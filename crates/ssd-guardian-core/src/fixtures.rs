use crate::model::{
    AppWriteSample, AttributionKind, ConfidenceLevel, DataSource, DriveAnalysisInput,
    DriveMetadata, DriveTelemetry, IoMeasurementScope, ManufacturerSpecs, TelemetryHistory,
};
use crate::nvme::{
    bytes_to_data_units_rounded, celsius_to_kelvin_int, CriticalWarningFlags, NvmeRawSmartLog,
};

/// Real-world CrystalDiskInfo reference fixture for HFS512GEJ9X125N.
/// Used strictly as a test fixture and reference inspection preset—never hardcoded as live hardware.
pub fn crystaldiskinfo_hfs512_input() -> DriveAnalysisInput {
    DriveAnalysisInput {
        drive: DriveMetadata {
            model: "HFS512GEJ9X125N".to_string(),
            capacity_gb: Some(512.1),
            interface: "NVMe".to_string(),
            pcie_link: Some("4.0 x4".to_string()),
            firmware: Some("51022A20".to_string()),
            drive_letter: Some("C:".to_string()),
        },
        telemetry: DriveTelemetry {
            health_pct: Some(89),
            percentage_used: Some(11),
            temperature_c: Some(64),
            temperature_sensor_1_c: Some(58),
            temperature_sensor_2_c: None,
            total_host_reads_gb: Some(115_549),
            total_host_writes_gb: Some(86_008),
            total_host_reads_gib: None,
            total_host_writes_gib: None,
            data_units_read: Some(bytes_to_data_units_rounded(115_549u128 * 1_000_000_000)),
            data_units_written: Some(bytes_to_data_units_rounded(86_008u128 * 1_000_000_000)),
            power_on_count: Some(6_860),
            power_on_hours: Some(5_919),
            unsafe_shutdowns: Some(370),
            critical_warning: Some(CriticalWarningFlags::from_raw(0)),
            available_spare_pct: Some(100),
            available_spare_threshold_pct: Some(10),
            media_errors: Some(0),
            error_info_log_entries: Some(0),
            warning_composite_temp_time_minutes: Some(0),
            critical_composite_temp_time_minutes: Some(0),
            data_source: DataSource::CrystalDiskInfoFixture,
            collected_at: "2026-12-08T10:00:00Z".to_string(),
            telemetry_error: None,
        },
        specs: ManufacturerSpecs::default(),
        history: TelemetryHistory {
            previous_unsafe_shutdowns: Some(370),
            previous_media_errors: Some(0),
            previous_error_info_log_entries: Some(0),
            previous_temperature_c: Some(61),
            observation_window_minutes: Some(30),
            system_idle: None,
        },
        app_writes: vec![
            AppWriteSample {
                app_name: "Docker".to_string(),
                data_written_bytes: 18_000_000_000,
                measurement_period_minutes: 30,
                baseline_bytes_per_period: Some(2_400_000_000),
                attribution: AttributionKind::Direct,
                pid: None,
                process_start_time: None,
                read_bytes: None,
                sampling_interval_secs: Some(1800),
                associated_drive: None,
                attribution_confidence: ConfidenceLevel::Medium,
                io_scope: IoMeasurementScope::SimulatedFixtureIo,
            },
            AppWriteSample {
                app_name: "Browser Cache".to_string(),
                data_written_bytes: 620_000_000,
                measurement_period_minutes: 30,
                baseline_bytes_per_period: Some(550_000_000),
                attribution: AttributionKind::Estimated,
                pid: None,
                process_start_time: None,
                read_bytes: None,
                sampling_interval_secs: Some(1800),
                associated_drive: None,
                attribution_confidence: ConfidenceLevel::Low,
                io_scope: IoMeasurementScope::SimulatedFixtureIo,
            },
            AppWriteSample {
                app_name: "Windows Pagefile / Kernel".to_string(),
                data_written_bytes: 940_000_000,
                measurement_period_minutes: 30,
                baseline_bytes_per_period: Some(800_000_000),
                attribution: AttributionKind::Unattributed,
                pid: None,
                process_start_time: None,
                read_bytes: None,
                sampling_interval_secs: Some(1800),
                associated_drive: None,
                attribution_confidence: ConfidenceLevel::Low,
                io_scope: IoMeasurementScope::SimulatedFixtureIo,
            },
        ],
        is_fixture_data: true,
        diagnostics: None,
    }
}

/// Raw 512-byte NVMe Log Page 02h representation matching the CrystalDiskInfo HFS512GEJ9X125N fixture.
pub fn crystaldiskinfo_hfs512_raw_log() -> NvmeRawSmartLog {
    NvmeRawSmartLog {
        critical_warning: CriticalWarningFlags::from_raw(0),
        composite_temperature_kelvin: Some(celsius_to_kelvin_int(64)),
        available_spare_pct: 100,
        available_spare_threshold_pct: 10,
        percentage_used: 11,
        data_units_read: bytes_to_data_units_rounded(115_549u128 * 1_000_000_000),
        data_units_written: bytes_to_data_units_rounded(86_008u128 * 1_000_000_000),
        host_read_commands: 1_920_000_000,
        host_write_commands: 1_450_000_000,
        controller_busy_time_minutes: 14_200,
        power_cycles: 6_860,
        power_on_hours: 5_919,
        unsafe_shutdowns: 370,
        media_errors: 0,
        error_info_log_entries: 0,
        warning_composite_temp_time_minutes: 0,
        critical_composite_temp_time_minutes: 0,
        temperature_sensors_kelvin: [
            Some(celsius_to_kelvin_int(58)),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ],
    }
}

/// Calm, cool idle fixture demonstrating the Sleeping capybara state.
pub fn quiet_idle_fixture_input() -> DriveAnalysisInput {
    DriveAnalysisInput {
        drive: DriveMetadata {
            model: "HFS512GEJ9X125N (Idle Scenario)".to_string(),
            capacity_gb: Some(512.1),
            interface: "NVMe".to_string(),
            pcie_link: Some("4.0 x4".to_string()),
            firmware: Some("51022A20".to_string()),
            drive_letter: Some("C:".to_string()),
        },
        telemetry: DriveTelemetry {
            health_pct: Some(96),
            percentage_used: Some(4),
            temperature_c: Some(38),
            temperature_sensor_1_c: Some(36),
            temperature_sensor_2_c: None,
            total_host_reads_gb: Some(24_100),
            total_host_writes_gb: Some(14_800),
            total_host_reads_gib: None,
            total_host_writes_gib: None,
            data_units_read: None,
            data_units_written: None,
            power_on_count: Some(412),
            power_on_hours: Some(1_120),
            unsafe_shutdowns: Some(0),
            critical_warning: Some(CriticalWarningFlags::from_raw(0)),
            available_spare_pct: Some(100),
            available_spare_threshold_pct: Some(10),
            media_errors: Some(0),
            error_info_log_entries: Some(0),
            warning_composite_temp_time_minutes: Some(0),
            critical_composite_temp_time_minutes: Some(0),
            data_source: DataSource::CrystalDiskInfoFixture,
            collected_at: "2026-12-08T10:00:00Z".to_string(),
            telemetry_error: None,
        },
        specs: ManufacturerSpecs::default(),
        history: TelemetryHistory::default(),
        app_writes: vec![AppWriteSample {
            app_name: "System Background".to_string(),
            data_written_bytes: 120_000_000,
            measurement_period_minutes: 30,
            baseline_bytes_per_period: Some(150_000_000),
            attribution: AttributionKind::Unattributed,
            pid: None,
            process_start_time: None,
            read_bytes: None,
            sampling_interval_secs: Some(1800),
            associated_drive: None,
            attribution_confidence: ConfidenceLevel::Low,
            io_scope: IoMeasurementScope::SimulatedFixtureIo,
        }],
        is_fixture_data: true,
        diagnostics: None,
    }
}

/// Active healthy scenario with elevated application writes (Curious state).
pub fn curious_app_writes_fixture_input() -> DriveAnalysisInput {
    let mut input = quiet_idle_fixture_input();
    input.drive.model = "HFS512GEJ9X125N (Heavy App Writes)".to_string();
    input.telemetry.temperature_c = Some(47);
    input.app_writes = vec![
        AppWriteSample {
            app_name: "Docker".to_string(),
            data_written_bytes: 18_000_000_000,
            measurement_period_minutes: 30,
            baseline_bytes_per_period: Some(2_400_000_000),
            attribution: AttributionKind::Direct,
            pid: None,
            process_start_time: None,
            read_bytes: None,
            sampling_interval_secs: Some(1800),
            associated_drive: None,
            attribution_confidence: ConfidenceLevel::Medium,
            io_scope: IoMeasurementScope::SimulatedFixtureIo,
        },
        AppWriteSample {
            app_name: "Steam Updater".to_string(),
            data_written_bytes: 4_200_000_000,
            measurement_period_minutes: 30,
            baseline_bytes_per_period: Some(3_000_000_000),
            attribution: AttributionKind::Direct,
            pid: None,
            process_start_time: None,
            read_bytes: None,
            sampling_interval_secs: Some(1800),
            associated_drive: None,
            attribution_confidence: ConfidenceLevel::Medium,
            io_scope: IoMeasurementScope::SimulatedFixtureIo,
        },
    ];
    input
}

/// Critical hardware warning scenario (Urgent state).
pub fn urgent_critical_fixture_input() -> DriveAnalysisInput {
    let mut input = crystaldiskinfo_hfs512_input();
    input.drive.model = "NVMe Test Drive (Critical Warning)".to_string();
    input.telemetry.critical_warning = Some(CriticalWarningFlags::from_raw(0b0000_0101));
    input.telemetry.available_spare_pct = Some(8);
    input.telemetry.media_errors = Some(14);
    input.history.previous_media_errors = Some(9);
    input
}
