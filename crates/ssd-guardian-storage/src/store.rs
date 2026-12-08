use crate::migrations::run_migrations;
use rusqlite::{params, Connection, OptionalExtension, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveIdentityRecord {
    pub drive_key: String,
    pub model: String,
    pub serial: Option<String>,
    pub firmware: Option<String>,
    pub interface: String,
    pub capacity_gb: Option<f64>,
    pub drive_letter: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthReadingRecord {
    pub timestamp_unix: i64,
    pub health_pct: Option<u8>,
    pub percentage_used: Option<u8>,
    pub temperature_c: Option<i32>,
    pub temp_sensor_1_c: Option<i32>,
    pub temp_sensor_2_c: Option<i32>,
    pub total_writes_gb: Option<u64>,
    pub total_reads_gb: Option<u64>,
    pub data_units_written: Option<u64>,
    pub data_units_read: Option<u64>,
    pub power_on_hours: Option<u64>,
    pub power_cycles: Option<u64>,
    pub unsafe_shutdowns: Option<u64>,
    pub media_errors: Option<u64>,
    pub error_log_entries: Option<u64>,
    pub warning_temp_time_min: Option<u32>,
    pub critical_temp_time_min: Option<u32>,
    pub critical_warning_raw: Option<u8>,
    pub data_source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessAggregateRecord {
    pub bucket_start_unix: i64,
    pub interval_secs: u32,
    pub pid: u32,
    pub process_start_time_ft: u64,
    pub process_name: String,
    pub logical_read_bytes: u64,
    pub logical_write_bytes: u64,
    pub disk_read_bytes: u64,
    pub disk_write_bytes: u64,
    pub io_layer: String,
    pub attribution_confidence: String,
    pub is_system_or_unattributed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertInput {
    pub created_at_unix: i64,
    pub metric_id: String,
    pub severity: String,
    pub title: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredAlert {
    pub id: i64,
    pub created_at_unix: i64,
    pub metric_id: String,
    pub severity: String,
    pub title: String,
    pub message: String,
    pub acknowledged: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredDailyWrite {
    pub day_utc: String,
    pub host_write_bytes_delta: u64,
    pub physical_disk_write_bytes: u64,
    pub attributed_process_write_bytes: u64,
    pub unattributed_write_bytes: u64,
    pub sample_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredHealthPoint {
    pub timestamp_unix: i64,
    pub temperature_c: Option<i32>,
    pub health_pct: Option<u8>,
    pub total_writes_gb: Option<u64>,
    pub unsafe_shutdowns: Option<u64>,
    pub media_errors: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredAppBaseline {
    pub app_name: String,
    pub ema_bytes_per_min: f64,
    pub max_bytes_per_min: f64,
    pub sample_count: i64,
    pub updated_at_unix: i64,
}

#[derive(Debug, Clone, Default)]
pub struct PendingBatchItem {
    pub drive: Option<DriveIdentityRecord>,
    pub health: Option<HealthReadingRecord>,
    pub processes: Vec<ProcessAggregateRecord>,
    pub alerts: Vec<AlertInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FlushStats {
    pub health_rows_inserted: usize,
    pub process_rows_inserted: usize,
    pub alerts_inserted: usize,
    pub counter_resets_detected: usize,
    pub drive_replacements_detected: usize,
}

pub struct GuardianStore {
    conn: Connection,
    retention_days: u32,
    pending: Vec<PendingBatchItem>,
    pub transactions_committed: u64,
    pub schema_version: i64,
}

impl GuardianStore {
    /// Open or create the SQLite WAL database, run crash recovery checks, and apply migrations.
    pub fn open(path: impl AsRef<Path>, retention_days: u32) -> Result<Self> {
        if let Some(parent) = path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let mut conn = Connection::open(path)?;
        Self::configure_and_migrate(&mut conn)?;
        let schema_version = run_migrations(&mut conn)?;
        Ok(Self {
            conn,
            retention_days: retention_days.max(1),
            pending: Vec::new(),
            transactions_committed: 0,
            schema_version,
        })
    }

    /// Open an in-memory SQLite database (useful for deterministic unit tests).
    pub fn open_in_memory(retention_days: u32) -> Result<Self> {
        let mut conn = Connection::open_in_memory()?;
        Self::configure_and_migrate(&mut conn)?;
        let schema_version = run_migrations(&mut conn)?;
        Ok(Self {
            conn,
            retention_days: retention_days.max(1),
            pending: Vec::new(),
            transactions_committed: 0,
            schema_version,
        })
    }

    fn configure_and_migrate(conn: &mut Connection) -> Result<()> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA wal_autocheckpoint = 1000;",
        )?;
        // Crash recovery checkpoint & integrity verification on startup.
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        let check: String = conn.query_row("PRAGMA quick_check;", [], |r| r.get(0))?;
        if check.to_lowercase() != "ok" {
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
                Some(format!("SQLite quick_check failed: {check}")),
            ));
        }
        Ok(())
    }

    /// Queue a telemetry/process batch in memory without touching SSD flash yet.
    pub fn enqueue(&mut self, item: PendingBatchItem) {
        self.pending.push(item);
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Flush all buffered samples in one atomic SQLite transaction to minimize SSD write amplification.
    pub fn flush(&mut self) -> Result<FlushStats> {
        if self.pending.is_empty() {
            return Ok(FlushStats {
                health_rows_inserted: 0,
                process_rows_inserted: 0,
                alerts_inserted: 0,
                counter_resets_detected: 0,
                drive_replacements_detected: 0,
            });
        }

        let items = std::mem::take(&mut self.pending);
        let tx = self.conn.transaction()?;
        let mut stats = FlushStats {
            health_rows_inserted: 0,
            process_rows_inserted: 0,
            alerts_inserted: 0,
            counter_resets_detected: 0,
            drive_replacements_detected: 0,
        };

        for item in items {
            let Some(drive) = item.drive else {
                continue;
            };
            let now_ts = item
                .health
                .as_ref()
                .map(|h| h.timestamp_unix)
                .unwrap_or_else(current_unix_secs);

            let (drive_id, replaced) = upsert_drive(&tx, &drive, now_ts)?;
            if replaced {
                stats.drive_replacements_detected += 1;
            }

            let mut host_write_delta: u64 = 0;

            if let Some(h) = &item.health {
                // Compare against previous reading for safe delta & counter-reset detection.
                let prev_units_written: Option<u64> = tx
                    .query_row(
                        "SELECT data_units_written FROM health_readings WHERE drive_id = ?1 ORDER BY timestamp_unix DESC, id DESC LIMIT 1",
                        params![drive_id],
                        |r| r.get::<_, Option<i64>>(0),
                    )
                    .optional()?
                    .flatten()
                    .and_then(|v| u64::try_from(v).ok());

                if let (Some(prev_u), Some(curr_u)) = (prev_units_written, h.data_units_written) {
                    if curr_u < prev_u {
                        stats.counter_resets_detected += 1;
                        host_write_delta = curr_u.saturating_mul(512_000);
                        tx.execute(
                            "INSERT INTO alerts (drive_id, created_at_unix, metric_id, severity, title, message, acknowledged)
                             VALUES (?1, ?2, 'lifetime_writes', 'Notice', 'Drive write counter reset detected', ?3, 0)",
                            params![
                                drive_id,
                                h.timestamp_unix,
                                format!("Data Units Written decreased from {prev_u} to {curr_u}; history baseline reset safely.")
                            ],
                        )?;
                        stats.alerts_inserted += 1;
                    } else {
                        host_write_delta = curr_u.saturating_sub(prev_u).saturating_mul(512_000);
                    }
                }

                tx.execute(
                    "INSERT INTO health_readings (
                        drive_id, timestamp_unix, health_pct, percentage_used, temperature_c,
                        temp_sensor_1_c, temp_sensor_2_c, total_writes_gb, total_reads_gb,
                        data_units_written, data_units_read, power_on_hours, power_cycles,
                        unsafe_shutdowns, media_errors, error_log_entries,
                        warning_temp_time_min, critical_temp_time_min, critical_warning_raw, data_source
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
                    params![
                        drive_id,
                        h.timestamp_unix,
                        h.health_pct.map(|v| v as i64),
                        h.percentage_used.map(|v| v as i64),
                        h.temperature_c.map(|v| v as i64),
                        h.temp_sensor_1_c.map(|v| v as i64),
                        h.temp_sensor_2_c.map(|v| v as i64),
                        h.total_writes_gb.map(|v| v as i64),
                        h.total_reads_gb.map(|v| v as i64),
                        h.data_units_written.map(|v| v as i64),
                        h.data_units_read.map(|v| v as i64),
                        h.power_on_hours.map(|v| v as i64),
                        h.power_cycles.map(|v| v as i64),
                        h.unsafe_shutdowns.map(|v| v as i64),
                        h.media_errors.map(|v| v as i64),
                        h.error_log_entries.map(|v| v as i64),
                        h.warning_temp_time_min.map(|v| v as i64),
                        h.critical_temp_time_min.map(|v| v as i64),
                        h.critical_warning_raw.map(|v| v as i64),
                        h.data_source,
                    ],
                )?;
                stats.health_rows_inserted += 1;
            }

            let mut attr_proc_writes: u64 = 0;
            let mut unattr_writes: u64 = 0;
            let mut phys_disk_writes: u64 = 0;

            for p in &item.processes {
                tx.execute(
                    "INSERT INTO process_aggregates (
                        drive_id, bucket_start_unix, interval_secs, pid, process_start_time_ft,
                        process_name, logical_read_bytes, logical_write_bytes,
                        disk_read_bytes, disk_write_bytes, io_layer, attribution_confidence,
                        is_system_or_unattributed
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        drive_id,
                        p.bucket_start_unix,
                        p.interval_secs as i64,
                        p.pid as i64,
                        p.process_start_time_ft as i64,
                        p.process_name,
                        p.logical_read_bytes as i64,
                        p.logical_write_bytes as i64,
                        p.disk_read_bytes as i64,
                        p.disk_write_bytes as i64,
                        p.io_layer,
                        p.attribution_confidence,
                        if p.is_system_or_unattributed { 1 } else { 0 },
                    ],
                )?;
                stats.process_rows_inserted += 1;

                let write_for_totals = if p.disk_write_bytes > 0 {
                    phys_disk_writes = phys_disk_writes.saturating_add(p.disk_write_bytes);
                    p.disk_write_bytes
                } else {
                    p.logical_write_bytes
                };

                if p.is_system_or_unattributed {
                    unattr_writes = unattr_writes.saturating_add(write_for_totals);
                } else {
                    attr_proc_writes = attr_proc_writes.saturating_add(write_for_totals);
                    let mins = (p.interval_secs as f64 / 60.0).max(1.0 / 60.0);
                    let rate_per_min = write_for_totals as f64 / mins;
                    update_app_baseline(&tx, &p.process_name, rate_per_min, p.bucket_start_unix)?;
                }
            }

            if item.health.is_some() || !item.processes.is_empty() {
                let day_utc = unix_to_utc_day(now_ts);
                tx.execute(
                    "INSERT INTO daily_write_totals (
                        drive_id, day_utc, host_write_bytes_delta, physical_disk_write_bytes,
                        attributed_process_write_bytes, unattributed_write_bytes, sample_count
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1)
                    ON CONFLICT(drive_id, day_utc) DO UPDATE SET
                        host_write_bytes_delta = host_write_bytes_delta + excluded.host_write_bytes_delta,
                        physical_disk_write_bytes = physical_disk_write_bytes + excluded.physical_disk_write_bytes,
                        attributed_process_write_bytes = attributed_process_write_bytes + excluded.attributed_process_write_bytes,
                        unattributed_write_bytes = unattributed_write_bytes + excluded.unattributed_write_bytes,
                        sample_count = sample_count + 1",
                    params![
                        drive_id,
                        day_utc,
                        host_write_delta as i64,
                        phys_disk_writes as i64,
                        attr_proc_writes as i64,
                        unattr_writes as i64,
                    ],
                )?;
            }

            for a in &item.alerts {
                tx.execute(
                    "INSERT INTO alerts (drive_id, created_at_unix, metric_id, severity, title, message, acknowledged)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
                    params![
                        drive_id,
                        a.created_at_unix,
                        a.metric_id,
                        a.severity,
                        a.title,
                        a.message
                    ],
                )?;
                stats.alerts_inserted += 1;
            }
        }

        tx.commit()?;
        self.transactions_committed += 1;
        Ok(stats)
    }

    /// Delete records older than `retention_days` (preserving unacknowledged alerts).
    pub fn prune_expired(&mut self, now_unix: i64) -> Result<usize> {
        let cutoff = now_unix - (self.retention_days as i64) * 86_400;
        let cutoff_day = unix_to_utc_day(cutoff);
        let tx = self.conn.transaction()?;
        let mut deleted = 0usize;
        deleted += tx.execute(
            "DELETE FROM health_readings WHERE timestamp_unix < ?1",
            params![cutoff],
        )?;
        deleted += tx.execute(
            "DELETE FROM process_aggregates WHERE bucket_start_unix < ?1",
            params![cutoff],
        )?;
        deleted += tx.execute(
            "DELETE FROM daily_write_totals WHERE day_utc < ?1",
            params![cutoff_day],
        )?;
        deleted += tx.execute(
            "DELETE FROM alerts WHERE acknowledged = 1 AND created_at_unix < ?1",
            params![cutoff],
        )?;
        tx.commit()?;
        self.transactions_committed += 1;
        Ok(deleted)
    }

    pub fn recent_health_points(
        &self,
        drive_key: &str,
        limit: usize,
    ) -> Result<Vec<StoredHealthPoint>> {
        let mut stmt = self.conn.prepare(
            "SELECT h.timestamp_unix, h.temperature_c, h.health_pct, h.total_writes_gb, h.unsafe_shutdowns, h.media_errors
             FROM health_readings h
             JOIN drives d ON d.id = h.drive_id
             WHERE d.drive_key = ?1
             ORDER BY h.timestamp_unix DESC, h.id DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![drive_key, limit as i64], |r| {
            Ok(StoredHealthPoint {
                timestamp_unix: r.get(0)?,
                temperature_c: r.get(1)?,
                health_pct: r.get::<_, Option<i64>>(2)?.map(|v| v as u8),
                total_writes_gb: r.get::<_, Option<i64>>(3)?.map(|v| v as u64),
                unsafe_shutdowns: r.get::<_, Option<i64>>(4)?.map(|v| v as u64),
                media_errors: r.get::<_, Option<i64>>(5)?.map(|v| v as u64),
            })
        })?;
        let mut out: Vec<StoredHealthPoint> = rows.collect::<Result<Vec<_>>>()?;
        out.reverse();
        Ok(out)
    }

    pub fn daily_write_totals(
        &self,
        drive_key: &str,
        limit_days: usize,
    ) -> Result<Vec<StoredDailyWrite>> {
        let mut stmt = self.conn.prepare(
            "SELECT w.day_utc, w.host_write_bytes_delta, w.physical_disk_write_bytes,
                    w.attributed_process_write_bytes, w.unattributed_write_bytes, w.sample_count
             FROM daily_write_totals w
             JOIN drives d ON d.id = w.drive_id
             WHERE d.drive_key = ?1
             ORDER BY w.day_utc DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![drive_key, limit_days as i64], |r| {
            Ok(StoredDailyWrite {
                day_utc: r.get(0)?,
                host_write_bytes_delta: r.get::<_, i64>(1)?.max(0) as u64,
                physical_disk_write_bytes: r.get::<_, i64>(2)?.max(0) as u64,
                attributed_process_write_bytes: r.get::<_, i64>(3)?.max(0) as u64,
                unattributed_write_bytes: r.get::<_, i64>(4)?.max(0) as u64,
                sample_count: r.get::<_, i64>(5)?.max(0) as u64,
            })
        })?;
        let mut out: Vec<StoredDailyWrite> = rows.collect::<Result<Vec<_>>>()?;
        out.reverse();
        Ok(out)
    }

    pub fn recent_alerts(&self, limit: usize) -> Result<Vec<StoredAlert>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, created_at_unix, metric_id, severity, title, message, acknowledged
             FROM alerts
             ORDER BY created_at_unix DESC, id DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(StoredAlert {
                id: r.get(0)?,
                created_at_unix: r.get(1)?,
                metric_id: r.get(2)?,
                severity: r.get(3)?,
                title: r.get(4)?,
                message: r.get(5)?,
                acknowledged: r.get::<_, i64>(6)? != 0,
            })
        })?;
        rows.collect()
    }

    pub fn acknowledge_alert(&mut self, alert_id: i64) -> Result<bool> {
        let changed = self.conn.execute(
            "UPDATE alerts SET acknowledged = 1 WHERE id = ?1",
            params![alert_id],
        )?;
        Ok(changed > 0)
    }

    pub fn get_app_baseline(&self, app_name: &str) -> Result<Option<StoredAppBaseline>> {
        self.conn
            .query_row(
                "SELECT app_name, ema_bytes_per_min, max_bytes_per_min, sample_count, updated_at_unix
                 FROM app_baselines WHERE app_name = ?1",
                params![app_name],
                |r| {
                    Ok(StoredAppBaseline {
                        app_name: r.get(0)?,
                        ema_bytes_per_min: r.get(1)?,
                        max_bytes_per_min: r.get(2)?,
                        sample_count: r.get(3)?,
                        updated_at_unix: r.get(4)?,
                    })
                },
            )
            .optional()
    }

    pub fn count_drives(&self) -> Result<i64> {
        self.conn
            .query_row("SELECT COUNT(*) FROM drives", [], |r| r.get(0))
    }

    pub fn latest_drive_key(&self) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT drive_key FROM drives WHERE replaced = 0 ORDER BY last_seen_unix DESC, id DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()
    }
}

fn upsert_drive(
    tx: &rusqlite::Transaction<'_>,
    drive: &DriveIdentityRecord,
    now_ts: i64,
) -> Result<(i64, bool)> {
    let existing: Option<i64> = tx
        .query_row(
            "SELECT id FROM drives WHERE drive_key = ?1",
            params![drive.drive_key],
            |r| r.get(0),
        )
        .optional()?;

    if let Some(id) = existing {
        tx.execute(
            "UPDATE drives SET firmware = COALESCE(?1, firmware), capacity_gb = COALESCE(?2, capacity_gb),
             drive_letter = COALESCE(?3, drive_letter), last_seen_unix = ?4 WHERE id = ?5",
            params![drive.firmware, drive.capacity_gb, drive.drive_letter, now_ts, id],
        )?;
        return Ok((id, false));
    }

    // Detect if a previous non-replaced drive occupied the same drive_letter (e.g. C:) with a different drive_key.
    let mut replaced = false;
    if let Some(letter) = &drive.drive_letter {
        let prev_in_slot = tx.execute(
            "UPDATE drives SET replaced = 1 WHERE drive_letter = ?1 AND drive_key != ?2 AND replaced = 0",
            params![letter, drive.drive_key],
        )?;
        if prev_in_slot > 0 {
            replaced = true;
        }
    }

    tx.execute(
        "INSERT INTO drives (drive_key, model, serial, firmware, interface, capacity_gb, drive_letter, first_seen_unix, last_seen_unix, replaced)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, 0)",
        params![
            drive.drive_key,
            drive.model,
            drive.serial,
            drive.firmware,
            drive.interface,
            drive.capacity_gb,
            drive.drive_letter,
            now_ts
        ],
    )?;
    let new_id = tx.last_insert_rowid();
    Ok((new_id, replaced))
}

fn update_app_baseline(
    tx: &rusqlite::Transaction<'_>,
    app_name: &str,
    rate_bytes_per_min: f64,
    updated_at_unix: i64,
) -> Result<()> {
    let prev: Option<(f64, f64, i64)> = tx
        .query_row(
            "SELECT ema_bytes_per_min, max_bytes_per_min, sample_count FROM app_baselines WHERE app_name = ?1",
            params![app_name],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;

    match prev {
        Some((ema, max_r, count)) => {
            let alpha = 0.2;
            let new_ema = alpha * rate_bytes_per_min + (1.0 - alpha) * ema;
            let new_max = max_r.max(rate_bytes_per_min);
            tx.execute(
                "UPDATE app_baselines SET ema_bytes_per_min = ?1, max_bytes_per_min = ?2, sample_count = ?3, updated_at_unix = ?4 WHERE app_name = ?5",
                params![new_ema, new_max, count + 1, updated_at_unix, app_name],
            )?;
        }
        None => {
            tx.execute(
                "INSERT INTO app_baselines (app_name, ema_bytes_per_min, max_bytes_per_min, sample_count, updated_at_unix)
                 VALUES (?1, ?2, ?2, 1, ?3)",
                params![app_name, rate_bytes_per_min, updated_at_unix],
            )?;
        }
    }
    Ok(())
}

pub fn current_unix_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn unix_to_utc_day(unix_secs: i64) -> String {
    let z = unix_secs.div_euclid(86_400) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}
