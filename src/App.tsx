import { useCallback, useEffect, useState } from "react";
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

function detectPreferredTheme(): "light" | "dark" {
  if (typeof window !== "undefined" && window.matchMedia) {
    return window.matchMedia("(prefers-color-scheme: dark)").matches
      ? "dark"
      : "light";
  }
  return "light";
}

function detectReducedMotion(): boolean {
  if (typeof window !== "undefined" && window.matchMedia) {
    return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  }
  return false;
}

export function App() {
  const [theme, setTheme] = useState<"light" | "dark">(detectPreferredTheme);
  const [reducedMotion, setReducedMotion] =
    useState<boolean>(detectReducedMotion);
  const [scenario, setScenario] = useState<string>("crystaldiskinfo");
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

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  useEffect(() => {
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
  }, []);

  const refreshHistoryAndService = useCallback(async () => {
    try {
      const [hRes, sRes] = await Promise.all([
        fetch("/api/history"),
        fetch("/api/service-status"),
      ]);
      if (hRes.ok) {
        setHistory((await hRes.json()) as HistoryPayload);
      }
      if (sRes.ok) {
        setServiceStatus((await sRes.json()) as ServiceRuntimeStatus);
      }
    } catch {
      // Standalone mode without local Rust HTTP bridge
    }
  }, []);

  useEffect(() => {
    let cancelled = false;

    async function loadReport() {
      setLoading(true);
      setErrorMsg(null);
      try {
        const res = await fetch(
          `/api/report?scenario=${encodeURIComponent(scenario)}`
        );
        if (!res.ok) {
          const errBody = await res.json().catch(() => ({}));
          throw new Error(errBody.error || `Server returned ${res.status}`);
        }
        const data = (await res.json()) as DriveIntelligenceReport;
        if (!cancelled) {
          setReport(data);
          setUsingFallback(false);
          if (!data.is_fixture_data) {
            void refreshHistoryAndService();
          } else {
            setHistory(null);
            void fetch("/api/service-status")
              .then((r) => (r.ok ? r.json() : null))
              .then((s) => {
                if (!cancelled && s) setServiceStatus(s as ServiceRuntimeStatus);
              })
              .catch(() => {});
          }
        }
      } catch (err) {
        if (!cancelled) {
          if (scenario === "crystaldiskinfo") {
            setReport(crystaldiskinfoFixture as DriveIntelligenceReport);
            setUsingFallback(true);
            setErrorMsg(null);
          } else {
            setErrorMsg(
              err instanceof Error
                ? `Rust API unavailable (${err.message}). Start ssd-guardian-server to inspect live or alternate scenarios.`
                : "Rust API unavailable."
            );
          }
        }
      } finally {
        if (!cancelled) {
          setLoading(false);
        }
      }
    }

    loadReport();
    return () => {
      cancelled = true;
    };
  }, [scenario, refreshHistoryAndService]);

  const handleAckAlert = useCallback(
    async (alertId: number) => {
      try {
        const res = await fetch("/api/alerts/ack", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ alert_id: alertId }),
        });
        if (res.ok) {
          await refreshHistoryAndService();
        }
      } catch {
        // Ignore in offline mode
      }
    },
    [refreshHistoryAndService]
  );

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
        </div>
      </header>

      {(report.is_fixture_data || usingFallback || errorMsg || loading) && (
        <div className="banner-notice" role="status">
          <span>
            {loading
              ? "Updating drive diagnostics..."
              : errorMsg
              ? errorMsg
              : report.is_fixture_data
              ? usingFallback
                ? "Viewing offline CrystalDiskInfo reference fixture (HFS512GEJ9X125N) — start the local Rust server for live Windows storage checks."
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
