import { useCallback, useEffect, useRef, useState } from "react";
import {
  acknowledgeDriveAlert,
  fetchDriveHistory,
  fetchDriveReport,
  fetchMonitoringStatus,
  getAutostartEnabled,
  isTauriDesktop,
  minimizeWindowToTray,
  sendDesktopAlertNotification,
  setAutostartEnabled,
} from "./api/client";
import { Dashboard } from "./components/Dashboard";
import crystaldiskinfoFixture from "./data/crystaldiskinfoFixture.json";
import type {
  DriveIntelligenceReport,
  HistoryPayload,
  ScenarioOption,
  ServiceRuntimeStatus,
} from "./types/report";

const DEFAULT_SCENARIOS: ScenarioOption[] = [
  {
    id: "crystaldiskinfo",
    label: "HFS512GEJ9X125N (Reference Fixture)",
    description:
      "CrystalDiskInfo test fixture: 89% health, 64°C warm, 86 TB written, 370 unsafe shutdowns.",
    is_fixture: true,
  },
  {
    id: "live",
    label: "This PC (Live Hardware & Service IPC)",
    description:
      "Reads real NVMe SMART Log 02h via Windows service IPC or local IOCTL collector.",
    is_fixture: false,
  },
  {
    id: "idle",
    label: "Quiet Cool Idle (Fixture)",
    description: "Healthy drive resting at 38°C.",
    is_fixture: true,
  },
  {
    id: "curious",
    label: "Elevated App Writes (Fixture)",
    description: "Healthy drive with Docker writing 18 GB in 30 minutes.",
    is_fixture: true,
  },
  {
    id: "urgent",
    label: "Critical Warning (Fixture)",
    description: "Simulated hardware critical warning and media errors.",
    is_fixture: true,
  },
];

const ONBOARDING_STORAGE_KEY = "ssd_guardian_onboarding_dismissed_v1";

function detectPreferredTheme(): "light" | "dark" {
  if (typeof window !== "undefined") {
    const param = new URLSearchParams(window.location.search).get("theme");
    if (param === "dark" || param === "light") {
      return param;
    }
    if (window.matchMedia) {
      return window.matchMedia("(prefers-color-scheme: dark)").matches
        ? "dark"
        : "light";
    }
  }
  return "light";
}

function detectInitialScenario(inDesktop: boolean): string {
  if (typeof window !== "undefined") {
    const param = new URLSearchParams(window.location.search).get("scenario");
    if (param) return param;
  }
  return inDesktop ? "live" : "crystaldiskinfo";
}

function detectReducedMotion(): boolean {
  if (typeof window !== "undefined" && window.matchMedia) {
    return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  }
  return false;
}

export function App() {
  const inDesktop = isTauriDesktop();
  const [theme, setTheme] = useState<"light" | "dark">(detectPreferredTheme);
  const [reducedMotion, setReducedMotion] =
    useState<boolean>(detectReducedMotion);
  const [scenario, setScenario] = useState<string>(() =>
    detectInitialScenario(inDesktop)
  );
  const [scenarios, setScenarios] =
    useState<ScenarioOption[]>(DEFAULT_SCENARIOS);
  const [report, setReport] = useState<DriveIntelligenceReport>(
    crystaldiskinfoFixture as DriveIntelligenceReport
  );
  const [history, setHistory] = useState<HistoryPayload | null>(null);
  const [serviceStatus, setServiceStatus] =
    useState<ServiceRuntimeStatus | null>(null);
  const [usingFallback, setUsingFallback] = useState<boolean>(false);
  const [loading, setLoading] = useState<boolean>(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [autostart, setAutostart] = useState<boolean>(false);
  const [showOnboarding, setShowOnboarding] = useState<boolean>(() => {
    try {
      if (
        typeof window !== "undefined" &&
        new URLSearchParams(window.location.search).get("onboarding") === "0"
      ) {
        return false;
      }
      return localStorage.getItem(ONBOARDING_STORAGE_KEY) !== "true";
    } catch {
      return true;
    }
  });
  const lastNotifiedSeverityRef = useRef<string | null>(null);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  useEffect(() => {
    if (inDesktop) {
      void getAutostartEnabled().then(setAutostart);
      return;
    }
    let active = true;
    fetch("/api/scenarios")
      .then((res) => (res.ok ? res.json() : Promise.reject()))
      .then((list: ScenarioOption[]) => {
        if (active && Array.isArray(list) && list.length > 0) {
          setScenarios(list);
        }
      })
      .catch(() => {
        // Keep default list in standalone fixture preview
      });
    return () => {
      active = false;
    };
  }, [inDesktop]);

  const refreshHistoryAndService = useCallback(async () => {
    try {
      const [hData, sData] = await Promise.all([
        fetchDriveHistory(),
        fetchMonitoringStatus(),
      ]);
      if (hData) setHistory(hData);
      if (sData) setServiceStatus(sData);
    } catch {
      // Standalone mode without local Rust backend
    }
  }, []);

  const fetchLiveAndStatus = useCallback(
    async (
      targetScenario: string,
      options?: { silent?: boolean; isCancelled?: () => boolean }
    ) => {
      const silent = options?.silent ?? false;
      const isCancelled = options?.isCancelled ?? (() => false);
      if (!silent) {
        setLoading(true);
      }
      setErrorMsg(null);
      try {
        const data = await fetchDriveReport(targetScenario);
        if (isCancelled()) return;
        setReport(data);
        setUsingFallback(false);

        const sev = data.overall_condition.severity;
        if (
          !data.is_fixture_data &&
          (sev === "Warning" || sev === "Critical") &&
          lastNotifiedSeverityRef.current !== sev
        ) {
          lastNotifiedSeverityRef.current = sev;
          void sendDesktopAlertNotification(
            `SSD Guardian: ${data.overall_condition.status_label}`,
            data.primary_concern?.title ?? data.overall_condition.headline
          );
        }

        if (!data.is_fixture_data) {
          void refreshHistoryAndService();
        } else {
          setHistory(null);
          void fetchMonitoringStatus()
            .then((s) => {
              if (!isCancelled() && s) setServiceStatus(s);
            })
            .catch(() => {});
        }
      } catch (err) {
        if (isCancelled()) return;
        if (targetScenario === "crystaldiskinfo") {
          setReport(crystaldiskinfoFixture as DriveIntelligenceReport);
          setUsingFallback(true);
          setErrorMsg(null);
        } else {
          setErrorMsg(
            err instanceof Error
              ? `Live backend unavailable (${err.message}). Start ssd-guardian-service or ssd-guardian-server to inspect live hardware.`
              : "Live backend unavailable."
          );
        }
      } finally {
        if (!silent && !isCancelled()) {
          setLoading(false);
        }
      }
    },
    [refreshHistoryAndService]
  );

  useEffect(() => {
    let cancelled = false;
    const isCancelled = () => cancelled;

    void fetchLiveAndStatus(scenario, { silent: false, isCancelled });

    if (scenario !== "live") {
      return () => {
        cancelled = true;
      };
    }

    // Fast post-startup sync so desktop UI picks up background service once Poll #1 finishes,
    // followed by 5-second silent live polling matching MonitorConfig.poll_interval_secs.
    const warmupTimer = window.setTimeout(() => {
      if (!cancelled) {
        void fetchLiveAndStatus("live", { silent: true, isCancelled });
      }
    }, 1800);

    const pollInterval = window.setInterval(() => {
      if (!cancelled) {
        void fetchLiveAndStatus("live", { silent: true, isCancelled });
      }
    }, 5000);

    return () => {
      cancelled = true;
      window.clearTimeout(warmupTimer);
      window.clearInterval(pollInterval);
    };
  }, [scenario, fetchLiveAndStatus]);

  const handleAckAlert = useCallback(
    async (alertId: number) => {
      try {
        const ok = await acknowledgeDriveAlert(alertId);
        if (ok) {
          await refreshHistoryAndService();
        }
      } catch {
        // Ignore in offline mode
      }
    },
    [refreshHistoryAndService]
  );

  const handleToggleAutostart = async () => {
    try {
      const next = await setAutostartEnabled(!autostart);
      setAutostart(next);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "Failed to update startup setting");
    }
  };

  const dismissOnboarding = () => {
    setShowOnboarding(false);
    try {
      localStorage.setItem(ONBOARDING_STORAGE_KEY, "true");
    } catch {
      // Ignore storage failures
    }
  };

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="brand">
          <div className="brand-mark" aria-hidden="true">
            SSD
          </div>
          <div>
            <h1 className="brand-title">SSD Guardian</h1>
            <p className="brand-subtitle">
              Clear drive intelligence without SMART jargon
            </p>
          </div>
        </div>

        <div className="topbar-controls">
          <label htmlFor="scenario-select" className="brand-subtitle">
            Source:
          </label>
          <select
            id="scenario-select"
            className="control-select"
            value={scenario}
            onChange={(e) => setScenario(e.target.value)}
            aria-label="Select drive telemetry source or fixture scenario"
          >
            {scenarios.map((s) => (
              <option key={s.id} value={s.id}>
                {s.label}
              </option>
            ))}
          </select>

          {scenario === "live" && (
            <button
              type="button"
              className="control-btn"
              onClick={() => void fetchLiveAndStatus("live", { silent: false })}
              disabled={loading}
            >
              {loading ? "Refreshing..." : "Refresh now"}
            </button>
          )}

          <button
            type="button"
            className="control-btn"
            onClick={() =>
              setTheme((prev) => (prev === "light" ? "dark" : "light"))
            }
            aria-label={`Switch to ${
              theme === "light" ? "dark" : "light"
            } theme`}
          >
            {theme === "light" ? "Dark theme" : "Light theme"}
          </button>

          <button
            type="button"
            className="control-btn"
            aria-pressed={reducedMotion}
            onClick={() => setReducedMotion((prev) => !prev)}
          >
            {reducedMotion ? "Motion: Reduced" : "Motion: Standard"}
          </button>

          {inDesktop && (
            <>
              <button
                type="button"
                className="control-btn"
                aria-pressed={autostart}
                onClick={handleToggleAutostart}
              >
                {autostart ? "Start with Windows: On" : "Start with Windows: Off"}
              </button>
              <button
                type="button"
                className="control-btn"
                onClick={() => void minimizeWindowToTray()}
              >
                Minimize to tray
              </button>
            </>
          )}
        </div>
      </header>

      {showOnboarding && (
        <section
          className="surface-card"
          aria-label="Welcome to SSD Guardian"
          style={{ marginBottom: "1rem" }}
        >
          <div className="section-header">
            <h2 className="section-title">Welcome to SSD Guardian</h2>
            <button
              type="button"
              className="control-btn"
              onClick={dismissOnboarding}
            >
              Got it
            </button>
          </div>
          <p className="concern-body" style={{ marginBottom: "0.45rem" }}>
            SSD Guardian translates hardware telemetry into plain English: your
            drive condition, any item worth watching, concrete next steps, and
            which apps write the most data.
          </p>
          <p className="action-reason" style={{ margin: 0 }}>
            {inDesktop
              ? "Closing this window minimizes SSD Guardian to the system tray while background monitoring continues over firewall-free Named Pipe IPC."
              : "Switch Source to This PC (Live Hardware & Service IPC) to inspect your actual SSD instead of the CrystalDiskInfo reference fixture."}
          </p>
        </section>
      )}

      {(report.is_fixture_data || usingFallback || errorMsg || loading) && (
        <div className="banner-notice" role="status">
          <span>
            {loading
              ? "Updating drive diagnostics..."
              : errorMsg
              ? errorMsg
              : report.is_fixture_data
              ? usingFallback
                ? "Viewing offline CrystalDiskInfo reference fixture (HFS512GEJ9X125N) — start the local Rust service for live Windows storage checks."
                : "Viewing test fixture / scenario preset (not live production telemetry)."
              : "Connected to live local Windows storage telemetry."}
          </span>
        </div>
      )}

      <Dashboard
        report={report}
        reducedMotion={reducedMotion}
        history={history}
        serviceStatus={serviceStatus}
        onAckAlert={handleAckAlert}
      />
    </div>
  );
}

export default App;
