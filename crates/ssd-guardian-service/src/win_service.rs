use std::process::Command;

#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::{Arc, OnceLock};

pub const SERVICE_NAME: &str = "SsdGuardianMonitor";

#[cfg(windows)]
const SERVICE_WIN32_OWN_PROCESS: u32 = 0x0000_0010;
#[cfg(windows)]
const SERVICE_START_PENDING: u32 = 0x0000_0002;
#[cfg(windows)]
const SERVICE_RUNNING: u32 = 0x0000_0004;
#[cfg(windows)]
const SERVICE_STOP_PENDING: u32 = 0x0000_0003;
#[cfg(windows)]
const SERVICE_STOPPED: u32 = 0x0000_0001;
#[cfg(windows)]
const SERVICE_ACCEPT_STOP: u32 = 0x0000_0001;
#[cfg(windows)]
const SERVICE_ACCEPT_SHUTDOWN: u32 = 0x0000_0004;
#[cfg(windows)]
const SERVICE_CONTROL_STOP: u32 = 0x0000_0001;
#[cfg(windows)]
const SERVICE_CONTROL_SHUTDOWN: u32 = 0x0000_0005;

#[cfg(windows)]
#[repr(C)]
struct ServiceStatus {
    dw_service_type: u32,
    dw_current_state: u32,
    dw_controls_accepted: u32,
    dw_win32_exit_code: u32,
    dw_service_specific_exit_code: u32,
    dw_check_point: u32,
    dw_wait_hint: u32,
}

#[cfg(windows)]
#[repr(C)]
struct ServiceTableEntryW {
    lp_service_name: *const u16,
    lp_service_proc: unsafe extern "system" fn(u32, *mut *mut u16),
}

#[cfg(windows)]
#[link(name = "advapi32")]
extern "system" {
    fn StartServiceCtrlDispatcherW(lp_service_start_table: *const ServiceTableEntryW) -> i32;
    fn RegisterServiceCtrlHandlerW(
        lp_service_name: *const u16,
        lp_handler_proc: unsafe extern "system" fn(u32),
    ) -> *mut c_void;
    fn SetServiceStatus(h_service_status: *mut c_void, lp_service_status: *const ServiceStatus) -> i32;
}

#[cfg(windows)]
static STOP_FLAG: OnceLock<Arc<AtomicBool>> = OnceLock::new();
#[cfg(windows)]
static STATUS_HANDLE: OnceLock<usize> = OnceLock::new();
#[cfg(windows)]
static SERVICE_RUNNER: OnceLock<Box<dyn Fn(Arc<AtomicBool>) + Send + Sync>> = OnceLock::new();

#[cfg(windows)]
unsafe extern "system" fn service_ctrl_handler(control: u32) {
    if control == SERVICE_CONTROL_STOP || control == SERVICE_CONTROL_SHUTDOWN {
        if let Some(flag) = STOP_FLAG.get() {
            flag.store(true, Ordering::SeqCst);
        }
        if let Some(&h) = STATUS_HANDLE.get() {
            let st = ServiceStatus {
                dw_service_type: SERVICE_WIN32_OWN_PROCESS,
                dw_current_state: SERVICE_STOP_PENDING,
                dw_controls_accepted: 0,
                dw_win32_exit_code: 0,
                dw_service_specific_exit_code: 0,
                dw_check_point: 1,
                dw_wait_hint: 5000,
            };
            SetServiceStatus(h as *mut c_void, &st);
        }
    }
}

#[cfg(windows)]
unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
    let name: Vec<u16> = SERVICE_NAME.encode_utf16().chain(std::iter::once(0)).collect();
    let h = RegisterServiceCtrlHandlerW(name.as_ptr(), service_ctrl_handler);
    if h.is_null() {
        return;
    }
    let _ = STATUS_HANDLE.set(h as usize);

    let pending = ServiceStatus {
        dw_service_type: SERVICE_WIN32_OWN_PROCESS,
        dw_current_state: SERVICE_START_PENDING,
        dw_controls_accepted: 0,
        dw_win32_exit_code: 0,
        dw_service_specific_exit_code: 0,
        dw_check_point: 1,
        dw_wait_hint: 3000,
    };
    SetServiceStatus(h, &pending);

    let running = ServiceStatus {
        dw_service_type: SERVICE_WIN32_OWN_PROCESS,
        dw_current_state: SERVICE_RUNNING,
        dw_controls_accepted: SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN,
        dw_win32_exit_code: 0,
        dw_service_specific_exit_code: 0,
        dw_check_point: 0,
        dw_wait_hint: 0,
    };
    SetServiceStatus(h, &running);

    if let (Some(runner), Some(flag)) = (SERVICE_RUNNER.get(), STOP_FLAG.get()) {
        runner(Arc::clone(flag));
    }

    let stopped = ServiceStatus {
        dw_service_type: SERVICE_WIN32_OWN_PROCESS,
        dw_current_state: SERVICE_STOPPED,
        dw_controls_accepted: 0,
        dw_win32_exit_code: 0,
        dw_service_specific_exit_code: 0,
        dw_check_point: 0,
        dw_wait_hint: 0,
    };
    SetServiceStatus(h, &stopped);
}

/// Dispatch to Windows Service Control Manager (`StartServiceCtrlDispatcherW`).
#[cfg(windows)]
pub fn run_as_windows_service<F>(runner: F) -> Result<(), String>
where
    F: Fn(Arc<AtomicBool>) + Send + Sync + 'static,
{
    let _ = STOP_FLAG.set(Arc::new(AtomicBool::new(false)));
    let _ = SERVICE_RUNNER.set(Box::new(runner));

    let name: Vec<u16> = SERVICE_NAME.encode_utf16().chain(std::iter::once(0)).collect();
    let table = [
        ServiceTableEntryW {
            lp_service_name: name.as_ptr(),
            lp_service_proc: service_main,
        },
        ServiceTableEntryW {
            lp_service_name: std::ptr::null(),
            lp_service_proc: service_main,
        },
    ];
    let ok = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
    if ok == 0 {
        return Err("StartServiceCtrlDispatcherW failed (launch via SCM or use --daemon)".to_string());
    }
    Ok(())
}

/// Configure per-user HKCU Run autostart for the non-admin background daemon.
pub fn install_user_autostart(exe_path: &str) -> Result<(), String> {
    let val = format!("\"{exe_path}\" --daemon");
    let out = Command::new("reg")
        .args([
            "add",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            SERVICE_NAME,
            "/t",
            "REG_SZ",
            "/d",
            &val,
            "/f",
        ])
        .output()
        .map_err(|e| format!("Failed to invoke reg.exe: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(())
}

pub fn uninstall_user_autostart() -> Result<(), String> {
    let out = Command::new("reg")
        .args([
            "delete",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            SERVICE_NAME,
            "/f",
        ])
        .output()
        .map_err(|e| format!("Failed to invoke reg.exe: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(())
}

pub fn format_scm_install_instructions(exe_path: &str) -> String {
    format!(
        "Run in an elevated Administrator terminal to install with full ETW Kernel DiskIo support and automatic crash recovery:\n\
         sc.exe create {SERVICE_NAME} binPath= \"\\\"{exe_path}\\\" --service\" start= auto DisplayName= \"SSD Guardian Background Monitor\"\n\
         sc.exe failure {SERVICE_NAME} reset= 86400 actions= restart/5000/restart/10000/restart/30000\n\
         sc.exe start {SERVICE_NAME}"
    )
}
