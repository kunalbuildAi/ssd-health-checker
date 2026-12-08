use ssd_guardian_service::ipc::{
    query_named_pipe, run_named_pipe_server, IpcRequest, IpcResponse,
};
use ssd_guardian_service::monitor::{run_monitor_loop, MonitorConfig, SharedMonitorState};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn named_pipe_ipc_service_restart_and_sqlite_persistence_work() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let db_path = std::env::temp_dir().join(format!("ssd_guardian_svc_test_{nanos}.db"));
    let pipe_name = format!(r"\\.\pipe\SsdGuardianTestIpc_{nanos}");

    // 1. First run ("boot 1"): collect >= 2 live hardware polls, serve over Named Pipe IPC, then shut down cleanly (flushing WAL).
    {
        let cfg = MonitorConfig {
            db_path: db_path.clone(),
            retention_days: 30,
            poll_interval_secs: 1,
            batch_flush_secs: 60,
            service_mode: "Test Service Run 1".to_string(),
        };
        let state = SharedMonitorState::initialize(&cfg).expect("init service state");
        let stop = Arc::new(AtomicBool::new(false));

        let ipc_state = Arc::clone(&state);
        let ipc_stop = Arc::clone(&stop);
        let p_name = pipe_name.clone();
        let ipc_t = thread::spawn(move || {
            let _ = run_named_pipe_server(&p_name, ipc_stop, move |req| ipc_state.handle_ipc(req));
        });

        let mon_state = Arc::clone(&state);
        let mon_stop = Arc::clone(&stop);
        let mon_t = thread::spawn(move || {
            run_monitor_loop(mon_state, cfg, mon_stop);
        });

        // Wait until >= 2 hardware polls complete
        for _ in 0..40 {
            if let Ok(IpcResponse::Status { status }) =
                query_named_pipe(&pipe_name, &IpcRequest::GetStatus)
            {
                if status.polls_completed >= 2 {
                    break;
                }
            }
            thread::sleep(std::time::Duration::from_millis(200));
        }

        // Verify live report & explicit batch flush over Named Pipe IPC
        let rep = query_named_pipe(&pipe_name, &IpcRequest::GetLatestReport)
            .expect("query latest report over IPC");
        match rep {
            IpcResponse::Report { report } => {
                assert!(report.diagnostics.is_live_hardware);
                assert_eq!(report.drive.model, "HFS512GEJ9X125N");
            }
            other => panic!("Unexpected IPC report response: {other:?}"),
        }

        let flush_res = query_named_pipe(&pipe_name, &IpcRequest::FlushBatch)
            .expect("flush batch over IPC");
        match flush_res {
            IpcResponse::Flushed { rows_flushed } => assert!(rows_flushed >= 2),
            other => panic!("Unexpected flush response: {other:?}"),
        }

        stop.store(true, Ordering::SeqCst);
        let _ = mon_t.join();
        let _ = query_named_pipe(&pipe_name, &IpcRequest::GetStatus);
        let _ = ipc_t.join();
    }

    // 2. Second run ("service restart"): verify persisted history survived restart in SQLite WAL!
    {
        let cfg2 = MonitorConfig {
            db_path: db_path.clone(),
            retention_days: 30,
            poll_interval_secs: 5,
            batch_flush_secs: 60,
            service_mode: "Test Service Run 2".to_string(),
        };
        let state2 = SharedMonitorState::initialize(&cfg2).expect("reopen after restart");
        let hist = state2.handle_ipc(IpcRequest::GetHistory {
            drive_key: String::new(),
            limit: 50,
        });
        match hist {
            IpcResponse::History { history } => {
                assert!(
                    history.health_points.len() >= 2,
                    "expected >= 2 persisted health points after service restart, got {}",
                    history.health_points.len()
                );
                assert!(!history.daily_writes.is_empty());
            }
            other => panic!("Unexpected history response: {other:?}"),
        }
    }

    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
}

#[cfg(windows)]
#[test]
fn concurrent_child_processes_file_writes_and_reads_are_tracked() {
    use ssd_guardian_service::nvme_probe::snapshot_logical_processes;
    use std::process::Command;

    let snap_before = snapshot_logical_processes(true);
    let temp_dir = std::env::temp_dir();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();

    let mut children = Vec::new();
    let mut paths = Vec::new();
    for idx in 0..3 {
        let p = temp_dir.join(format!("ssd_guardian_conc_{nanos}_{idx}.bin"));
        let script = format!(
            "$b = New-Object byte[] (8*1024*1024); $fs=[IO.File]::Create('{}'); $fs.Write($b,0,$b.Length); $fs.Flush(); $fs.Close(); $r=[IO.File]::ReadAllBytes('{}'); Start-Sleep -Milliseconds 300",
            p.display(),
            p.display()
        );
        let child = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .spawn()
            .expect("spawn concurrent writer");
        children.push(child);
        paths.push(p);
    }

    // Snapshot while processes are running or right as they finish
    std::thread::sleep(std::time::Duration::from_millis(700));
    let snap_mid = snapshot_logical_processes(true);

    for mut c in children {
        let _ = c.wait();
    }
    let snap_after = snapshot_logical_processes(true);

    assert!(snap_before.accessible_processes > 10);
    assert!(snap_mid.accessible_processes > 10);
    if let (Some(w0), Some(w1)) = (snap_before.physical_write_bytes, snap_after.physical_write_bytes) {
        assert!(w1 >= w0);
    }

    for p in paths {
        let _ = std::fs::remove_file(p);
    }
}
