use serde::Deserialize;
use ssd_guardian_core::{kelvin_to_celsius_int, telemetry_from_nvme_log, DriveMetadata, DriveTelemetry, ManufacturerSpecs};
use std::collections::HashMap;
use std::ffi::c_void;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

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
    fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> *mut c_void;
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
pub struct HardwareProbeResult {
    pub drive_key: String,
    pub serial: Option<String>,
    pub drive_index: u32,
    pub drive: DriveMetadata,
    pub telemetry: DriveTelemetry,
    pub specs: ManufacturerSpecs,
    pub raw_data_units_written: Option<u64>,
    pub raw_data_units_read: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct LogicalProcessSample {
    pub pid: u32,
    pub creation_time_ft: u64,
    pub start_time_utc: String,
    pub name: String,
    pub read_bytes: u64,
    pub write_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct LogicalProcessSnapshot {
    pub samples: HashMap<(u32, u64), LogicalProcessSample>,
    pub total_processes: usize,
    pub accessible_processes: usize,
    pub access_denied_processes: usize,
    pub physical_read_bytes: Option<u64>,
    pub physical_write_bytes: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PsDiskMetadata {
    device_id: Option<String>,
    friendly_name: Option<String>,
    serial_number: Option<String>,
    size_bytes: Option<u64>,
    bus_type: Option<String>,
    firmware_version: Option<String>,
    drive_letter: Option<String>,
}

pub fn current_iso_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    unix_secs_to_iso(secs)
}

pub fn filetime_to_iso_utc(ft: u64) -> String {
    const EPOCH_DIFF_SECS: u64 = 11_644_473_600;
    let unix_secs = (ft / 10_000_000).saturating_sub(EPOCH_DIFF_SECS);
    unix_secs_to_iso(unix_secs)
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

/// Discover primary SSD metadata once at startup (avoids spawning PowerShell on every poll!).
pub fn discover_primary_disk_metadata() -> PsDiskMetadataCache {
    let script = r#"
$disk = Get-PhysicalDisk -ErrorAction SilentlyContinue | Where-Object { $_.BusType -eq 'NVMe' -or $_.MediaType -eq 'SSD' } | Select-Object -First 1
if ($null -eq $disk) { $disk = Get-PhysicalDisk -ErrorAction SilentlyContinue | Select-Object -First 1 }
$part = if ($disk) { Get-Partition -DiskNumber ([int]$disk.DeviceId) -ErrorAction SilentlyContinue | Where-Object { $_.DriveLetter } | Select-Object -First 1 } else { $null }
[PSCustomObject]@{
  DeviceId = if ($disk) { [string]$disk.DeviceId } else { $null }
  FriendlyName = if ($disk) { $disk.FriendlyName } else { $null }
  SerialNumber = if ($disk) { $disk.SerialNumber } else { $null }
  SizeBytes = if ($disk) { [uint64]$disk.Size } else { $null }
  BusType = if ($disk) { [string]$disk.BusType } else { $null }
  FirmwareVersion = if ($disk) { $disk.FirmwareVersion } else { $null }
  DriveLetter = if ($part -and $part.DriveLetter) { "$($part.DriveLetter):" } else { $null }
} | ConvertTo-Json -Compress
"#;
    let fallback = PsDiskMetadataCache {
        drive_index: 0,
        drive_key: "PhysicalDrive0".to_string(),
        serial: None,
        drive: DriveMetadata {
            model: "Local NVMe Drive".to_string(),
            capacity_gb: None,
            interface: "NVMe".to_string(),
            pcie_link: None,
            firmware: None,
            drive_letter: Some("C:".to_string()),
        },
    };

    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(out) = cmd.output() else {
        return fallback;
    };
    let Ok(meta) = serde_json::from_str::<PsDiskMetadata>(String::from_utf8_lossy(&out.stdout).trim()) else {
        return fallback;
    };

    let drive_index = meta
        .device_id
        .as_deref()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let model = meta
        .friendly_name
        .unwrap_or_else(|| "Local NVMe Drive".to_string());
    let serial = meta.serial_number.map(|s| s.trim().to_string());
    let drive_key = match &serial {
        Some(s) if !s.is_empty() => format!("{model}::{s}"),
        _ => format!("{model}::disk{drive_index}"),
    };

    PsDiskMetadataCache {
        drive_index,
        drive_key,
        serial,
        drive: DriveMetadata {
            model,
            capacity_gb: meta
                .size_bytes
                .map(|b| (b as f64 / 1_000_000_000.0 * 10.0).round() / 10.0),
            interface: meta.bus_type.unwrap_or_else(|| "NVMe".to_string()),
            pcie_link: None,
            firmware: meta.firmware_version,
            drive_letter: meta.drive_letter,
        },
    }
}

#[derive(Debug, Clone)]
pub struct PsDiskMetadataCache {
    pub drive_index: u32,
    pub drive_key: String,
    pub serial: Option<String>,
    pub drive: DriveMetadata,
}

#[cfg(windows)]
pub fn probe_nvme_hardware(cache: &PsDiskMetadataCache) -> Result<HardwareProbeResult, String> {
    let path_str = format!("\\\\.\\PhysicalDrive{}", cache.drive_index);
    let wide: Vec<u16> = path_str.encode_utf16().chain(std::iter::once(0)).collect();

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
        return Err(format!("CreateFileW({path_str}) failed: Win32 {}", unsafe {
            GetLastError()
        }));
    }

    struct HandleGuard(*mut c_void);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0); }
        }
    }
    let _guard = HandleGuard(handle);

    let smart_bytes = query_nvme_protocol_data(handle, NVME_DATA_TYPE_LOG_PAGE, 2, 512)?;
    let log = ssd_guardian_core::NvmeRawSmartLog::parse(&smart_bytes)
        .map_err(|e| format!("NVMe SMART Log Page 02h parse error: {e}"))?;

    let specs = match query_nvme_protocol_data(handle, NVME_DATA_TYPE_IDENTIFY, 1, 4096) {
        Ok(id_bytes) if id_bytes.len() >= 270 => {
            let wctemp_k = u16::from_le_bytes([id_bytes[266], id_bytes[267]]);
            let cctemp_k = u16::from_le_bytes([id_bytes[268], id_bytes[269]]);
            ManufacturerSpecs {
                rated_tbw_tb: None,
                warning_temp_c: kelvin_to_celsius_int(wctemp_k),
                critical_temp_c: kelvin_to_celsius_int(cctemp_k),
                max_operating_temp_c: None,
                source_note: Some("NVMe Identify Controller (WCTEMP/CCTEMP)".to_string()),
            }
        }
        _ => ManufacturerSpecs::default(),
    };

    let ts = current_iso_timestamp();
    let telemetry = telemetry_from_nvme_log(&log, &ts);
    Ok(HardwareProbeResult {
        drive_key: cache.drive_key.clone(),
        serial: cache.serial.clone(),
        drive_index: cache.drive_index,
        drive: cache.drive.clone(),
        telemetry,
        specs,
        raw_data_units_written: u64::try_from(log.data_units_written).ok(),
        raw_data_units_read: u64::try_from(log.data_units_read).ok(),
    })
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
    in_buf[24..28].copy_from_slice(&40u32.to_le_bytes());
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
        return Err(format!("DeviceIoControl failed: Win32 {}", unsafe {
            GetLastError()
        }));
    }
    if (returned as usize) < 48 + payload_len {
        return Err(format!("Short IOCTL response: {returned} bytes"));
    }
    Ok(out_buf[48..48 + payload_len].to_vec())
}

#[cfg(not(windows))]
pub fn probe_nvme_hardware(_cache: &PsDiskMetadataCache) -> Result<HardwareProbeResult, String> {
    Err("Windows only".to_string())
}

#[cfg(windows)]
pub fn snapshot_logical_processes(include_phys_perf: bool) -> LogicalProcessSnapshot {
    snapshot_logical_processes_for_drive(if include_phys_perf { Some(0) } else { None })
}

#[cfg(windows)]
pub fn snapshot_logical_processes_for_drive(drive_index: Option<u32>) -> LogicalProcessSnapshot {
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
                let ph = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
                if ph.is_null() {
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
                    let ok_io = unsafe { GetProcessIoCounters(ph, &mut io) } != 0;
                    let ok_tm = unsafe { GetProcessTimes(ph, &mut ct, &mut et, &mut kt, &mut ut) } != 0;
                    unsafe { CloseHandle(ph) };
                    if ok_io && ok_tm {
                        accessible_processes += 1;
                        samples.insert(
                            (pid, ct),
                            LogicalProcessSample {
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
        unsafe { CloseHandle(snap) };
    }

    let (physical_read_bytes, physical_write_bytes) = if let Some(idx) = drive_index {
        query_physical_disk_perf_raw_for(idx)
    } else {
        (None, None)
    };

    LogicalProcessSnapshot {
        samples,
        total_processes,
        accessible_processes,
        access_denied_processes,
        physical_read_bytes,
        physical_write_bytes,
    }
}

#[cfg(not(windows))]
pub fn snapshot_logical_processes(include_phys_perf: bool) -> LogicalProcessSnapshot {
    snapshot_logical_processes_for_drive(if include_phys_perf { Some(0) } else { None })
}

#[cfg(not(windows))]
pub fn snapshot_logical_processes_for_drive(_drive_index: Option<u32>) -> LogicalProcessSnapshot {
    LogicalProcessSnapshot {
        samples: HashMap::new(),
        total_processes: 0,
        accessible_processes: 0,
        access_denied_processes: 0,
        physical_read_bytes: None,
        physical_write_bytes: None,
    }
}

const IOCTL_DISK_PERFORMANCE: u32 = 0x0007_0020;

#[cfg(windows)]
fn query_physical_disk_perf_raw_for(drive_index: u32) -> (Option<u64>, Option<u64>) {
    let wide: Vec<u16> = format!("\\\\.\\PhysicalDrive{drive_index}\0")
        .encode_utf16()
        .collect();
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
