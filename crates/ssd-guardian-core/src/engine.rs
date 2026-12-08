use crate::model::{
    ActionItem, ActionUrgency, AppWriteExplanation, AppWriteSample, AppWritesSummary,
    AttributionKind, CapybaraExplanation, CapybaraState, ConfidenceLevel, CounterDelta,
    DataSource, DiagnosticContext, DriveAnalysisInput, DriveIntelligenceReport, DriveTelemetry,
    EnduranceSummary, FivePartExplanation, IoMeasurementScope, LiveMonitoringDiagnostics,
    ManufacturerSpecs, MeasurementProvenance, MetricExplanation, MetricValue, OverallCondition,
    PrimaryConcern, Severity, TelemetryHistory, ThresholdInfo,
};
use crate::nvme::{
    bytes_to_binary_gib_rounded, bytes_to_decimal_gb, derive_health_percent,
    kelvin_to_celsius_int, NvmeRawSmartLog,
};

const NAND_AMPLIFICATION_NOTE: &str = "Application-level writes measure data sent by software to the operating system and are not necessarily identical to physical NAND flash writes due to caching, compression, and write amplification.";

/// Convert a validated raw NVMe Log Page 02h structure into normalized telemetry.
pub fn telemetry_from_nvme_log(
    log: &NvmeRawSmartLog,
    collected_at: impl Into<String>,
) -> DriveTelemetry {
    let bytes_read = crate::nvme::data_units_to_bytes(log.data_units_read);
    let bytes_written = crate::nvme::data_units_to_bytes(log.data_units_written);

    DriveTelemetry {
        health_pct: Some(derive_health_percent(log.percentage_used)),
        percentage_used: Some(log.percentage_used),
        temperature_c: log.composite_temperature_kelvin.and_then(kelvin_to_celsius_int),
        temperature_sensor_1_c: log.temperature_sensors_kelvin[0].and_then(kelvin_to_celsius_int),
        temperature_sensor_2_c: log.temperature_sensors_kelvin[1].and_then(kelvin_to_celsius_int),
        total_host_reads_gb: Some(bytes_to_decimal_gb(bytes_read).round() as u64),
        total_host_writes_gb: Some(bytes_to_decimal_gb(bytes_written).round() as u64),
        total_host_reads_gib: Some(bytes_to_binary_gib_rounded(bytes_read)),
        total_host_writes_gib: Some(bytes_to_binary_gib_rounded(bytes_written)),
        data_units_read: Some(log.data_units_read),
        data_units_written: Some(log.data_units_written),
        power_on_count: u64::try_from(log.power_cycles).ok(),
        power_on_hours: u64::try_from(log.power_on_hours).ok(),
        unsafe_shutdowns: u64::try_from(log.unsafe_shutdowns).ok(),
        critical_warning: Some(log.critical_warning),
        available_spare_pct: Some(log.available_spare_pct),
        available_spare_threshold_pct: Some(log.available_spare_threshold_pct),
        media_errors: u64::try_from(log.media_errors).ok(),
        error_info_log_entries: u64::try_from(log.error_info_log_entries).ok(),
        warning_composite_temp_time_minutes: Some(log.warning_composite_temp_time_minutes),
        critical_composite_temp_time_minutes: Some(log.critical_composite_temp_time_minutes),
        data_source: DataSource::NvmeSmartLog,
        collected_at: collected_at.into(),
        telemetry_error: None,
    }
}

/// Evaluate change between a previous snapshot counter and the current reading.
pub fn evaluate_counter_delta(previous: Option<u64>, current: Option<u64>) -> CounterDelta {
    match (previous, current) {
        (Some(prev), Some(curr)) if curr > prev => CounterDelta::Increased(curr - prev),
        (Some(prev), Some(curr)) if curr == prev => CounterDelta::Unchanged,
        (Some(prev), Some(curr)) => CounterDelta::ResetDetected {
            previous: prev,
            current: curr,
        },
        _ => CounterDelta::NoBaseline,
    }
}

/// Primary entry point: analyze drive telemetry, history, optional specs, and app writes.
pub fn analyze_drive(input: &DriveAnalysisInput) -> DriveIntelligenceReport {
    let t = &input.telemetry;
    let specs = &input.specs;
    let history = &input.history;
    let ts = t.collected_at.clone();

    let mut metrics = vec![
        explain_ssd_health(t, specs, &ts),
        explain_temperature(t, specs, history, &ts),
        explain_lifetime_writes(t, specs, &ts),
        explain_lifetime_reads(t, &ts),
        explain_unsafe_shutdowns(t, history, &ts),
        explain_media_errors(t, history, &ts),
        explain_critical_warning(t, &ts),
        explain_available_spare(t, &ts),
        explain_power_on_hours(t, &ts),
        explain_power_on_count(t, &ts),
        explain_error_log_entries(t, history, &ts),
        explain_warning_temp_time(t, &ts),
        explain_critical_temp_time(t, &ts),
        explain_temp_sensor(
            "temperature_sensor_1",
            "Temperature Sensor 1",
            "Secondary Temperature Sensor",
            t.temperature_sensor_1_c,
            t.data_source,
            &ts,
        ),
        explain_temp_sensor(
            "temperature_sensor_2",
            "Temperature Sensor 2",
            "Third Temperature Sensor",
            t.temperature_sensor_2_c,
            t.data_source,
            &ts,
        ),
    ];

    for m in &mut metrics {
        m.provenance = classify_metric_provenance(m.supported, m.data_source, input.is_fixture_data);
    }

    let app_writes = analyze_app_writes_with_provenance(&input.app_writes, input.is_fixture_data);
    let overall_condition = derive_overall_condition(t, &metrics);
    let primary_concern = derive_primary_concern(&metrics, &app_writes);
    let action_plan = build_action_plan(&metrics, &primary_concern);
    let endurance_summary = build_endurance_summary(t, specs);
    let capybara = build_capybara_explanation(&overall_condition, &primary_concern, &app_writes, t);
    let diagnostics = input
        .diagnostics
        .clone()
        .unwrap_or_else(|| build_default_diagnostics(input, &metrics));

    DriveIntelligenceReport {
        drive: input.drive.clone(),
        overall_condition,
        primary_concern,
        action_plan,
        app_writes,
        endurance_summary,
        capybara,
        metrics,
        is_fixture_data: input.is_fixture_data,
        data_source: t.data_source,
        generated_at: ts,
        diagnostics,
    }
}

fn classify_metric_provenance(
    supported: bool,
    source: DataSource,
    is_fixture: bool,
) -> MeasurementProvenance {
    if !supported || source == DataSource::CorruptedOrUnavailable {
        return MeasurementProvenance::UnsupportedValue;
    }
    if is_fixture || source == DataSource::CrystalDiskInfoFixture {
        return MeasurementProvenance::SimulatedFixtureValue;
    }
    match source {
        DataSource::NvmeSmartLog => MeasurementProvenance::RealHardwareMeasurement,
        DataSource::WindowsStorageCollector | DataSource::OsProcessIoTelemetry => {
            MeasurementProvenance::RealWindowsOsMeasurement
        }
        DataSource::EstimatedHostTelemetry => MeasurementProvenance::EstimatedValue,
        DataSource::CrystalDiskInfoFixture => MeasurementProvenance::SimulatedFixtureValue,
        DataSource::CorruptedOrUnavailable => MeasurementProvenance::UnsupportedValue,
    }
}

fn build_default_diagnostics(
    input: &DriveAnalysisInput,
    metrics: &[MetricExplanation],
) -> LiveMonitoringDiagnostics {
    let unsupported_metrics = metrics
        .iter()
        .filter(|m| !m.supported)
        .map(|m| m.friendly_name.clone())
        .collect();
    let mut collection_errors = Vec::new();
    if let Some(err) = &input.telemetry.telemetry_error {
        collection_errors.push(err.clone());
    }

    if input.is_fixture_data {
        LiveMonitoringDiagnostics {
            collector_status: "Fixture Mode (Not Live Hardware)".to_string(),
            last_successful_collection: Some(input.telemetry.collected_at.clone()),
            ssd_detection_status: format!("Fixture device profile: {}", input.drive.model),
            smart_access_status: "Simulated CrystalDiskInfo fixture dataset".to_string(),
            process_monitoring_status: if input.app_writes.is_empty() {
                "No fixture process samples".to_string()
            } else {
                format!("Simulated fixture process samples ({} entries)", input.app_writes.len())
            },
            unsupported_metrics,
            collection_errors,
            measurement_source: "Simulated / Reference Fixture".to_string(),
            last_update_time: input.telemetry.collected_at.clone(),
            is_live_hardware: false,
            physical_disk_delta: None,
        }
    } else {
        LiveMonitoringDiagnostics {
            collector_status: if collection_errors.is_empty() {
                "Active".to_string()
            } else {
                "Degraded".to_string()
            },
            last_successful_collection: if collection_errors.is_empty() {
                Some(input.telemetry.collected_at.clone())
            } else {
                None
            },
            ssd_detection_status: format!("Detected {} ({})", input.drive.model, input.drive.interface),
            smart_access_status: format!("{:?}", input.telemetry.data_source),
            process_monitoring_status: format!("{} tracked process sample(s)", input.app_writes.len()),
            unsupported_metrics,
            collection_errors,
            measurement_source: "Live Local Hardware / OS Telemetry".to_string(),
            last_update_time: input.telemetry.collected_at.clone(),
            is_live_hardware: input.telemetry.data_source == DataSource::NvmeSmartLog,
            physical_disk_delta: None,
        }
    }
}

fn unavailable_metric(
    metric_id: &str,
    technical_name: &str,
    friendly_name: &str,
    unit: Option<&str>,
    data_source: DataSource,
    timestamp: &str,
    reason: &str,
) -> MetricExplanation {
    MetricExplanation {
        metric_id: metric_id.to_string(),
        technical_name: technical_name.to_string(),
        friendly_name: friendly_name.to_string(),
        title: format!("{friendly_name} data is unavailable."),
        value: None,
        display_value: "Not supported or unavailable".to_string(),
        unit: unit.map(str::to_string),
        severity: Severity::Unknown,
        status_label: "Unavailable".to_string(),
        diagnostic_context: DiagnosticContext::InsufficientInformation,
        explanation: FivePartExplanation {
            summary: reason.to_string(),
            what_is_happening: reason.to_string(),
            what_it_means: "This device or telemetry collector did not supply a valid value for this metric. A missing value is never treated as zero.".to_string(),
            is_it_concerning: "We cannot evaluate this specific metric without a valid reading.".to_string(),
            what_user_should_do: "Check whether your drive firmware or collector permissions support this sensor, and rely on supported metrics in the meantime.".to_string(),
            action_required_now: false,
            action_now_summary: "No immediate action required from this missing reading alone.".to_string(),
        },
        recommended_actions: vec![
            "Verify telemetry permissions or run with standard storage access if live collection is disabled.".to_string(),
        ],
        data_source,
        confidence_level: ConfidenceLevel::Unknown,
        manufacturer_threshold: None,
        provenance: MeasurementProvenance::UnsupportedValue,
        timestamp: timestamp.to_string(),
        supported: false,
    }
}

fn explain_ssd_health(
    t: &DriveTelemetry,
    specs: &ManufacturerSpecs,
    timestamp: &str,
) -> MetricExplanation {
    if t.telemetry_error.is_some() {
        return unavailable_metric(
            "ssd_health",
            "Percentage Used / Health",
            "SSD Health",
            Some("%"),
            t.data_source,
            timestamp,
            "SMART endurance telemetry is unreadable or corrupted, so drive health cannot be verified.",
        );
    }

    let pct_used = match (t.percentage_used, t.health_pct) {
        (Some(u), _) => Some(u),
        (None, Some(h)) if h <= 100 => Some(100 - h),
        _ => None,
    };

    let Some(used) = pct_used else {
        return unavailable_metric(
            "ssd_health",
            "Percentage Used / Health",
            "SSD Health",
            Some("%"),
            t.data_source,
            timestamp,
            "The drive did not report an endurance consumption percentage.",
        );
    };

    let health = t.health_pct.unwrap_or_else(|| derive_health_percent(used));

    let (title, severity, status_label, context, is_concerning, action_now, what_to_do, actions) =
        if used >= 100 {
            (
                "Your SSD has reached or exceeded its rated endurance indicator.".to_string(),
                Severity::Warning,
                "Endurance Reached".to_string(),
                DiagnosticContext::HardwareReportedWarning,
                "Reaching 100% endurance consumed does not mean the drive will fail immediately, but it has passed its vendor endurance benchmark.",
                true,
                "Back up important files and plan a drive replacement when convenient.",
                vec![
                    "Ensure you have a current backup of important files.".to_string(),
                    "Monitor media errors and available spare closely.".to_string(),
                    "Plan a proactive SSD upgrade if this drive holds critical data.".to_string(),
                ],
            )
        } else if used >= 85 {
            (
                "Your SSD has used most of its rated endurance.".to_string(),
                Severity::Attention,
                "Aging".to_string(),
                DiagnosticContext::UnusualButPotentiallyHarmless,
                "The drive still works normally, though a large share of its rated endurance has been consumed.",
                false,
                "Keep regular backups current and monitor error counters.",
                vec![
                    "Verify your automatic backups are up to date.".to_string(),
                    "Check periodically for media errors or spare capacity changes.".to_string(),
                ],
            )
        } else {
            (
                "Your SSD is in good condition.".to_string(),
                Severity::Good,
                "Good".to_string(),
                DiagnosticContext::NormalOperatingBehavior,
                "No. This endurance reading is well within normal operating range.",
                false,
                "Nothing needs to be done right now.",
                vec!["Continue normal use and keep regular backups.".to_string()],
            )
        };

    let summary = format!(
        "Your drive reports {used}% of its rated endurance consumed. This is an endurance indicator, not a guaranteed prediction of remaining physical life."
    );

    let threshold = specs.rated_tbw_tb.map(|tbw| ThresholdInfo {
        label: "Manufacturer Rated Endurance".to_string(),
        value: format!("{tbw:.0} TBW"),
        source: specs
            .source_note
            .clone()
            .unwrap_or_else(|| "Manufacturer specification".to_string()),
    });

    MetricExplanation {
        metric_id: "ssd_health".to_string(),
        technical_name: "Percentage Used / Health".to_string(),
        friendly_name: "SSD Health".to_string(),
        title,
        value: Some(MetricValue::Percentage(health)),
        display_value: format!("{health}% ({used}% used)"),
        unit: Some("%".to_string()),
        severity,
        status_label,
        diagnostic_context: context,
        explanation: FivePartExplanation {
            summary: summary.clone(),
            what_is_happening: format!(
                "The drive reports {health}% remaining health indicator ({used}% of its rated endurance consumed)."
            ),
            what_it_means: "Percentage Used is a manufacturer-defined counter estimating how much rated flash wear has occurred compared with the drive's design specification. It is not a countdown clock to failure.".to_string(),
            is_it_concerning: is_concerning.to_string(),
            what_user_should_do: what_to_do.to_string(),
            action_required_now: action_now,
            action_now_summary: if action_now {
                "Action advised: verify backups soon.".to_string()
            } else {
                "No immediate action needed.".to_string()
            },
        },
        recommended_actions: actions,
        data_source: t.data_source,
        confidence_level: ConfidenceLevel::High,
        manufacturer_threshold: threshold,
        timestamp: timestamp.to_string(),
        provenance: MeasurementProvenance::RealHardwareMeasurement,
        supported: true,
    }
}

fn explain_temperature(
    t: &DriveTelemetry,
    specs: &ManufacturerSpecs,
    history: &TelemetryHistory,
    timestamp: &str,
) -> MetricExplanation {
    if t.telemetry_error.is_some() {
        return unavailable_metric(
            "temperature",
            "Composite Temperature",
            "Drive Temperature",
            Some("°C"),
            t.data_source,
            timestamp,
            "Temperature telemetry could not be validated from SMART data.",
        );
    }

    let Some(temp_c) = t.temperature_c else {
        return unavailable_metric(
            "temperature",
            "Composite Temperature",
            "Drive Temperature",
            Some("°C"),
            t.data_source,
            timestamp,
            "The drive did not report a composite temperature sensor reading.",
        );
    };

    let warn_time = t.warning_composite_temp_time_minutes.unwrap_or(0);
    let crit_time = t.critical_composite_temp_time_minutes.unwrap_or(0);
    let crit_temp_flag = t
        .critical_warning
        .map(|f| f.temperature_threshold_exceeded)
        .unwrap_or(false);

    let known_threshold = match (specs.warning_temp_c, specs.critical_temp_c) {
        (Some(w), Some(c)) => Some(ThresholdInfo {
            label: "Manufacturer Thermal Thresholds".to_string(),
            value: format!("Warning {w}°C / Critical {c}°C"),
            source: specs
                .source_note
                .clone()
                .unwrap_or_else(|| "Manufacturer datasheet".to_string()),
        }),
        (Some(w), None) => Some(ThresholdInfo {
            label: "Manufacturer Warning Threshold".to_string(),
            value: format!("{w}°C"),
            source: specs
                .source_note
                .clone()
                .unwrap_or_else(|| "Manufacturer datasheet".to_string()),
        }),
        (None, Some(c)) => Some(ThresholdInfo {
            label: "Manufacturer Critical Threshold".to_string(),
            value: format!("{c}°C"),
            source: specs
                .source_note
                .clone()
                .unwrap_or_else(|| "Manufacturer datasheet".to_string()),
        }),
        (None, None) => None,
    };

    let idle_note = match history.system_idle {
        Some(true) => " Because the computer appears idle right now, this warm reading is worth checking sooner.",
        Some(false) => " Heavy disk activity can temporarily raise SSD temperature.",
        None => "",
    };

    // Case 1: Hardware itself reports a thermal warning or critical temperature event.
    if crit_temp_flag || crit_time > 0 || specs.critical_temp_c.is_some_and(|c| temp_c >= c) {
        return MetricExplanation {
            metric_id: "temperature".to_string(),
            technical_name: "Composite Temperature".to_string(),
            friendly_name: "Drive Temperature".to_string(),
            title: format!("Your SSD reached a hardware thermal threshold at {temp_c}°C."),
            value: Some(MetricValue::Integer(temp_c as i64)),
            display_value: format!("{temp_c}°C"),
            unit: Some("°C".to_string()),
            severity: Severity::Critical,
            status_label: "Thermal Warning".to_string(),
            diagnostic_context: DiagnosticContext::ConfirmedCriticalCondition,
            explanation: FivePartExplanation {
                summary: format!(
                    "Your SSD is reporting {temp_c}°C alongside a drive-reported thermal threshold event."
                ),
                what_is_happening: format!("The drive temperature is {temp_c}°C and the controller recorded thermal threshold exposure."),
                what_it_means: "The SSD controller may slow down (throttle) to protect its flash memory and controller from heat.".to_string(),
                is_it_concerning: "Yes. Sustained temperatures above the drive's threshold can cause slowdowns and increase hardware stress.".to_string(),
                what_user_should_do: "Pause heavy transfers, verify laptop or desktop airflow, and inspect heatsink contact.".to_string(),
                action_required_now: true,
                action_now_summary: "Action recommended now: reduce workload and check cooling.".to_string(),
            },
            recommended_actions: vec![
                "Pause heavy file transfers or benchmarks while cooling improves.".to_string(),
                "Check SSD cooling, thermal pads, and case airflow.".to_string(),
                "Check whether applications are generating sustained disk activity.".to_string(),
            ],
            data_source: t.data_source,
            confidence_level: ConfidenceLevel::High,
            manufacturer_threshold: known_threshold,
            timestamp: timestamp.to_string(),
            provenance: MeasurementProvenance::RealHardwareMeasurement,
            supported: true,
        };
    }

    // Case 2: Manufacturer warning threshold known and exceeded, OR warm (>= 60°C) without known threshold.
    let exceeds_known_warning = specs.warning_temp_c.is_some_and(|w| temp_c >= w);
    if exceeds_known_warning || warn_time > 0 || temp_c >= 60 {
        let summary = format!(
            "Your SSD is currently reporting {temp_c}°C. This deserves attention, especially if the temperature remains high when your computer is idle.{idle_note}"
        );
        let what_it_means = if exceeds_known_warning {
            format!(
                "The drive is at or above its configured warning mark ({}°C).",
                specs.warning_temp_c.unwrap_or(temp_c)
            )
        } else if let Some(w) = specs.warning_temp_c {
            format!(
                "The drive is running warm at {temp_c}°C, which is still {}°C below its hardware-reported warning threshold ({w}°C). Zero thermal warning minutes have been recorded.",
                w - temp_c
            )
        } else {
            "NVMe SSDs commonly run warmer than spinning hard drives under load, and we do not have this model's exact manufacturer thermal limits on file. Zero thermal warning minutes have been recorded so far.".to_string()
        };

        return MetricExplanation {
            metric_id: "temperature".to_string(),
            technical_name: "Composite Temperature".to_string(),
            friendly_name: "Drive Temperature".to_string(),
            title: "Your SSD is running warm.".to_string(),
            value: Some(MetricValue::Integer(temp_c as i64)),
            display_value: format!("{temp_c}°C"),
            unit: Some("°C".to_string()),
            severity: Severity::Attention,
            status_label: "Warm".to_string(),
            diagnostic_context: if exceeds_known_warning || warn_time > 0 {
                DiagnosticContext::HardwareReportedWarning
            } else {
                DiagnosticContext::UnusualButPotentiallyHarmless
            },
            explanation: FivePartExplanation {
                summary,
                what_is_happening: format!(
                    "The drive's composite sensor currently reads {temp_c}°C (with {warn_time} warning minutes and {crit_time} critical minutes recorded)."
                ),
                what_it_means,
                is_it_concerning: "It is not an immediate failure, and the drive has not flagged a thermal limit, but staying this warm at idle can cause thermal throttling over time.".to_string(),
                what_user_should_do: "Check the temperature again after the computer sits idle for 10 minutes, and verify airflow or heatsink contact if it stays warm.".to_string(),
                action_required_now: false,
                action_now_summary: "Worth checking soon—re-check when idle; no emergency shutdown needed.".to_string(),
            },
            recommended_actions: vec![
                "Check temperature when the computer is idle.".to_string(),
                "Check SSD cooling and heatsink installation.".to_string(),
                "Check whether applications are generating sustained disk activity.".to_string(),
                "Monitor for thermal warnings or throttling.".to_string(),
            ],
            data_source: t.data_source,
            confidence_level: if known_threshold.is_some() {
                ConfidenceLevel::High
            } else {
                ConfidenceLevel::Medium
            },
            manufacturer_threshold: known_threshold,
            timestamp: timestamp.to_string(),
            provenance: MeasurementProvenance::RealHardwareMeasurement,
            supported: true,
        };
    }

    // Case 3: Moderately elevated (50..=59°C) or cool (< 50°C).
    let (title, severity, status, context, summary, concerning, actions) = if temp_c >= 50 {
        (
            format!("Your SSD temperature is slightly elevated at {temp_c}°C."),
            Severity::Notice,
            "Slightly Warm".to_string(),
            DiagnosticContext::UnusualButPotentiallyHarmless,
            format!("Your SSD is currently at {temp_c}°C, which is typical during active file transfers or updates.{idle_note}"),
            "Usually harmless during active use. Only check airflow if it climbs further at idle.",
            vec![
                "Keep normal airflow around the laptop or PC vents unobstructed.".to_string(),
                "Re-check when idle if temperatures continue rising.".to_string(),
            ],
        )
    } else {
        (
            "Your SSD temperature is in a comfortable range.".to_string(),
            Severity::Good,
            "Normal".to_string(),
            DiagnosticContext::NormalOperatingBehavior,
            format!("Your SSD is currently running at {temp_c}°C, which is cool and healthy."),
            "No. This temperature is well within comfortable operating behavior.",
            vec!["No cooling changes needed.".to_string()],
        )
    };

    MetricExplanation {
        metric_id: "temperature".to_string(),
        technical_name: "Composite Temperature".to_string(),
        friendly_name: "Drive Temperature".to_string(),
        title,
        value: Some(MetricValue::Integer(temp_c as i64)),
        display_value: format!("{temp_c}°C"),
        unit: Some("°C".to_string()),
        severity,
        status_label: status,
        diagnostic_context: context,
        explanation: FivePartExplanation {
            summary,
            what_is_happening: format!("The drive's primary temperature sensor reads {temp_c}°C."),
            what_it_means: "Flash memory and NVMe controllers warm up during active reads/writes and cool down when idle.".to_string(),
            is_it_concerning: concerning.to_string(),
            what_user_should_do: if temp_c >= 50 {
                "No immediate action needed; keep vents clear.".to_string()
            } else {
                "Nothing needs to be done right now.".to_string()
            },
            action_required_now: false,
            action_now_summary: "No immediate action needed.".to_string(),
        },
        recommended_actions: actions,
        data_source: t.data_source,
        confidence_level: if known_threshold.is_some() {
            ConfidenceLevel::High
        } else {
            ConfidenceLevel::Medium
        },
        manufacturer_threshold: known_threshold,
        timestamp: timestamp.to_string(),
        provenance: MeasurementProvenance::RealHardwareMeasurement,
        supported: true,
    }
}

fn format_lifetime_gb_headline(gb: u64) -> String {
    if gb >= 10_000 {
        let rounded_tb = (gb + 500) / 1_000;
        format!("{rounded_tb} TB")
    } else if gb >= 1_000 {
        format!("{:.1} TB", gb as f64 / 1_000.0)
    } else {
        format!("{gb} GB")
    }
}

fn format_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn explain_lifetime_writes(
    t: &DriveTelemetry,
    specs: &ManufacturerSpecs,
    timestamp: &str,
) -> MetricExplanation {
    if t.telemetry_error.is_some() {
        return unavailable_metric(
            "lifetime_writes",
            "Data Units Written / Total Host Writes",
            "Lifetime Data Written",
            Some("GB"),
            t.data_source,
            timestamp,
            "Lifetime host write counters could not be validated.",
        );
    }

    let Some(gb) = t.total_host_writes_gb else {
        return unavailable_metric(
            "lifetime_writes",
            "Data Units Written / Total Host Writes",
            "Lifetime Data Written",
            Some("GB"),
            t.data_source,
            timestamp,
            "The drive did not report lifetime host write volume.",
        );
    };

    let tb_headline = format_lifetime_gb_headline(gb);
    let exact_gb_str = format_thousands(gb);
    let tb_exact = gb as f64 / 1_000.0;

    let (summary, what_it_means, is_concerning, severity, threshold) = match specs.rated_tbw_tb {
        Some(rated_tbw) if rated_tbw > 0.0 => {
            let pct_of_tbw = (tb_exact / rated_tbw) * 100.0;
            (
                format!(
                    "This is the total data written to the drive since it was first used ({tb_exact:.1} TB of the manufacturer's {rated_tbw:.0} TBW rating, or {pct_of_tbw:.1}%)."
                ),
                format!(
                    "Compared against the supplied {rated_tbw:.0} TBW specification, the drive has written {pct_of_tbw:.1}% of that benchmark."
                ),
                if pct_of_tbw >= 100.0 {
                    "The drive has exceeded its rated TBW specification, though drives often continue operating beyond warranty ratings."
                } else {
                    "Write volume is within the supplied manufacturer specification."
                },
                if pct_of_tbw >= 100.0 {
                    Severity::Attention
                } else {
                    Severity::Good
                },
                Some(ThresholdInfo {
                    label: "Rated Endurance (TBW)".to_string(),
                    value: format!("{rated_tbw:.0} TB"),
                    source: specs
                        .source_note
                        .clone()
                        .unwrap_or_else(|| "Manufacturer datasheet".to_string()),
                }),
            )
        }
        _ => (
            "This is the total data written to the drive since it was first used. We cannot determine whether this is excessive without knowing its rated endurance.".to_string(),
            "Every save, update, download, and browser cache write adds to this cumulative counter. Without the manufacturer's official TBW specification, we cannot judge whether this total is high or low.".to_string(),
            "By itself, a cumulative write total is not an error. Check the drive's Percentage Used (endurance indicator) for hardware-reported wear.",
            Severity::Good,
            None,
        ),
    };

    MetricExplanation {
        metric_id: "lifetime_writes".to_string(),
        technical_name: "Data Units Written / Total Host Writes".to_string(),
        friendly_name: "Lifetime Data Written".to_string(),
        title: format!("Your SSD has written {tb_headline}."),
        value: Some(MetricValue::Unsigned(gb)),
        display_value: format!("{tb_headline} ({exact_gb_str} GB)"),
        unit: Some("GB".to_string()),
        severity,
        status_label: if specs.rated_tbw_tb.is_none() {
            "Informational".to_string()
        } else {
            "Normal".to_string()
        },
        diagnostic_context: DiagnosticContext::NormalOperatingBehavior,
        explanation: FivePartExplanation {
            summary,
            what_is_happening: format!(
                "The controller has recorded {exact_gb_str} GB ({tb_exact:.1} TB) of host writes over the drive's life."
            ),
            what_it_means,
            is_it_concerning: is_concerning.to_string(),
            what_user_should_do: "No action needed unless an app is writing unusually large amounts of data every day.".to_string(),
            action_required_now: false,
            action_now_summary: "No immediate action needed.".to_string(),
        },
        recommended_actions: vec![
            "Check app-level write activity if you want to see which programs write the most today.".to_string(),
        ],
        data_source: t.data_source,
        confidence_level: if specs.rated_tbw_tb.is_some() {
            ConfidenceLevel::High
        } else {
            ConfidenceLevel::Medium
        },
        manufacturer_threshold: threshold,
        timestamp: timestamp.to_string(),
        provenance: MeasurementProvenance::RealHardwareMeasurement,
        supported: true,
    }
}

fn explain_lifetime_reads(t: &DriveTelemetry, timestamp: &str) -> MetricExplanation {
    let Some(gb) = t.total_host_reads_gb else {
        return unavailable_metric(
            "lifetime_reads",
            "Data Units Read / Total Host Reads",
            "Lifetime Data Read",
            Some("GB"),
            t.data_source,
            timestamp,
            "Lifetime host read volume was not reported.",
        );
    };

    let tb_headline = format_lifetime_gb_headline(gb);
    let exact_gb_str = format_thousands(gb);

    MetricExplanation {
        metric_id: "lifetime_reads".to_string(),
        technical_name: "Data Units Read / Total Host Reads".to_string(),
        friendly_name: "Lifetime Data Read".to_string(),
        title: format!("Your SSD has read {tb_headline}."),
        value: Some(MetricValue::Unsigned(gb)),
        display_value: format!("{tb_headline} ({exact_gb_str} GB)"),
        unit: Some("GB".to_string()),
        severity: Severity::Good,
        status_label: "Normal".to_string(),
        diagnostic_context: DiagnosticContext::NormalOperatingBehavior,
        explanation: FivePartExplanation {
            summary: format!(
                "Your SSD has read {exact_gb_str} GB of data since first use. Reading data does not wear out flash memory cells the way writing does."
            ),
            what_is_happening: format!("The drive recorded {exact_gb_str} GB of cumulative host reads."),
            what_it_means: "Reads reflect normal loading of Windows, apps, and files. Unlike writes, reading does not consume program/erase cycles.".to_string(),
            is_it_concerning: "No. High read volume is normal for an active computer.".to_string(),
            what_user_should_do: "Nothing needs to be done.".to_string(),
            action_required_now: false,
            action_now_summary: "No immediate action needed.".to_string(),
        },
        recommended_actions: vec![],
        data_source: t.data_source,
        confidence_level: ConfidenceLevel::High,
        manufacturer_threshold: None,
        timestamp: timestamp.to_string(),
        provenance: MeasurementProvenance::RealHardwareMeasurement,
        supported: true,
    }
}

fn explain_unsafe_shutdowns(
    t: &DriveTelemetry,
    history: &TelemetryHistory,
    timestamp: &str,
) -> MetricExplanation {
    if t.telemetry_error.is_some() {
        return unavailable_metric(
            "unsafe_shutdowns",
            "Unsafe Shutdowns",
            "Unexpected Shutdowns",
            Some("events"),
            t.data_source,
            timestamp,
            "Unsafe shutdown counter could not be validated.",
        );
    }

    let Some(count) = t.unsafe_shutdowns else {
        return unavailable_metric(
            "unsafe_shutdowns",
            "Unsafe Shutdowns",
            "Unexpected Shutdowns",
            Some("events"),
            t.data_source,
            timestamp,
            "The drive did not report an unsafe shutdown counter.",
        );
    };

    let delta = evaluate_counter_delta(history.previous_unsafe_shutdowns, Some(count));
    let count_str = format_thousands(count);

    let (severity, status_label, context, trend_note, action_now) = match delta {
        CounterDelta::Increased(inc) => (
            if inc >= 3 {
                Severity::Warning
            } else {
                Severity::Attention
            },
            "Increasing".to_string(),
            DiagnosticContext::UnusualButPotentiallyHarmless,
            format!(" {inc} new unsafe shutdown event(s) were recorded since the previous check."),
            true,
        ),
        CounterDelta::ResetDetected { previous, current } => (
            Severity::Notice,
            "Counter Reset".to_string(),
            DiagnosticContext::InsufficientInformation,
            format!(
                " Notice: this counter decreased from {previous} to {current}, which suggests a counter reset or different drive snapshot."
            ),
            false,
        ),
        CounterDelta::Unchanged | CounterDelta::NoBaseline => {
            if count == 0 {
                (
                    Severity::Good,
                    "Good".to_string(),
                    DiagnosticContext::NormalOperatingBehavior,
                    String::new(),
                    false,
                )
            } else {
                (
                    Severity::Notice,
                    "Historical Count".to_string(),
                    DiagnosticContext::UnusualButPotentiallyHarmless,
                    " No new increase was detected in the current check; this reflects cumulative history over the drive's lifetime.".to_string(),
                    false,
                )
            }
        }
    };

    let title = if count == 0 {
        "No unsafe shutdowns recorded.".to_string()
    } else {
        format!("Your SSD has recorded {count_str} unsafe shutdowns.")
    };

    let summary = if count == 0 {
        "The drive has recorded zero shutdown events that were not considered safe.".to_string()
    } else {
        format!(
            "The drive has recorded {count_str} shutdown events that were not considered safe.{trend_note}"
        )
    };

    let actions = if count == 0 {
        vec!["Continue shutting down Windows normally.".to_string()]
    } else {
        vec![
            "Check for unexpected power interruptions.".to_string(),
            "Review Windows shutdown and restart events.".to_string(),
            "Avoid forcing power-offs where possible.".to_string(),
        ]
    };

    MetricExplanation {
        metric_id: "unsafe_shutdowns".to_string(),
        technical_name: "Unsafe Shutdowns".to_string(),
        friendly_name: "Unexpected Shutdowns".to_string(),
        title,
        value: Some(MetricValue::Unsigned(count)),
        display_value: format!("{count_str} events"),
        unit: Some("events".to_string()),
        severity,
        status_label,
        diagnostic_context: context,
        explanation: FivePartExplanation {
            summary,
            what_is_happening: format!(
                "The SSD logged {count_str} power losses or sleep/shutdown transitions where it did not receive a standard standby-immediate command first."
            ),
            what_it_means: "Some laptops and Windows fast-startup or sleep transitions also increment this counter on certain drives, in addition to power cuts or holding the power button. This counter alone does not prove hardware harm.".to_string(),
            is_it_concerning: if count == 0 {
                "No. All recorded shutdowns have been clean.".to_string()
            } else if matches!(delta, CounterDelta::Increased(_)) {
                "New unsafe shutdowns are actively occurring, so it is worth checking for power drops, crashes, or forced power-offs.".to_string()
            } else {
                "A high lifetime number without active increases or media errors is worth keeping an eye on, rather than a sign of hardware failure.".to_string()
            },
            what_user_should_do: if count == 0 {
                "Nothing needs to be done.".to_string()
            } else {
                "Use standard Start menu shutdowns, check battery/outlet stability, and watch whether this number grows over time.".to_string()
            },
            action_required_now: action_now,
            action_now_summary: if action_now {
                "Recent increase detected: check power stability and Windows event logs.".to_string()
            } else {
                "No emergency action; monitor whether the count increases over time.".to_string()
            },
        },
        recommended_actions: actions,
        data_source: t.data_source,
        confidence_level: ConfidenceLevel::High,
        manufacturer_threshold: None,
        timestamp: timestamp.to_string(),
        provenance: MeasurementProvenance::RealHardwareMeasurement,
        supported: true,
    }
}

fn explain_media_errors(
    t: &DriveTelemetry,
    history: &TelemetryHistory,
    timestamp: &str,
) -> MetricExplanation {
    if t.telemetry_error.is_some() {
        return unavailable_metric(
            "media_errors",
            "Media and Data Integrity Errors",
            "Media Errors",
            Some("errors"),
            t.data_source,
            timestamp,
            "Media error counters could not be validated from SMART data.",
        );
    }

    let Some(errors) = t.media_errors else {
        return unavailable_metric(
            "media_errors",
            "Media and Data Integrity Errors",
            "Media Errors",
            Some("errors"),
            t.data_source,
            timestamp,
            "The drive did not report a media and data integrity error counter.",
        );
    };

    let delta = evaluate_counter_delta(history.previous_media_errors, Some(errors));

    if errors == 0 && !matches!(delta, CounterDelta::ResetDetected { .. }) {
        return MetricExplanation {
            metric_id: "media_errors".to_string(),
            technical_name: "Media and Data Integrity Errors".to_string(),
            friendly_name: "Media Errors".to_string(),
            title: "No media errors reported.".to_string(),
            value: Some(MetricValue::Unsigned(0)),
            display_value: "0 errors".to_string(),
            unit: Some("errors".to_string()),
            severity: Severity::Good,
            status_label: "Good".to_string(),
            diagnostic_context: DiagnosticContext::NormalOperatingBehavior,
            explanation: FivePartExplanation {
                summary: "Your SSD currently reports zero media and data integrity errors.".to_string(),
                what_is_happening: "The controller has detected 0 unrecoverable media or data integrity errors.".to_string(),
                what_it_means: "Data stored on and read from the flash memory matches internal error-correction checks cleanly.".to_string(),
                is_it_concerning: "No. Zero media errors is the ideal result.".to_string(),
                what_user_should_do: "Nothing needs to be done right now.".to_string(),
                action_required_now: false,
                action_now_summary: "No immediate action needed.".to_string(),
            },
            recommended_actions: vec![],
            data_source: t.data_source,
            confidence_level: ConfidenceLevel::High,
            manufacturer_threshold: Some(ThresholdInfo {
                label: "NVMe Integrity Target".to_string(),
                value: "0 errors".to_string(),
                source: "NVMe Specification".to_string(),
            }),
            timestamp: timestamp.to_string(),
            provenance: MeasurementProvenance::RealHardwareMeasurement,
            supported: true,
        };
    }

    let (severity, status_label, context, summary, actions) = match delta {
        CounterDelta::Increased(inc) => (
            Severity::Critical,
            "Active Errors".to_string(),
            DiagnosticContext::ConfirmedCriticalCondition,
            format!(
                "Your SSD reports {errors} media and data integrity errors ({inc} new since the previous reading)."
            ),
            vec![
                "Back up important files to another drive or cloud storage immediately.".to_string(),
                "Avoid heavy disk writes until your backup is complete.".to_string(),
                "Plan to replace the SSD if errors continue increasing.".to_string(),
            ],
        ),
        CounterDelta::ResetDetected { previous, current } => (
            Severity::Warning,
            "Counter Reset".to_string(),
            DiagnosticContext::InsufficientInformation,
            format!(
                "Media error counter changed unexpectedly from {previous} to {current}. Verify backup integrity and re-scan."
            ),
            vec!["Back up important files and re-run diagnostics.".to_string()],
        ),
        CounterDelta::Unchanged | CounterDelta::NoBaseline => (
            Severity::Warning,
            "Errors Recorded".to_string(),
            DiagnosticContext::HardwareReportedWarning,
            format!(
                "Your SSD reports {errors} media and data integrity error(s). Monitor closely to verify whether this count increases."
            ),
            vec![
                "Verify you have a recent backup of important files.".to_string(),
                "Monitor this counter to check whether new errors appear.".to_string(),
            ],
        ),
    };

    MetricExplanation {
        metric_id: "media_errors".to_string(),
        technical_name: "Media and Data Integrity Errors".to_string(),
        friendly_name: "Media Errors".to_string(),
        title: format!("Your SSD reports {errors} media error(s)."),
        value: Some(MetricValue::Unsigned(errors)),
        display_value: format!("{errors} errors"),
        unit: Some("errors".to_string()),
        severity,
        status_label,
        diagnostic_context: context,
        explanation: FivePartExplanation {
            summary,
            what_is_happening: format!("The controller recorded {errors} unrecovered media or integrity error(s)."),
            what_it_means: "Media errors indicate the drive encountered blocks it could not verify cleanly with error correction.".to_string(),
            is_it_concerning: "Yes. Any non-zero media error count should be taken seriously, especially if it increases over time.".to_string(),
            what_user_should_do: "Make sure your important data is backed up and watch whether the count rises.".to_string(),
            action_required_now: true,
            action_now_summary: "Action required now: back up important files.".to_string(),
        },
        recommended_actions: actions,
        data_source: t.data_source,
        confidence_level: ConfidenceLevel::High,
        manufacturer_threshold: Some(ThresholdInfo {
            label: "NVMe Integrity Target".to_string(),
            value: "0 errors".to_string(),
            source: "NVMe Specification".to_string(),
        }),
        timestamp: timestamp.to_string(),
        provenance: MeasurementProvenance::RealHardwareMeasurement,
        supported: true,
    }
}

fn explain_critical_warning(t: &DriveTelemetry, timestamp: &str) -> MetricExplanation {
    if t.telemetry_error.is_some() {
        return unavailable_metric(
            "critical_warning",
            "Critical Warning",
            "Critical Hardware Warnings",
            None,
            t.data_source,
            timestamp,
            "Critical warning flags could not be validated from SMART data.",
        );
    }

    let Some(flags) = t.critical_warning else {
        return unavailable_metric(
            "critical_warning",
            "Critical Warning",
            "Critical Hardware Warnings",
            None,
            t.data_source,
            timestamp,
            "The drive did not report an NVMe critical warning field.",
        );
    };

    if !flags.any_active() {
        return MetricExplanation {
            metric_id: "critical_warning".to_string(),
            technical_name: "Critical Warning".to_string(),
            friendly_name: "Critical Hardware Warnings".to_string(),
            title: "No critical hardware warnings reported.".to_string(),
            value: Some(MetricValue::Unsigned(0)),
            display_value: "0 (None)".to_string(),
            unit: None,
            severity: Severity::Good,
            status_label: "Good".to_string(),
            diagnostic_context: DiagnosticContext::NormalOperatingBehavior,
            explanation: FivePartExplanation {
                summary: "The drive's NVMe critical warning field is currently zero.".to_string(),
                what_is_happening: "All hardware critical-warning flags on the SSD controller are clear (0x00).".to_string(),
                what_it_means: "The drive is not reporting low spare blocks, read-only lockout, reliability degradation, or critical temperature failure.".to_string(),
                is_it_concerning: "No. Everything in the hardware warning register is clear.".to_string(),
                what_user_should_do: "Nothing needs to be done right now.".to_string(),
                action_required_now: false,
                action_now_summary: "No immediate action needed.".to_string(),
            },
            recommended_actions: vec![],
            data_source: t.data_source,
            confidence_level: ConfidenceLevel::High,
            manufacturer_threshold: Some(ThresholdInfo {
                label: "NVMe Warning Register".to_string(),
                value: "0x00 (all flags clear)".to_string(),
                source: "NVMe Specification".to_string(),
            }),
            timestamp: timestamp.to_string(),
            provenance: MeasurementProvenance::RealHardwareMeasurement,
            supported: true,
        };
    }

    let reasons = flags.active_descriptions();
    let reasons_joined = reasons.join("; ");
    let mut actions = vec![
        "Back up your important files immediately.".to_string(),
        "Check drive warranty status and prepare a replacement SSD.".to_string(),
    ];
    if flags.temperature_threshold_exceeded {
        actions.push("Improve cooling and airflow right away.".to_string());
    }

    MetricExplanation {
        metric_id: "critical_warning".to_string(),
        technical_name: "Critical Warning".to_string(),
        friendly_name: "Critical Hardware Warnings".to_string(),
        title: "Your SSD has raised a critical hardware warning.".to_string(),
        value: Some(MetricValue::Unsigned(flags.raw as u64)),
        display_value: format!("0x{:02X} ({})", flags.raw, reasons.len()),
        unit: None,
        severity: Severity::Critical,
        status_label: "Critical Warning".to_string(),
        diagnostic_context: DiagnosticContext::ConfirmedCriticalCondition,
        explanation: FivePartExplanation {
            summary: format!("The drive's NVMe critical warning register is non-zero: {reasons_joined}."),
            what_is_happening: format!("Active hardware flag(s): {reasons_joined}."),
            what_it_means: "The SSD firmware itself is warning the operating system of an urgent hardware condition.".to_string(),
            is_it_concerning: "Yes. A hardware critical warning requires prompt backup and inspection.".to_string(),
            what_user_should_do: "Back up important data immediately and check the specific warning details.".to_string(),
            action_required_now: true,
            action_now_summary: "Action required now: back up important files immediately.".to_string(),
        },
        recommended_actions: actions,
        data_source: t.data_source,
        confidence_level: ConfidenceLevel::High,
        manufacturer_threshold: Some(ThresholdInfo {
            label: "NVMe Warning Register".to_string(),
            value: "0x00 (all flags clear)".to_string(),
            source: "NVMe Specification".to_string(),
        }),
        timestamp: timestamp.to_string(),
        provenance: MeasurementProvenance::RealHardwareMeasurement,
        supported: true,
    }
}

fn explain_available_spare(t: &DriveTelemetry, timestamp: &str) -> MetricExplanation {
    let (Some(spare), Some(thresh)) = (t.available_spare_pct, t.available_spare_threshold_pct) else {
        return unavailable_metric(
            "available_spare",
            "Available Spare / Threshold",
            "Reserve Spare Capacity",
            Some("%"),
            t.data_source,
            timestamp,
            "Available spare capacity or threshold was not reported.",
        );
    };

    if spare > 100 || thresh > 100 {
        return unavailable_metric(
            "available_spare",
            "Available Spare / Threshold",
            "Reserve Spare Capacity",
            Some("%"),
            DataSource::CorruptedOrUnavailable,
            timestamp,
            "Reported spare percentage exceeded 100%, indicating invalid SMART telemetry.",
        );
    }

    let below_threshold = spare <= thresh;
    let (title, severity, status_label, context, concerning, action_now) = if below_threshold {
        (
            format!("Reserve spare capacity is low ({spare}%)."),
            Severity::Critical,
            "Below Threshold".to_string(),
            DiagnosticContext::ConfirmedCriticalCondition,
            "Yes. The drive has exhausted nearly all of its factory reserve blocks.",
            true,
        )
    } else if spare < 50 {
        (
            format!("Reserve spare capacity is {spare}% (threshold {thresh}%)."),
            Severity::Notice,
            "Consuming Spare".to_string(),
            DiagnosticContext::UnusualButPotentiallyHarmless,
            "Some reserve blocks have been used to replace worn cells, though ample margin remains above the threshold.",
            false,
        )
    } else {
        (
            format!("Reserve spare capacity is full at {spare}%."),
            Severity::Good,
            "Good".to_string(),
            DiagnosticContext::NormalOperatingBehavior,
            "No. All factory reserve blocks remain available above the minimum threshold.",
            false,
        )
    };

    MetricExplanation {
        metric_id: "available_spare".to_string(),
        technical_name: "Available Spare / Threshold".to_string(),
        friendly_name: "Reserve Spare Capacity".to_string(),
        title,
        value: Some(MetricValue::Percentage(spare)),
        display_value: format!("{spare}% (threshold {thresh}%)"),
        unit: Some("%".to_string()),
        severity,
        status_label,
        diagnostic_context: context,
        explanation: FivePartExplanation {
            summary: format!(
                "Your SSD has {spare}% of its reserve spare capacity available, well above the drive's {thresh}% minimum threshold."
            ),
            what_is_happening: format!(
                "Available spare stands at {spare}%, compared with a controller threshold of {thresh}%."
            ),
            what_it_means: "SSDs keep extra hidden blocks to swap in if any flash cells wear out. 100% means those reserves are untouched.".to_string(),
            is_it_concerning: concerning.to_string(),
            what_user_should_do: if action_now {
                "Back up files and prepare a drive replacement.".to_string()
            } else {
                "Nothing needs to be done right now.".to_string()
            },
            action_required_now: action_now,
            action_now_summary: if action_now {
                "Action required now: back up files.".to_string()
            } else {
                "No immediate action needed.".to_string()
            },
        },
        recommended_actions: if action_now {
            vec!["Back up important files promptly.".to_string()]
        } else {
            vec![]
        },
        data_source: t.data_source,
        confidence_level: ConfidenceLevel::High,
        manufacturer_threshold: Some(ThresholdInfo {
            label: "Available Spare Threshold".to_string(),
            value: format!("{thresh}%"),
            source: "Drive NVMe Firmware".to_string(),
        }),
        timestamp: timestamp.to_string(),
        provenance: MeasurementProvenance::RealHardwareMeasurement,
        supported: true,
    }
}

fn explain_power_on_hours(t: &DriveTelemetry, timestamp: &str) -> MetricExplanation {
    let Some(hours) = t.power_on_hours else {
        return unavailable_metric(
            "power_on_hours",
            "Power On Hours",
            "Total Active Time",
            Some("hours"),
            t.data_source,
            timestamp,
            "Power-on hours were not reported.",
        );
    };

    let days = hours as f64 / 24.0;
    MetricExplanation {
        metric_id: "power_on_hours".to_string(),
        technical_name: "Power On Hours".to_string(),
        friendly_name: "Total Active Time".to_string(),
        title: format!("Your SSD has been powered on for {} hours.", format_thousands(hours)),
        value: Some(MetricValue::Unsigned(hours)),
        display_value: format!("{} hrs (~{days:.0} days)", format_thousands(hours)),
        unit: Some("hours".to_string()),
        severity: Severity::Good,
        status_label: "Informational".to_string(),
        diagnostic_context: DiagnosticContext::NormalOperatingBehavior,
        explanation: FivePartExplanation {
            summary: format!(
                "This drive has been powered on for {} hours (roughly {days:.0} full days of runtime).",
                format_thousands(hours)
            ),
            what_is_happening: format!("Cumulative powered-on duration is {} hours.", format_thousands(hours)),
            what_it_means: "Shows how long the drive has been actively powered since manufacture.".to_string(),
            is_it_concerning: "No. Operating hours alone do not indicate wear or failure.".to_string(),
            what_user_should_do: "Nothing needs to be done.".to_string(),
            action_required_now: false,
            action_now_summary: "No immediate action needed.".to_string(),
        },
        recommended_actions: vec![],
        data_source: t.data_source,
        confidence_level: ConfidenceLevel::High,
        manufacturer_threshold: None,
        timestamp: timestamp.to_string(),
        provenance: MeasurementProvenance::RealHardwareMeasurement,
        supported: true,
    }
}

fn explain_power_on_count(t: &DriveTelemetry, timestamp: &str) -> MetricExplanation {
    let Some(count) = t.power_on_count else {
        return unavailable_metric(
            "power_on_count",
            "Power Cycles",
            "Power-On Count",
            Some("cycles"),
            t.data_source,
            timestamp,
            "Power cycle count was not reported.",
        );
    };

    MetricExplanation {
        metric_id: "power_on_count".to_string(),
        technical_name: "Power Cycles".to_string(),
        friendly_name: "Power-On Count".to_string(),
        title: format!("Your SSD has started up {} times.", format_thousands(count)),
        value: Some(MetricValue::Unsigned(count)),
        display_value: format!("{} cycles", format_thousands(count)),
        unit: Some("cycles".to_string()),
        severity: Severity::Good,
        status_label: "Informational".to_string(),
        diagnostic_context: DiagnosticContext::NormalOperatingBehavior,
        explanation: FivePartExplanation {
            summary: format!(
                "The drive has completed {} power-on cycles, including sleep/wake transitions.",
                format_thousands(count)
            ),
            what_is_happening: format!("Cumulative power cycle count is {}.", format_thousands(count)),
            what_it_means: "Modern laptops wake and sleep the NVMe controller frequently for power saving, which increments this counter.".to_string(),
            is_it_concerning: "No. High power cycle counts are common on modern Windows power-managed systems.".to_string(),
            what_user_should_do: "Nothing needs to be done.".to_string(),
            action_required_now: false,
            action_now_summary: "No immediate action needed.".to_string(),
        },
        recommended_actions: vec![],
        data_source: t.data_source,
        confidence_level: ConfidenceLevel::High,
        manufacturer_threshold: None,
        timestamp: timestamp.to_string(),
        provenance: MeasurementProvenance::RealHardwareMeasurement,
        supported: true,
    }
}

fn explain_error_log_entries(
    t: &DriveTelemetry,
    history: &TelemetryHistory,
    timestamp: &str,
) -> MetricExplanation {
    let Some(entries) = t.error_info_log_entries else {
        return unavailable_metric(
            "error_info_log_entries",
            "Number of Error Information Log Entries",
            "Controller Error Log",
            Some("entries"),
            t.data_source,
            timestamp,
            "Error information log count was not reported.",
        );
    };

    let delta = evaluate_counter_delta(history.previous_error_info_log_entries, Some(entries));
    let (severity, status_label, context) = if entries == 0 {
        (
            Severity::Good,
            "Good".to_string(),
            DiagnosticContext::NormalOperatingBehavior,
        )
    } else if matches!(delta, CounterDelta::Increased(_)) {
        (
            Severity::Attention,
            "New Entries".to_string(),
            DiagnosticContext::HardwareReportedWarning,
        )
    } else {
        (
            Severity::Notice,
            "Historical Entries".to_string(),
            DiagnosticContext::UnusualButPotentiallyHarmless,
        )
    };

    MetricExplanation {
        metric_id: "error_info_log_entries".to_string(),
        technical_name: "Number of Error Information Log Entries".to_string(),
        friendly_name: "Controller Error Log".to_string(),
        title: if entries == 0 {
            "Controller error log is empty.".to_string()
        } else {
            format!("Controller error log contains {entries} entries.")
        },
        value: Some(MetricValue::Unsigned(entries)),
        display_value: format!("{entries} entries"),
        unit: Some("entries".to_string()),
        severity,
        status_label,
        diagnostic_context: context,
        explanation: FivePartExplanation {
            summary: if entries == 0 {
                "The drive has logged zero controller error entries.".to_string()
            } else {
                format!("The drive's internal error log contains {entries} historical entries.")
            },
            what_is_happening: format!("Error Information Log Entries count is {entries}."),
            what_it_means: "Tracks command or controller error records over the drive's lifetime.".to_string(),
            is_it_concerning: if entries == 0 {
                "No. Zero entries means no controller errors have been logged.".to_string()
            } else {
                "Worth watching alongside media errors and system stability.".to_string()
            },
            what_user_should_do: if entries == 0 {
                "Nothing needs to be done.".to_string()
            } else {
                "Monitor whether new entries appear over time.".to_string()
            },
            action_required_now: false,
            action_now_summary: "No immediate action needed.".to_string(),
        },
        recommended_actions: vec![],
        data_source: t.data_source,
        confidence_level: ConfidenceLevel::High,
        manufacturer_threshold: None,
        timestamp: timestamp.to_string(),
        provenance: MeasurementProvenance::RealHardwareMeasurement,
        supported: true,
    }
}

fn explain_warning_temp_time(t: &DriveTelemetry, timestamp: &str) -> MetricExplanation {
    let Some(mins) = t.warning_composite_temp_time_minutes else {
        return unavailable_metric(
            "warning_composite_temp_time",
            "Warning Composite Temperature Time",
            "Time Above Warning Temp",
            Some("minutes"),
            t.data_source,
            timestamp,
            "Warning composite temperature duration was not reported.",
        );
    };

    let (severity, status, context) = if mins == 0 {
        (
            Severity::Good,
            "Good".to_string(),
            DiagnosticContext::NormalOperatingBehavior,
        )
    } else {
        (
            Severity::Attention,
            "Recorded".to_string(),
            DiagnosticContext::HardwareReportedWarning,
        )
    };

    MetricExplanation {
        metric_id: "warning_composite_temp_time".to_string(),
        technical_name: "Warning Composite Temperature Time".to_string(),
        friendly_name: "Time Above Warning Temp".to_string(),
        title: if mins == 0 {
            "Zero minutes spent above warning temperature.".to_string()
        } else {
            format!("SSD spent {mins} minutes above its warning temperature.")
        },
        value: Some(MetricValue::Unsigned(mins as u64)),
        display_value: format!("{mins} minutes"),
        unit: Some("minutes".to_string()),
        severity,
        status_label: status,
        diagnostic_context: context,
        explanation: FivePartExplanation {
            summary: if mins == 0 {
                "The drive has spent 0 minutes at or above the manufacturer's internal warning temperature threshold.".to_string()
            } else {
                format!("The drive accumulated {mins} minutes at or above its internal warning temperature.")
            },
            what_is_happening: format!("Warning temperature duration is {mins} minutes."),
            what_it_means: "Counts total lifetime minutes where composite temperature exceeded the firmware's warning threshold.".to_string(),
            is_it_concerning: if mins == 0 {
                "No. Even if the drive currently feels warm, it has not crossed the firmware's warning threshold.".to_string()
            } else {
                "Indicates the drive ran hot enough in the past to cross its firmware warning limit.".to_string()
            },
            what_user_should_do: "Keep airflow clear and watch current temperature when idle.".to_string(),
            action_required_now: false,
            action_now_summary: "No immediate action needed.".to_string(),
        },
        recommended_actions: vec![],
        data_source: t.data_source,
        confidence_level: ConfidenceLevel::High,
        manufacturer_threshold: None,
        timestamp: timestamp.to_string(),
        provenance: MeasurementProvenance::RealHardwareMeasurement,
        supported: true,
    }
}

fn explain_critical_temp_time(t: &DriveTelemetry, timestamp: &str) -> MetricExplanation {
    let Some(mins) = t.critical_composite_temp_time_minutes else {
        return unavailable_metric(
            "critical_composite_temp_time",
            "Critical Composite Temperature Time",
            "Time Above Critical Temp",
            Some("minutes"),
            t.data_source,
            timestamp,
            "Critical composite temperature duration was not reported.",
        );
    };

    let (severity, status, context) = if mins == 0 {
        (
            Severity::Good,
            "Good".to_string(),
            DiagnosticContext::NormalOperatingBehavior,
        )
    } else {
        (
            Severity::Critical,
            "Critical Recorded".to_string(),
            DiagnosticContext::ConfirmedCriticalCondition,
        )
    };

    MetricExplanation {
        metric_id: "critical_composite_temp_time".to_string(),
        technical_name: "Critical Composite Temperature Time".to_string(),
        friendly_name: "Time Above Critical Temp".to_string(),
        title: if mins == 0 {
            "Zero minutes spent at critical temperature.".to_string()
        } else {
            format!("SSD spent {mins} minutes at critical temperature.")
        },
        value: Some(MetricValue::Unsigned(mins as u64)),
        display_value: format!("{mins} minutes"),
        unit: Some("minutes".to_string()),
        severity,
        status_label: status,
        diagnostic_context: context,
        explanation: FivePartExplanation {
            summary: if mins == 0 {
                "The drive has never reached its firmware's critical temperature threshold (0 minutes).".to_string()
            } else {
                format!("The drive recorded {mins} minutes at or above its critical temperature threshold.")
            },
            what_is_happening: format!("Critical temperature duration is {mins} minutes."),
            what_it_means: "Counts minutes where the SSD reached extreme temperature limits set by the manufacturer.".to_string(),
            is_it_concerning: if mins == 0 {
                "No. Zero critical thermal minutes recorded.".to_string()
            } else {
                "Yes. Crossing critical thermal thresholds can degrade stability and performance.".to_string()
            },
            what_user_should_do: if mins == 0 {
                "Nothing needs to be done.".to_string()
            } else {
                "Check cooling immediately and ensure airflow is unobstructed.".to_string()
            },
            action_required_now: mins > 0,
            action_now_summary: if mins > 0 {
                "Action advised: improve SSD cooling.".to_string()
            } else {
                "No immediate action needed.".to_string()
            },
        },
        recommended_actions: vec![],
        data_source: t.data_source,
        confidence_level: ConfidenceLevel::High,
        manufacturer_threshold: None,
        timestamp: timestamp.to_string(),
        provenance: MeasurementProvenance::RealHardwareMeasurement,
        supported: true,
    }
}

fn explain_temp_sensor(
    metric_id: &str,
    technical_name: &str,
    friendly_name: &str,
    temp_c: Option<i32>,
    data_source: DataSource,
    timestamp: &str,
) -> MetricExplanation {
    let Some(temp) = temp_c else {
        return unavailable_metric(
            metric_id,
            technical_name,
            friendly_name,
            Some("°C"),
            data_source,
            timestamp,
            "This optional secondary temperature sensor is not implemented on this drive.",
        );
    };

    let (severity, status, context) = if temp >= 65 {
        (
            Severity::Attention,
            "Warm".to_string(),
            DiagnosticContext::UnusualButPotentiallyHarmless,
        )
    } else if temp >= 55 {
        (
            Severity::Notice,
            "Moderately Warm".to_string(),
            DiagnosticContext::UnusualButPotentiallyHarmless,
        )
    } else {
        (
            Severity::Good,
            "Normal".to_string(),
            DiagnosticContext::NormalOperatingBehavior,
        )
    };

    MetricExplanation {
        metric_id: metric_id.to_string(),
        technical_name: technical_name.to_string(),
        friendly_name: friendly_name.to_string(),
        title: format!("{friendly_name} is {temp}°C."),
        value: Some(MetricValue::Integer(temp as i64)),
        display_value: format!("{temp}°C"),
        unit: Some("°C".to_string()),
        severity,
        status_label: status,
        diagnostic_context: context,
        explanation: FivePartExplanation {
            summary: format!("Secondary sensor reports approximately {temp}°C."),
            what_is_happening: format!("{technical_name} reads {temp}°C, typically measuring NAND flash or controller board area."),
            what_it_means: "Secondary sensors help distinguish a hot controller chip from cooler flash memory modules.".to_string(),
            is_it_concerning: if temp >= 65 {
                "Warm enough to monitor alongside the composite sensor.".to_string()
            } else {
                "Within typical active operating range.".to_string()
            },
            what_user_should_do: "Monitor alongside primary composite temperature.".to_string(),
            action_required_now: false,
            action_now_summary: "No immediate action needed.".to_string(),
        },
        recommended_actions: vec![],
        data_source,
        confidence_level: ConfidenceLevel::Medium,
        manufacturer_threshold: None,
        timestamp: timestamp.to_string(),
        provenance: MeasurementProvenance::RealHardwareMeasurement,
        supported: true,
    }
}

/// Format bytes cleanly in human-friendly SI units (MB / GB / TB).
pub fn format_bytes_human(bytes: u64) -> String {
    if bytes >= 1_000_000_000_000 {
        format!("{:.1} TB", bytes as f64 / 1_000_000_000_000.0)
    } else if bytes >= 1_000_000_000 {
        let gb = bytes as f64 / 1_000_000_000.0;
        if (gb - gb.round()).abs() < 0.05 {
            format!("{:.0} GB", gb.round())
        } else {
            format!("{gb:.1} GB")
        }
    } else if bytes >= 1_000_000 {
        format!("{:.0} MB", bytes as f64 / 1_000_000.0)
    } else if bytes >= 1_000 {
        format!("{:.0} KB", bytes as f64 / 1_000.0)
    } else {
        format!("{bytes} B")
    }
}

/// Analyze application-level disk write samples and compare against historical baselines.
pub fn analyze_app_writes(samples: &[AppWriteSample]) -> AppWritesSummary {
    analyze_app_writes_with_provenance(samples, false)
}

/// Analyze application-level disk write samples with explicit fixture vs. live OS provenance.
pub fn analyze_app_writes_with_provenance(
    samples: &[AppWriteSample],
    is_fixture: bool,
) -> AppWritesSummary {
    let mut apps = Vec::with_capacity(samples.len());
    let mut total_bytes = 0u64;
    let mut has_unusual = false;

    for s in samples {
        total_bytes = total_bytes.saturating_add(s.data_written_bytes);
        let written_str = format_bytes_human(s.data_written_bytes);
        let baseline_ratio = s
            .baseline_bytes_per_period
            .filter(|&b| b > 0)
            .map(|b| s.data_written_bytes as f64 / b as f64);

        let is_unusual = match baseline_ratio {
            Some(ratio) => ratio >= 2.0 && s.data_written_bytes >= 1_000_000_000,
            None => s.data_written_bytes >= 10_000_000_000,
        };
        if is_unusual {
            has_unusual = true;
        }

        let attribution_label = match s.attribution {
            AttributionKind::Direct => "Direct attribution".to_string(),
            AttributionKind::Estimated => "Estimated attribution".to_string(),
            AttributionKind::Unattributed => "Unattributed / system-level".to_string(),
        };

        let io_scope = if is_fixture {
            IoMeasurementScope::SimulatedFixtureIo
        } else {
            s.io_scope
        };

        let io_scope_label = match io_scope {
            IoMeasurementScope::LogicalProcessIo => {
                "Logical process I/O (not proven physical SSD writes)".to_string()
            }
            IoMeasurementScope::ConfirmedPhysicalDiskIo => {
                "Confirmed physical disk I/O".to_string()
            }
            IoMeasurementScope::SimulatedFixtureIo => "Simulated fixture sample".to_string(),
            IoMeasurementScope::UnattributedSystemIo => {
                "Unattributed / kernel or protected process I/O".to_string()
            }
        };

        let provenance = if is_fixture {
            MeasurementProvenance::SimulatedFixtureValue
        } else {
            match io_scope {
                IoMeasurementScope::LogicalProcessIo => {
                    MeasurementProvenance::RealWindowsOsMeasurement
                }
                IoMeasurementScope::ConfirmedPhysicalDiskIo => {
                    MeasurementProvenance::RealHardwareMeasurement
                }
                IoMeasurementScope::SimulatedFixtureIo => {
                    MeasurementProvenance::SimulatedFixtureValue
                }
                IoMeasurementScope::UnattributedSystemIo => MeasurementProvenance::EstimatedValue,
            }
        };

        let explanation = match (is_unusual, s.baseline_bytes_per_period) {
            (true, Some(_)) => format!(
                "{} has written {} in the last {} minutes. This is higher than its usual activity.",
                s.app_name, written_str, s.measurement_period_minutes
            ),
            (true, None) => format!(
                "{} has written {} in the last {} minutes, which is substantial write activity without a prior baseline.",
                s.app_name, written_str, s.measurement_period_minutes
            ),
            (false, Some(_)) => format!(
                "{} has written {} in the last {} minutes, which matches its typical activity.",
                s.app_name, written_str, s.measurement_period_minutes
            ),
            (false, None) => format!(
                "{} has written {} in the last {} minutes.",
                s.app_name, written_str, s.measurement_period_minutes
            ),
        };

        let period_secs = s
            .sampling_interval_secs
            .unwrap_or_else(|| s.measurement_period_minutes.saturating_mul(60))
            .max(1) as u64;
        let rate_bytes_per_min = (s.data_written_bytes.saturating_mul(60)) / period_secs;
        let rate_display = format!("{}/min", format_bytes_human(rate_bytes_per_min));

        apps.push(AppWriteExplanation {
            app_name: s.app_name.clone(),
            data_written_bytes: s.data_written_bytes,
            data_written_display: written_str,
            measurement_period_minutes: s.measurement_period_minutes,
            baseline_display: s.baseline_bytes_per_period.map(format_bytes_human),
            baseline_ratio,
            is_unusual,
            attribution: s.attribution,
            attribution_label,
            pid: s.pid,
            process_start_time: s.process_start_time.clone(),
            read_bytes: s.read_bytes,
            read_bytes_display: s.read_bytes.map(format_bytes_human),
            sampling_interval_secs: s.sampling_interval_secs,
            write_rate_bytes_per_min: Some(rate_bytes_per_min),
            write_rate_display: Some(rate_display),
            associated_drive: s.associated_drive.clone(),
            attribution_confidence: s.attribution_confidence,
            io_scope,
            io_scope_label,
            provenance,
            explanation,
            nand_write_note: NAND_AMPLIFICATION_NOTE.to_string(),
        });
    }

    apps.sort_by(|a, b| b.data_written_bytes.cmp(&a.data_written_bytes));

    AppWritesSummary {
        apps,
        total_attributed_bytes: total_bytes,
        total_attributed_display: format_bytes_human(total_bytes),
        has_unusual_activity: has_unusual,
        nand_amplification_explanation: NAND_AMPLIFICATION_NOTE.to_string(),
    }
}

fn derive_overall_condition(t: &DriveTelemetry, metrics: &[MetricExplanation]) -> OverallCondition {
    if let Some(err) = &t.telemetry_error {
        return OverallCondition {
            status_label: "Insufficient Data".to_string(),
            severity: Severity::Unknown,
            diagnostic_context: DiagnosticContext::InsufficientInformation,
            headline: "Drive telemetry could not be verified.".to_string(),
            summary: format!("Unable to trust SMART readings right now: {err}"),
            confidence_level: ConfidenceLevel::Unknown,
        };
    }

    let core_ids = [
        "ssd_health",
        "temperature",
        "media_errors",
        "critical_warning",
        "available_spare",
    ];
    let core_metrics: Vec<&MetricExplanation> = metrics
        .iter()
        .filter(|m| core_ids.contains(&m.metric_id.as_str()))
        .collect();

    if core_metrics.iter().all(|m| !m.supported) {
        return OverallCondition {
            status_label: "Insufficient Data".to_string(),
            severity: Severity::Unknown,
            diagnostic_context: DiagnosticContext::InsufficientInformation,
            headline: "Drive health metrics are missing.".to_string(),
            summary: "None of the core SMART indicators were reported by the drive or collector.".to_string(),
            confidence_level: ConfidenceLevel::Unknown,
        };
    }

    let has_critical = metrics.iter().any(|m| m.severity == Severity::Critical);
    let has_warning = metrics.iter().any(|m| m.severity == Severity::Warning);
    let has_attention = metrics.iter().any(|m| m.severity == Severity::Attention);
    let has_missing_core = core_metrics.iter().any(|m| !m.supported);

    if has_critical {
        OverallCondition {
            status_label: "Critical Warning".to_string(),
            severity: Severity::Critical,
            diagnostic_context: DiagnosticContext::ConfirmedCriticalCondition,
            headline: "Urgent drive warning detected.".to_string(),
            summary: "Your SSD reported a critical hardware condition. Back up important files promptly and inspect the highlighted concern.".to_string(),
            confidence_level: ConfidenceLevel::High,
        }
    } else if has_warning {
        OverallCondition {
            status_label: "Warning".to_string(),
            severity: Severity::Warning,
            diagnostic_context: DiagnosticContext::HardwareReportedWarning,
            headline: "Drive needs closer attention.".to_string(),
            summary: "Core endurance or integrity counters show a warning condition. Review the highlighted concern and verify backups.".to_string(),
            confidence_level: ConfidenceLevel::High,
        }
    } else if has_attention {
        OverallCondition {
            status_label: "Good (Check Warmth)".to_string(),
            severity: Severity::Attention,
            diagnostic_context: DiagnosticContext::UnusualButPotentiallyHarmless,
            headline: "Your SSD is healthy overall, with one item to watch.".to_string(),
            summary: "Core health, media integrity, and critical warning checks are clean, though a monitored condition deserves a quick check.".to_string(),
            confidence_level: if has_missing_core {
                ConfidenceLevel::Medium
            } else {
                ConfidenceLevel::High
            },
        }
    } else if has_missing_core {
        OverallCondition {
            status_label: "Partially Reported".to_string(),
            severity: Severity::Notice,
            diagnostic_context: DiagnosticContext::InsufficientInformation,
            headline: "Reported drive metrics look healthy, though some readings are missing.".to_string(),
            summary: "Available metrics show normal operation, but one or more core sensors were unavailable.".to_string(),
            confidence_level: ConfidenceLevel::Medium,
        }
    } else {
        OverallCondition {
            status_label: "Healthy".to_string(),
            severity: Severity::Good,
            diagnostic_context: DiagnosticContext::NormalOperatingBehavior,
            headline: "Your SSD is healthy and running normally.".to_string(),
            summary: "Endurance, temperature, media integrity, and hardware warning checks are all in normal operating range.".to_string(),
            confidence_level: ConfidenceLevel::High,
        }
    }
}

fn severity_rank(s: Severity) -> u8 {
    match s {
        Severity::Critical => 5,
        Severity::Warning => 4,
        Severity::Attention => 3,
        Severity::Notice => 2,
        Severity::Unknown => 1,
        Severity::Good => 0,
    }
}

fn derive_primary_concern(
    metrics: &[MetricExplanation],
    app_writes: &AppWritesSummary,
) -> Option<PrimaryConcern> {
    let top_metric = metrics
        .iter()
        .filter(|m| m.supported && severity_rank(m.severity) >= 2)
        .max_by_key(|m| (severity_rank(m.severity), m.metric_id == "temperature"));

    if let Some(m) = top_metric {
        return Some(PrimaryConcern {
            metric_id: m.metric_id.clone(),
            title: m.title.clone(),
            explanation: m.explanation.summary.clone(),
            severity: m.severity,
            diagnostic_context: m.diagnostic_context,
            action_required_now: m.explanation.action_required_now,
        });
    }

    if app_writes.has_unusual_activity {
        if let Some(app) = app_writes.apps.iter().find(|a| a.is_unusual) {
            return Some(PrimaryConcern {
                metric_id: "app_writes".to_string(),
                title: format!("{} is writing more data than usual.", app.app_name),
                explanation: app.explanation.clone(),
                severity: Severity::Notice,
                diagnostic_context: DiagnosticContext::UnusualButPotentiallyHarmless,
                action_required_now: false,
            });
        }
    }

    None
}

fn build_action_plan(
    metrics: &[MetricExplanation],
    primary_concern: &Option<PrimaryConcern>,
) -> Vec<ActionItem> {
    let mut plan = Vec::new();
    let mut seen = std::collections::HashSet::new();

    // Prioritize primary concern actions first.
    let mut ordered: Vec<&MetricExplanation> = metrics.iter().collect();
    ordered.sort_by(|a, b| {
        let a_primary = primary_concern
            .as_ref()
            .is_some_and(|p| p.metric_id == a.metric_id);
        let b_primary = primary_concern
            .as_ref()
            .is_some_and(|p| p.metric_id == b.metric_id);
        b_primary
            .cmp(&a_primary)
            .then_with(|| severity_rank(b.severity).cmp(&severity_rank(a.severity)))
    });

    for m in ordered {
        if !m.supported || m.severity == Severity::Good {
            continue;
        }
        let urgency = if m.explanation.action_required_now {
            ActionUrgency::RightNow
        } else if matches!(m.severity, Severity::Attention | Severity::Warning) {
            ActionUrgency::WhenConvenient
        } else {
            ActionUrgency::KeepMonitoring
        };

        for (idx, action_text) in m.recommended_actions.iter().enumerate() {
            if seen.insert(action_text.clone()) {
                plan.push(ActionItem {
                    id: format!("{}_{}", m.metric_id, idx),
                    text: action_text.clone(),
                    reason: m.friendly_name.clone(),
                    urgency,
                    related_metric_id: m.metric_id.clone(),
                });
            }
        }
    }

    if plan.is_empty() {
        plan.push(ActionItem {
            id: "keep_backups".to_string(),
            text: "Nothing needs attention right now—keep regular backups as usual.".to_string(),
            reason: "Routine care".to_string(),
            urgency: ActionUrgency::KeepMonitoring,
            related_metric_id: "ssd_health".to_string(),
        });
    }

    plan
}

fn build_endurance_summary(t: &DriveTelemetry, specs: &ManufacturerSpecs) -> EnduranceSummary {
    let total_written_display = match (t.total_host_writes_gb, t.total_host_writes_gib) {
        (Some(gb), Some(gib)) if gib != gb => format!(
            "{} ({} GB / {} GiB)",
            format_lifetime_gb_headline(gb),
            format_thousands(gb),
            format_thousands(gib)
        ),
        (Some(gb), _) => format!("{} ({} GB)", format_lifetime_gb_headline(gb), format_thousands(gb)),
        _ => "Unavailable".to_string(),
    };
    let total_read_display = match (t.total_host_reads_gb, t.total_host_reads_gib) {
        (Some(gb), Some(gib)) if gib != gb => format!(
            "{} ({} GB / {} GiB)",
            format_lifetime_gb_headline(gb),
            format_thousands(gb),
            format_thousands(gib)
        ),
        (Some(gb), _) => format!("{} ({} GB)", format_lifetime_gb_headline(gb), format_thousands(gb)),
        _ => "Unavailable".to_string(),
    };
    let rated_tbw_display = specs
        .rated_tbw_tb
        .map(|tbw| format!("{tbw:.0} TBW"))
        .unwrap_or_else(|| "Not provided by drive/spec".to_string());

    let endurance_note = match (t.percentage_used, specs.rated_tbw_tb) {
        (Some(used), None) => format!(
            "Your drive reports {used}% of its rated endurance consumed. This is an endurance indicator, not a guaranteed prediction of remaining physical life, and no manufacturer TBW limit was provided."
        ),
        (Some(used), Some(tbw)) => format!(
            "Your drive reports {used}% of its rated endurance consumed against a {tbw:.0} TBW specification. This remains an endurance indicator rather than a guaranteed lifespan prediction."
        ),
        (None, _) => "Endurance consumption percentage was not reported by this device.".to_string(),
    };

    EnduranceSummary {
        health_pct: t.health_pct,
        percentage_used: t.percentage_used,
        total_written_gb: t.total_host_writes_gb,
        total_written_gib: t.total_host_writes_gib,
        total_written_display,
        total_read_gb: t.total_host_reads_gb,
        total_read_gib: t.total_host_reads_gib,
        total_read_display,
        rated_tbw_tb: specs.rated_tbw_tb,
        rated_tbw_display,
        endurance_note,
    }
}

fn build_capybara_explanation(
    overall: &OverallCondition,
    primary_concern: &Option<PrimaryConcern>,
    app_writes: &AppWritesSummary,
    t: &DriveTelemetry,
) -> CapybaraExplanation {
    match overall.severity {
        Severity::Critical => CapybaraExplanation {
            state: CapybaraState::Urgent,
            state_label: "Urgent".to_string(),
            headline: "Let's protect your files first.".to_string(),
            message: primary_concern
                .as_ref()
                .map(|c| c.explanation.clone())
                .unwrap_or_else(|| overall.summary.clone()),
            reassurance: "Stay calm—start by backing up important files before making changes.".to_string(),
        },
        Severity::Warning | Severity::Attention | Severity::Unknown => CapybaraExplanation {
            state: CapybaraState::Worried,
            state_label: "Needs Attention".to_string(),
            headline: primary_concern
                .as_ref()
                .map(|c| c.title.clone())
                .unwrap_or_else(|| overall.headline.clone()),
            message: primary_concern
                .as_ref()
                .map(|c| c.explanation.clone())
                .unwrap_or_else(|| overall.summary.clone()),
            reassurance: "Your drive is still operating normally—no need to panic, just check the suggested steps when you can.".to_string(),
        },
        Severity::Notice => CapybaraExplanation {
            state: CapybaraState::Curious,
            state_label: "Curious".to_string(),
            headline: primary_concern
                .as_ref()
                .map(|c| c.title.clone())
                .unwrap_or_else(|| "Something interesting caught my eye.".to_string()),
            message: primary_concern
                .as_ref()
                .map(|c| c.explanation.clone())
                .unwrap_or_else(|| overall.summary.clone()),
            reassurance: "This looks harmless so far, and I'll keep an eye on how it changes.".to_string(),
        },
        Severity::Good => {
            if app_writes.has_unusual_activity {
                let first_unusual = app_writes.apps.iter().find(|a| a.is_unusual);
                CapybaraExplanation {
                    state: CapybaraState::Curious,
                    state_label: "Curious".to_string(),
                    headline: "Your drive is healthy, and an app is busy writing.".to_string(),
                    message: first_unusual
                        .map(|a| a.explanation.clone())
                        .unwrap_or_else(|| overall.summary.clone()),
                    reassurance: "The SSD itself is healthy; check the app activity below if you did not expect heavy writes.".to_string(),
                }
            } else if t.temperature_c.is_some_and(|c| c <= 42) && app_writes.total_attributed_bytes < 500_000_000 {
                CapybaraExplanation {
                    state: CapybaraState::Sleeping,
                    state_label: "Sleeping".to_string(),
                    headline: "All quiet—your SSD is resting comfortably.".to_string(),
                    message: "Nothing unusual is happening. Temperature is cool and every health check looks clear.".to_string(),
                    reassurance: "You do not need to do anything right now.".to_string(),
                }
            } else {
                CapybaraExplanation {
                    state: CapybaraState::Happy,
                    state_label: "Happy".to_string(),
                    headline: "Your SSD is in great shape!".to_string(),
                    message: overall.summary.clone(),
                    reassurance: "Everything looks calm and healthy. You're good to go.".to_string(),
                }
            }
        }
    }
}
