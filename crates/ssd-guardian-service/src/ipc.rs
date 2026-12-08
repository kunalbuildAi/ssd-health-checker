use serde::{Deserialize, Serialize};
use ssd_guardian_core::DriveIntelligenceReport;
use ssd_guardian_storage::{StoredAlert, StoredDailyWrite, StoredHealthPoint};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const NAMED_PIPE_PATH: &str = r"\\.\pipe\SsdGuardianIpc";

/// Strictly allowlisted IPC commands (zero shell execution, zero arbitrary paths).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd")]
pub enum IpcRequest {
    GetStatus,
    GetLatestReport,
    GetHistory { drive_key: String, limit: usize },
    GetAlerts { limit: usize },
    AcknowledgeAlert { alert_id: i64 },
    FlushBatch,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceRuntimeStatus {
    pub service_mode: String,
    pub running: bool,
    pub uptime_secs: u64,
    pub db_path: String,
    pub db_transactions_committed: u64,
    pub db_pending_items: usize,
    pub etw_status: String,
    pub etw_queue_depth: usize,
    pub etw_queue_capacity: usize,
    pub etw_dropped_events: u64,
    pub polls_completed: u64,
    pub last_poll_utc: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryPayload {
    pub health_points: Vec<StoredHealthPoint>,
    pub daily_writes: Vec<StoredDailyWrite>,
    pub alerts: Vec<StoredAlert>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum IpcResponse {
    Status { status: ServiceRuntimeStatus },
    Report { report: Box<DriveIntelligenceReport> },
    History { history: HistoryPayload },
    Alerts { alerts: Vec<StoredAlert> },
    Ack { acknowledged: bool },
    Flushed { rows_flushed: usize },
    Error { message: String },
}

#[cfg(windows)]
const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
#[cfg(windows)]
const PIPE_TYPE_MESSAGE: u32 = 0x0000_0004;
#[cfg(windows)]
const PIPE_READMODE_MESSAGE: u32 = 0x0000_0002;
#[cfg(windows)]
const PIPE_WAIT: u32 = 0x0000_0000;
#[cfg(windows)]
const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
#[cfg(windows)]
const PIPE_UNLIMITED_INSTANCES: u32 = 255;
#[cfg(windows)]
const INVALID_HANDLE_VALUE: isize = -1;
#[cfg(windows)]
const GENERIC_READ: u32 = 0x8000_0000;
#[cfg(windows)]
const GENERIC_WRITE: u32 = 0x4000_0000;
#[cfg(windows)]
const OPEN_EXISTING: u32 = 3;

#[cfg(windows)]
#[repr(C)]
struct SecurityAttributes {
    n_length: u32,
    lp_security_descriptor: *mut c_void,
    b_inherit_handle: i32,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn CreateNamedPipeW(
        lp_name: *const u16,
        dw_open_mode: u32,
        dw_pipe_mode: u32,
        n_max_instances: u32,
        n_out_buffer_size: u32,
        n_in_buffer_size: u32,
        n_default_time_out: u32,
        lp_security_attributes: *mut SecurityAttributes,
    ) -> *mut c_void;
    fn ConnectNamedPipe(h_named_pipe: *mut c_void, lp_overlapped: *mut c_void) -> i32;
    fn DisconnectNamedPipe(h_named_pipe: *mut c_void) -> i32;
    fn CreateFileW(
        lp_file_name: *const u16,
        dw_desired_access: u32,
        dw_share_mode: u32,
        lp_security_attributes: *mut c_void,
        dw_creation_disposition: u32,
        dw_flags_and_attributes: u32,
        h_template_file: *mut c_void,
    ) -> *mut c_void;
    fn ReadFile(
        h_file: *mut c_void,
        lp_buffer: *mut u8,
        n_number_of_bytes_to_read: u32,
        lp_number_of_bytes_read: *mut u32,
        lp_overlapped: *mut c_void,
    ) -> i32;
    fn WriteFile(
        h_file: *mut c_void,
        lp_buffer: *const u8,
        n_number_of_bytes_to_write: u32,
        lp_number_of_bytes_written: *mut u32,
        lp_overlapped: *mut c_void,
    ) -> i32;
    fn FlushFileBuffers(h_file: *mut c_void) -> i32;
    fn CloseHandle(h_object: *mut c_void) -> i32;
    fn WaitNamedPipeW(lp_named_pipe_name: *const u16, n_time_out: u32) -> i32;
    fn GetLastError() -> u32;
    fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
}

#[cfg(windows)]
#[link(name = "advapi32")]
extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        string_security_descriptor: *const u16,
        string_sd_revision: u32,
        security_descriptor: *mut *mut c_void,
        security_descriptor_size: *mut u32,
    ) -> i32;
}

/// Run the restricted Named Pipe IPC server loop (local clients only via `PIPE_REJECT_REMOTE_CLIENTS` + explicit DACL).
#[cfg(windows)]
pub fn run_named_pipe_server<F>(
    pipe_name: &str,
    stop_flag: Arc<AtomicBool>,
    handler: F,
) -> Result<(), String>
where
    F: Fn(IpcRequest) -> IpcResponse + Send + Sync + 'static,
{
    let wide_pipe: Vec<u16> = pipe_name.encode_utf16().chain(std::iter::once(0)).collect();
    // Allow SYSTEM (SY), Administrators (BA), and Authenticated local users (AU) R/W; reject network clients via PIPE_REJECT_REMOTE_CLIENTS.
    let sddl: Vec<u16> = "D:(A;;GRGW;;;SY)(A;;GRGW;;;BA)(A;;GRGW;;;AU)\0"
        .encode_utf16()
        .collect();
    let mut sd: *mut c_void = std::ptr::null_mut();
    let ok_sd = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut sd,
            std::ptr::null_mut(),
        )
    };
    if ok_sd == 0 || sd.is_null() {
        return Err(format!(
            "Failed to build pipe security descriptor: Win32 {}",
            unsafe { GetLastError() }
        ));
    }

    struct SdGuard(*mut c_void);
    impl Drop for SdGuard {
        fn drop(&mut self) {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
    let _sd_guard = SdGuard(sd);

    while !stop_flag.load(Ordering::Relaxed) {
        let mut sa = SecurityAttributes {
            n_length: std::mem::size_of::<SecurityAttributes>() as u32,
            lp_security_descriptor: sd,
            b_inherit_handle: 0,
        };
        let pipe = unsafe {
            CreateNamedPipeW(
                wide_pipe.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                256 * 1024,
                16 * 1024,
                1000,
                &mut sa,
            )
        };
        if pipe as isize == INVALID_HANDLE_VALUE || pipe.is_null() {
            let err = unsafe { GetLastError() };
            return Err(format!("CreateNamedPipeW({pipe_name}) failed: Win32 {err}"));
        }

        let connected = unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) };
        let last_err = unsafe { GetLastError() };
        if connected == 0 && last_err != 535 {
            // 535 = ERROR_PIPE_CONNECTED (client connected between Create and Connect)
            unsafe { CloseHandle(pipe) };
            continue;
        }

        let mut req_buf = vec![0u8; 16 * 1024];
        let mut bytes_read: u32 = 0;
        let ok_read = unsafe {
            ReadFile(
                pipe,
                req_buf.as_mut_ptr(),
                req_buf.len() as u32,
                &mut bytes_read,
                std::ptr::null_mut(),
            )
        };

        if ok_read != 0 && bytes_read > 0 {
            let resp = match serde_json::from_slice::<IpcRequest>(&req_buf[..bytes_read as usize]) {
                Ok(req) => handler(req),
                Err(err) => IpcResponse::Error {
                    message: format!("Invalid IPC request: {err}"),
                },
            };
            if let Ok(resp_bytes) = serde_json::to_vec(&resp) {
                let mut written: u32 = 0;
                unsafe {
                    WriteFile(
                        pipe,
                        resp_bytes.as_ptr(),
                        resp_bytes.len() as u32,
                        &mut written,
                        std::ptr::null_mut(),
                    );
                    FlushFileBuffers(pipe);
                }
            }
        }

        unsafe {
            DisconnectNamedPipe(pipe);
            CloseHandle(pipe);
        }
    }
    Ok(())
}

#[cfg(windows)]
const ERROR_PIPE_BUSY: u32 = 231;

/// Send a typed request to the background service over the restricted local Named Pipe.
#[cfg(windows)]
pub fn query_named_pipe(pipe_name: &str, req: &IpcRequest) -> Result<IpcResponse, String> {
    let wide_pipe: Vec<u16> = pipe_name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut handle: *mut c_void = std::ptr::null_mut();
    let mut last_err = 0u32;

    for attempt in 0..16 {
        let candidate = unsafe {
            CreateFileW(
                wide_pipe.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if candidate as isize != INVALID_HANDLE_VALUE && !candidate.is_null() {
            handle = candidate;
            break;
        }
        last_err = unsafe { GetLastError() };
        if last_err == ERROR_PIPE_BUSY && attempt < 15 {
            unsafe {
                WaitNamedPipeW(wide_pipe.as_ptr(), 250);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            continue;
        }
        return Err(format!("Named pipe unavailable (Win32 error {last_err})"));
    }

    if handle as isize == INVALID_HANDLE_VALUE || handle.is_null() {
        return Err(format!("Named pipe unavailable (Win32 error {last_err})"));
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

    let req_bytes = serde_json::to_vec(req).map_err(|e| e.to_string())?;
    let mut written: u32 = 0;
    let ok_w = unsafe {
        WriteFile(
            handle,
            req_bytes.as_ptr(),
            req_bytes.len() as u32,
            &mut written,
            std::ptr::null_mut(),
        )
    };
    if ok_w == 0 {
        return Err(format!("Pipe write failed: Win32 {}", unsafe { GetLastError() }));
    }

    let mut out = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let mut bytes_read: u32 = 0;
        let ok_r = unsafe {
            ReadFile(
                handle,
                chunk.as_mut_ptr(),
                chunk.len() as u32,
                &mut bytes_read,
                std::ptr::null_mut(),
            )
        };
        if bytes_read > 0 {
            out.extend_from_slice(&chunk[..bytes_read as usize]);
        }
        let err = unsafe { GetLastError() };
        if ok_r != 0 {
            // Complete message read (or non-MORE_DATA)
            if err != 234 {
                break;
            }
        } else if err == 234 {
            // ERROR_MORE_DATA
            continue;
        } else {
            break;
        }
    }

    serde_json::from_slice::<IpcResponse>(&out)
        .map_err(|e| format!("Failed to decode IPC response: {e}"))
}

#[cfg(not(windows))]
pub fn query_named_pipe(_pipe_name: &str, _req: &IpcRequest) -> Result<IpcResponse, String> {
    Err("Windows Named Pipe IPC only supported on Windows".to_string())
}
