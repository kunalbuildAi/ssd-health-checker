use serde::Deserialize;
use ssd_guardian_core::{
    kelvin_to_celsius_int, telemetry_from_nvme_log, AppWriteSample, AttributionKind,
    ConfidenceLevel, DataSource, DriveAnalysisInput, DriveMetadata, DriveTelemetry,
    IoMeasurementScope, LiveMonitoringDiagnostics, ManufacturerSpecs, NvmeRawSmartLog,
    PhysicalDiskIoDelta, TelemetryHistory,
};
use std::collections::HashMap;
use std::ffi::c_void;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// Win32 constants
const OPEN_EXISTING: u32 = 3;
const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;
const INVALID_HANDLE_VALUE: isize = -1;
const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
const STORAGE_ADAPTER_PROTOCOL_SPECIFIC_PROPERTY: u32 = 49;
const PROPERTY_STANDARD_QUERY: u32 = 0;
const PROTOCOL_TYPE_NVME: u32 = 3;
const NVME_DATA_TYPE_IDENTIFY: u32 = 1;
const NVME_DATA_TYPE_LOG_PAGE: u32 = 2;

const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const MAX_PATH: usize = 260;

#[repr(C)]
struct IoCounters {
    read_operation_count: u64,
    write_operation_count: u64,
    other_operation_count: u64,
    read_transfer_count: u64,
    write_transfer_count: u64,
    other_transfer_count: u64,
}

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; MAX_PATH],
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(
        lp_file_name: *const u16,
        dw_desired_access: u32,
        dw_share_mode: u32,
        lp_security_attributes: *mut c_void,
        dw_creation_disposition: u32,
        dw_flags_and_attributes: u32,
        h_template_file: *mut c_void,
    ) -> *mut c_void;

    fn DeviceIoControl(
        h_device: *mut c_void,
        dw_io_control_code: u32,
        lp_in_buffer: *const c_void,
        n_in_buffer_size: u32,
        lp_out_buffer: *mut c_void,
        n_out_buffer_size: u32,
        lp_bytes_returned: *mut u32,
        lp_overlapped: *mut c_void,
    ) -> i32;

    fn CloseHandle(h_object: *mut c_void) -> i32;
    fn GetLastError() -> u32;

    fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> *mut c_void;
    fn Process32FirstW(h_snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(h_snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;

    fn OpenProcess(
        dw_desired_access: u32,
        b_inherit_handle: i32,
        dw_process_id: u32,
    ) -> *mut c_void;

    fn GetProcessIoCounters(h_process: *mut c_void, lp_io_counters: *mut IoCounters) -> i32;
    fn GetProcessTimes(
        h_process: *mut c_void,
        lp_creation_time: *mut u64,
        lp_exit_time: *mut u64,
        lp_kernel_time: *mut u64,
        lp_user_time: *mut u64,
    ) -> i32;
}

#[derive(Debug, Clone)]
pub struct TrackedProcessSample {
    pub pid: u32,
    pub creation_time_ft: u64,
    pub start_time_utc: String,
    pub name: String,
    pub read_bytes: u64,
    pub write_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct ProcessDeltaRecord {
    pub pid: u32,
    pub name: String,
    pub start_time_utc: String,
    pub read_bytes_delta: u64,
    pub write_bytes_delta: u64,
    #[allow(dead_code)]
    pub cumulative_read_bytes: u64,
    #[allow(dead_code)]
    pub cumulative_write_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct ProcessSnapshotSummary {
    pub samples: HashMap<(u32, u64), TrackedProcessSample>,
    pub total_processes: usize,
    pub accessible_processes: usize,
    pub access_denied_processes: usize,
    pub physical_read_bytes: Option<u64>,
    pub physical_write_bytes: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct ProcessDeltaReport {
    pub deltas: Vec<ProcessDeltaRecord>,
    pub sampling_interval_secs: u32,
    pub total_processes: usize,
    pub accessible_processes: usize,
    pub access_denied_processes: usize,
    pub terminated_processes_observed: usize,
    pub pid_reuses_detected: usize,
    pub physical_disk_delta: Option<PhysicalDiskIoDelta>,
}

pub struct CollectorState {
    inner: Mutex<CollectorInner>,
}

struct CollectorInner {
    prev_snapshot: Option<ProcessSnapshotSummary>,
    prev_instant: Option<Instant>,
    prev_unsafe_shutdowns: Option<u64>,
    prev_media_errors: Option<u64>,
    prev_error_log_entries: Option<u64>,
    prev_temperature_c: Option<i32>,
    last_successful_collection: Option<String>,
}

impl CollectorState {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(CollectorInner {
                prev_snapshot: None,
                prev_instant: None,
                prev_unsafe_shutdowns: None,
                prev_media_errors: None,
                prev_error_log_entries: None,
                prev_temperature_c: None,
                last_successful_collection: None,
            }),
        }
    }

    pub fn collect_live_windows_drive(&self) -> Result<DriveAnalysisInput, String> {
        collect_live_windows_drive_with_state(Some(self))
    }
}

impl Default for CollectorState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PsDiskMetadata {
    device_id: Option<String>,
    friendly_name: Option<String>,
    size_bytes: Option<u64>,
    bus_type: Option<String>,
    firmware_version: Option<String>,
    drive_letter: Option<String>,
}

pub fn filetime_to_iso_utc(ft: u64) -> String {
    // Windows FILETIME: 100-nanosecond intervals since 1601-01-01.
    const EPOCH_DIFF_SECS: u64 = 11_644_473_600;
    let total_secs = ft / 10_000_000;
    let unix_secs = total_secs.saturating_sub(EPOCH_DIFF_SECS);
    unix_secs_to_iso(unix_secs)
}

pub fn current_iso_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    unix_secs_to_iso(secs)
}

fn unix_secs_to_iso(secs: u64) -> String {
    let days_since_epoch = secs / 86_400;
    let sod = secs % 86_400;
    let hour = sod / 3_600;
    let min = (sod % 3_600) / 60;
    let sec = sod % 60;
    let (year, month, day) = civil_from_days(days_since_epoch as i64);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}Z")
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y, m as u32, d as u32)
}

#[cfg(windows)]
pub fn query_nvme_smart_and_identify(
    drive_index: u32,
) -> Result<(NvmeRawSmartLog, Option<(Option<i32>, Option<i32>)>), String> {
    let path_str = format!("\\\\.\\PhysicalDrive{drive_index}");
    let wide: Vec<u16> = path_str.encode_utf16().chain(std::iter::once(0)).collect();

    // dwDesiredAccess = 0 (metadata query) succeeds on NVMe IOCTL_STORAGE_QUERY_PROPERTY without elevation.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };

    if handle as isize == INVALID_HANDLE_VALUE || handle.is_null() {
        let err = unsafe { GetLastError() };
        return Err(format!("CreateFileW({path_str}, 0) failed with Win32 error {err}"));
    }

    struct HandleGuard(*mut c_void);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    let _guard = HandleGuard(handle);

    let smart_bytes = query_nvme_protocol_data(handle, NVME_DATA_TYPE_LOG_PAGE, 2, 512)?;
    let smart_log = NvmeRawSmartLog::parse(&smart_bytes)
        .map_err(|e| format!("NVMe SMART Log Page 02h validation failed: {e}"))?;

    let identify_thresholds = match query_nvme_protocol_data(handle, NVME_DATA_TYPE_IDENTIFY, 1, 4096) {
        Ok(id_bytes) if id_bytes.len() >= 270 => {
            let wctemp_k = u16::from_le_bytes([id_bytes[266], id_bytes[267]]);
            let cctemp_k = u16::from_le_bytes([id_bytes[268], id_bytes[269]]);
            Some((
                kelvin_to_celsius_int(wctemp_k),
                kelvin_to_celsius_int(cctemp_k),
            ))
        }
        _ => None,
    };

    Ok((smart_log, identify_thresholds))
}

#[cfg(windows)]
fn query_nvme_protocol_data(
    handle: *mut c_void,
    data_type: u32,
    request_value: u32,
    payload_len: usize,
) -> Result<Vec<u8>, String> {
    let mut in_buf = vec![0u8; 48];
    in_buf[0..4].copy_from_slice(&STORAGE_ADAPTER_PROTOCOL_SPECIFIC_PROPERTY.to_le_bytes());
    in_buf[4..8].copy_from_slice(&PROPERTY_STANDARD_QUERY.to_le_bytes());
    in_buf[8..12].copy_from_slice(&PROTOCOL_TYPE_NVME.to_le_bytes());
    in_buf[12..16].copy_from_slice(&data_type.to_le_bytes());
    in_buf[16..20].copy_from_slice(&request_value.to_le_bytes());
    in_buf[20..24].copy_from_slice(&0u32.to_le_bytes());
    in_buf[24..28].copy_from_slice(&40u32.to_le_bytes()); // ProtocolDataOffset
    in_buf[28..32].copy_from_slice(&(payload_len as u32).to_le_bytes());

    let mut out_buf = vec![0u8; 48 + payload_len];
    let mut returned: u32 = 0;

    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            in_buf.as_ptr() as *const c_void,
            in_buf.len() as u32,
            out_buf.as_mut_ptr() as *mut c_void,
            out_buf.len() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };

    if ok == 0 {
        let err = unsafe { GetLastError() };
        return Err(format!(
            "DeviceIoControl(IOCTL_STORAGE_QUERY_PROPERTY, data_type={data_type}, req={request_value}) failed with Win32 error {err}"
        ));
    }

    if (returned as usize) < 48 + payload_len {
        return Err(format!(
            "Short IOCTL response: expected >= {} bytes, got {}",
            48 + payload_len,
            returned
        ));
    }

    let offset_in_spec = u32::from_le_bytes([out_buf[24], out_buf[25], out_buf[26], out_buf[27]]) as usize;
    let start = if offset_in_spec >= 40 && 8 + offset_in_spec + payload_len <= out_buf.len() {
        8 + offset_in_spec
    } else {
        48
    };

    Ok(out_buf[start..start + payload_len].to_vec())
}

#[cfg(not(windows))]
pub fn query_nvme_smart_and_identify(
    _drive_index: u32,
) -> Result<(NvmeRawSmartLog, Option<(Option<i32>, Option<i32>)>), String> {
    Err("Windows NVMe IOCTL collector only runs on Windows".to_string())
}

#[cfg(windows)]
pub fn snapshot_processes_win32(include_phys_disk: bool) -> ProcessSnapshotSummary {
    let mut samples = HashMap::new();
    let mut total_processes = 0usize;
    let mut accessible_processes = 0usize;
    let mut access_denied_processes = 0usize;

    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap as isize != INVALID_HANDLE_VALUE && !snap.is_null() {
        let mut entry = ProcessEntry32W {
            dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0u16; MAX_PATH],
        };

        let mut has_next = unsafe { Process32FirstW(snap, &mut entry) };
        while has_next != 0 {
            total_processes += 1;
            let pid = entry.th32_process_id;
            let end = entry
                .sz_exe_file
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(MAX_PATH);
            let name = String::from_utf16_lossy(&entry.sz_exe_file[..end]);

            if pid > 0 {
                let proc_h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
                if proc_h.is_null() {
                    access_denied_processes += 1;
                } else {
                    let mut io = IoCounters {
                        read_operation_count: 0,
                        write_operation_count: 0,
                        other_operation_count: 0,
                        read_transfer_count: 0,
                        write_transfer_count: 0,
                        other_transfer_count: 0,
                    };
                    let mut ct = 0u64;
                    let mut et = 0u64;
                    let mut kt = 0u64;
                    let mut ut = 0u64;

                    let ok_io = unsafe { GetProcessIoCounters(proc_h, &mut io) } != 0;
                    let ok_times =
                        unsafe { GetProcessTimes(proc_h, &mut ct, &mut et, &mut kt, &mut ut) } != 0;
                    unsafe {
                        CloseHandle(proc_h);
                    }

                    if ok_io && ok_times {
                        accessible_processes += 1;
                        samples.insert(
                            (pid, ct),
                            TrackedProcessSample {
                                pid,
                                creation_time_ft: ct,
                                start_time_utc: filetime_to_iso_utc(ct),
                                name,
                                read_bytes: io.read_transfer_count,
                                write_bytes: io.write_transfer_count,
                            },
                        );
                    } else {
                        access_denied_processes += 1;
                    }
                }
            }

            has_next = unsafe { Process32NextW(snap, &mut entry) };
        }
        unsafe {
            CloseHandle(snap);
        }
    }

    let (physical_read_bytes, physical_write_bytes) = if include_phys_disk {
        query_physical_disk_perf_raw()
    } else {
        (None, None)
    };

    ProcessSnapshotSummary {
        samples,
        total_processes,
        accessible_processes,
        access_denied_processes,
        physical_read_bytes,
        physical_write_bytes,
    }
}

#[cfg(not(windows))]
pub fn snapshot_processes_win32(_include_phys_disk: bool) -> ProcessSnapshotSummary {
    ProcessSnapshotSummary {
        samples: HashMap::new(),
        total_processes: 0,
        accessible_processes: 0,
        access_denied_processes: 0,
        physical_read_bytes: None,
        physical_write_bytes: None,
    }
}

/// Compute safe process I/O deltas keyed by `(pid, creation_time_ft)` to catch PID reuse and termination.
pub fn compute_process_deltas(
    prev: &ProcessSnapshotSummary,
    curr: &ProcessSnapshotSummary,
    interval_secs: u32,
) -> ProcessDeltaReport {
    let mut prev_by_pid: HashMap<u32, u64> = HashMap::new();
    for &(pid, ct) in prev.samples.keys() {
        prev_by_pid.insert(pid, ct);
    }

    let mut terminated_processes_observed = 0usize;
    for key in prev.samples.keys() {
        if !curr.samples.contains_key(key) {
            terminated_processes_observed += 1;
        }
    }

    let mut pid_reuses_detected = 0usize;
    let mut deltas = Vec::new();
    let mut total_proc_read_delta = 0u64;
    let mut total_proc_write_delta = 0u64;

    for (key, cur_sample) in &curr.samples {
        let (read_delta, write_delta) = if let Some(prev_sample) = prev.samples.get(key) {
            (
                cur_sample.read_bytes.saturating_sub(prev_sample.read_bytes),
                cur_sample.write_bytes.saturating_sub(prev_sample.write_bytes),
            )
        } else {
            if let Some(&old_ct) = prev_by_pid.get(&cur_sample.pid) {
                if old_ct != cur_sample.creation_time_ft {
                    pid_reuses_detected += 1;
                }
            }
            // Newly spawned or PID-reused process: its entire lifetime I/O happened inside this window.
            (cur_sample.read_bytes, cur_sample.write_bytes)
        };

        total_proc_read_delta = total_proc_read_delta.saturating_add(read_delta);
        total_proc_write_delta = total_proc_write_delta.saturating_add(write_delta);

        if write_delta > 0 || read_delta > 0 {
            deltas.push(ProcessDeltaRecord {
                pid: cur_sample.pid,
                name: cur_sample.name.clone(),
                start_time_utc: cur_sample.start_time_utc.clone(),
                read_bytes_delta: read_delta,
                write_bytes_delta: write_delta,
                cumulative_read_bytes: cur_sample.read_bytes,
                cumulative_write_bytes: cur_sample.write_bytes,
            });
        }
    }

    deltas.sort_by(|a, b| {
        b.write_bytes_delta
            .cmp(&a.write_bytes_delta)
            .then_with(|| b.read_bytes_delta.cmp(&a.read_bytes_delta))
    });

    let physical_disk_delta = match (
        prev.physical_read_bytes,
        curr.physical_read_bytes,
        prev.physical_write_bytes,
        curr.physical_write_bytes,
    ) {
        (Some(pr), Some(cr), Some(pw), Some(cw)) => Some(PhysicalDiskIoDelta {
            drive_label: "0 C:".to_string(),
            physical_read_bytes_delta: cr.saturating_sub(pr),
            physical_write_bytes_delta: cw.saturating_sub(pw),
            accessible_process_read_bytes_delta: total_proc_read_delta,
            accessible_process_write_bytes_delta: total_proc_write_delta,
            sampling_interval_secs: interval_secs.max(1),
            terminated_processes_observed,
            pid_reuses_detected,
        }),
        _ => None,
    };

    ProcessDeltaReport {
        deltas,
        sampling_interval_secs: interval_secs.max(1),
        total_processes: curr.total_processes,
        accessible_processes: curr.accessible_processes,
        access_denied_processes: curr.access_denied_processes,
        terminated_processes_observed,
        pid_reuses_detected,
        physical_disk_delta,
    }
}

#[cfg(windows)]
fn query_physical_disk_perf_raw() -> (Option<u64>, Option<u64>) {
    const IOCTL_DISK_PERFORMANCE: u32 = 0x0007_0020;
    let wide: Vec<u16> = "\\\\.\\PhysicalDrive0\0".encode_utf16().collect();
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if handle as isize == INVALID_HANDLE_VALUE || handle.is_null() {
        return (None, None);
    }
    let mut out_buf = [0u8; 128];
    let mut returned: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_DISK_PERFORMANCE,
            std::ptr::null(),
            0,
            out_buf.as_mut_ptr() as *mut c_void,
            out_buf.len() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    unsafe { CloseHandle(handle) };
    if ok != 0 && returned >= 16 {
        let bytes_read = i64::from_le_bytes(out_buf[0..8].try_into().unwrap_or([0; 8])).max(0) as u64;
        let bytes_written = i64::from_le_bytes(out_buf[8..16].try_into().unwrap_or([0; 8])).max(0) as u64;
        (Some(bytes_read), Some(bytes_written))
    } else {
        (None, None)
    }
}

#[cfg(not(windows))]
fn query_physical_disk_perf_raw() -> (Option<u64>, Option<u64>) {
    (None, None)
}

fn query_windows_disk_metadata() -> PsDiskMetadata {
    let script = r#"
$disk = Get-PhysicalDisk -ErrorAction SilentlyContinue | Where-Object { $_.BusType -eq 'NVMe' -or $_.MediaType -eq 'SSD' } | Select-Object -First 1
if ($null -eq $disk) { $disk = Get-PhysicalDisk -ErrorAction SilentlyContinue | Select-Object -First 1 }
$part = if ($disk) { Get-Partition -DiskNumber ([int]$disk.DeviceId) -ErrorAction SilentlyContinue | Where-Object { $_.DriveLetter } | Select-Object -First 1 } else { $null }
[PSCustomObject]@{
  DeviceId = if ($disk) { [string]$disk.DeviceId } else { $null }
  FriendlyName = if ($disk) { $disk.FriendlyName } else { $null }
  SizeBytes = if ($disk) { [uint64]$disk.Size } else { $null }
  BusType = if ($disk) { [string]$disk.BusType } else { $null }
  FirmwareVersion = if ($disk) { $disk.FirmwareVersion } else { $null }
  DriveLetter = if ($part -and $part.DriveLetter) { "$($part.DriveLetter):" } else { $null }
} | ConvertTo-Json -Compress
"#;
    let Ok(out) = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
    else {
        return PsDiskMetadata {
            device_id: Some("0".to_string()),
            friendly_name: None,
            size_bytes: None,
            bus_type: None,
            firmware_version: None,
            drive_letter: None,
        };
    };

    serde_json::from_str::<PsDiskMetadata>(String::from_utf8_lossy(&out.stdout).trim()).unwrap_or(
        PsDiskMetadata {
            device_id: Some("0".to_string()),
            friendly_name: None,
            size_bytes: None,
            bus_type: None,
            firmware_version: None,
            drive_letter: None,
        },
    )
}

pub fn collect_live_windows_drive_with_state(
    state: Option<&CollectorState>,
) -> Result<DriveAnalysisInput, String> {
    let now_iso = current_iso_timestamp();
    let meta = query_windows_disk_metadata();
    let drive_index: u32 = meta
        .device_id
        .as_deref()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let mut collection_errors = Vec::new();
    let (telemetry, specs, smart_access_status) = match query_nvme_smart_and_identify(drive_index) {
        Ok((raw_log, thresholds)) => {
            let t = telemetry_from_nvme_log(&raw_log, &now_iso);
            let specs = match thresholds {
                Some((warn_c, crit_c)) => ManufacturerSpecs {
                    rated_tbw_tb: None, // Not exposed by NVMe Identify Controller; never fabricate.
                    warning_temp_c: warn_c,
                    critical_temp_c: crit_c,
                    max_operating_temp_c: None,
                    source_note: Some("NVMe Identify Controller (WCTEMP/CCTEMP)".to_string()),
                },
                None => ManufacturerSpecs::default(),
            };
            (
                t,
                specs,
                format!(
                    "NVMe Log Page 02h + Identify Controller OK on \\\\.\\PhysicalDrive{drive_index} (non-admin IOCTL_STORAGE_QUERY_PROPERTY); CIM StorageReliabilityCounter requires admin"
                ),
            )
        }
        Err(err) => {
            collection_errors.push(err.clone());
            (
                DriveTelemetry {
                    data_source: DataSource::CorruptedOrUnavailable,
                    collected_at: now_iso.clone(),
                    telemetry_error: Some(err.clone()),
                    ..Default::default()
                },
                ManufacturerSpecs::default(),
                format!("Failed: {err}"),
            )
        }
    };

    // Process snapshot + real sampling interval delta
    let delta_report = if let Some(st) = state {
        let mut guard = st.inner.lock().map_err(|_| "Collector lock poisoned".to_string())?;
        if guard.prev_snapshot.is_none() {
            let first = snapshot_processes_win32(true);
            guard.prev_snapshot = Some(first);
            guard.prev_instant = Some(Instant::now());
            drop(guard);
            // Short 1s baseline interval on cold start so real deltas are observed immediately.
            std::thread::sleep(Duration::from_secs(1));
            guard = st.inner.lock().map_err(|_| "Collector lock poisoned".to_string())?;
        }

        let curr_snap = snapshot_processes_win32(true);
        let elapsed_secs = guard
            .prev_instant
            .map(|i| i.elapsed().as_secs().max(1) as u32)
            .unwrap_or(1);

        let delta = guard
            .prev_snapshot
            .as_ref()
            .map(|prev| compute_process_deltas(prev, &curr_snap, elapsed_secs))
            .unwrap_or(ProcessDeltaReport {
                deltas: vec![],
                sampling_interval_secs: elapsed_secs,
                total_processes: curr_snap.total_processes,
                accessible_processes: curr_snap.accessible_processes,
                access_denied_processes: curr_snap.access_denied_processes,
                terminated_processes_observed: 0,
                pid_reuses_detected: 0,
                physical_disk_delta: None,
            });

        let history = TelemetryHistory {
            previous_unsafe_shutdowns: guard.prev_unsafe_shutdowns,
            previous_media_errors: guard.prev_media_errors,
            previous_error_info_log_entries: guard.prev_error_log_entries,
            previous_temperature_c: guard.prev_temperature_c,
            observation_window_minutes: Some((elapsed_secs / 60).max(1)),
            system_idle: None,
        };

        guard.prev_snapshot = Some(curr_snap);
        guard.prev_instant = Some(Instant::now());
        if telemetry.telemetry_error.is_none() {
            guard.prev_unsafe_shutdowns = telemetry.unsafe_shutdowns;
            guard.prev_media_errors = telemetry.media_errors;
            guard.prev_error_log_entries = telemetry.error_info_log_entries;
            guard.prev_temperature_c = telemetry.temperature_c;
            guard.last_successful_collection = Some(now_iso.clone());
        }

        (delta, history, guard.last_successful_collection.clone())
    } else {
        let s1 = snapshot_processes_win32(true);
        std::thread::sleep(Duration::from_secs(1));
        let s2 = snapshot_processes_win32(true);
        let d = compute_process_deltas(&s1, &s2, 1);
        (d, TelemetryHistory::default(), Some(now_iso.clone()))
    };

    let (delta, history, last_ok) = delta_report;

    let app_writes: Vec<AppWriteSample> = delta
        .deltas
        .iter()
        .filter(|d| d.write_bytes_delta > 0)
        .take(6)
        .map(|d| AppWriteSample {
            app_name: d.name.clone(),
            data_written_bytes: d.write_bytes_delta,
            measurement_period_minutes: (delta.sampling_interval_secs / 60).max(1),
            baseline_bytes_per_period: None,
            attribution: AttributionKind::Estimated,
            pid: Some(d.pid),
            process_start_time: Some(d.start_time_utc.clone()),
            read_bytes: Some(d.read_bytes_delta),
            sampling_interval_secs: Some(delta.sampling_interval_secs),
            associated_drive: None, // GetProcessIoCounters covers logical process I/O across files/pipes/network.
            attribution_confidence: ConfidenceLevel::Medium,
            io_scope: IoMeasurementScope::LogicalProcessIo,
        })
        .collect();

    let mut unsupported_metrics = vec![
        "Manufacturer Rated TBW (not in NVMe SMART/Identify)".to_string(),
        "Per-process physical drive mapping (GetProcessIoCounters is logical I/O only)".to_string(),
        "Temperature Sensors 3–8 (hardware returned 0 K / unsupported)".to_string(),
    ];
    if telemetry.temperature_sensor_2_c.is_none() {
        unsupported_metrics.push("Temperature Sensor 2".to_string());
    }

    let model_name = meta
        .friendly_name
        .unwrap_or_else(|| "Local NVMe Drive".to_string());

    let diagnostics = LiveMonitoringDiagnostics {
        collector_status: if collection_errors.is_empty() {
            "Active (Windows NVMe IOCTL + Process I/O)".to_string()
        } else {
            "Degraded".to_string()
        },
        last_successful_collection: last_ok,
        ssd_detection_status: format!(
            "Detected {} on \\\\.\\PhysicalDrive{drive_index} ({})",
            model_name,
            meta.drive_letter.as_deref().unwrap_or("no drive letter")
        ),
        smart_access_status,
        process_monitoring_status: format!(
            "Active via Win32 GetProcessIoCounters ({}/{} accessible, {} protected/denied, {} exited, {} PID reuses, {}s window)",
            delta.accessible_processes,
            delta.total_processes,
            delta.access_denied_processes,
            delta.terminated_processes_observed,
            delta.pid_reuses_detected,
            delta.sampling_interval_secs
        ),
        unsupported_metrics,
        collection_errors,
        measurement_source: if telemetry.telemetry_error.is_none() {
            "Live Hardware (NVMe SMART Log 02h) + Windows Process I/O".to_string()
        } else {
            "Unavailable (Hardware Collection Error)".to_string()
        },
        last_update_time: now_iso,
        is_live_hardware: telemetry.telemetry_error.is_none(),
        physical_disk_delta: delta.physical_disk_delta,
    };

    Ok(DriveAnalysisInput {
        drive: DriveMetadata {
            model: model_name,
            capacity_gb: meta
                .size_bytes
                .map(|b| (b as f64 / 1_000_000_000.0 * 10.0).round() / 10.0),
            interface: meta.bus_type.unwrap_or_else(|| "NVMe".to_string()),
            pcie_link: None, // Not exposed by Get-PhysicalDisk without PCI config space query.
            firmware: meta.firmware_version,
            drive_letter: meta.drive_letter,
        },
        telemetry,
        specs,
        history,
        app_writes,
        is_fixture_data: false,
        diagnostics: Some(diagnostics),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_snap(
        entries: Vec<(u32, u64, &str, u64, u64)>,
        phys_r: Option<u64>,
        phys_w: Option<u64>,
    ) -> ProcessSnapshotSummary {
        let mut samples = HashMap::new();
        for (pid, ct, name, r, w) in entries {
            samples.insert(
                (pid, ct),
                TrackedProcessSample {
                    pid,
                    creation_time_ft: ct,
                    start_time_utc: filetime_to_iso_utc(ct),
                    name: name.to_string(),
                    read_bytes: r,
                    write_bytes: w,
                },
            );
        }
        ProcessSnapshotSummary {
            total_processes: samples.len(),
            accessible_processes: samples.len(),
            access_denied_processes: 0,
            samples,
            physical_read_bytes: phys_r,
            physical_write_bytes: phys_w,
        }
    }

    #[test]
    fn compute_process_deltas_handles_pid_reuse_and_process_termination() {
        // Previous snapshot:
        // - PID 4242 (old creation time 133000000000000000) wrote 900 MB
        // - PID 5001 (exiting process) wrote 200 MB
        // - PID 7777 (steady process) wrote 100 MB
        let prev = make_snap(
            vec![
                (4242, 133_000_000_000_000_000, "old_worker.exe", 10_000, 900_000_000),
                (5001, 133_000_000_100_000_000, "exited_job.exe", 5_000, 200_000_000),
                (7777, 133_000_000_200_000_000, "chrome.exe", 50_000_000, 100_000_000),
            ],
            Some(1_000_000_000),
            Some(2_000_000_000),
        );

        // Current snapshot:
        // - PID 4242 was REUSED by a brand-new process (different creation time!) that wrote 12 MB
        // - PID 5001 terminated
        // - PID 7777 wrote +40 MB
        let curr = make_snap(
            vec![
                (4242, 133_000_005_000_000_000, "reused_new.exe", 1_000_000, 12_000_000),
                (7777, 133_000_000_200_000_000, "chrome.exe", 75_000_000, 140_000_000),
            ],
            Some(1_025_000_000),
            Some(2_055_000_000),
        );

        let report = compute_process_deltas(&prev, &curr, 5);
        assert_eq!(report.pid_reuses_detected, 1);
        assert_eq!(report.terminated_processes_observed, 2); // old 4242 + 5001

        let chrome = report.deltas.iter().find(|d| d.pid == 7777).expect("chrome delta");
        assert_eq!(chrome.write_bytes_delta, 40_000_000);
        assert_eq!(chrome.read_bytes_delta, 25_000_000);

        // PID 4242 must report its own 12 MB without subtracting old_worker.exe's 900 MB!
        let reused = report.deltas.iter().find(|d| d.pid == 4242).expect("reused pid delta");
        assert_eq!(reused.name, "reused_new.exe");
        assert_eq!(reused.write_bytes_delta, 12_000_000);
        assert_eq!(reused.read_bytes_delta, 1_000_000);

        let phys = report.physical_disk_delta.expect("physical delta");
        assert_eq!(phys.physical_write_bytes_delta, 55_000_000);
        assert_eq!(phys.accessible_process_write_bytes_delta, 52_000_000);
        assert_eq!(phys.pid_reuses_detected, 1);
    }

    #[cfg(windows)]
    #[test]
    fn windows_live_nvme_smart_and_process_termination_probe() {
        // 1. Validate real PhysicalDrive0 NVMe Log Page 02h + Identify Controller
        let (log, thresholds) = query_nvme_smart_and_identify(0)
            .expect("PhysicalDrive0 NVMe SMART Log 02h should be readable via IOCTL");
        assert!(log.available_spare_pct <= 100);
        assert!(log.composite_temperature_kelvin.is_some());
        assert!(thresholds.is_some());

        // 2. Spawn a real short-lived child process, snapshot before and after termination
        let snap1 = snapshot_processes_win32(false);
        assert!(snap1.accessible_processes > 10);

        let mut child = Command::new("cmd")
            .args(["/C", "echo test > NUL"])
            .spawn()
            .expect("spawn child process");
        let child_pid = child.id();
        let _ = child.wait();

        let snap2 = snapshot_processes_win32(false);
        // Ensure delta calculation handles live processes cleanly without panicking
        let delta = compute_process_deltas(&snap1, &snap2, 1);
        assert!(delta.accessible_processes > 0);
        assert!(
            !snap2.samples.keys().any(|(pid, _)| *pid == child_pid),
            "exited child process should not linger as active in snap2"
        );
    }
}
