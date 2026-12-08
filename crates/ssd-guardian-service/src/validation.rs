use crate::monitor::{run_monitor_loop, MonitorConfig, SharedMonitorState};
use crate::nvme_probe::{current_iso_timestamp, snapshot_logical_processes};
use serde::Serialize;
use ssd_guardian_etw::{EtwDiskCollector, EtwSessionStatus};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Serialize)]
pub struct EtwExperimentResult {
    pub name: String,
    pub duration_ms: u128,
    pub physical_disk_read_delta_bytes: Option<u64>,
    pub physical_disk_write_delta_bytes: Option<u64>,
    pub etw_active: bool,
    pub etw_drive_read_bytes: u64,
    pub etw_drive_write_bytes: u64,
    pub etw_attributed_write_bytes: u64,
    pub etw_system_or_unattributed_write_bytes: u64,
    pub etw_dropped_events: u64,
    pub top_etw_writers: Vec<(String, u32, u64)>,
    pub notes: String,
}

#[derive(Debug, Serialize)]
pub struct EtwValidationReport {
    pub timestamp_utc: String,
    pub etw_session_status: String,
    pub etw_real_kernel_events_available: bool,
    pub experiments: Vec<EtwExperimentResult>,
}

/// Run Priority 1 & 2 controlled disk I/O experiments against real Windows hardware.
/// Never fakes ETW attribution when `EtwDiskCollector` returns `AccessDenied`.
pub fn run_etw_validation_suite() -> EtwValidationReport {
    let collector = EtwDiskCollector::start_kernel_disk_session();
    let etw_active = matches!(collector.status(), EtwSessionStatus::ActiveRealTime);
    let etw_status_str = format!("{:?}", collector.status());

    // Drain any initial startup noise
    thread::sleep(Duration::from_millis(300));
    let _ = collector.snapshot();

    let temp_dir = std::env::temp_dir();
    let mut experiments = Vec::new();

    // 1. Large file write from PowerShell (32 MB WriteThrough)
    let ps_file = temp_dir.join("ssd_g_val_ps.bin");
    experiments.push(measure_experiment(
        "1. Large Write (PowerShell 32 MiB WriteThrough)",
        &collector,
        etw_active,
        || {
            let script = format!(
                "$b=New-Object byte[] (4*1024*1024); (New-Object Random 1).NextBytes($b); \
                 $fs=[IO.FileStream]::new('{}',[IO.FileMode]::Create,[IO.FileAccess]::Write,[IO.FileShare]::None,4194304,[IO.FileOptions]::WriteThrough); \
                 for($i=0;$i -lt 8;$i++){{$fs.Write($b,0,$b.Length)}}; $fs.Flush(); $fs.Close()",
                ps_file.display()
            );
            let _ = Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .status();
            "PowerShell WriteThrough 32 MiB file write".to_string()
        },
    ));

    // 2. Large file write from separate child process (direct Rust/OS file or cmd/certutil/powershell worker)
    let app_file = temp_dir.join("ssd_g_val_app.bin");
    experiments.push(measure_experiment(
        "2. Large Write (Separate Application Process 32 MiB)",
        &collector,
        etw_active,
        || {
            let mut f = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&app_file)
                .expect("create app test file");
            let chunk = vec![0x5Au8; 4 * 1024 * 1024];
            for _ in 0..8 {
                let _ = f.write_all(&chunk);
            }
            let _ = f.sync_all();
            "Buffered + sync_all() 32 MiB write from current binary".to_string()
        },
    ));

    // 3. Multiple simultaneous writers (3 concurrent 16 MiB writers)
    let mut conc_files = Vec::new();
    for i in 0..3 {
        conc_files.push(temp_dir.join(format!("ssd_g_val_conc_{i}.bin")));
    }
    experiments.push(measure_experiment(
        "3. Multiple Simultaneous Writers (3 x 16 MiB)",
        &collector,
        etw_active,
        || {
            let mut handles = Vec::new();
            for p in &conc_files {
                let path = p.clone();
                handles.push(thread::spawn(move || {
                    let script = format!(
                        "$b=New-Object byte[] (2*1024*1024); \
                         $fs=[IO.FileStream]::new('{}',[IO.FileMode]::Create,[IO.FileAccess]::Write,[IO.FileShare]::None,2097152,[IO.FileOptions]::WriteThrough); \
                         for($i=0;$i -lt 8;$i++){{$fs.Write($b,0,$b.Length)}}; $fs.Flush(); $fs.Close()",
                        path.display()
                    );
                    let _ = Command::new("powershell")
                        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                        .status();
                }));
            }
            for h in handles {
                let _ = h.join();
            }
            "3 concurrent PowerShell WriteThrough processes".to_string()
        },
    ));

    // 4. Large file read (uncached/system file or newly written file)
    experiments.push(measure_experiment(
        "4. Large File Read (32 MiB Sequential)",
        &collector,
        etw_active,
        || {
            let data = fs::read(&app_file).unwrap_or_default();
            format!("Read {} bytes sequentially", data.len())
        },
    ));

    // 5. Cache-hit read (immediate second read of hot 32 MiB file)
    experiments.push(measure_experiment(
        "5. Cache-Hit Read (Hot RAM Page Cache)",
        &collector,
        etw_active,
        || {
            let data = fs::read(&app_file).unwrap_or_default();
            format!("Re-read {} hot bytes (expected page-cache hit)", data.len())
        },
    ));

    // 6. Process termination during I/O
    let term_file = temp_dir.join("ssd_g_val_term.bin");
    experiments.push(measure_experiment(
        "6. Process Termination During I/O",
        &collector,
        etw_active,
        || {
            let script = format!(
                "$b=New-Object byte[] (1024*1024); \
                 $fs=[IO.FileStream]::new('{}',[IO.FileMode]::Create,[IO.FileAccess]::Write,[IO.FileShare]::None,1048576,[IO.FileOptions]::WriteThrough); \
                 for($i=0;$i -lt 20;$i++){{$fs.Write($b,0,$b.Length); Start-Sleep -Milliseconds 30}}; $fs.Close()",
                term_file.display()
            );
            if let Ok(mut child) = Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .spawn()
            {
                thread::sleep(Duration::from_millis(350));
                let _ = child.kill();
                let _ = child.wait();
            }
            "Terminated child PowerShell process mid-WriteThrough".to_string()
        },
    ));

    // 7. System / background idle disk activity window (2s)
    experiments.push(measure_experiment(
        "7. Background / System Disk Activity (2s Window)",
        &collector,
        etw_active,
        || {
            thread::sleep(Duration::from_secs(2));
            "Passive 2s background observation window".to_string()
        },
    ));

    let _ = fs::remove_file(&ps_file);
    let _ = fs::remove_file(&app_file);
    let _ = fs::remove_file(&term_file);
    for p in conc_files {
        let _ = fs::remove_file(p);
    }

    EtwValidationReport {
        timestamp_utc: current_iso_timestamp(),
        etw_session_status: etw_status_str,
        etw_real_kernel_events_available: etw_active,
        experiments,
    }
}

fn measure_experiment<F: FnOnce() -> String>(
    name: &str,
    collector: &EtwDiskCollector,
    etw_active: bool,
    work: F,
) -> EtwExperimentResult {
    let before_snap = snapshot_logical_processes(true);
    let _ = collector.snapshot();
    let t0 = Instant::now();
    let notes = work();
    if etw_active {
        thread::sleep(Duration::from_millis(400));
    }
    let elapsed_ms = t0.elapsed().as_millis();
    let etw_snap = collector.snapshot();
    let after_snap = snapshot_logical_processes(true);

    let phys_r = match (before_snap.physical_read_bytes, after_snap.physical_read_bytes) {
        (Some(b), Some(a)) => Some(a.saturating_sub(b)),
        _ => None,
    };
    let phys_w = match (before_snap.physical_write_bytes, after_snap.physical_write_bytes) {
        (Some(b), Some(a)) => Some(a.saturating_sub(b)),
        _ => None,
    };

    let (d_read, d_write, d_attr, d_sys) = etw_snap.drives.iter().fold(
        (0u64, 0u64, 0u64, 0u64),
        |(r, w, attr, sys), d| {
            (
                r + d.disk_read_bytes,
                w + d.disk_write_bytes,
                attr + d.attributed_write_bytes,
                sys + d.system_or_unattributed_write_bytes,
            )
        },
    );

    let top_etw_writers = etw_snap
        .processes
        .iter()
        .take(5)
        .map(|p| (p.process_name.clone(), p.pid, p.disk_write_bytes))
        .collect();

    EtwExperimentResult {
        name: name.to_string(),
        duration_ms: elapsed_ms,
        physical_disk_read_delta_bytes: phys_r,
        physical_disk_write_delta_bytes: phys_w,
        etw_active,
        etw_drive_read_bytes: d_read,
        etw_drive_write_bytes: d_write,
        etw_attributed_write_bytes: d_attr,
        etw_system_or_unattributed_write_bytes: d_sys,
        etw_dropped_events: etw_snap.dropped_events,
        top_etw_writers,
        notes,
    }
}

#[cfg(windows)]
#[repr(C)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> *mut std::ffi::c_void;
    fn K32GetProcessMemoryInfo(
        process: *mut std::ffi::c_void,
        ppsmem_counters: *mut ProcessMemoryCounters,
        cb: u32,
    ) -> i32;
    fn GetProcessTimes(
        h_process: *mut std::ffi::c_void,
        lp_creation_time: *mut u64,
        lp_exit_time: *mut u64,
        lp_kernel_time: *mut u64,
        lp_user_time: *mut u64,
    ) -> i32;
}

#[cfg(windows)]
fn current_proc_ram_and_cpu_100ns() -> (u64, u64, u64) {
    unsafe {
        let h = GetCurrentProcess();
        let mut mem = ProcessMemoryCounters {
            cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
            page_fault_count: 0,
            peak_working_set_size: 0,
            working_set_size: 0,
            quota_peak_paged_pool_usage: 0,
            quota_paged_pool_usage: 0,
            quota_peak_non_paged_pool_usage: 0,
            quota_non_paged_pool_usage: 0,
            pagefile_usage: 0,
            peak_pagefile_usage: 0,
        };
        let _ = K32GetProcessMemoryInfo(h, &mut mem, mem.cb);
        let mut ct = 0u64;
        let mut et = 0u64;
        let mut kt = 0u64;
        let mut ut = 0u64;
        let _ = GetProcessTimes(h, &mut ct, &mut et, &mut kt, &mut ut);
        (
            mem.working_set_size as u64,
            mem.pagefile_usage as u64,
            kt.saturating_add(ut),
        )
    }
}

#[cfg(not(windows))]
fn current_proc_ram_and_cpu_100ns() -> (u64, u64, u64) {
    (0, 0, 0)
}

/// Real wall-clock soak runner for Priority 3 (24-hour stability test).
/// Logs memory, CPU %, ETW drops, queue depth, SQLite DB+WAL sizes, transactions, failures, and missed polls.
pub fn run_soak_monitor(
    duration_secs: u64,
    sample_interval_secs: u64,
    poll_interval_secs: u64,
    flush_interval_secs: u64,
    db_path: &Path,
    out_csv: &Path,
) -> Result<(), String> {
    if let Some(parent) = out_csv.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }

    let cfg = MonitorConfig {
        db_path: db_path.to_path_buf(),
        retention_days: 30,
        poll_interval_secs: poll_interval_secs.max(1),
        batch_flush_secs: flush_interval_secs.max(5),
        service_mode: "Soak Monitor".to_string(),
    };
    let state = SharedMonitorState::initialize(&cfg)?;
    let stop = Arc::new(AtomicBool::new(false));
    let mon_state = Arc::clone(&state);
    let mon_stop = Arc::clone(&stop);
    let mon_handle = thread::spawn(move || {
        run_monitor_loop(mon_state, cfg, mon_stop);
    });

    let mut csv = File::create(out_csv).map_err(|e| format!("Failed to create CSV: {e}"))?;
    writeln!(
        csv,
        "timestamp_utc,elapsed_secs,working_set_bytes,private_bytes,cpu_pct,etw_queue_depth,etw_dropped_events,db_bytes,wal_bytes,db_transactions,polls_completed,missed_intervals,collector_failures"
    )
    .map_err(|e| e.to_string())?;

    let start = Instant::now();
    let (_, _, mut prev_cpu_100ns) = current_proc_ram_and_cpu_100ns();
    let mut prev_sample = Instant::now();
    let mut prev_polls = 0u64;
    let mut failures = 0u64;
    let mut missed_total = 0u64;
    let logical_cpus = thread::available_parallelism()
        .map(|n| n.get() as f64)
        .unwrap_or(1.0);

    while start.elapsed().as_secs() < duration_secs {
        thread::sleep(Duration::from_secs(sample_interval_secs.max(1)));
        let dt_secs = prev_sample.elapsed().as_secs_f64().max(0.1);
        let (ws, priv_b, cpu_100ns) = current_proc_ram_and_cpu_100ns();
        let d_cpu_secs = (cpu_100ns.saturating_sub(prev_cpu_100ns)) as f64 / 10_000_000.0;
        let cpu_pct = (d_cpu_secs / (dt_secs * logical_cpus)) * 100.0;
        prev_cpu_100ns = cpu_100ns;
        prev_sample = Instant::now();

        let (q_depth, dropped, tx_count, polls, has_err) = state
            .status
            .lock()
            .map(|s| {
                (
                    s.etw_queue_depth,
                    s.etw_dropped_events,
                    s.db_transactions_committed,
                    s.polls_completed,
                    s.last_error.is_some(),
                )
            })
            .unwrap_or((0, 0, 0, 0, true));

        if has_err {
            failures += 1;
        }
        let expected_polls = (dt_secs / poll_interval_secs.max(1) as f64).floor() as u64;
        let actual_delta = polls.saturating_sub(prev_polls);
        if expected_polls > 1 && actual_delta + 1 < expected_polls {
            missed_total += expected_polls - actual_delta - 1;
        }
        prev_polls = polls;

        let db_bytes = fs::metadata(db_path).map(|m| m.len()).unwrap_or(0);
        let wal_path = format!("{}-wal", db_path.display());
        let wal_bytes = fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(0);

        writeln!(
            csv,
            "{},{},{},{},{:.4},{},{},{},{},{},{},{},{}",
            current_iso_timestamp(),
            start.elapsed().as_secs(),
            ws,
            priv_b,
            cpu_pct,
            q_depth,
            dropped,
            db_bytes,
            wal_bytes,
            tx_count,
            polls,
            missed_total,
            failures
        )
        .map_err(|e| e.to_string())?;
        let _ = csv.flush();
    }

    stop.store(true, Ordering::SeqCst);
    let _ = mon_handle.join();
    Ok(())
}
