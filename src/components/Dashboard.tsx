import React, { useState } from "react";
import type {
  ActionUrgency,
  DriveIntelligenceReport,
  HistoryPayload,
  MeasurementProvenance,
  MetricExplanation,
  ServiceRuntimeStatus,
  Severity,
} from "../types/report";
import { CapybaraMascot } from "./CapybaraMascot";

interface DashboardProps {
  report: DriveIntelligenceReport;
  reducedMotion: boolean;
  history?: HistoryPayload | null;
  serviceStatus?: ServiceRuntimeStatus | null;
  onAckAlert?: (alertId: number) => void;
}

const PROVENANCE_LABEL: Record<MeasurementProvenance, string> = {
  RealHardwareMeasurement: "Real hardware",
  RealWindowsOsMeasurement: "Real Windows OS",
  SimulatedFixtureValue: "Simulated fixture",
  EstimatedValue: "Estimated",
  UnsupportedValue: "Unsupported",
};

const SEVERITY_CLASS: Record<Severity, string> = {
  Good: "severity--good",
  Notice: "severity--notice",
  Attention: "severity--attention",
  Warning: "severity--warning",
  Critical: "severity--critical",
  Unknown: "severity--unknown",
};

const URGENCY_LABEL: Record<ActionUrgency, { text: string; cls: string }> = {
  RightNow: { text: "Do now", cls: "severity--critical" },
  WhenConvenient: { text: "When convenient", cls: "severity--attention" },
  KeepMonitoring: { text: "Keep monitoring", cls: "severity--notice" },
};

const QUICK_CHECK_IDS = [
  "unsafe_shutdowns",
  "media_errors",
  "critical_warning",
  "available_spare",
];

function findMetric(
  metrics: MetricExplanation[],
  id: string
): MetricExplanation | undefined {
  return metrics.find((m) => m.metric_id === id);
}

function formatBytesCompact(bytes: number): string {
  if (bytes >= 1_000_000_000_000) return `${(bytes / 1_000_000_000_000).toFixed(1)} TB`;
  if (bytes >= 1_000_000_000) return `${(bytes / 1_000_000_000).toFixed(1)} GB`;
  if (bytes >= 1_000_000) return `${(bytes / 1_000_000).toFixed(0)} MB`;
  if (bytes >= 1_000) return `${(bytes / 1_000).toFixed(0)} KB`;
  return `${bytes} B`;
}

export const Dashboard: React.FC<DashboardProps> = ({
  report,
  reducedMotion,
  history,
  serviceStatus,
  onAckAlert,
}) => {
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [showLiveDiagnostics, setShowLiveDiagnostics] = useState(false);

  const tempMetric = findMetric(report.metrics, "temperature");
  const healthMetric = findMetric(report.metrics, "ssd_health");
  const writesMetric = findMetric(report.metrics, "lifetime_writes");
  const quickChecks = QUICK_CHECK_IDS.map((id) =>
    findMetric(report.metrics, id)
  ).filter((m): m is MetricExplanation => Boolean(m));

  const maxAppBytes = Math.max(
    1,
    ...report.app_writes.apps.map((a) => a.data_written_bytes)
  );

  const pctUsed = report.endurance_summary.percentage_used;
  const healthPct = report.endurance_summary.health_pct;

  return (
    <main className="dashboard-stack">
      {/* 1. Overall Drive Condition + Capybara Companion */}
      <section className="hero-grid" aria-label="Overall drive condition">
        <article className="surface-card condition-card">
          <div>
            <div className="drive-meta-row">
              <span className="drive-chip">{report.drive.model}</span>
              {report.drive.capacity_gb !== null && (
                <span>{report.drive.capacity_gb} GB</span>
              )}
              <span>{report.drive.interface}</span>
              {report.drive.pcie_link && (
                <span>PCIe {report.drive.pcie_link}</span>
              )}
              {report.drive.drive_letter && (
                <span>Drive {report.drive.drive_letter}</span>
              )}
            </div>
          </div>

          <div>
            <span
              className={`severity-pill ${
                SEVERITY_CLASS[report.overall_condition.severity]
              }`}
            >
              {report.overall_condition.status_label}
            </span>
            <h2 className="condition-headline" style={{ marginTop: "0.55rem" }}>
              {report.overall_condition.headline}
            </h2>
            <p className="condition-summary" style={{ marginTop: "0.45rem" }}>
              {report.overall_condition.summary}
            </p>
          </div>

          <div className="drive-meta-row">
            {tempMetric && (
              <span className="meta-pill">
                Temp: <strong>{tempMetric.display_value}</strong> (
                {PROVENANCE_LABEL[tempMetric.provenance]})
              </span>
            )}
            {healthMetric && (
              <span className="meta-pill">
                Health: <strong>{healthMetric.display_value}</strong> (
                {PROVENANCE_LABEL[healthMetric.provenance]})
              </span>
            )}
            <span>
              Confidence: <strong>{report.overall_condition.confidence_level}</strong>
            </span>
            <span>·</span>
            <span>
              Source:{" "}
              <strong>
                {report.is_fixture_data
                  ? "CrystalDiskInfo Reference Fixture"
                  : report.data_source}
              </strong>
            </span>
          </div>
        </article>

        <CapybaraMascot
          capybara={report.capybara}
          reducedMotion={reducedMotion}
        />
      </section>

      {/* 2. Most Important Current Concern & 3. What You Should Do */}
      <section className="two-col-grid" aria-label="Primary concern and actions">
        <article
          className={`surface-card ${
            report.primary_concern?.severity === "Critical"
              ? "concern-card--critical"
              : report.primary_concern
              ? "concern-card--attention"
              : "concern-card--good"
          }`}
        >
          <div className="section-header">
            <h2 className="section-title">Most Important Current Concern</h2>
            {report.primary_concern && (
              <span
                className={`severity-pill ${
                  SEVERITY_CLASS[report.primary_concern.severity]
                }`}
              >
                {report.primary_concern.action_required_now
                  ? "Action needed now"
                  : "Check when idle"}
              </span>
            )}
          </div>

          {report.primary_concern ? (
            <>
              <h3 className="concern-headline">
                {report.primary_concern.title}
              </h3>
              <p className="concern-body">
                {report.primary_concern.explanation}
              </p>

              {tempMetric &&
                report.primary_concern.metric_id === "temperature" && (
                  <div className="five-q-mini">
                    <p>
                      <strong>What does it mean?</strong>{" "}
                      {tempMetric.explanation.what_it_means}
                    </p>
                    <p>
                      <strong>Is it concerning?</strong>{" "}
                      {tempMetric.explanation.is_it_concerning}
                    </p>
                    <p>
                      <strong>Right now:</strong>{" "}
                      {tempMetric.explanation.action_now_summary}
                    </p>
                  </div>
                )}
            </>
          ) : (
            <>
              <h3 className="concern-headline">No active concerns found.</h3>
              <p className="concern-body">
                Temperature, endurance, error counters, and hardware warnings
                are all in comfortable operating range.
              </p>
            </>
          )}
        </article>

        <article className="surface-card">
          <div className="section-header">
            <h2 className="section-title">What You Should Do</h2>
          </div>
          <ul className="action-list">
            {report.action_plan.map((item) => {
              const badge = URGENCY_LABEL[item.urgency];
              return (
                <li key={item.id} className="action-item">
                  <div>
                    <p className="action-text">{item.text}</p>
                    <p className="action-reason">Related to: {item.reason}</p>
                  </div>
                  <span className={`urgency-tag ${badge.cls}`}>
                    {badge.text}
                  </span>
                </li>
              );
            })}
          </ul>
        </article>
      </section>

      {/* 4. Application-Level Write Activity */}
      <section className="surface-card" aria-label="Application write activity">
        <div className="section-header">
          <h2 className="section-title">Application-Level Write Activity</h2>
          <span className="meta-pill">
            Total tracked: {report.app_writes.total_attributed_display}
          </span>
        </div>

        {report.app_writes.apps.length === 0 ? (
          <p className="concern-body">
            No significant application write activity was captured in this
            observation window.
          </p>
        ) : (
          <div className="app-writes-list">
            {report.app_writes.apps.map((app) => {
              const widthPct = Math.max(
                6,
                Math.round((app.data_written_bytes / maxAppBytes) * 100)
              );
              return (
                <div key={app.app_name} className="app-write-row">
                  <div className="app-write-top">
                    <span className="app-write-name">
                      {app.app_name}
                      {app.pid !== null && (
                        <span className="diag-tech"> (PID {app.pid})</span>
                      )}
                    </span>
                    <div className="app-write-badges">
                      <span className="meta-pill">
                        Write: {app.data_written_display} /{" "}
                        {app.sampling_interval_secs
                          ? `${app.sampling_interval_secs}s`
                          : `${app.measurement_period_minutes}m`}
                      </span>
                      {app.write_rate_display && (
                        <span className="meta-pill">
                          Rate: {app.write_rate_display}
                        </span>
                      )}
                      {app.read_bytes_display && (
                        <span className="meta-pill">
                          Read: {app.read_bytes_display}
                        </span>
                      )}
                      {app.baseline_display && (
                        <span className="meta-pill">
                          Usual: {app.baseline_display}
                        </span>
                      )}
                      <span className="meta-pill">
                        {PROVENANCE_LABEL[app.provenance]}
                      </span>
                      <span className="meta-pill">{app.io_scope_label}</span>
                      <span className="meta-pill">
                        Drive: {app.associated_drive ?? "Undetermined"}
                      </span>
                      <span className="meta-pill">
                        Confidence: {app.attribution_confidence}
                      </span>
                      {app.is_unusual && (
                        <span className="severity-pill severity--attention">
                          Higher than usual
                        </span>
                      )}
                    </div>
                  </div>
                  <div className="bar-track" aria-hidden="true">
                    <div
                      className={`bar-fill ${
                        app.is_unusual ? "bar-fill--unusual" : ""
                      }`}
                      style={{ width: `${widthPct}%` }}
                    />
                  </div>
                  <p className="check-card-summary">{app.explanation}</p>
                </div>
              );
            })}
          </div>
        )}

        <div className="nand-note">
          <strong>Why this matters:</strong>{" "}
          {report.app_writes.nand_amplification_explanation}
        </div>
      </section>

      {/* 5. Lifetime Endurance Consumption */}
      <section
        className="surface-card"
        aria-label="Lifetime endurance consumption"
      >
        <div className="section-header">
          <h2 className="section-title">Lifetime Endurance Consumption</h2>
          {healthMetric && (
            <span
              className={`severity-pill ${SEVERITY_CLASS[healthMetric.severity]}`}
            >
              {healthMetric.title}
            </span>
          )}
        </div>

        {pctUsed !== null && healthPct !== null ? (
          <>
            <div
              style={{
                display: "flex",
                justifyContent: "space-between",
                fontSize: "0.9rem",
                fontWeight: 600,
              }}
            >
              <span>Endurance consumed: {pctUsed}%</span>
              <span>Health indicator: {healthPct}%</span>
            </div>
            <div
              className="bar-track"
              role="progressbar"
              aria-valuenow={pctUsed}
              aria-valuemin={0}
              aria-valuemax={100}
              aria-label="SSD endurance consumed percentage"
            >
              <div
                className="bar-fill bar-fill--good"
                style={{ width: `${Math.min(100, Math.max(2, pctUsed))}%` }}
              />
            </div>
          </>
        ) : (
          <p className="concern-body">
            Endurance percentage was not reported by this drive.
          </p>
        )}

        <p className="concern-body" style={{ marginTop: "0.5rem" }}>
          {report.endurance_summary.endurance_note}
        </p>

        <div className="endurance-stats">
          <div className="stat-box">
            <p className="stat-label">Lifetime Written</p>
            <p className="stat-val">
              {report.endurance_summary.total_written_display}
            </p>
          </div>
          <div className="stat-box">
            <p className="stat-label">Lifetime Read</p>
            <p className="stat-val">
              {report.endurance_summary.total_read_display}
            </p>
          </div>
          <div className="stat-box">
            <p className="stat-label">Manufacturer Rated TBW</p>
            <p className="stat-val">
              {report.endurance_summary.rated_tbw_display}
            </p>
          </div>
        </div>

        {writesMetric && (
          <div className="nand-note">
            <strong>{writesMetric.title}</strong>{" "}
            {writesMetric.explanation.summary}
          </div>
        )}
      </section>

      {/* Historical Trends, Daily Write Totals & Latest Alerts */}
      <section className="two-col-grid" aria-label="Historical trends and alerts">
        <article className="surface-card">
          <div className="section-header">
            <h2 className="section-title">Historical Trends &amp; Daily Writes</h2>
            <span className="meta-pill">
              {history && history.health_points.length > 0
                ? `${history.health_points.length} SQLite samples`
                : "SQLite WAL History"}
            </span>
          </div>

          {history && history.health_points.length > 0 ? (
            <>
              <div className="five-q-mini" style={{ marginBottom: "0.75rem" }}>
                <p>
                  <strong>Temperature Trend:</strong>{" "}
                  {(() => {
                    const temps = history.health_points
                      .map((p) => p.temperature_c)
                      .filter((v): v is number => v !== null);
                    if (temps.length === 0) return "No temperature history yet.";
                    const minT = Math.min(...temps);
                    const maxT = Math.max(...temps);
                    const latestT = temps[temps.length - 1];
                    return `Latest ${latestT}°C (min ${minT}°C / max ${maxT}°C across ${temps.length} readings)`;
                  })()}
                </p>
                <svg
                  viewBox="0 0 280 48"
                  width="100%"
                  height="48"
                  role="img"
                  aria-label="SSD temperature history sparkline"
                >
                  {(() => {
                    const pts = history.health_points
                      .map((p) => p.temperature_c)
                      .filter((v): v is number => v !== null);
                    if (pts.length < 2) return null;
                    const min = Math.min(...pts) - 2;
                    const max = Math.max(...pts) + 2;
                    const span = Math.max(1, max - min);
                    const coords = pts
                      .map((v, idx) => {
                        const x = (idx / (pts.length - 1)) * 276 + 2;
                        const y = 44 - ((v - min) / span) * 40;
                        return `${x.toFixed(1)},${y.toFixed(1)}`;
                      })
                      .join(" ");
                    return (
                      <polyline
                        fill="none"
                        stroke="var(--accent-info)"
                        strokeWidth="2.5"
                        points={coords}
                      />
                    );
                  })()}
                </svg>
              </div>

              {history.daily_writes.length > 0 && (
                <ul className="action-list">
                  {history.daily_writes.slice(-5).map((d) => (
                    <li key={d.day_utc} className="action-item">
                      <div>
                        <p className="action-text">{d.day_utc}</p>
                        <p className="action-reason">
                          Host delta: {formatBytesCompact(d.host_write_bytes_delta)} · App logical:{" "}
                          {formatBytesCompact(d.attributed_process_write_bytes)} · Unattributed:{" "}
                          {formatBytesCompact(d.unattributed_write_bytes)}
                        </p>
                      </div>
                      <span className="meta-pill">{d.sample_count} samples</span>
                    </li>
                  ))}
                </ul>
              )}
            </>
          ) : (
            <p className="concern-body">
              No persisted SQLite history loaded for this view yet. Run{" "}
              <code>ssd-guardian-service</code> or select <strong>This PC</strong> to record
              batched temperature and daily write trends.
            </p>
          )}
        </article>

        <article className="surface-card">
          <div className="section-header">
            <h2 className="section-title">Latest Alerts &amp; Service Status</h2>
            {serviceStatus && (
              <span
                className={`severity-pill ${
                  serviceStatus.running ? "severity--good" : "severity--notice"
                }`}
              >
                {serviceStatus.running ? "Service Running" : "Service Offline"}
              </span>
            )}
          </div>

          {serviceStatus && (
            <div className="five-q-mini" style={{ marginBottom: "0.75rem" }}>
              <p>
                <strong>Mode:</strong> {serviceStatus.service_mode}
              </p>
              <p>
                <strong>ETW Collector:</strong> {serviceStatus.etw_status}
              </p>
              <p>
                <strong>SQLite WAL:</strong> {serviceStatus.db_transactions_committed} committed tx (
                {serviceStatus.db_pending_items} buffered)
              </p>
            </div>
          )}

          {history && history.alerts.length > 0 ? (
            <ul className="action-list">
              {history.alerts.slice(0, 5).map((a) => (
                <li key={a.id} className="action-item">
                  <div>
                    <p className="action-text">{a.title}</p>
                    <p className="action-reason">{a.message}</p>
                  </div>
                  {a.acknowledged ? (
                    <span className="meta-pill">Acknowledged</span>
                  ) : (
                    onAckAlert && (
                      <button
                        type="button"
                        className="control-btn"
                        onClick={() => onAckAlert(a.id)}
                      >
                        Acknowledge
                      </button>
                    )
                  )}
                </li>
              ))}
            </ul>
          ) : (
            <p className="concern-body">No persisted warnings or alerts recorded.</p>
          )}
        </article>
      </section>

      {/* Key Health Checks */}
      <section className="surface-card" aria-label="Core hardware checks">
        <div className="section-header">
          <h2 className="section-title">Key Safety &amp; Integrity Checks</h2>
        </div>
        <div className="checks-grid">
          {quickChecks.map((m) => (
            <article key={m.metric_id} className="check-card">
              <div className="check-card-head">
                <h3 className="check-card-title">{m.title}</h3>
                <span className={`severity-pill ${SEVERITY_CLASS[m.severity]}`}>
                  {m.status_label}
                </span>
              </div>
              <p className="check-card-summary">{m.explanation.summary}</p>
            </article>
          ))}
        </div>
      </section>

      {/* 6. Live Monitoring Diagnostics & Expandable Technical Metrics */}
      <section className="surface-card" aria-label="Live monitoring diagnostics">
        <button
          type="button"
          className="disclosure-btn"
          aria-expanded={showLiveDiagnostics}
          onClick={() => setShowLiveDiagnostics((prev) => !prev)}
        >
          <span>
            Live Monitoring Diagnostics ({report.diagnostics.is_live_hardware ? "Live Hardware" : "Fixture / Simulated"})
          </span>
          <span>{showLiveDiagnostics ? "Hide diagnostics" : "Show diagnostics"}</span>
        </button>

        {showLiveDiagnostics && (
          <div className="diagnostics-list">
            <div className="diag-item">
              <div className="five-q-mini">
                <p>
                  <strong>Collector status:</strong> {report.diagnostics.collector_status}
                </p>
                <p>
                  <strong>Measurement source:</strong> {report.diagnostics.measurement_source}
                </p>
                <p>
                  <strong>Last successful collection:</strong>{" "}
                  {report.diagnostics.last_successful_collection ?? "None"}
                </p>
                <p>
                  <strong>Last update time:</strong> {report.diagnostics.last_update_time}
                </p>
                <p>
                  <strong>SSD detection status:</strong> {report.diagnostics.ssd_detection_status}
                </p>
                <p>
                  <strong>SMART access status:</strong> {report.diagnostics.smart_access_status}
                </p>
                <p>
                  <strong>Process monitoring status:</strong>{" "}
                  {report.diagnostics.process_monitoring_status}
                </p>
                <p>
                  <strong>Unsupported metrics:</strong>{" "}
                  {report.diagnostics.unsupported_metrics.length > 0
                    ? report.diagnostics.unsupported_metrics.join("; ")
                    : "None"}
                </p>
                <p>
                  <strong>Collection errors:</strong>{" "}
                  {report.diagnostics.collection_errors.length > 0
                    ? report.diagnostics.collection_errors.join("; ")
                    : "None"}
                </p>
                {report.diagnostics.physical_disk_delta && (
                  <p>
                    <strong>Physical vs. logical I/O window ({report.diagnostics.physical_disk_delta.sampling_interval_secs}s):</strong>{" "}
                    Physical disk {report.diagnostics.physical_disk_delta.drive_label} wrote{" "}
                    {report.diagnostics.physical_disk_delta.physical_write_bytes_delta.toLocaleString()} bytes; accessible process logical writes totaled{" "}
                    {report.diagnostics.physical_disk_delta.accessible_process_write_bytes_delta.toLocaleString()} bytes.
                  </p>
                )}
              </div>
            </div>
          </div>
        )}
      </section>

      <section className="surface-card" aria-label="Advanced diagnostics">
        <button
          type="button"
          className="disclosure-btn"
          aria-expanded={showAdvanced}
          onClick={() => setShowAdvanced((prev) => !prev)}
        >
          <span>
            Advanced Technical Diagnostics ({report.metrics.length} metrics)
          </span>
          <span>{showAdvanced ? "Hide details" : "Show details"}</span>
        </button>

        {showAdvanced && (
          <div className="diagnostics-list">
            {report.metrics.map((m) => (
              <article key={m.metric_id} className="diag-item">
                <div className="diag-top">
                  <div>
                    <strong>{m.friendly_name}</strong>{" "}
                    <span className="diag-tech">({m.technical_name})</span>
                  </div>
                  <div style={{ display: "flex", gap: "0.5rem", alignItems: "center", flexWrap: "wrap" }}>
                    <span className="meta-pill">{PROVENANCE_LABEL[m.provenance]}</span>
                    <span className="meta-pill">{m.display_value}</span>
                    <span
                      className={`severity-pill ${SEVERITY_CLASS[m.severity]}`}
                    >
                      {m.status_label}
                    </span>
                  </div>
                </div>

                <div className="five-q-mini">
                  <p>
                    <strong>1. What is happening:</strong>{" "}
                    {m.explanation.what_is_happening}
                  </p>
                  <p>
                    <strong>2. What it means:</strong>{" "}
                    {m.explanation.what_it_means}
                  </p>
                  <p>
                    <strong>3. Is it concerning:</strong>{" "}
                    {m.explanation.is_it_concerning}
                  </p>
                  <p>
                    <strong>4. What to do:</strong>{" "}
                    {m.explanation.what_user_should_do}
                  </p>
                  <p>
                    <strong>5. Right now:</strong>{" "}
                    {m.explanation.action_now_summary}
                  </p>
                </div>

                <div className="diag-meta">
                  <span>Supported: {m.supported ? "Yes" : "No"}</span>
                  <span>Provenance: {PROVENANCE_LABEL[m.provenance]}</span>
                  <span>Source: {m.data_source}</span>
                  <span>Confidence: {m.confidence_level}</span>
                  <span>
                    Threshold:{" "}
                    {m.manufacturer_threshold
                      ? `${m.manufacturer_threshold.value} (${m.manufacturer_threshold.source})`
                      : "Unknown / Not provided"}
                  </span>
                  <span>Context: {m.diagnostic_context}</span>
                </div>
              </article>
            ))}
          </div>
        )}
      </section>
    </main>
  );
};
