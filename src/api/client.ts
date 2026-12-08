import type {
  DriveIntelligenceReport,
  HistoryPayload,
  ServiceRuntimeStatus,
} from "../types/report";

interface TauriInternals {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
}

export function isTauriDesktop(): boolean {
  return (
    typeof window !== "undefined" &&
    Boolean((window as unknown as { __TAURI_INTERNALS__?: TauriInternals }).__TAURI_INTERNALS__)
  );
}

async function tauriInvoke<T>(
  cmd: string,
  args?: Record<string, unknown>
): Promise<T> {
  const internals = (
    window as unknown as { __TAURI_INTERNALS__: TauriInternals }
  ).__TAURI_INTERNALS__;
  return internals.invoke<T>(cmd, args);
}

export async function fetchDriveReport(
  scenario: string
): Promise<DriveIntelligenceReport> {
  if (isTauriDesktop()) {
    return tauriInvoke<DriveIntelligenceReport>("fetch_report", { scenario });
  }
  const res = await fetch(
    `/api/report?scenario=${encodeURIComponent(scenario)}`
  );
  if (!res.ok) {
    const errBody = await res.json().catch(() => ({}));
    throw new Error(errBody.error || `Server returned ${res.status}`);
  }
  return (await res.json()) as DriveIntelligenceReport;
}

export async function fetchDriveHistory(): Promise<HistoryPayload | null> {
  if (isTauriDesktop()) {
    return tauriInvoke<HistoryPayload>("fetch_history");
  }
  const res = await fetch("/api/history");
  return res.ok ? ((await res.json()) as HistoryPayload) : null;
}

export async function fetchMonitoringStatus(): Promise<ServiceRuntimeStatus | null> {
  if (isTauriDesktop()) {
    return tauriInvoke<ServiceRuntimeStatus>("fetch_service_status");
  }
  const res = await fetch("/api/service-status");
  return res.ok ? ((await res.json()) as ServiceRuntimeStatus) : null;
}

export async function acknowledgeDriveAlert(alertId: number): Promise<boolean> {
  if (isTauriDesktop()) {
    return tauriInvoke<boolean>("acknowledge_alert", { alertId });
  }
  const res = await fetch("/api/alerts/ack", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ alert_id: alertId }),
  });
  if (!res.ok) return false;
  const data = (await res.json()) as { acknowledged?: boolean };
  return Boolean(data.acknowledged);
}

export async function getAutostartEnabled(): Promise<boolean> {
  if (!isTauriDesktop()) return false;
  return tauriInvoke<boolean>("get_autostart_enabled");
}

export async function setAutostartEnabled(enabled: boolean): Promise<boolean> {
  if (!isTauriDesktop()) return false;
  return tauriInvoke<boolean>("set_autostart_enabled", { enabled });
}

export async function minimizeWindowToTray(): Promise<void> {
  if (isTauriDesktop()) {
    await tauriInvoke<void>("minimize_to_tray");
  }
}

export async function sendDesktopAlertNotification(
  title: string,
  body: string
): Promise<void> {
  if (isTauriDesktop()) {
    try {
      await tauriInvoke<void>("plugin:notification|notify", {
        options: { title, body },
      });
    } catch {
      // Ignore if notification permission not granted
    }
    return;
  }
  if (typeof Notification !== "undefined" && Notification.permission === "granted") {
    new Notification(title, { body });
  }
}
