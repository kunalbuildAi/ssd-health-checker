use rusqlite::Connection;
use ssd_guardian_storage::{
    AlertInput, DriveIdentityRecord, GuardianStore, HealthReadingRecord, PendingBatchItem,
    ProcessAggregateRecord, CURRENT_SCHEMA_VERSION,
};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_db_path(name: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("ssd_guardian_test_{name}_{nanos}.db"))
}

fn sample_drive(key: &str, model: &str) -> DriveIdentityRecord {
    DriveIdentityRecord {
        drive_key: key.to_string(),
        model: model.to_string(),
        serial: Some("SER123".to_string()),
        firmware: Some("51022A20".to_string()),
        interface: "NVMe".to_string(),
        capacity_gb: Some(512.1),
        drive_letter: Some("C:".to_string()),
    }
}

fn sample_health(ts: i64, temp_c: i32, data_units_written: u64) -> HealthReadingRecord {
    HealthReadingRecord {
        timestamp_unix: ts,
        health_pct: Some(89),
        percentage_used: Some(11),
        temperature_c: Some(temp_c),
        temp_sensor_1_c: Some(55),
        temp_sensor_2_c: Some(61),
        total_writes_gb: Some((data_units_written * 512_000) / 1_000_000_000),
        total_reads_gb: Some(124_116),
        data_units_written: Some(data_units_written),
        data_units_read: Some(242_414_307),
        power_on_hours: Some(5_920),
        power_cycles: Some(6_860),
        unsafe_shutdowns: Some(370),
        media_errors: Some(0),
        error_log_entries: Some(0),
        warning_temp_time_min: Some(0),
        critical_temp_time_min: Some(0),
        critical_warning_raw: Some(0),
        data_source: "NvmeSmartLog".to_string(),
    }
}

#[test]
fn sqlite_wal_migrations_batching_retention_and_baselines_work() {
    let db_path = temp_db_path("batch_ret");
    let mut store = GuardianStore::open(&db_path, 30).expect("open WAL store");
    assert_eq!(store.schema_version, CURRENT_SCHEMA_VERSION);

    let base_ts: i64 = 1_796_700_000;
    let drive = sample_drive("HFS512-SER123", "HFS512GEJ9X125N");

    // Batch 3 samples before flushing -> commits in 1 single SQLite transaction!
    store.enqueue(PendingBatchItem {
        drive: Some(drive.clone()),
        health: Some(sample_health(base_ts, 59, 180_421_000)),
        processes: vec![ProcessAggregateRecord {
            bucket_start_unix: base_ts,
            interval_secs: 60,
            pid: 1001,
            process_start_time_ft: 133_000_000,
            process_name: "chrome.exe".to_string(),
            logical_read_bytes: 5_000_000,
            logical_write_bytes: 12_000_000,
            disk_read_bytes: 0,
            disk_write_bytes: 0,
            io_layer: "LogicalAppWrites".to_string(),
            attribution_confidence: "Medium".to_string(),
            is_system_or_unattributed: false,
        }],
        alerts: vec![],
    });
    store.enqueue(PendingBatchItem {
        drive: Some(drive.clone()),
        health: Some(sample_health(base_ts + 60, 61, 180_421_100)),
        processes: vec![ProcessAggregateRecord {
            bucket_start_unix: base_ts + 60,
            interval_secs: 60,
            pid: 4,
            process_start_time_ft: 0,
            process_name: "System".to_string(),
            logical_read_bytes: 0,
            logical_write_bytes: 0,
            disk_read_bytes: 1_000_000,
            disk_write_bytes: 4_000_000,
            io_layer: "PhysicalDiskIo".to_string(),
            attribution_confidence: "High".to_string(),
            is_system_or_unattributed: true,
        }],
        alerts: vec![AlertInput {
            created_at_unix: base_ts + 60,
            metric_id: "temperature".to_string(),
            severity: "Attention".to_string(),
            title: "Warm reading".to_string(),
            message: "61C recorded".to_string(),
        }],
    });

    assert_eq!(store.pending_count(), 2);
    let stats = store.flush().expect("batch flush");
    assert_eq!(stats.health_rows_inserted, 2);
    assert_eq!(stats.process_rows_inserted, 2);
    assert_eq!(stats.alerts_inserted, 1);
    assert_eq!(store.transactions_committed, 1);

    let points = store.recent_health_points("HFS512-SER123", 10).unwrap();
    assert_eq!(points.len(), 2);
    assert_eq!(points[1].temperature_c, Some(61));

    let daily = store.daily_write_totals("HFS512-SER123", 7).unwrap();
    assert_eq!(daily.len(), 1);
    assert_eq!(daily[0].host_write_bytes_delta, 100 * 512_000);
    assert_eq!(daily[0].attributed_process_write_bytes, 12_000_000);
    assert_eq!(daily[0].unattributed_write_bytes, 4_000_000);

    let baseline = store.get_app_baseline("chrome.exe").unwrap().unwrap();
    assert!(baseline.ema_bytes_per_min > 0.0);

    // Retention pruning: insert an old 45-day record and prune at `base_ts`.
    store.enqueue(PendingBatchItem {
        drive: Some(drive.clone()),
        health: Some(sample_health(base_ts - 45 * 86_400, 50, 100)),
        processes: vec![],
        alerts: vec![],
    });
    store.flush().unwrap();
    let pruned = store.prune_expired(base_ts).unwrap();
    assert!(pruned >= 1);

    drop(store);
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
}

#[test]
fn counter_reset_drive_replacement_and_wal_crash_recovery() {
    let db_path = temp_db_path("reset_recovery");
    {
        let mut store = GuardianStore::open(&db_path, 30).unwrap();
        let ts = 1_796_700_000;
        let drive_old = sample_drive("OLD-NVME-1", "OldDrive512");

        store.enqueue(PendingBatchItem {
            drive: Some(drive_old.clone()),
            health: Some(sample_health(ts, 55, 50_000)),
            processes: vec![],
            alerts: vec![],
        });
        store.flush().unwrap();

        // Counter reset on same drive (50,000 -> 1,200)
        store.enqueue(PendingBatchItem {
            drive: Some(drive_old),
            health: Some(sample_health(ts + 60, 56, 1_200)),
            processes: vec![],
            alerts: vec![],
        });
        let st_reset = store.flush().unwrap();
        assert_eq!(st_reset.counter_resets_detected, 1);
        assert_eq!(st_reset.alerts_inserted, 1);

        // Drive replacement in C: slot
        let drive_new = sample_drive("NEW-NVME-2", "HFS512GEJ9X125N");
        store.enqueue(PendingBatchItem {
            drive: Some(drive_new),
            health: Some(sample_health(ts + 120, 58, 10)),
            processes: vec![],
            alerts: vec![],
        });
        let st_rep = store.flush().unwrap();
        assert_eq!(st_rep.drive_replacements_detected, 1);
        assert_eq!(store.count_drives().unwrap(), 2);
    }

    // Simulate uncheckpointed WAL write left on disk before "crash", then reopen with GuardianStore::open
    {
        let raw_conn = Connection::open(&db_path).unwrap();
        raw_conn
            .execute_batch("PRAGMA journal_mode = WAL; INSERT INTO alerts (drive_id, created_at_unix, metric_id, severity, title, message, acknowledged) VALUES (1, 1796700500, 'test', 'Notice', 'Uncheckpointed', 'From WAL', 0);")
            .unwrap();
    }

    let recovered = GuardianStore::open(&db_path, 30).expect("recover cleanly after WAL");
    let alerts = recovered.recent_alerts(10).unwrap();
    assert!(alerts.iter().any(|a| a.title == "Uncheckpointed"));

    drop(recovered);
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
}

#[test]
fn twenty_four_hour_stability_simulation_batches_cleanly_and_bounds_writes() {
    let db_path = temp_db_path("24h_stability");
    let mut store = GuardianStore::open(&db_path, 30).expect("open 24h store");
    let drive = sample_drive("HFS512-24H", "HFS512GEJ9X125N");
    let start_ts: i64 = 1_796_688_000; // 00:00:00 UTC

    // Simulate 24 hours of 1-minute polls (1,440 samples), batched into 24 hourly SQLite transactions.
    let mut units_written = 180_000_000u64;
    for hour in 0..24i64 {
        for min in 0..60i64 {
            let ts = start_ts + hour * 3600 + min * 60;
            units_written += 20; // ~10.24 MB/min
            store.enqueue(PendingBatchItem {
                drive: Some(drive.clone()),
                health: Some(sample_health(ts, 58 + (hour % 5) as i32, units_written)),
                processes: vec![
                    ProcessAggregateRecord {
                        bucket_start_unix: ts,
                        interval_secs: 60,
                        pid: 3100,
                        process_start_time_ft: 133_000_000,
                        process_name: "chrome.exe".to_string(),
                        logical_read_bytes: 2_000_000,
                        logical_write_bytes: 6_000_000,
                        disk_read_bytes: 0,
                        disk_write_bytes: 0,
                        io_layer: "LogicalAppWrites".to_string(),
                        attribution_confidence: "Medium".to_string(),
                        is_system_or_unattributed: false,
                    },
                    ProcessAggregateRecord {
                        bucket_start_unix: ts,
                        interval_secs: 60,
                        pid: 4,
                        process_start_time_ft: 0,
                        process_name: "System".to_string(),
                        logical_read_bytes: 500_000,
                        logical_write_bytes: 1_500_000,
                        disk_read_bytes: 0,
                        disk_write_bytes: 0,
                        io_layer: "UnattributedSystemIo".to_string(),
                        attribution_confidence: "Low".to_string(),
                        is_system_or_unattributed: true,
                    },
                ],
                alerts: vec![],
            });
        }
        store.flush().expect("hourly batch flush");
    }

    assert_eq!(store.transactions_committed, 24);
    let points = store.recent_health_points("HFS512-24H", 2000).unwrap();
    assert_eq!(points.len(), 1440);
    let daily = store.daily_write_totals("HFS512-24H", 7).unwrap();
    assert_eq!(daily.len(), 1);
    assert_eq!(daily[0].sample_count, 1440);
    assert_eq!(daily[0].attributed_process_write_bytes, 1440 * 6_000_000);
    assert_eq!(daily[0].unattributed_write_bytes, 1440 * 1_500_000);

    drop(store);
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
}
