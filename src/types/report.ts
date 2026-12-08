export type DataSource =
  | "NvmeSmartLog"
  | "CrystalDiskInfoFixture"
  | "WindowsStorageCollector"
  | "OsProcessIoTelemetry"
  | "EstimatedHostTelemetry"
  | "CorruptedOrUnavailable";

export type ConfidenceLevel = "High" | "Medium" | "Low" | "Unknown";

export type Severity =
  | "Good"
  | "Notice"
  | "Attention"
  | "Warning"
  | "Critical"
  | "Unknown";

export type DiagnosticContext =
  | "NormalOperatingBehavior"
  | "UnusualButPotentiallyHarmless"
  | "HardwareReportedWarning"
  | "ConfirmedCriticalCondition"
  | "InsufficientInformation";

export type AttributionKind = "Direct" | "Estimated" | "Unattributed";

export type MeasurementProvenance =
  | "RealHardwareMeasurement"
  | "RealWindowsOsMeasurement"
  | "SimulatedFixtureValue"
  | "EstimatedValue"
  | "UnsupportedValue";

export type IoMeasurementScope =
  | "LogicalProcessIo"
  | "ConfirmedPhysicalDiskIo"
  | "SimulatedFixtureIo"
  | "UnattributedSystemIo";

export type CapybaraState =
  | "Happy"
  | "Sleeping"
  | "Curious"
  | "Worried"
  | "Urgent";

export type ActionUrgency =
  | "RightNow"
  | "WhenConvenient"
  | "KeepMonitoring";

export interface DriveMetadata {
  model: string;
  capacity_gb: number | null;
  interface: string;
  pcie_link: string | null;
  firmware: string | null;
  drive_letter: string | null;
}

export interface ThresholdInfo {
  label: string;
  value: string;
  source: string;
}

export type MetricValue =
  | { kind: "Integer"; data: number }
  | { kind: "Unsigned"; data: number }
  | { kind: "Float"; data: number }
  | { kind: "Percentage"; data: number }
  | { kind: "Text"; data: string };

export interface FivePartExplanation {
  summary: string;
  what_is_happening: string;
  what_it_means: string;
  is_it_concerning: string;
  what_user_should_do: string;
  action_required_now: boolean;
  action_now_summary: string;
}

export interface MetricExplanation {
  metric_id: string;
  technical_name: string;
  friendly_name: string;
  title: string;
  value: MetricValue | null;
  display_value: string;
  unit: string | null;
  severity: Severity;
  status_label: string;
  diagnostic_context: DiagnosticContext;
  explanation: FivePartExplanation;
  recommended_actions: string[];
  data_source: DataSource;
  confidence_level: ConfidenceLevel;
  provenance: MeasurementProvenance;
  manufacturer_threshold: ThresholdInfo | null;
  timestamp: string;
  supported: boolean;
}

export interface OverallCondition {
  status_label: string;
  severity: Severity;
  diagnostic_context: DiagnosticContext;
  headline: string;
  summary: string;
  confidence_level: ConfidenceLevel;
}

export interface PrimaryConcern {
  metric_id: string;
  title: string;
  explanation: string;
  severity: Severity;
  diagnostic_context: DiagnosticContext;
  action_required_now: boolean;
}

export interface ActionItem {
  id: string;
  text: string;
  reason: string;
  urgency: ActionUrgency;
  related_metric_id: string;
}

export interface AppWriteExplanation {
  app_name: string;
  data_written_bytes: number;
  data_written_display: string;
  measurement_period_minutes: number;
  baseline_display: string | null;
  baseline_ratio: number | null;
  is_unusual: boolean;
  attribution: AttributionKind;
  attribution_label: string;
  pid: number | null;
  process_start_time: string | null;
  read_bytes: number | null;
  read_bytes_display: string | null;
  sampling_interval_secs: number | null;
  write_rate_bytes_per_min?: number | null;
  write_rate_display?: string | null;
  associated_drive: string | null;
  attribution_confidence: ConfidenceLevel;
  io_scope: IoMeasurementScope;
  io_scope_label: string;
  provenance: MeasurementProvenance;
  explanation: string;
  nand_write_note: string;
}

export interface AppWritesSummary {
  apps: AppWriteExplanation[];
  total_attributed_bytes: number;
  total_attributed_display: string;
  has_unusual_activity: boolean;
  nand_amplification_explanation: string;
}

export interface EnduranceSummary {
  health_pct: number | null;
  percentage_used: number | null;
  total_written_gb: number | null;
  total_written_gib?: number | null;
  total_written_display: string;
  total_read_gb: number | null;
  total_read_gib?: number | null;
  total_read_display: string;
  rated_tbw_tb: number | null;
  rated_tbw_display: string;
  endurance_note: string;
}

export interface CapybaraExplanation {
  state: CapybaraState;
  state_label: string;
  headline: string;
  message: string;
  reassurance: string;
}

export interface PhysicalDiskIoDelta {
  drive_label: string;
  physical_read_bytes_delta: number;
  physical_write_bytes_delta: number;
  accessible_process_read_bytes_delta: number;
  accessible_process_write_bytes_delta: number;
  sampling_interval_secs: number;
  terminated_processes_observed: number;
  pid_reuses_detected: number;
}

export interface LiveMonitoringDiagnostics {
  collector_status: string;
  last_successful_collection: string | null;
  ssd_detection_status: string;
  smart_access_status: string;
  process_monitoring_status: string;
  unsupported_metrics: string[];
  collection_errors: string[];
  measurement_source: string;
  last_update_time: string;
  is_live_hardware: boolean;
  physical_disk_delta: PhysicalDiskIoDelta | null;
}

export interface DriveIntelligenceReport {
  drive: DriveMetadata;
  overall_condition: OverallCondition;
  primary_concern: PrimaryConcern | null;
  action_plan: ActionItem[];
  app_writes: AppWritesSummary;
  endurance_summary: EnduranceSummary;
  capybara: CapybaraExplanation;
  metrics: MetricExplanation[];
  is_fixture_data: boolean;
  data_source: DataSource;
  generated_at: string;
  diagnostics: LiveMonitoringDiagnostics;
}

export interface ScenarioOption {
  id: string;
  label: string;
  description: string;
  is_fixture: boolean;
}

export interface StoredHealthPoint {
  timestamp_unix: number;
  temperature_c: number | null;
  health_pct: number | null;
  total_writes_gb: number | null;
  unsafe_shutdowns: number | null;
  media_errors: number | null;
}

export interface StoredDailyWrite {
  day_utc: string;
  host_write_bytes_delta: number;
  physical_disk_write_bytes: number;
  attributed_process_write_bytes: number;
  unattributed_write_bytes: number;
  sample_count: number;
}

export interface StoredAlert {
  id: number;
  created_at_unix: number;
  metric_id: string;
  severity: string;
  title: string;
  message: string;
  acknowledged: boolean;
}

export interface HistoryPayload {
  health_points: StoredHealthPoint[];
  daily_writes: StoredDailyWrite[];
  alerts: StoredAlert[];
}

export interface ServiceRuntimeStatus {
  service_mode: string;
  running: boolean;
  uptime_secs: number;
  db_path: string;
  db_transactions_committed: number;
  db_pending_items: number;
  etw_status: string;
  etw_queue_depth: number;
  etw_queue_capacity: number;
  etw_dropped_events: number;
  polls_completed: number;
  last_poll_utc: string | null;
  last_error: string | null;
}
