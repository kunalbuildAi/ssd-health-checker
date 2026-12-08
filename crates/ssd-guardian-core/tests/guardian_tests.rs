use ssd_guardian_core::fixtures::{
    crystaldiskinfo_hfs512_input, crystaldiskinfo_hfs512_raw_log, curious_app_writes_fixture_input,
    quiet_idle_fixture_input, urgent_critical_fixture_input,
};
use ssd_guardian_core::{
    analyze_drive, bytes_to_binary_gib_rounded, bytes_to_decimal_gb, data_units_to_bytes,
    evaluate_counter_delta, kelvin_to_celsius_exact, kelvin_to_celsius_int,
    telemetry_from_nvme_log, CapybaraState, CounterDelta, DataSource, DiagnosticContext,
    DriveAnalysisInput, DriveMetadata, DriveTelemetry, ManufacturerSpecs, MeasurementProvenance,
    MetricValue, NvmeRawSmartLog, Severity, SmartParseError, TelemetryHistory,
    NVME_DATA_UNIT_BYTES, NVME_SMART_LOG_BYTES,
};

fn metric<'a>(
    report: &'a ssd_guardian_core::DriveIntelligenceReport,
    id: &str,
) -> &'a ssd_guardian_core::MetricExplanation {
    report
        .metrics
        .iter()
        .find(|m| m.metric_id == id)
        .unwrap_or_else(|| panic!("missing metric '{id}'"))
}

#[test]
fn crystaldiskinfo_hfs512_fixture_matches_all_required_explanations() {
    let input = crystaldiskinfo_hfs512_input();
    let report = analyze_drive(&input);

    assert_eq!(report.drive.model, "HFS512GEJ9X125N");
    assert_eq!(report.drive.capacity_gb, Some(512.1));
    assert_eq!(report.drive.interface, "NVMe");
    assert_eq!(report.drive.pcie_link.as_deref(), Some("4.0 x4"));
    assert_eq!(report.drive.firmware.as_deref(), Some("51022A20"));
    assert_eq!(report.drive.drive_letter.as_deref(), Some("C:"));

    // 1. SSD health (89% health / 11% percentage used)
    let health = metric(&report, "ssd_health");
    assert!(health.supported);
    assert_eq!(health.value, Some(MetricValue::Percentage(89)));
    assert_eq!(health.title, "Your SSD is in good condition.");
    assert_eq!(health.status_label, "Good");
    assert_eq!(health.severity, Severity::Good);
    assert!(health
        .explanation
        .summary
        .contains("Your drive reports 11% of its rated endurance consumed."));
    assert!(health
        .explanation
        .summary
        .contains("not a guaranteed prediction of remaining physical life"));
    assert_eq!(report.endurance_summary.health_pct, Some(89));
    assert_eq!(report.endurance_summary.percentage_used, Some(11));

    // 2. Temperature (64°C warm, never declares overheating)
    let temp = metric(&report, "temperature");
    assert!(temp.supported);
    assert_eq!(temp.value, Some(MetricValue::Integer(64)));
    assert_eq!(temp.title, "Your SSD is running warm.");
    assert!(temp
        .explanation
        .summary
        .contains("Your SSD is currently reporting 64°C."));
    assert!(temp
        .explanation
        .summary
        .contains("remains high when your computer is idle"));
    assert_eq!(temp.manufacturer_threshold, None);
    for expected_action in [
        "Check temperature when the computer is idle.",
        "Check SSD cooling and heatsink installation.",
        "Check whether applications are generating sustained disk activity.",
        "Monitor for thermal warnings or throttling.",
    ] {
        assert!(
            temp.recommended_actions
                .iter()
                .any(|a| a == expected_action),
            "missing temperature action: {expected_action}"
        );
    }
    assert!(
        !temp.explanation.summary.to_lowercase().contains("overheating"),
        "must not declare overheating without manufacturer threshold"
    );

    // 3. Lifetime writes (86,008 GB -> 86 TB, no invented TBW rating)
    let writes = metric(&report, "lifetime_writes");
    assert!(writes.supported);
    assert_eq!(writes.value, Some(MetricValue::Unsigned(86_008)));
    assert!(writes.display_value.contains("86,008 GB"));
    assert_eq!(writes.title, "Your SSD has written 86 TB.");
    assert!(writes
        .explanation
        .summary
        .contains("This is the total data written to the drive since it was first used."));
    assert!(writes
        .explanation
        .summary
        .contains("We cannot determine whether this is excessive without knowing its rated endurance."));
    assert_eq!(writes.manufacturer_threshold, None);

    // 4. Lifetime reads (115,549 GB)
    let reads = metric(&report, "lifetime_reads");
    assert!(reads.supported);
    assert_eq!(reads.value, Some(MetricValue::Unsigned(115_549)));
    assert!(reads.display_value.contains("115,549 GB"));

    // 5. Unexpected shutdowns (370, does not claim damage)
    let shutdowns = metric(&report, "unsafe_shutdowns");
    assert!(shutdowns.supported);
    assert_eq!(shutdowns.value, Some(MetricValue::Unsigned(370)));
    assert_eq!(
        shutdowns.title,
        "Your SSD has recorded 370 unsafe shutdowns."
    );
    assert!(shutdowns
        .explanation
        .summary
        .contains("The drive has recorded 370 shutdown events that were not considered safe."));
    for expected_action in [
        "Check for unexpected power interruptions.",
        "Review Windows shutdown and restart events.",
        "Avoid forcing power-offs where possible.",
    ] {
        assert!(
            shutdowns
                .recommended_actions
                .iter()
                .any(|a| a == expected_action),
            "missing shutdown action: {expected_action}"
        );
    }
    assert!(
        !shutdowns.explanation.summary.to_lowercase().contains("damaged"),
        "must not claim unsafe shutdowns damaged the SSD"
    );

    // 6. Media errors (0)
    let media = metric(&report, "media_errors");
    assert!(media.supported);
    assert_eq!(media.value, Some(MetricValue::Unsigned(0)));
    assert_eq!(media.title, "No media errors reported.");
    assert_eq!(
        media.explanation.summary,
        "Your SSD currently reports zero media and data integrity errors."
    );
    assert_eq!(media.status_label, "Good");

    // 7. Critical warning (0)
    let crit = metric(&report, "critical_warning");
    assert!(crit.supported);
    assert_eq!(crit.value, Some(MetricValue::Unsigned(0)));
    assert_eq!(crit.title, "No critical hardware warnings reported.");
    assert_eq!(
        crit.explanation.summary,
        "The drive's NVMe critical warning field is currently zero."
    );
    assert_eq!(crit.status_label, "Good");

    // 8. Available spare (100% with 10% threshold)
    let spare = metric(&report, "available_spare");
    assert!(spare.supported);
    assert_eq!(spare.value, Some(MetricValue::Percentage(100)));
    assert!(spare.display_value.contains("100%"));
    assert!(spare.display_value.contains("10%"));

    // 9. Power on hours, count, temp times, sensor 1
    assert_eq!(
        metric(&report, "power_on_hours").value,
        Some(MetricValue::Unsigned(5_919))
    );
    assert_eq!(
        metric(&report, "power_on_count").value,
        Some(MetricValue::Unsigned(6_860))
    );
    assert_eq!(
        metric(&report, "warning_composite_temp_time").value,
        Some(MetricValue::Unsigned(0))
    );
    assert_eq!(
        metric(&report, "critical_composite_temp_time").value,
        Some(MetricValue::Unsigned(0))
    );
    assert_eq!(
        metric(&report, "temperature_sensor_1").value,
        Some(MetricValue::Integer(58))
    );

    // 10. Unsupported sensor 2 must not be zero
    let sensor2 = metric(&report, "temperature_sensor_2");
    assert!(!sensor2.supported);
    assert_eq!(sensor2.value, None);
    assert_eq!(sensor2.severity, Severity::Unknown);
}

#[test]
fn raw_nvme_log_page_02h_parsing_and_unit_conversions_match_spec() {
    let raw_log = crystaldiskinfo_hfs512_raw_log();
    let bytes = raw_log.to_bytes();
    assert_eq!(bytes.len(), NVME_SMART_LOG_BYTES);

    let parsed = NvmeRawSmartLog::parse(&bytes).expect("valid 512-byte NVMe SMART log");
    assert_eq!(parsed, raw_log);

    // Data Unit = 1,000 * 512 = 512,000 bytes
    assert_eq!(NVME_DATA_UNIT_BYTES, 512_000);
    assert_eq!(data_units_to_bytes(1), 512_000);
    assert_eq!(
        bytes_to_decimal_gb(data_units_to_bytes(parsed.data_units_written)).round() as u64,
        86_008
    );
    assert_eq!(
        bytes_to_decimal_gb(data_units_to_bytes(parsed.data_units_read)).round() as u64,
        115_549
    );

    // Kelvin conversions (0 K means unsupported, not -273°C or 0°C)
    assert_eq!(kelvin_to_celsius_int(0), None);
    assert_eq!(kelvin_to_celsius_exact(0), None);
    assert_eq!(kelvin_to_celsius_int(337), Some(64));
    assert_eq!(kelvin_to_celsius_int(331), Some(58));
    assert_eq!(parsed.temperature_sensors_kelvin[1], None);

    // Convert parsed NVMe log to telemetry and verify analysis
    let telemetry = telemetry_from_nvme_log(&parsed, "2026-12-08T10:00:00Z");
    assert_eq!(telemetry.health_pct, Some(89));
    assert_eq!(telemetry.percentage_used, Some(11));
    assert_eq!(telemetry.temperature_c, Some(64));
    assert_eq!(telemetry.temperature_sensor_1_c, Some(58));
    assert_eq!(telemetry.temperature_sensor_2_c, None);
    assert_eq!(telemetry.total_host_writes_gb, Some(86_008));
    assert_eq!(telemetry.total_host_reads_gb, Some(115_549));
    assert_eq!(telemetry.data_source, DataSource::NvmeSmartLog);

    // Real-hardware DataUnits cross-check: 180,421,193 units = 92,376 GB (SI) / 86,032 GiB rounded (CrystalDiskInfo "GB")
    let hw_written_bytes = data_units_to_bytes(180_421_193);
    assert_eq!(bytes_to_decimal_gb(hw_written_bytes).round() as u64, 92_376);
    assert_eq!(bytes_to_binary_gib_rounded(hw_written_bytes), 86_032);
}

#[test]
fn missing_and_unsupported_metrics_never_coerce_to_zero() {
    let input = DriveAnalysisInput {
        drive: DriveMetadata {
            model: "Partial Sensor SSD".to_string(),
            capacity_gb: None,
            interface: "NVMe".to_string(),
            pcie_link: None,
            firmware: None,
            drive_letter: None,
        },
        telemetry: DriveTelemetry {
            collected_at: "2026-12-08T10:00:00Z".to_string(),
            data_source: DataSource::WindowsStorageCollector,
            ..Default::default()
        },
        specs: ManufacturerSpecs::default(),
        history: TelemetryHistory::default(),
        app_writes: vec![],
        is_fixture_data: false,
        diagnostics: None,
    };

    let report = analyze_drive(&input);
    assert_eq!(
        report.overall_condition.diagnostic_context,
        DiagnosticContext::InsufficientInformation
    );
    assert_eq!(report.overall_condition.severity, Severity::Unknown);

    for m in &report.metrics {
        assert!(!m.supported, "{} should be marked unsupported", m.metric_id);
        assert_eq!(m.value, None, "{} must not invent a 0 value", m.metric_id);
        assert_eq!(m.severity, Severity::Unknown);
        assert_eq!(m.provenance, MeasurementProvenance::UnsupportedValue);
    }
}

#[test]
fn corrupted_or_invalid_smart_data_is_rejected_and_flagged() {
    // 1. Short buffer
    let short_err = NvmeRawSmartLog::parse(&[0u8; 64]).unwrap_err();
    assert_eq!(
        short_err,
        SmartParseError::InvalidBufferLength {
            expected: 512,
            actual: 64
        }
    );

    // 2. All 0xFF buffer
    let erased_err = NvmeRawSmartLog::parse(&[0xFFu8; 512]).unwrap_err();
    assert_eq!(erased_err, SmartParseError::AllBytesErasedOrCorrupted);

    // 3. Available Spare > 100%
    let mut bad_spare = crystaldiskinfo_hfs512_raw_log().to_bytes();
    bad_spare[3] = 142;
    assert_eq!(
        NvmeRawSmartLog::parse(&bad_spare).unwrap_err(),
        SmartParseError::OutOfRangePercentage {
            field: "available_spare",
            value: 142
        }
    );

    // 4. Implausible Kelvin temperature (e.g. 50 K = -223°C)
    let mut bad_temp = crystaldiskinfo_hfs512_raw_log().to_bytes();
    bad_temp[1..3].copy_from_slice(&50u16.to_le_bytes());
    assert_eq!(
        NvmeRawSmartLog::parse(&bad_temp).unwrap_err(),
        SmartParseError::ImplausibleTemperature {
            field: "composite_temperature",
            kelvin: 50
        }
    );

    // 5. Telemetry with parse error produces InsufficientInformation overall
    let mut input = crystaldiskinfo_hfs512_input();
    input.telemetry.telemetry_error = Some("CRC mismatch in SMART payload".to_string());
    let report = analyze_drive(&input);
    assert_eq!(
        report.overall_condition.diagnostic_context,
        DiagnosticContext::InsufficientInformation
    );
    assert_eq!(report.overall_condition.severity, Severity::Unknown);
}

#[test]
fn counter_increases_and_resets_are_handled_contextually() {
    assert_eq!(evaluate_counter_delta(Some(370), Some(370)), CounterDelta::Unchanged);
    assert_eq!(
        evaluate_counter_delta(Some(370), Some(373)),
        CounterDelta::Increased(3)
    );
    assert_eq!(
        evaluate_counter_delta(Some(370), Some(12)),
        CounterDelta::ResetDetected {
            previous: 370,
            current: 12
        }
    );

    // Increasing unsafe shutdowns escalates attention
    let mut inc_shutdowns = crystaldiskinfo_hfs512_input();
    inc_shutdowns.history.previous_unsafe_shutdowns = Some(367);
    let rep_inc = analyze_drive(&inc_shutdowns);
    let s_metric = metric(&rep_inc, "unsafe_shutdowns");
    assert_eq!(s_metric.severity, Severity::Warning);
    assert!(s_metric.explanation.action_required_now);
    assert!(s_metric.explanation.summary.contains("3 new unsafe shutdown"));

    // Counter reset in unsafe shutdowns flags InsufficientInformation instead of underflow
    let mut reset_shutdowns = crystaldiskinfo_hfs512_input();
    reset_shutdowns.history.previous_unsafe_shutdowns = Some(900);
    let rep_reset = analyze_drive(&reset_shutdowns);
    let s_reset = metric(&rep_reset, "unsafe_shutdowns");
    assert_eq!(
        s_reset.diagnostic_context,
        DiagnosticContext::InsufficientInformation
    );
    assert!(s_reset.explanation.summary.contains("decreased from 900 to 370"));

    // Increasing media errors -> ConfirmedCriticalCondition
    let mut media_inc = crystaldiskinfo_hfs512_input();
    media_inc.telemetry.media_errors = Some(4);
    media_inc.history.previous_media_errors = Some(1);
    let rep_media = analyze_drive(&media_inc);
    let m_metric = metric(&rep_media, "media_errors");
    assert_eq!(m_metric.severity, Severity::Critical);
    assert_eq!(
        m_metric.diagnostic_context,
        DiagnosticContext::ConfirmedCriticalCondition
    );
    assert_eq!(rep_media.capybara.state, CapybaraState::Urgent);
}

#[test]
fn drive_specific_temperature_thresholds_are_used_only_when_supplied() {
    let mut input = crystaldiskinfo_hfs512_input();
    // Supply explicit manufacturer threshold: warning 60°C, critical 75°C
    input.specs = ManufacturerSpecs {
        rated_tbw_tb: Some(300.0),
        warning_temp_c: Some(60),
        critical_temp_c: Some(75),
        max_operating_temp_c: None,
        source_note: Some("Test Spec Sheet".to_string()),
    };

    let report = analyze_drive(&input);
    let temp = metric(&report, "temperature");
    assert_eq!(
        temp.diagnostic_context,
        DiagnosticContext::HardwareReportedWarning
    );
    assert!(temp.manufacturer_threshold.is_some());
    assert_eq!(
        temp.manufacturer_threshold.as_ref().unwrap().source,
        "Test Spec Sheet"
    );

    // Also verify when drive is warm (64C) below WCTEMP (86C), wording stays accurate
    let mut below_wctemp = crystaldiskinfo_hfs512_input();
    below_wctemp.specs = ManufacturerSpecs {
        rated_tbw_tb: None,
        warning_temp_c: Some(86),
        critical_temp_c: Some(87),
        max_operating_temp_c: None,
        source_note: Some("NVMe Identify Controller".to_string()),
    };
    let rep_below = analyze_drive(&below_wctemp);
    let temp_below = metric(&rep_below, "temperature");
    assert!(temp_below
        .explanation
        .what_it_means
        .contains("below its hardware-reported warning threshold (86°C)"));

    let writes = metric(&report, "lifetime_writes");
    assert!(writes.manufacturer_threshold.is_some());
    assert!(writes.explanation.summary.contains("300 TBW"));
}

#[test]
fn no_fabricated_lifespan_predictions_or_tbw_ratings_appear_when_unknown() {
    let input = crystaldiskinfo_hfs512_input();
    let report = analyze_drive(&input);
    let serialized = serde_json::to_string(&report).unwrap().to_lowercase();

    for forbidden in [
        "years left",
        "years remaining",
        "months left",
        "months remaining",
        "days remaining",
        "300 tbw",
        "400 tbw",
        "600 tbw",
        "overheating",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "report must never contain fabricated phrase '{forbidden}'"
        );
    }

    assert_eq!(report.endurance_summary.rated_tbw_tb, None);
    assert_eq!(
        report.endurance_summary.rated_tbw_display,
        "Not provided by drive/spec"
    );
}

#[test]
fn all_capybara_states_and_app_write_explanations_are_data_driven() {
    let idle = analyze_drive(&quiet_idle_fixture_input());
    assert_eq!(idle.capybara.state, CapybaraState::Sleeping);

    let curious = analyze_drive(&curious_app_writes_fixture_input());
    assert_eq!(curious.capybara.state, CapybaraState::Curious);
    assert_eq!(
        curious.app_writes.apps[0].explanation,
        "Docker has written 18 GB in the last 30 minutes. This is higher than its usual activity."
    );
    assert!(curious
        .app_writes
        .nand_amplification_explanation
        .contains("not necessarily identical to physical NAND flash writes"));

    let worried = analyze_drive(&crystaldiskinfo_hfs512_input());
    assert_eq!(worried.capybara.state, CapybaraState::Worried);

    let urgent = analyze_drive(&urgent_critical_fixture_input());
    assert_eq!(urgent.capybara.state, CapybaraState::Urgent);

    // Happy state: cool/warm normal with low/moderate activity and no concerns
    let mut happy_in = quiet_idle_fixture_input();
    happy_in.telemetry.temperature_c = Some(45);
    let happy = analyze_drive(&happy_in);
    assert_eq!(happy.capybara.state, CapybaraState::Happy);
}
