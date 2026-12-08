use rusqlite::{Connection, Result};

pub const CURRENT_SCHEMA_VERSION: i64 = 1;

struct Migration {
    version: i64,
    name: &'static str,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "initial_ssd_guardian_schema",
    sql: r#"
        CREATE TABLE IF NOT EXISTS drives (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            drive_key TEXT NOT NULL UNIQUE,
            model TEXT NOT NULL,
            serial TEXT,
            firmware TEXT,
            interface TEXT NOT NULL,
            capacity_gb REAL,
            drive_letter TEXT,
            first_seen_unix INTEGER NOT NULL,
            last_seen_unix INTEGER NOT NULL,
            replaced INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS health_readings (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            drive_id INTEGER NOT NULL REFERENCES drives(id) ON DELETE CASCADE,
            timestamp_unix INTEGER NOT NULL,
            health_pct INTEGER,
            percentage_used INTEGER,
            temperature_c INTEGER,
            temp_sensor_1_c INTEGER,
            temp_sensor_2_c INTEGER,
            total_writes_gb INTEGER,
            total_reads_gb INTEGER,
            data_units_written INTEGER,
            data_units_read INTEGER,
            power_on_hours INTEGER,
            power_cycles INTEGER,
            unsafe_shutdowns INTEGER,
            media_errors INTEGER,
            error_log_entries INTEGER,
            warning_temp_time_min INTEGER,
            critical_temp_time_min INTEGER,
            critical_warning_raw INTEGER,
            data_source TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_health_readings_drive_ts
            ON health_readings(drive_id, timestamp_unix DESC);

        CREATE TABLE IF NOT EXISTS process_aggregates (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            drive_id INTEGER NOT NULL REFERENCES drives(id) ON DELETE CASCADE,
            bucket_start_unix INTEGER NOT NULL,
            interval_secs INTEGER NOT NULL,
            pid INTEGER NOT NULL,
            process_start_time_ft INTEGER NOT NULL,
            process_name TEXT NOT NULL,
            logical_read_bytes INTEGER NOT NULL,
            logical_write_bytes INTEGER NOT NULL,
            disk_read_bytes INTEGER NOT NULL,
            disk_write_bytes INTEGER NOT NULL,
            io_layer TEXT NOT NULL,
            attribution_confidence TEXT NOT NULL,
            is_system_or_unattributed INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_process_agg_drive_ts
            ON process_aggregates(drive_id, bucket_start_unix DESC);

        CREATE TABLE IF NOT EXISTS daily_write_totals (
            drive_id INTEGER NOT NULL REFERENCES drives(id) ON DELETE CASCADE,
            day_utc TEXT NOT NULL,
            host_write_bytes_delta INTEGER NOT NULL DEFAULT 0,
            physical_disk_write_bytes INTEGER NOT NULL DEFAULT 0,
            attributed_process_write_bytes INTEGER NOT NULL DEFAULT 0,
            unattributed_write_bytes INTEGER NOT NULL DEFAULT 0,
            sample_count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (drive_id, day_utc)
        );

        CREATE TABLE IF NOT EXISTS app_baselines (
            app_name TEXT PRIMARY KEY,
            ema_bytes_per_min REAL NOT NULL,
            max_bytes_per_min REAL NOT NULL,
            sample_count INTEGER NOT NULL,
            updated_at_unix INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS alerts (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            drive_id INTEGER NOT NULL REFERENCES drives(id) ON DELETE CASCADE,
            created_at_unix INTEGER NOT NULL,
            metric_id TEXT NOT NULL,
            severity TEXT NOT NULL,
            title TEXT NOT NULL,
            message TEXT NOT NULL,
            acknowledged INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_alerts_drive_ts
            ON alerts(drive_id, created_at_unix DESC);
    "#,
}];

/// Apply pending forward migrations inside explicit transactions.
pub fn run_migrations(conn: &mut Connection) -> Result<i64> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at_unix INTEGER NOT NULL
        );",
    )?;

    let current: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )?;

    for m in MIGRATIONS {
        if m.version > current {
            let tx = conn.transaction()?;
            tx.execute_batch(m.sql)?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            tx.execute(
                "INSERT INTO schema_migrations (version, name, applied_at_unix) VALUES (?1, ?2, ?3)",
                rusqlite::params![m.version, m.name, now],
            )?;
            tx.commit()?;
        }
    }

    let final_version: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )?;
    Ok(final_version)
}
