use crate::ipc::{HistoryPayload, IpcRequest, IpcResponse, ServiceRuntimeStatus};
use crate::nvme_probe::{
    current_iso_timestamp, discover_primary_disk_metadata, probe_nvme_hardware,
    snapshot_logical_processes_for_drive, LogicalProcessSnapshot, PsDiskMetadataCache,
};
use ssd_guardian_core::{
    analyze_drive, AppWriteSample, AttributionKind, ConfidenceLevel, DriveAnalysisInput,
    DriveIntelligenceReport, IoMeasurementScope, LiveMonitoringDiagnostics, PhysicalDiskIoDelta,
    TelemetryHistory,
};
use ssd_guardian_etw::{EtwDiskCollector, EtwSessionStatus};
use ssd_guardian_storage::{
    current_unix_secs, AlertInput, DriveIdentityRecord, GuardianStore, HealthReadingRecord,
    PendingBatchItem, ProcessAggregateRecord,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct MonitorConfig {
    pub db_path: PathBuf,
    pub retention_days: u32,
    pub poll_interval_secs: u64,
    pub batch_flush_secs: u64,
    pub service_mode: String,
}

impl Default for MonitorConfig {
    fn default() -> Self {
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            db_path: local_app_data.join("SSDGuardian").join("ssd_guardian.db"),
            retention_days: 30,
            poll_interval_secs: 5,
            batch_flush_secs: 60,
            service_mode: "Background Daemon".to_string(),
        }
    }
}

pub struct SharedMonitorState {
    pub store: Mutex<GuardianStore>,
    pub latest_report: Mutex<Option<DriveIntelligenceReport>>,
    pub last_drive_key: Mutex<String>,
    pub etw: Mutex<Option<EtwDiskCollector>>,
    pub status: Mutex<ServiceRuntimeStatus>,
    started_at: Instant,
}

impl SharedMonitorState {
    pub fn initialize(config: &MonitorConfig) -> Result<Arc<Self>, String> {
        let store = GuardianStore::open(&config.db_path, config.retention_days)
            .map_err(|e| format!("Failed to open SQLite WAL database: {e}"))?;

        let etw_collector = EtwDiskCollector::start_kernel_disk_session();
        let etw_status_str = format_etw_status(etw_collector.status());
        let db_tx = store.transactions_committed;
        let initial_drive_key = store
            .latest_drive_key()
            .ok()
            .flatten()
            .unwrap_or_else(|| "PhysicalDrive0".to_string());

        Ok(Arc::new(Self {
            store: Mutex::new(store),
            latest_report: Mutex::new(None),
            last_drive_key: Mutex::new(initial_drive_key),
            etw: Mutex::new(Some(etw_collector)),
            status: Mutex::new(ServiceRuntimeStatus {
                service_mode: config.service_mode.clone(),
                running: true,
                uptime_secs: 0,
                db_path: config.db_path.display().to_string(),
                db_transactions_committed: db_tx,
                db_pending_items: 0,
                etw_status: etw_status_str,
                etw_queue_depth: 0,
                etw_queue_capacity: ssd_guardian_etw::MAX_ETW_QUEUE_CAPACITY,
                etw_dropped_events: 0,
                polls_completed: 0,
                last_poll_utc: None,
                last_error: None,
            }),
            started_at: Instant::now(),
        }))
    }

    pub fn handle_ipc(&self, req: IpcRequest) -> IpcResponse {
        match req {
            IpcRequest::GetStatus => {
                if let Ok(mut st) = self.status.lock() {
                    st.uptime_secs = self.started_at.elapsed().as_secs();
                    if let Ok(store) = self.store.lock() {
                        st.db_transactions_committed = store.transactions_committed;
                        st.db_pending_items = store.pending_count();
                    }
                    IpcResponse::Status { status: st.clone() }
                } else {
                    IpcResponse::Error {
                        message: "Status lock poisoned".to_string(),
                    }
                }
            }
            IpcRequest::GetLatestReport => match self.latest_report.lock() {
                Ok(g) => match g.as_ref() {
                    Some(rep) => IpcResponse::Report {
                        report: Box::new(rep.clone()),
                    },
                    None => IpcResponse::Error {
                        message: "Initial poll still in progress".to_string(),
                    },
                },
                Err(_) => IpcResponse::Error {
                    message: "Report lock poisoned".to_string(),
                },
            },
            IpcRequest::GetHistory { drive_key, limit } => {
                let effective_key = if drive_key.is_empty() {
                    self.last_drive_key
                        .lock()
                        .map(|g| g.clone())
                        .unwrap_or_else(|_| "PhysicalDrive0".to_string())
                } else {
                    drive_key
                };
                match self.store.lock() {
                    Ok(store) => {
                        let health_points = store
                            .recent_health_points(&effective_key, limit.min(500))
                            .unwrap_or_default();
                        let daily_writes = store
                            .daily_write_totals(&effective_key, 30)
                            .unwrap_or_default();
                        let alerts = store.recent_alerts(25).unwrap_or_default();
                        IpcResponse::History {
                            history: HistoryPayload {
                                health_points,
                                daily_writes,
                                alerts,
                            },
                        }
                    }
                    Err(_) => IpcResponse::Error {
                        message: "Store lock poisoned".to_string(),
                    },
                }
            }
            IpcRequest::GetAlerts { limit } => match self.store.lock() {
                Ok(store) => IpcResponse::Alerts {
                    alerts: store.recent_alerts(limit.min(100)).unwrap_or_default(),
                },
                Err(_) => IpcResponse::Error {
                    message: "Store lock poisoned".to_string(),
                },
            },
            IpcRequest::AcknowledgeAlert { alert_id } => match self.store.lock() {
                Ok(mut store) => match store.acknowledge_alert(alert_id) {
                    Ok(ok) => IpcResponse::Ack { acknowledged: ok },
                    Err(e) => IpcResponse::Error {
                        message: e.to_string(),
                    },
                },
                Err(_) => IpcResponse::Error {
                    message: "Store lock poisoned".to_string(),
                },
            },
            IpcRequest::FlushBatch => match self.store.lock() {
                Ok(mut store) => match store.flush() {
                    Ok(stats) => IpcResponse::Flushed {
                        rows_flushed: stats.health_rows_inserted + stats.process_rows_inserted,
                    },
                    Err(e) => IpcResponse::Error {
                        message: e.to_string(),
                    },
                },
                Err(_) => IpcResponse::Error {
                    message: "Store lock poisoned".to_string(),
                },
            },
        }
    }
}

fn format_etw_status(st: &EtwSessionStatus) -> String {
    match st {
        EtwSessionStatus::ActiveRealTime => "ETW Real-Time Kernel DiskIo Active".to_string(),
        EtwSessionStatus::AccessDenied { win32_error, .. } => format!(
            "ETW Access Denied (Win32 {win32_error}: requires Service/Performance Log Users); using Win32 Process + Disk IOCTL fallback"
        ),
        EtwSessionStatus::Failed { win32_error, detail } => {
            format!("ETW Unavailable (Win32 {win32_error}: {detail})")
        }
        EtwSessionStatus::Stopped => "ETW Stopped".to_string(),
    }
}

/// Run the continuous background polling + batched SQLite persistence loop until `stop_flag` is set.
pub fn run_monitor_loop(
    state: Arc<SharedMonitorState>,
    config: MonitorConfig,
    stop_flag: Arc<AtomicBool>,
) {
    let disk_cache: PsDiskMetadataCache = discover_primary_disk_metadata();
    if let Ok(mut dk) = state.last_drive_key.lock() {
        *dk = disk_cache.drive_key.clone();
    }

    let mut prev_proc_snap: Option<LogicalProcessSnapshot> = None;
    let mut prev_instant: Option<Instant> = None;
    let mut prev_unsafe_shutdowns: Option<u64> = None;
    let mut prev_media_errors: Option<u64> = None;
    let mut prev_err_log: Option<u64> = None;
    let mut prev_temp_c: Option<i32> = None;
    let mut last_flush = Instant::now();
    let mut last_prune = Instant::now();

    while !stop_flag.load(Ordering::Relaxed) {
        let now_unix = current_unix_secs();
        let now_iso = current_iso_timestamp();

        let hw_res = probe_nvme_hardware(&disk_cache);
        let curr_proc = snapshot_logical_processes_for_drive(Some(disk_cache.drive_index));
        let interval_secs = prev_instant
            .map(|i| i.elapsed().as_secs().max(1) as u32)
            .unwrap_or(config.poll_interval_secs.max(1) as u32);

        let etw_snap = state
            .etw
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|e| e.snapshot()));

        let (app_writes, phys_delta, proc_records, proc_status_str) = build_process_observations(
            prev_proc_snap.as_ref(),
            &curr_proc,
            etw_snap.as_ref(),
            interval_secs,
            now_unix,
            &state,
        );

        prev_proc_snap = Some(curr_proc);
        prev_instant = Some(Instant::now());

        match hw_res {
            Ok(hw) => {
                let history = TelemetryHistory {
                    previous_unsafe_shutdowns: prev_unsafe_shutdowns,
                    previous_media_errors: prev_media_errors,
                    previous_error_info_log_entries: prev_err_log,
                    previous_temperature_c: prev_temp_c,
                    observation_window_minutes: Some((interval_secs / 60).max(1)),
                    system_idle: None,
                };

                let etw_active = etw_snap
                    .as_ref()
                    .is_some_and(|s| s.status == EtwSessionStatus::ActiveRealTime);

                let diagnostics = LiveMonitoringDiagnostics {
                    collector_status: format!(
                        "{} ({})",
                        config.service_mode,
                        if etw_active {
                            "ETW Kernel DiskIo + NVMe IOCTL"
                        } else {
                            "NVMe IOCTL + Win32 Process I/O"
                        }
                    ),
                    last_successful_collection: Some(now_iso.clone()),
                    ssd_detection_status: format!(
                        "Detected {} on \\\\.\\PhysicalDrive{} ({})",
                        hw.drive.model,
                        hw.drive_index,
                        hw.drive.drive_letter.as_deref().unwrap_or("no drive letter")
                    ),
                    smart_access_status: format!(
                        "NVMe Log Page 02h + Identify Controller OK on \\\\.\\PhysicalDrive{}",
                        hw.drive_index
                    ),
                    process_monitoring_status: proc_status_str,
                    unsupported_metrics: vec![
                        "Manufacturer Rated TBW (not exposed by NVMe SMART/Identify)".to_string(),
                        "Temperature Sensors 3–8 (0 K unsupported)".to_string(),
                    ],
                    collection_errors: vec![],
                    measurement_source: if etw_active {
                        "Live Hardware (NVMe SMART 02h) + Kernel ETW DiskIo".to_string()
                    } else {
                        "Live Hardware (NVMe SMART 02h) + Win32 Logical Process I/O".to_string()
                    },
                    last_update_time: now_iso.clone(),
                    is_live_hardware: true,
                    physical_disk_delta: phys_delta,
                };

                let input = DriveAnalysisInput {
                    drive: hw.drive.clone(),
                    telemetry: hw.telemetry.clone(),
                    specs: hw.specs.clone(),
                    history,
                    app_writes,
                    is_fixture_data: false,
                    diagnostics: Some(diagnostics),
                };

                let report = analyze_drive(&input);

                let mut alerts = Vec::new();
                if let Some(c) = &report.primary_concern {
                    if matches!(
                        c.severity,
                        ssd_guardian_core::Severity::Warning | ssd_guardian_core::Severity::Critical
                    ) {
                        alerts.push(AlertInput {
                            created_at_unix: now_unix,
                            metric_id: c.metric_id.clone(),
                            severity: format!("{:?}", c.severity),
                            title: c.title.clone(),
                            message: c.explanation.clone(),
                        });
                    }
                }

                prev_unsafe_shutdowns = hw.telemetry.unsafe_shutdowns;
                prev_media_errors = hw.telemetry.media_errors;
                prev_err_log = hw.telemetry.error_info_log_entries;
                prev_temp_c = hw.telemetry.temperature_c;

                if let Ok(mut rep_guard) = state.latest_report.lock() {
                    *rep_guard = Some(report);
                }

                if let Ok(mut store) = state.store.lock() {
                    store.enqueue(PendingBatchItem {
                        drive: Some(DriveIdentityRecord {
                            drive_key: hw.drive_key,
                            model: hw.drive.model,
                            serial: hw.serial,
                            firmware: hw.drive.firmware,
                            interface: hw.drive.interface,
                            capacity_gb: hw.drive.capacity_gb,
                            drive_letter: hw.drive.drive_letter,
                        }),
                        health: Some(HealthReadingRecord {
                            timestamp_unix: now_unix,
                            health_pct: hw.telemetry.health_pct,
                            percentage_used: hw.telemetry.percentage_used,
                            temperature_c: hw.telemetry.temperature_c,
                            temp_sensor_1_c: hw.telemetry.temperature_sensor_1_c,
                            temp_sensor_2_c: hw.telemetry.temperature_sensor_2_c,
                            total_writes_gb: hw.telemetry.total_host_writes_gb,
                            total_reads_gb: hw.telemetry.total_host_reads_gb,
                            data_units_written: hw.raw_data_units_written,
                            data_units_read: hw.raw_data_units_read,
                            power_on_hours: hw.telemetry.power_on_hours,
                            power_cycles: hw.telemetry.power_on_count,
                            unsafe_shutdowns: hw.telemetry.unsafe_shutdowns,
                            media_errors: hw.telemetry.media_errors,
                            error_log_entries: hw.telemetry.error_info_log_entries,
                            warning_temp_time_min: hw.telemetry.warning_composite_temp_time_minutes,
                            critical_temp_time_min: hw.telemetry.critical_composite_temp_time_minutes,
                            critical_warning_raw: hw.telemetry.critical_warning.map(|c| c.raw),
                            data_source: "NvmeSmartLog".to_string(),
                        }),
                        processes: proc_records,
                        alerts,
                    });

                    // Flush only on batch interval (e.g., 60s) to minimize SSD writes.
                    if last_flush.elapsed().as_secs() >= config.batch_flush_secs {
                        let _ = store.flush();
                        last_flush = Instant::now();
                    }
                    if last_prune.elapsed().as_secs() >= 3600 {
                        let _ = store.prune_expired(now_unix);
                        last_prune = Instant::now();
                    }
                }

                if let Ok(mut st) = state.status.lock() {
                    st.polls_completed += 1;
                    st.last_poll_utc = Some(now_iso);
                    st.last_error = None;
                    st.uptime_secs = state.started_at.elapsed().as_secs();
                    if let Some(es) = &etw_snap {
                        st.etw_status = format_etw_status(&es.status);
                        st.etw_queue_depth = es.queue_depth;
                        st.etw_dropped_events = es.dropped_events;
                    }
                    if let Ok(store) = state.store.lock() {
                        st.db_transactions_committed = store.transactions_committed;
                        st.db_pending_items = store.pending_count();
                    }
                }
            }
            Err(err) => {
                if let Ok(mut st) = state.status.lock() {
                    st.last_error = Some(err);
                    st.uptime_secs = state.started_at.elapsed().as_secs();
                }
            }
        }

        // Sleep in small increments so shutdown signal stops within 250ms.
        let deadline = Instant::now() + Duration::from_secs(config.poll_interval_secs.max(1));
        while !stop_flag.load(Ordering::Relaxed) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    // Final crash-safe flush on clean shutdown.
    if let Ok(mut store) = state.store.lock() {
        let _ = store.flush();
    }
    if let Ok(mut st) = state.status.lock() {
        st.running = false;
    }
}

fn build_process_observations(
    prev: Option<&LogicalProcessSnapshot>,
    curr: &LogicalProcessSnapshot,
    etw: Option<&ssd_guardian_etw::EtwTelemetrySnapshot>,
    interval_secs: u32,
    now_unix: i64,
    state: &Arc<SharedMonitorState>,
) -> (
    Vec<AppWriteSample>,
    Option<PhysicalDiskIoDelta>,
    Vec<ProcessAggregateRecord>,
    String,
) {
    // Prefer real-time ETW physical DiskIo events when active; otherwise use Win32 GetProcessIoCounters deltas.
    if let Some(etw_snap) = etw {
        if etw_snap.status == EtwSessionStatus::ActiveRealTime && !etw_snap.processes.is_empty() {
            let mut app_writes = Vec::new();
            let mut records = Vec::new();
            for p in etw_snap.processes.iter().take(8) {
                if p.disk_write_bytes == 0 && p.disk_read_bytes == 0 {
                    continue;
                }
                let baseline = state
                    .store
                    .lock()
                    .ok()
                    .and_then(|s| s.get_app_baseline(&p.process_name).ok().flatten())
                    .map(|b| (b.ema_bytes_per_min * ((interval_secs as f64) / 60.0).max(1.0)) as u64);

                app_writes.push(AppWriteSample {
                    app_name: p.process_name.clone(),
                    data_written_bytes: p.disk_write_bytes,
                    measurement_period_minutes: (interval_secs / 60).max(1),
                    baseline_bytes_per_period: baseline,
                    attribution: if p.is_system_or_unattributed {
                        AttributionKind::Unattributed
                    } else {
                        AttributionKind::Direct
                    },
                    pid: Some(p.pid),
                    process_start_time: None,
                    read_bytes: Some(p.disk_read_bytes),
                    sampling_interval_secs: Some(interval_secs),
                    associated_drive: p.associated_disk.map(|d| format!("PhysicalDrive{d}")),
                    attribution_confidence: if p.is_system_or_unattributed {
                        ConfidenceLevel::Low
                    } else {
                        ConfidenceLevel::High
                    },
                    io_scope: if p.is_system_or_unattributed {
                        IoMeasurementScope::UnattributedSystemIo
                    } else {
                        IoMeasurementScope::ConfirmedPhysicalDiskIo
                    },
                });
                records.push(ProcessAggregateRecord {
                    bucket_start_unix: now_unix,
                    interval_secs,
                    pid: p.pid,
                    process_start_time_ft: p.creation_time_ft,
                    process_name: p.process_name.clone(),
                    logical_read_bytes: 0,
                    logical_write_bytes: 0,
                    disk_read_bytes: p.disk_read_bytes,
                    disk_write_bytes: p.disk_write_bytes,
                    io_layer: "PhysicalDiskIo".to_string(),
                    attribution_confidence: if p.is_system_or_unattributed {
                        "Low".to_string()
                    } else {
                        "High".to_string()
                    },
                    is_system_or_unattributed: p.is_system_or_unattributed,
                });
            }
            let status = format!(
                "ETW Kernel DiskIo Active ({} events, {} dropped)",
                etw_snap.events_processed, etw_snap.dropped_events
            );
            return (app_writes, None, records, status);
        }
    }

    let Some(prev_snap) = prev else {
        return (
            vec![],
            None,
            vec![],
            format!(
                "Baseline captured ({}/{} processes accessible, {} protected/denied)",
                curr.accessible_processes, curr.total_processes, curr.access_denied_processes
            ),
        );
    };

    let mut prev_by_pid: HashMap<u32, u64> = HashMap::new();
    for &(pid, ct) in prev_snap.samples.keys() {
        prev_by_pid.insert(pid, ct);
    }

    let terminated = prev_snap
        .samples
        .keys()
        .filter(|k| !curr.samples.contains_key(k))
        .count();
    let mut pid_reuses = 0usize;
    let mut total_proc_r = 0u64;
    let mut total_proc_w = 0u64;
    let mut deltas = Vec::new();

    for (key, cur) in &curr.samples {
        let (rd, wd) = if let Some(p) = prev_snap.samples.get(key) {
            (
                cur.read_bytes.saturating_sub(p.read_bytes),
                cur.write_bytes.saturating_sub(p.write_bytes),
            )
        } else {
            if let Some(&old_ct) = prev_by_pid.get(&cur.pid) {
                if old_ct != cur.creation_time_ft {
                    pid_reuses += 1;
                }
            }
            (cur.read_bytes, cur.write_bytes)
        };
        total_proc_r = total_proc_r.saturating_add(rd);
        total_proc_w = total_proc_w.saturating_add(wd);
        if wd > 0 {
            deltas.push((cur, rd, wd));
        }
    }

    deltas.sort_by(|a, b| b.2.cmp(&a.2));

    let phys_delta = match (
        prev_snap.physical_read_bytes,
        curr.physical_read_bytes,
        prev_snap.physical_write_bytes,
        curr.physical_write_bytes,
    ) {
        (Some(pr), Some(cr), Some(pw), Some(cw)) => Some(PhysicalDiskIoDelta {
            drive_label: "0 C:".to_string(),
            physical_read_bytes_delta: cr.saturating_sub(pr),
            physical_write_bytes_delta: cw.saturating_sub(pw),
            accessible_process_read_bytes_delta: total_proc_r,
            accessible_process_write_bytes_delta: total_proc_w,
            sampling_interval_secs: interval_secs,
            terminated_processes_observed: terminated,
            pid_reuses_detected: pid_reuses,
        }),
        _ => None,
    };

    let mut app_writes = Vec::new();
    let mut records = Vec::new();
    for (cur, rd, wd) in deltas.into_iter().take(6) {
        let baseline = state
            .store
            .lock()
            .ok()
            .and_then(|s| s.get_app_baseline(&cur.name).ok().flatten())
            .map(|b| (b.ema_bytes_per_min * ((interval_secs as f64) / 60.0).max(1.0)) as u64);

        app_writes.push(AppWriteSample {
            app_name: cur.name.clone(),
            data_written_bytes: wd,
            measurement_period_minutes: (interval_secs / 60).max(1),
            baseline_bytes_per_period: baseline,
            attribution: AttributionKind::Estimated,
            pid: Some(cur.pid),
            process_start_time: Some(cur.start_time_utc.clone()),
            read_bytes: Some(rd),
            sampling_interval_secs: Some(interval_secs),
            associated_drive: None,
            attribution_confidence: ConfidenceLevel::Medium,
            io_scope: IoMeasurementScope::LogicalProcessIo,
        });
        records.push(ProcessAggregateRecord {
            bucket_start_unix: now_unix,
            interval_secs,
            pid: cur.pid,
            process_start_time_ft: cur.creation_time_ft,
            process_name: cur.name.clone(),
            logical_read_bytes: rd,
            logical_write_bytes: wd,
            disk_read_bytes: 0,
            disk_write_bytes: 0,
            io_layer: "LogicalAppWrites".to_string(),
            attribution_confidence: "Medium".to_string(),
            is_system_or_unattributed: false,
        });
    }

    let status = format!(
        "Win32 Logical Process I/O ({}/{} accessible, {} denied, {} exited, {} PID reuses, {}s window)",
        curr.accessible_processes,
        curr.total_processes,
        curr.access_denied_processes,
        terminated,
        pid_reuses,
        interval_secs
    );
    (app_writes, phys_delta, records, status)
}
