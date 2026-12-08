use ssd_guardian_core::fixtures::{
    crystaldiskinfo_hfs512_input, curious_app_writes_fixture_input, quiet_idle_fixture_input,
    urgent_critical_fixture_input,
};
use ssd_guardian_core::{analyze_drive, DriveAnalysisInput, DriveIntelligenceReport};
use ssd_guardian_service::ipc::{
    query_named_pipe, HistoryPayload, IpcRequest, IpcResponse, ServiceRuntimeStatus,
    NAMED_PIPE_PATH,
};
use ssd_guardian_service::nvme_probe::{
    current_iso_timestamp, discover_primary_disk_metadata, probe_nvme_hardware,
};
use ssd_guardian_service::win_service::{
    install_user_autostart, uninstall_user_autostart, SERVICE_NAME,
};
use ssd_guardian_storage::GuardianStore;
use std::path::PathBuf;
use std::process::Command;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, WindowEvent};

fn resolve_service_exe() -> Option<PathBuf> {
    if let Ok(curr) = std::env::current_exe() {
        if let Some(dir) = curr.parent() {
            let beside = dir.join("ssd-guardian-service.exe");
            if beside.is_file() {
                return Some(beside);
            }
        }
    }
    None
}

fn ensure_single_background_service_running() {
    // Check Named Pipe IPC first: NEVER spawn a duplicate background service!
    if query_named_pipe(NAMED_PIPE_PATH, &IpcRequest::GetStatus).is_ok() {
        return;
    }

    if let Some(svc_exe) = resolve_service_exe() {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let _ = Command::new(svc_exe)
                .arg("--daemon")
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
        #[cfg(not(windows))]
        {
            let _ = Command::new(svc_exe).arg("--daemon").spawn();
        }
    }
}

fn default_db_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("SSDGuardian")
        .join("ssd_guardian.db")
}

#[tauri::command]
fn fetch_report(scenario: String) -> Result<DriveIntelligenceReport, String> {
    if scenario == "live" {
        if let Ok(IpcResponse::Report { report }) =
            query_named_pipe(NAMED_PIPE_PATH, &IpcRequest::GetLatestReport)
        {
            return Ok(*report);
        }

        // Single-probe non-admin NVMe fallback if background service is not running yet.
        let cache = discover_primary_disk_metadata();
        let hw = probe_nvme_hardware(&cache)?;
        let ts = current_iso_timestamp();
        let input = DriveAnalysisInput {
            drive: hw.drive,
            telemetry: hw.telemetry,
            specs: hw.specs,
            history: ssd_guardian_core::TelemetryHistory::default(),
            app_writes: vec![],
            is_fixture_data: false,
            diagnostics: Some(ssd_guardian_core::LiveMonitoringDiagnostics {
                collector_status: "Desktop Fallback (Background service not active)".to_string(),
                last_successful_collection: Some(ts.clone()),
                ssd_detection_status: format!("Detected PhysicalDrive{}", hw.drive_index),
                smart_access_status: "NVMe Log 02h + Identify OK via IOCTL_STORAGE_QUERY_PROPERTY".to_string(),
                process_monitoring_status: "Start ssd-guardian-service for continuous process tracking".to_string(),
                unsupported_metrics: vec!["Manufacturer Rated TBW".to_string()],
                collection_errors: vec![],
                measurement_source: "Live Hardware (NVMe SMART 02h)".to_string(),
                last_update_time: ts,
                is_live_hardware: true,
                physical_disk_delta: None,
            }),
        };
        return Ok(analyze_drive(&input));
    }

    let input = match scenario.as_str() {
        "idle" => quiet_idle_fixture_input(),
        "curious" => curious_app_writes_fixture_input(),
        "urgent" => urgent_critical_fixture_input(),
        _ => crystaldiskinfo_hfs512_input(),
    };
    Ok(analyze_drive(&input))
}

#[tauri::command]
fn fetch_history() -> HistoryPayload {
    if let Ok(IpcResponse::History { history }) = query_named_pipe(
        NAMED_PIPE_PATH,
        &IpcRequest::GetHistory {
            drive_key: String::new(),
            limit: 120,
        },
    ) {
        return history;
    }

    let db = default_db_path();
    if let Ok(store) = GuardianStore::open(&db, 30) {
        let dk = store
            .latest_drive_key()
            .ok()
            .flatten()
            .unwrap_or_else(|| "PhysicalDrive0".to_string());
        return HistoryPayload {
            health_points: store.recent_health_points(&dk, 120).unwrap_or_default(),
            daily_writes: store.daily_write_totals(&dk, 30).unwrap_or_default(),
            alerts: store.recent_alerts(25).unwrap_or_default(),
        };
    }

    HistoryPayload {
        health_points: vec![],
        daily_writes: vec![],
        alerts: vec![],
    }
}

#[tauri::command]
fn fetch_service_status() -> ServiceRuntimeStatus {
    if let Ok(IpcResponse::Status { status }) =
        query_named_pipe(NAMED_PIPE_PATH, &IpcRequest::GetStatus)
    {
        return status;
    }

    ServiceRuntimeStatus {
        service_mode: "Desktop Standalone (Background Service Offline)".to_string(),
        running: false,
        uptime_secs: 0,
        db_path: default_db_path().display().to_string(),
        db_transactions_committed: 0,
        db_pending_items: 0,
        etw_status: "Start ssd-guardian-service for continuous ETW/WAL monitoring".to_string(),
        etw_queue_depth: 0,
        etw_queue_capacity: 8192,
        etw_dropped_events: 0,
        polls_completed: 0,
        last_poll_utc: None,
        last_error: None,
    }
}

#[tauri::command]
fn acknowledge_alert(alert_id: i64) -> bool {
    if let Ok(IpcResponse::Ack { acknowledged }) = query_named_pipe(
        NAMED_PIPE_PATH,
        &IpcRequest::AcknowledgeAlert { alert_id },
    ) {
        return acknowledged;
    }
    if let Ok(mut store) = GuardianStore::open(default_db_path(), 30) {
        return store.acknowledge_alert(alert_id).unwrap_or(false);
    }
    false
}

#[tauri::command]
fn get_autostart_enabled() -> bool {
    let out = Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            SERVICE_NAME,
        ])
        .output();
    matches!(out, Ok(o) if o.status.success())
}

#[tauri::command]
fn set_autostart_enabled(enabled: bool) -> Result<bool, String> {
    if enabled {
        let exe = resolve_service_exe()
            .map(|p| p.display().to_string())
            .ok_or_else(|| {
                "ssd-guardian-service.exe was not found next to the desktop binary".to_string()
            })?;
        install_user_autostart(&exe)?;
        Ok(true)
    } else {
        let _ = uninstall_user_autostart();
        Ok(false)
    }
}

#[tauri::command]
fn minimize_to_tray(window: tauri::Window) {
    let _ = window.hide();
}

pub fn run() {
    ensure_single_background_service_running();

    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let show_item =
                MenuItem::with_id(app, "show", "Open SSD Guardian", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(
                app,
                "quit",
                "Quit UI (Keep Background Monitoring)",
                true,
                None::<&str>,
            )?;
            let menu = Menu::with_items(app, &[&show_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("SSD Guardian — Drive Health Monitor")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(win) = app.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                    "quit" => {
                        // Exits only the UI shell; ssd-guardian-service continues monitoring!
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(win) = app.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _tray = tray_builder.build(app)?;

            // Honor `--minimized` when launched from Windows autostart
            if std::env::args().any(|a| a == "--minimized") {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the desktop window hides to tray so monitoring continues unobtrusively
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            fetch_report,
            fetch_history,
            fetch_service_status,
            acknowledge_alert,
            get_autostart_enabled,
            set_autostart_enabled,
            minimize_to_tray
        ])
        .run(tauri::generate_context!())
        .expect("error while running SSD Guardian desktop app");
}
