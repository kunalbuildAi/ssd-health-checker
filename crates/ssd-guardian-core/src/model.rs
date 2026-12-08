use serde::{Deserialize, Serialize};

use crate::nvme::CriticalWarningFlags;

/// Drive identification metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DriveMetadata {
    pub model: String,
    pub capacity_gb: Option<f64>,
    pub interface: String,
    pub pcie_link: Option<String>,
    pub firmware: Option<String>,
    pub drive_letter: Option<String>,
}

/// Optional manufacturer specifications.
/// Must remain `None` when not verified from an authoritative datasheet.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ManufacturerSpecs {
    pub rated_tbw_tb: Option<f64>,
    pub warning_temp_c: Option<i32>,
    pub critical_temp_c: Option<i32>,
    pub max_operating_temp_c: Option<i32>,
    pub source_note: Option<String>,
}

/// Origin of a telemetry measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataSource {
    NvmeSmartLog,
    CrystalDiskInfoFixture,
    WindowsStorageCollector,
    OsProcessIoTelemetry,
    EstimatedHostTelemetry,
    CorruptedOrUnavailable,
}

/// Explicit classification of whether a metric comes from real hardware, OS counters,
/// simulation fixtures, estimation, or is unsupported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeasurementProvenance {
    RealHardwareMeasurement,
    RealWindowsOsMeasurement,
    SimulatedFixtureValue,
    EstimatedValue,
    UnsupportedValue,
}

/// Distinguishes logical Win32 process I/O from confirmed physical SSD writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IoMeasurementScope {
    LogicalProcessIo,
    ConfirmedPhysicalDiskIo,
    SimulatedFixtureIo,
    UnattributedSystemIo,
}

/// Confidence in the accuracy and completeness of an assessment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConfidenceLevel {
    High,
    Medium,
    Low,
    Unknown,
}

/// Severity levels for user-facing cards and badges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Severity {
    Good,
    Notice,
    Attention,
    Warning,
    Critical,
    Unknown,
}

/// Contextual diagnostic classification required across the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiagnosticContext {
    NormalOperatingBehavior,
    UnusualButPotentiallyHarmless,
    HardwareReportedWarning,
    ConfirmedCriticalCondition,
    InsufficientInformation,
}

/// Manufacturer or NVMe-spec threshold attached to a metric when known.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThresholdInfo {
    pub label: String,
    pub value: String,
    pub source: String,
}

/// Typed metric value so consumers do not parse display strings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data")]
pub enum MetricValue {
    Integer(i64),
    Unsigned(u64),
    Float(f64),
    Percentage(u8),
    Text(String),
}

/// Five-question structured explanation for ordinary computer users.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FivePartExplanation {
    pub summary: String,
    pub what_is_happening: String,
    pub what_it_means: String,
    pub is_it_concerning: String,
    pub what_user_should_do: String,
    pub action_required_now: bool,
    pub action_now_summary: String,
}

/// Full structured explanation for a single hardware or derived metric.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricExplanation {
    pub metric_id: String,
    pub technical_name: String,
    pub friendly_name: String,
    pub title: String,
    pub value: Option<MetricValue>,
    pub display_value: String,
    pub unit: Option<String>,
    pub severity: Severity,
    pub status_label: String,
    pub diagnostic_context: DiagnosticContext,
    pub explanation: FivePartExplanation,
    pub recommended_actions: Vec<String>,
    pub data_source: DataSource,
    pub confidence_level: ConfidenceLevel,
    pub provenance: MeasurementProvenance,
    pub manufacturer_threshold: Option<ThresholdInfo>,
    pub timestamp: String,
    pub supported: bool,
}

/// Normalized drive telemetry input.
/// Missing or unsupported metrics MUST be `None`, never defaulted to `0`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DriveTelemetry {
    pub health_pct: Option<u8>,
    pub percentage_used: Option<u8>,
    pub temperature_c: Option<i32>,
    pub temperature_sensor_1_c: Option<i32>,
    pub temperature_sensor_2_c: Option<i32>,
    pub total_host_reads_gb: Option<u64>,
    pub total_host_writes_gb: Option<u64>,
    #[serde(default)]
    pub total_host_reads_gib: Option<u64>,
    #[serde(default)]
    pub total_host_writes_gib: Option<u64>,
    pub data_units_read: Option<u128>,
    pub data_units_written: Option<u128>,
    pub power_on_count: Option<u64>,
    pub power_on_hours: Option<u64>,
    pub unsafe_shutdowns: Option<u64>,
    pub critical_warning: Option<CriticalWarningFlags>,
    pub available_spare_pct: Option<u8>,
    pub available_spare_threshold_pct: Option<u8>,
    pub media_errors: Option<u64>,
    pub error_info_log_entries: Option<u64>,
    pub warning_composite_temp_time_minutes: Option<u32>,
    pub critical_composite_temp_time_minutes: Option<u32>,
    pub data_source: DataSource,
    pub collected_at: String,
    pub telemetry_error: Option<String>,
}

impl Default for DriveTelemetry {
    fn default() -> Self {
        Self {
            health_pct: None,
            percentage_used: None,
            temperature_c: None,
            temperature_sensor_1_c: None,
            temperature_sensor_2_c: None,
            total_host_reads_gb: None,
            total_host_writes_gb: None,
            total_host_reads_gib: None,
            total_host_writes_gib: None,
            data_units_read: None,
            data_units_written: None,
            power_on_count: None,
            power_on_hours: None,
            unsafe_shutdowns: None,
            critical_warning: None,
            available_spare_pct: None,
            available_spare_threshold_pct: None,
            media_errors: None,
            error_info_log_entries: None,
            warning_composite_temp_time_minutes: None,
            critical_composite_temp_time_minutes: None,
            data_source: DataSource::CorruptedOrUnavailable,
            collected_at: String::new(),
            telemetry_error: None,
        }
    }
}

/// Previous snapshot values for evaluating trends, deltas, and counter resets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetryHistory {
    pub previous_unsafe_shutdowns: Option<u64>,
    pub previous_media_errors: Option<u64>,
    pub previous_error_info_log_entries: Option<u64>,
    pub previous_temperature_c: Option<i32>,
    pub observation_window_minutes: Option<u32>,
    pub system_idle: Option<bool>,
}

/// Change detected between a previous snapshot and current reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CounterDelta {
    Increased(u64),
    Unchanged,
    ResetDetected { previous: u64, current: u64 },
    NoBaseline,
}

/// Attribution certainty for application-level disk write tracking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttributionKind {
    Direct,
    Estimated,
    Unattributed,
}

/// Raw per-application disk write measurement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppWriteSample {
    pub app_name: String,
    pub data_written_bytes: u64,
    pub measurement_period_minutes: u32,
    pub baseline_bytes_per_period: Option<u64>,
    pub attribution: AttributionKind,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub process_start_time: Option<String>,
    #[serde(default)]
    pub read_bytes: Option<u64>,
    #[serde(default)]
    pub sampling_interval_secs: Option<u32>,
    #[serde(default)]
    pub associated_drive: Option<String>,
    #[serde(default = "default_confidence_medium")]
    pub attribution_confidence: ConfidenceLevel,
    #[serde(default = "default_io_scope_logical")]
    pub io_scope: IoMeasurementScope,
}

fn default_confidence_medium() -> ConfidenceLevel {
    ConfidenceLevel::Medium
}

fn default_io_scope_logical() -> IoMeasurementScope {
    IoMeasurementScope::LogicalProcessIo
}

/// Human-friendly explanation of an application's disk write activity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppWriteExplanation {
    pub app_name: String,
    pub data_written_bytes: u64,
    pub data_written_display: String,
    pub measurement_period_minutes: u32,
    pub baseline_display: Option<String>,
    pub baseline_ratio: Option<f64>,
    pub is_unusual: bool,
    pub attribution: AttributionKind,
    pub attribution_label: String,
    pub pid: Option<u32>,
    pub process_start_time: Option<String>,
    pub read_bytes: Option<u64>,
    pub read_bytes_display: Option<String>,
    pub sampling_interval_secs: Option<u32>,
    #[serde(default)]
    pub write_rate_bytes_per_min: Option<u64>,
    #[serde(default)]
    pub write_rate_display: Option<String>,
    pub associated_drive: Option<String>,
    pub attribution_confidence: ConfidenceLevel,
    pub io_scope: IoMeasurementScope,
    pub io_scope_label: String,
    pub provenance: MeasurementProvenance,
    pub explanation: String,
    pub nand_write_note: String,
}

/// Summary of application-level write activity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppWritesSummary {
    pub apps: Vec<AppWriteExplanation>,
    pub total_attributed_bytes: u64,
    pub total_attributed_display: String,
    pub has_unusual_activity: bool,
    pub nand_amplification_explanation: String,
}

/// Five mascot states communicated in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CapybaraState {
    Happy,
    Sleeping,
    Curious,
    Worried,
    Urgent,
}

/// Reusable capybara explanation payload generated strictly from telemetry results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapybaraExplanation {
    pub state: CapybaraState,
    pub state_label: String,
    pub headline: String,
    pub message: String,
    pub reassurance: String,
}

/// Urgency level for prioritized user actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionUrgency {
    RightNow,
    WhenConvenient,
    KeepMonitoring,
}

/// Concrete action item for the dashboard's "What you should do" section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionItem {
    pub id: String,
    pub text: String,
    pub reason: String,
    pub urgency: ActionUrgency,
    pub related_metric_id: String,
}

/// Overall 5-second drive summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverallCondition {
    pub status_label: String,
    pub severity: Severity,
    pub diagnostic_context: DiagnosticContext,
    pub headline: String,
    pub summary: String,
    pub confidence_level: ConfidenceLevel,
}

/// Most important current concern surfaced on the dashboard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrimaryConcern {
    pub metric_id: String,
    pub title: String,
    pub explanation: String,
    pub severity: Severity,
    pub diagnostic_context: DiagnosticContext,
    pub action_required_now: bool,
}

/// Endurance overview card data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnduranceSummary {
    pub health_pct: Option<u8>,
    pub percentage_used: Option<u8>,
    pub total_written_gb: Option<u64>,
    #[serde(default)]
    pub total_written_gib: Option<u64>,
    pub total_written_display: String,
    pub total_read_gb: Option<u64>,
    #[serde(default)]
    pub total_read_gib: Option<u64>,
    pub total_read_display: String,
    pub rated_tbw_tb: Option<f64>,
    pub rated_tbw_display: String,
    pub endurance_note: String,
}

/// Comparison between physical disk delta and sum of accessible logical process I/O deltas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhysicalDiskIoDelta {
    pub drive_label: String,
    pub physical_read_bytes_delta: u64,
    pub physical_write_bytes_delta: u64,
    pub accessible_process_read_bytes_delta: u64,
    pub accessible_process_write_bytes_delta: u64,
    pub sampling_interval_secs: u32,
    pub terminated_processes_observed: usize,
    pub pid_reuses_detected: usize,
}

/// Collector health and hardware provenance details shown in Live Monitoring Diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveMonitoringDiagnostics {
    pub collector_status: String,
    pub last_successful_collection: Option<String>,
    pub ssd_detection_status: String,
    pub smart_access_status: String,
    pub process_monitoring_status: String,
    pub unsupported_metrics: Vec<String>,
    pub collection_errors: Vec<String>,
    pub measurement_source: String,
    pub last_update_time: String,
    pub is_live_hardware: bool,
    pub physical_disk_delta: Option<PhysicalDiskIoDelta>,
}

/// Complete analysis input bundle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DriveAnalysisInput {
    pub drive: DriveMetadata,
    pub telemetry: DriveTelemetry,
    pub specs: ManufacturerSpecs,
    pub history: TelemetryHistory,
    pub app_writes: Vec<AppWriteSample>,
    pub is_fixture_data: bool,
    #[serde(default)]
    pub diagnostics: Option<LiveMonitoringDiagnostics>,
}

/// Typed contract returned from the Rust engine to the React UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DriveIntelligenceReport {
    pub drive: DriveMetadata,
    pub overall_condition: OverallCondition,
    pub primary_concern: Option<PrimaryConcern>,
    pub action_plan: Vec<ActionItem>,
    pub app_writes: AppWritesSummary,
    pub endurance_summary: EnduranceSummary,
    pub capybara: CapybaraExplanation,
    pub metrics: Vec<MetricExplanation>,
    pub is_fixture_data: bool,
    pub data_source: DataSource,
    pub generated_at: String,
    pub diagnostics: LiveMonitoringDiagnostics,
}
