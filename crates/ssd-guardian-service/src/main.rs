use ssd_guardian_service::ipc::{
    query_named_pipe, run_named_pipe_server, IpcRequest, IpcResponse, NAMED_PIPE_PATH,
};
use ssd_guardian_service::monitor::{run_monitor_loop, MonitorConfig, SharedMonitorState};
use ssd_guardian_service::validation::{run_etw_validation_suite, run_soak_monitor};
use ssd_guardian_service::win_service::{
    format_scm_install_instructions, install_user_autostart, run_as_windows_service,
    uninstall_user_autostart,
};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::thread;

fn run_service_body(mode_label: &str, stop_flag: Arc<AtomicBool>) {
    let mut cfg = MonitorConfig::default();
    cfg.service_mode = mode_label.to_string();
    if let Ok(p) = std::env::var("SSD_GUARDIAN_POLL_SECS") {
        if let Ok(v) = p.parse::<u64>() {
            cfg.poll_interval_secs = v.max(1);
        }
    }
    if let Ok(f) = std::env::var("SSD_GUARDIAN_FLUSH_SECS") {
        if let Ok(v) = f.parse::<u64>() {
            cfg.batch_flush_secs = v.max(5);
        }
    }
    if let Ok(db) = std::env::var("SSD_GUARDIAN_DB_PATH") {
        cfg.db_path = std::path::PathBuf::from(db);
    }

    let state = SharedMonitorState::initialize(&cfg).expect("initialize SSD Guardian monitor state");
    let state_ipc = Arc::clone(&state);
    let stop_ipc = Arc::clone(&stop_flag);

    let ipc_thread = thread::spawn(move || {
        #[cfg(windows)]
        if let Err(err) = run_named_pipe_server(NAMED_PIPE_PATH, stop_ipc, move |req| {
            state_ipc.handle_ipc(req)
        }) {
            eprintln!("IPC server error: {err}");
        }
    });

    run_monitor_loop(state, cfg, stop_flag);
    let _ = query_named_pipe(NAMED_PIPE_PATH, &IpcRequest::GetStatus);
    let _ = ipc_thread.join();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "ssd-guardian-service.exe".to_string());

    if args.iter().any(|a| a == "--install-autostart") {
        match install_user_autostart(&exe) {
            Ok(()) => println!("Installed HKCU autostart entry for {exe} --daemon"),
            Err(e) => {
                eprintln!("Failed to install autostart: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if args.iter().any(|a| a == "--uninstall-autostart") {
        match uninstall_user_autostart() {
            Ok(()) => println!("Removed HKCU autostart entry"),
            Err(e) => {
                eprintln!("Failed to remove autostart: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if args.iter().any(|a| a == "--print-service-install") {
        println!("{}", format_scm_install_instructions(&exe));
        return;
    }

    if args.iter().any(|a| a == "--validate-etw") {
        let report = run_etw_validation_suite();
        println!(
            "{}",
            serde_json::to_string_pretty(&report).expect("serialize ETW validation report")
        );
        return;
    }

    if args.iter().any(|a| a == "--soak-monitor") {
        let arg_val = |flag: &str| -> Option<String> {
            args.windows(2)
                .find(|w| w[0] == flag)
                .map(|w| w[1].clone())
        };
        let seconds = arg_val("--seconds")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or_else(|| {
                arg_val("--hours")
                    .and_then(|h| h.parse::<u64>().ok())
                    .unwrap_or(24)
                    * 3600
            });
        let interval = arg_val("--interval")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(60);
        let out_csv = arg_val("--out")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("ssd_guardian_soak.csv"));
        let db_path = arg_val("--db")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| MonitorConfig::default().db_path);
        if let Err(err) = run_soak_monitor(seconds, interval, 5, 60, &db_path, &out_csv) {
            eprintln!("Soak monitor failed: {err}");
            std::process::exit(1);
        }
        println!("Soak monitoring finished cleanly: {}", out_csv.display());
        return;
    }

    if args.iter().any(|a| a == "--once-json") {
        let mut cfg = MonitorConfig::default();
        cfg.service_mode = "One-Shot Diagnostic".to_string();
        let state = SharedMonitorState::initialize(&cfg).expect("init state");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);
        let st_clone = Arc::clone(&state);
        let t = thread::spawn(move || {
            run_monitor_loop(st_clone, cfg, stop_clone);
        });
        // Wait for 2 polls (~6s) so process delta is captured cleanly.
        for _ in 0..40 {
            if let Ok(s) = state.status.lock() {
                if s.polls_completed >= 2 {
                    break;
                }
            }
            thread::sleep(std::time::Duration::from_millis(250));
        }
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = t.join();
        match state.handle_ipc(IpcRequest::GetLatestReport) {
            IpcResponse::Report { report } => {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            }
            other => {
                eprintln!("Failed: {other:?}");
                std::process::exit(1);
            }
        }
        return;
    }

    if args.iter().any(|a| a == "--service") {
        #[cfg(windows)]
        if let Err(err) = run_as_windows_service(|stop_flag| {
            run_service_body("Windows Service (SCM)", stop_flag);
        }) {
            eprintln!("{err}");
            std::process::exit(1);
        }
        return;
    }

    // Default / --daemon: unprivileged background monitor daemon with Named Pipe IPC
    println!("Starting SSD Guardian background monitor daemon (IPC: {NAMED_PIPE_PATH})");
    let stop = Arc::new(AtomicBool::new(false));
    run_service_body("Background Daemon", stop);
}
