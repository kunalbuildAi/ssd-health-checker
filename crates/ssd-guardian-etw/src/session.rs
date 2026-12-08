use crate::aggregator::{EtwDiskAggregator, EtwDriveStats, EtwProcessStats};
use crate::parser::{
    parse_disk_io_type_group1, DiskIoEvent, DISK_IO_PROVIDER_GUID_BYTES, MS_KERNEL_DISK_GUID_BYTES,
};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

pub const MAX_ETW_QUEUE_CAPACITY: usize = 8192;
const EVENT_TRACE_REAL_TIME_MODE: u32 = 0x0000_0100;
const EVENT_TRACE_SYSTEM_LOGGER_MODE: u32 = 0x0200_0000;
const PROCESS_TRACE_MODE_REAL_TIME: u32 = 0x0000_0100;
const PROCESS_TRACE_MODE_EVENT_RECORD: u32 = 0x1000_0000;
const EVENT_TRACE_CONTROL_STOP: u32 = 1;
const EVENT_TRACE_FLAG_DISK_IO: u32 = 0x0000_0100;
const WNODE_FLAG_TRACED_GUID: u32 = 0x0002_0000;
const EVENT_HEADER_FLAG_64_BIT_HEADER: u16 = 0x0040;
const EVENT_CONTROL_CODE_ENABLE_PROVIDER: u32 = 1;
const TRACE_LEVEL_INFORMATION: u8 = 4;
const SYSTEM_TRACE_CONTROL_GUID_BYTES: [u8; 16] = [
    0xad, 0x4a, 0x81, 0x9e, 0x04, 0x32, 0xd2, 0x11, 0x9a, 0x82, 0x00, 0x60, 0x08, 0xa8, 0x69, 0x39,
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EtwSessionStatus {
    ActiveRealTime,
    AccessDenied { win32_error: u32, detail: String },
    Failed { win32_error: u32, detail: String },
    Stopped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EtwTelemetrySnapshot {
    pub status: EtwSessionStatus,
    pub queue_capacity: usize,
    pub queue_depth: usize,
    pub dropped_events: u64,
    pub events_processed: u64,
    pub duplicate_events_ignored: u64,
    pub processes: Vec<EtwProcessStats>,
    pub drives: Vec<EtwDriveStats>,
}

/// Bounded MPSC queue wrapper tracking dropped events under burst load.
pub struct BoundedEtwQueue {
    tx: SyncSender<DiskIoEvent>,
    rx: Mutex<Option<Receiver<DiskIoEvent>>>,
    depth: Arc<AtomicU64>,
    dropped: Arc<AtomicU64>,
    capacity: usize,
}

impl BoundedEtwQueue {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        let (tx, rx) = sync_channel(cap);
        Self {
            tx,
            rx: Mutex::new(Some(rx)),
            depth: Arc::new(AtomicU64::new(0)),
            dropped: Arc::new(AtomicU64::new(0)),
            capacity: cap,
        }
    }

    pub fn try_push(&self, ev: DiskIoEvent) -> bool {
        match self.tx.try_send(ev) {
            Ok(()) => {
                self.depth.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    pub fn take_receiver(&self) -> Option<Receiver<DiskIoEvent>> {
        self.rx.lock().ok().and_then(|mut g| g.take())
    }

    pub fn decrement_depth(&self) {
        let _ = self.depth.try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
            Some(v.saturating_sub(1))
        });
    }

    pub fn current_depth(&self) -> usize {
        self.depth.load(Ordering::Relaxed) as usize
    }

    pub fn dropped_count(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }
}

#[cfg(windows)]
#[repr(C)]
struct EventHeader {
    size: u16,
    header_type: u16,
    flags: u16,
    event_property: u16,
    thread_id: u32,
    process_id: u32,
    time_stamp: i64,
    provider_id: [u8; 16],
    id: u16,
    version: u8,
    channel: u8,
    level: u8,
    opcode: u8,
    task: u16,
    keyword: u64,
    kernel_time: u32,
    user_time: u32,
    activity_id: [u8; 16],
}

#[cfg(windows)]
#[repr(C)]
struct EventRecord {
    event_header: EventHeader,
    buffer_context: [u8; 8],
    extended_data_count: u16,
    user_data_length: u16,
    extended_data: *mut c_void,
    user_data: *mut c_void,
    user_context: *mut c_void,
}

#[cfg(windows)]
#[repr(C)]
struct EventTraceLogfileW {
    log_file_name: *mut u16,
    logger_name: *mut u16,
    current_time: i64,
    buffers_read: u32,
    process_trace_mode: u32,
    current_event: [u8; 104], // EVENT_TRACE placeholder
    logfile_header: [u8; 280], // TRACE_LOGFILE_HEADER placeholder
    buffer_callback: *mut c_void,
    buffer_size: u32,
    filled: u32,
    events_lost: u32,
    event_record_callback: Option<unsafe extern "system" fn(*mut EventRecord)>,
    is_kernel_trace: u32,
    context: *mut c_void,
}

#[cfg(windows)]
#[link(name = "advapi32")]
extern "system" {
    fn StartTraceW(
        trace_handle: *mut u64,
        instance_name: *const u16,
        properties: *mut u8,
    ) -> u32;
    fn ControlTraceW(
        trace_handle: u64,
        instance_name: *const u16,
        properties: *mut u8,
        control_code: u32,
    ) -> u32;
    fn OpenTraceW(logfile: *mut EventTraceLogfileW) -> u64;
    fn ProcessTrace(
        handle_array: *const u64,
        handle_count: u32,
        start_time: *const i64,
        end_time: *const i64,
    ) -> u32;
    fn CloseTrace(trace_handle: u64) -> u32;
    fn EnableTraceEx2(
        trace_handle: u64,
        provider_id: *const u8,
        control_code: u32,
        level: u8,
        match_any_keyword: u64,
        match_all_keyword: u64,
        timeout: u32,
        enable_parameters: *const c_void,
    ) -> u32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn OpenThread(dw_desired_access: u32, b_inherit_handle: i32, dw_thread_id: u32) -> *mut c_void;
    fn GetProcessIdOfThread(thread: *mut c_void) -> u32;
    fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> *mut c_void;
    fn GetProcessTimes(
        h_process: *mut c_void,
        lp_creation_time: *mut u64,
        lp_exit_time: *mut u64,
        lp_kernel_time: *mut u64,
        lp_user_time: *mut u64,
    ) -> i32;
    fn QueryFullProcessImageNameW(
        h_process: *mut c_void,
        dw_flags: u32,
        lp_exe_name: *mut u16,
        lpdw_size: *mut u32,
    ) -> i32;
    fn CloseHandle(h_object: *mut c_void) -> i32;
}

/// Live Windows ETW Kernel Disk I/O collector handle.
/// Falls back cleanly to `EtwSessionStatus::AccessDenied` when run without Service / Administrator / Performance Log Users privileges.
pub struct EtwDiskCollector {
    status: EtwSessionStatus,
    session_name: String,
    queue: Arc<BoundedEtwQueue>,
    aggregator: Arc<Mutex<EtwDiskAggregator>>,
    stop_flag: Arc<AtomicBool>,
    trace_handle: u64,
    worker: Option<JoinHandle<()>>,
    consumer: Option<JoinHandle<()>>,
}

#[cfg(windows)]
static ACTIVE_ETW_QUEUE: Mutex<Option<Arc<BoundedEtwQueue>>> = Mutex::new(None);

#[cfg(windows)]
unsafe extern "system" fn etw_event_record_callback(record: *mut EventRecord) {
    if record.is_null() {
        return;
    }
    let rec = &*record;
    let is_classic_disk = rec.event_header.provider_id == DISK_IO_PROVIDER_GUID_BYTES;
    let is_modern_disk = rec.event_header.provider_id == MS_KERNEL_DISK_GUID_BYTES;
    if !is_classic_disk && !is_modern_disk {
        return;
    }
    if rec.user_data.is_null() || rec.user_data_length == 0 {
        return;
    }
    let payload = std::slice::from_raw_parts(
        rec.user_data as *const u8,
        rec.user_data_length as usize,
    );
    let is_64 = (rec.event_header.flags & EVENT_HEADER_FLAG_64_BIT_HEADER) != 0;
    let opcode = if is_classic_disk {
        rec.event_header.opcode
    } else if rec.event_header.opcode != 0 {
        rec.event_header.opcode
    } else {
        rec.event_header.id as u8
    };
    if let Some(ev) = parse_disk_io_type_group1(
        opcode,
        rec.event_header.process_id,
        rec.event_header.time_stamp,
        is_64,
        payload,
    ) {
        if let Ok(guard) = ACTIVE_ETW_QUEUE.lock() {
            if let Some(q) = guard.as_ref() {
                let _ = q.try_push(ev);
            }
        }
    }
}

#[cfg(windows)]
fn resolve_pid_and_name(pid_opt: Option<u32>, tid_opt: Option<u32>) -> (Option<u32>, u64, Option<String>) {
    let resolved_pid = pid_opt.or_else(|| {
        tid_opt.and_then(|tid| {
            let th = unsafe { OpenThread(0x0040, 0, tid) }; // THREAD_QUERY_LIMITED_INFORMATION
            if th.is_null() {
                return None;
            }
            let p = unsafe { GetProcessIdOfThread(th) };
            unsafe { CloseHandle(th) };
            if p == 0 { None } else { Some(p) }
        })
    });

    let Some(pid) = resolved_pid else {
        return (None, 0, None);
    };
    if pid == 0 || pid == 4 {
        return (Some(pid), 0, Some("System".to_string()));
    }

    let ph = unsafe { OpenProcess(0x1000, 0, pid) }; // PROCESS_QUERY_LIMITED_INFORMATION
    if ph.is_null() {
        return (Some(pid), 0, None);
    }

    let mut ct = 0u64;
    let mut et = 0u64;
    let mut kt = 0u64;
    let mut ut = 0u64;
    let _ = unsafe { GetProcessTimes(ph, &mut ct, &mut et, &mut kt, &mut ut) };

    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let ok_name = unsafe { QueryFullProcessImageNameW(ph, 0, buf.as_mut_ptr(), &mut len) } != 0;
    unsafe { CloseHandle(ph) };

    let name = if ok_name && len > 0 {
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit('\\').next().map(|s| s.to_string())
    } else {
        None
    };

    (Some(pid), ct, name)
}

impl EtwDiskCollector {
    /// Attempt to start a real-time Windows ETW kernel DiskIo session.
    /// Never bypasses Windows privileges: returns `AccessDenied` cleanly when unprivileged.
    pub fn start_kernel_disk_session() -> Self {
        let queue = Arc::new(BoundedEtwQueue::new(MAX_ETW_QUEUE_CAPACITY));
        let aggregator = Arc::new(Mutex::new(EtwDiskAggregator::new()));
        let stop_flag = Arc::new(AtomicBool::new(false));

        #[cfg(not(windows))]
        {
            return Self {
                status: EtwSessionStatus::Failed {
                    win32_error: 0,
                    detail: "ETW only supported on Windows".to_string(),
                },
                session_name: String::new(),
                queue,
                aggregator,
                stop_flag,
                trace_handle: 0,
                worker: None,
                consumer: None,
            };
        }

        #[cfg(windows)]
        {
            if let Ok(mut g) = ACTIVE_ETW_QUEUE.lock() {
                *g = Some(Arc::clone(&queue));
            }

            // Strategy 1: Dedicated Windows 8+ SystemLogger session (`SsdGuardianDiskTrace`)
            // Avoids colliding with `NT Kernel Logger`.
            let (session_name, session_handle, start_rc) =
                try_start_dedicated_system_logger("SsdGuardianDiskTrace")
                    .or_else(|rc1| {
                        // Strategy 2: User-named session + EnableTraceEx2(Microsoft-Windows-Kernel-Disk)
                        // Sanctioned path for Performance Log Users group members.
                        try_start_kernel_disk_provider_session("SsdGuardianKernelDisk")
                            .map_err(|rc2| rc1.min(rc2))
                    })
                    .unwrap_or_else(|err_rc| (String::new(), 0, err_rc));

            if start_rc == 5 || start_rc == 1314 {
                return Self {
                    status: EtwSessionStatus::AccessDenied {
                        win32_error: start_rc,
                        detail: format!(
                            "Win32 StartTraceW/EnableTraceEx2 returned error {start_rc} (requires Windows Service LocalSystem, Administrator, or Performance Log Users)"
                        ),
                    },
                    session_name: String::new(),
                    queue,
                    aggregator,
                    stop_flag,
                    trace_handle: 0,
                    worker: None,
                    consumer: None,
                };
            }

            if start_rc != 0 && start_rc != 183 {
                return Self {
                    status: EtwSessionStatus::Failed {
                        win32_error: start_rc,
                        detail: format!("Win32 StartTraceW failed with error {start_rc}"),
                    },
                    session_name: String::new(),
                    queue,
                    aggregator,
                    stop_flag,
                    trace_handle: 0,
                    worker: None,
                    consumer: None,
                };
            }

            // Start bounded queue consumer thread -> aggregator
            let rx = queue.take_receiver();
            let q_ref = Arc::clone(&queue);
            let agg_ref = Arc::clone(&aggregator);
            let stop_ref = Arc::clone(&stop_flag);
            let worker = thread::spawn(move || {
                if let Some(rx) = rx {
                    while !stop_ref.load(Ordering::Relaxed) {
                        match rx.recv_timeout(std::time::Duration::from_millis(250)) {
                            Ok(ev) => {
                                q_ref.decrement_depth();
                                let (pid, ct, name) = resolve_pid_and_name(ev.pid, ev.issuing_thread_id);
                                if let Ok(mut agg) = agg_ref.lock() {
                                    agg.ingest(&ev, pid, ct, name.as_deref());
                                }
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    }
                }
            });

            // Open real-time ETW trace consumer
            let mut wide_logger: Vec<u16> =
                session_name.encode_utf16().chain(std::iter::once(0)).collect();
            let mut logfile: EventTraceLogfileW = unsafe { std::mem::zeroed() };
            logfile.logger_name = wide_logger.as_mut_ptr();
            logfile.process_trace_mode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
            logfile.event_record_callback = Some(etw_event_record_callback);

            let open_handle = unsafe { OpenTraceW(&mut logfile) };
            if open_handle == u64::MAX {
                stop_flag.store(true, Ordering::Relaxed);
                return Self {
                    status: EtwSessionStatus::Failed {
                        win32_error: 5,
                        detail: "OpenTraceW returned INVALID_PROCESSTRACE_HANDLE".to_string(),
                    },
                    session_name,
                    queue,
                    aggregator,
                    stop_flag,
                    trace_handle: session_handle,
                    worker: Some(worker),
                    consumer: None,
                };
            }

            let consumer = thread::spawn(move || {
                let handles = [open_handle];
                let _ = unsafe {
                    ProcessTrace(handles.as_ptr(), 1, std::ptr::null(), std::ptr::null())
                };
                let _ = unsafe { CloseTrace(open_handle) };
            });

            Self {
                status: EtwSessionStatus::ActiveRealTime,
                session_name,
                queue,
                aggregator,
                stop_flag,
                trace_handle: session_handle,
                worker: Some(worker),
                consumer: Some(consumer),
            }
        }
    }

    pub fn snapshot(&self) -> EtwTelemetrySnapshot {
        let (processes, drives, events_processed, duplicate_events_ignored) =
            if let Ok(mut agg) = self.aggregator.lock() {
                let (p, d) = agg.snapshot_and_reset_deltas();
                (
                    p,
                    d,
                    agg.metrics.events_processed,
                    agg.metrics.duplicate_events_ignored,
                )
            } else {
                (vec![], vec![], 0, 0)
            };

        EtwTelemetrySnapshot {
            status: self.status.clone(),
            queue_capacity: self.queue.capacity(),
            queue_depth: self.queue.current_depth(),
            dropped_events: self.queue.dropped_count(),
            events_processed,
            duplicate_events_ignored,
            processes,
            drives,
        }
    }

    pub fn status(&self) -> &EtwSessionStatus {
        &self.status
    }
}

impl Drop for EtwDiskCollector {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        #[cfg(windows)]
        if self.trace_handle != 0 && !self.session_name.is_empty() {
            let wide_name: Vec<u16> = self
                .session_name
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let prop_size = 120 + wide_name.len() * 2 + 64;
            let mut props = vec![0u8; prop_size];
            props[0..4].copy_from_slice(&(prop_size as u32).to_le_bytes());
            props[48 + 68..48 + 72].copy_from_slice(&120u32.to_le_bytes());
            unsafe {
                ControlTraceW(
                    self.trace_handle,
                    wide_name.as_ptr(),
                    props.as_mut_ptr(),
                    EVENT_TRACE_CONTROL_STOP,
                );
            }
        }
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        if let Some(c) = self.consumer.take() {
            let _ = c.join();
        }
    }
}

#[cfg(windows)]
fn try_start_dedicated_system_logger(name: &str) -> Result<(String, u64, u32), u32> {
    let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let prop_size = 120 + wide_name.len() * 2 + 64;
    let mut props = vec![0u8; prop_size];
    props[0..4].copy_from_slice(&(prop_size as u32).to_le_bytes());
    props[24..40].copy_from_slice(&SYSTEM_TRACE_CONTROL_GUID_BYTES);
    props[44..48].copy_from_slice(&WNODE_FLAG_TRACED_GUID.to_le_bytes());
    props[48..52].copy_from_slice(&64u32.to_le_bytes());
    props[48 + 16..48 + 20]
        .copy_from_slice(&(EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_SYSTEM_LOGGER_MODE).to_le_bytes());
    props[48 + 24..48 + 28].copy_from_slice(&EVENT_TRACE_FLAG_DISK_IO.to_le_bytes());
    props[48 + 68..48 + 72].copy_from_slice(&120u32.to_le_bytes());

    let mut handle: u64 = 0;
    let rc = unsafe { StartTraceW(&mut handle, wide_name.as_ptr(), props.as_mut_ptr()) };
    if rc == 0 || rc == 183 {
        Ok((name.to_string(), handle, rc))
    } else {
        Err(rc)
    }
}

#[cfg(windows)]
fn try_start_kernel_disk_provider_session(name: &str) -> Result<(String, u64, u32), u32> {
    let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let prop_size = 120 + wide_name.len() * 2 + 64;
    let mut props = vec![0u8; prop_size];
    props[0..4].copy_from_slice(&(prop_size as u32).to_le_bytes());
    props[44..48].copy_from_slice(&WNODE_FLAG_TRACED_GUID.to_le_bytes());
    props[48..52].copy_from_slice(&64u32.to_le_bytes());
    props[48 + 16..48 + 20].copy_from_slice(&EVENT_TRACE_REAL_TIME_MODE.to_le_bytes());
    props[48 + 68..48 + 72].copy_from_slice(&120u32.to_le_bytes());

    let mut handle: u64 = 0;
    let rc = unsafe { StartTraceW(&mut handle, wide_name.as_ptr(), props.as_mut_ptr()) };
    if rc != 0 && rc != 183 {
        return Err(rc);
    }
    let en_rc = unsafe {
        EnableTraceEx2(
            handle,
            MS_KERNEL_DISK_GUID_BYTES.as_ptr(),
            EVENT_CONTROL_CODE_ENABLE_PROVIDER,
            TRACE_LEVEL_INFORMATION,
            u64::MAX,
            0,
            0,
            std::ptr::null(),
        )
    };
    if en_rc != 0 {
        unsafe {
            ControlTraceW(handle, wide_name.as_ptr(), props.as_mut_ptr(), EVENT_TRACE_CONTROL_STOP);
        }
        return Err(en_rc);
    }
    Ok((name.to_string(), handle, rc))
}
