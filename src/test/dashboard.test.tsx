import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, expect, it, vi, afterEach } from "vitest";
import App from "../App";
import { CapybaraMascot } from "../components/CapybaraMascot";
import { Dashboard } from "../components/Dashboard";
import fixtureData from "../data/crystaldiskinfoFixture.json";
import type {
  CapybaraState,
  DriveIntelligenceReport,
} from "../types/report";

const fixtureReport = fixtureData as DriveIntelligenceReport;

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("SSD Guardian Dashboard & Capybara UI", () => {
  it("renders the CrystalDiskInfo HFS512GEJ9X125N fixture in plain English", () => {
    render(<Dashboard report={fixtureReport} reducedMotion={false} />);

    expect(screen.getByText("HFS512GEJ9X125N")).toBeInTheDocument();
    expect(
      screen.getAllByText(/Your SSD is running warm\./i).length
    ).toBeGreaterThan(0);
    expect(
      screen.getAllByText(/Your SSD is currently reporting 64°C\./i).length
    ).toBeGreaterThan(0);
    expect(
      screen.getByText(/Your SSD has written 86 TB\./i)
    ).toBeInTheDocument();
    expect(
      screen.getByText(/Your SSD has recorded 370 unsafe shutdowns\./i)
    ).toBeInTheDocument();
    expect(screen.getByText(/No media errors reported\./i)).toBeInTheDocument();
    expect(
      screen.getByText(/No critical hardware warnings reported\./i)
    ).toBeInTheDocument();
    expect(screen.getByText(/Endurance consumed: 11%/i)).toBeInTheDocument();
    expect(screen.getByText(/Health indicator: 89%/i)).toBeInTheDocument();
    expect(
      screen.getByText(
        /Docker has written 18 GB in the last 30 minutes\. This is higher than its usual activity\./i
      )
    ).toBeInTheDocument();
    expect(
      screen.getByText(/not necessarily identical to physical NAND flash writes/i)
    ).toBeInTheDocument();
  });

  it("keeps advanced technical diagnostics and live monitoring diagnostics collapsed until expanded", () => {
    render(<Dashboard report={fixtureReport} reducedMotion={false} />);

    const liveToggle = screen.getByRole("button", {
      name: /Live Monitoring Diagnostics/i,
    });
    expect(liveToggle).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(liveToggle);
    expect(liveToggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText(/Collector status:/i)).toBeInTheDocument();
    expect(screen.getByText(/Measurement source:/i)).toBeInTheDocument();
    expect(screen.getByText(/SMART access status:/i)).toBeInTheDocument();
    expect(screen.getByText(/Process monitoring status:/i)).toBeInTheDocument();

    const toggle = screen.getByRole("button", {
      name: /Advanced Technical Diagnostics/i,
    });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(
      screen.queryByText("(Composite Temperature)")
    ).not.toBeInTheDocument();

    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("(Composite Temperature)")).toBeInTheDocument();
    expect(
      screen.getAllByText(/Simulated fixture/i).length
    ).toBeGreaterThan(0);
    expect(
      screen.getAllByText(/Unknown \/ Not provided/i).length
    ).toBeGreaterThan(0);
  });

  it("never displays fabricated TBW ratings or lifespan countdowns on unknown specs", () => {
    const { container } = render(
      <Dashboard report={fixtureReport} reducedMotion={false} />
    );
    const text = container.textContent?.toLowerCase() ?? "";

    expect(text).toContain("not provided by drive/spec");
    expect(text).not.toContain("years remaining");
    expect(text).not.toContain("months remaining");
    expect(text).not.toContain("overheating");
    expect(text).not.toContain("300 tbw");
  });

  it.each<[CapybaraState, string]>([
    ["Happy", "Happy"],
    ["Sleeping", "Sleeping"],
    ["Curious", "Curious"],
    ["Worried", "Needs Attention"],
    ["Urgent", "Urgent"],
  ])("renders CapybaraMascot state %s cleanly", (state, label) => {
    render(
      <CapybaraMascot
        reducedMotion={true}
        capybara={{
          state,
          state_label: label,
          headline: `Headline for ${state}`,
          message: `Message for ${state}`,
          reassurance: "Calm guidance.",
        }}
      />
    );

    const card = screen.getByLabelText("SSD Guardian capybara companion");
    expect(card).toHaveAttribute("data-capybara-state", state);
    expect(card).toHaveClass("capybara-card--static");
    expect(screen.getByText(label)).toBeInTheDocument();
    expect(screen.getByText(`Headline for ${state}`)).toBeInTheDocument();
  });

  it("supports switching light/dark theme and reduced motion in App", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockRejectedValue(new Error("offline test"))
    );

    render(<App />);

    await waitFor(() => {
      expect(
        screen.getByText(/Viewing offline CrystalDiskInfo reference fixture/i)
      ).toBeInTheDocument();
    });

    const themeBtn = screen.getByRole("button", {
      name: /Switch to dark theme/i,
    });
    fireEvent.click(themeBtn);
    expect(document.documentElement.getAttribute("data-theme")).toBe("dark");

    const motionBtn = screen.getByRole("button", {
      name: /Motion:/i,
    });
    const before = motionBtn.getAttribute("aria-pressed");
    fireEvent.click(motionBtn);
    expect(motionBtn.getAttribute("aria-pressed")).toBe(
      before === "true" ? "false" : "true"
    );
  });

  it("renders historical trends, daily write totals, per-minute rates, alerts, and service status", () => {
    const onAck = vi.fn();
    render(
      <Dashboard
        report={fixtureReport}
        reducedMotion={false}
        onAckAlert={onAck}
        serviceStatus={{
          service_mode: "Background Daemon",
          running: true,
          uptime_secs: 120,
          db_path: "C:\\temp\\ssd_guardian.db",
          db_transactions_committed: 3,
          db_pending_items: 1,
          etw_status: "ETW Real-Time Kernel DiskIo Active",
          etw_queue_depth: 0,
          etw_queue_capacity: 8192,
          etw_dropped_events: 0,
          polls_completed: 24,
          last_poll_utc: "2026-12-08T11:20:00Z",
          last_error: null,
        }}
        history={{
          health_points: [
            {
              timestamp_unix: 1796700000,
              temperature_c: 58,
              health_pct: 89,
              total_writes_gb: 92376,
              unsafe_shutdowns: 370,
              media_errors: 0,
            },
            {
              timestamp_unix: 1796700060,
              temperature_c: 61,
              health_pct: 89,
              total_writes_gb: 92377,
              unsafe_shutdowns: 370,
              media_errors: 0,
            },
          ],
          daily_writes: [
            {
              day_utc: "2026-12-08",
              host_write_bytes_delta: 512000000,
              physical_disk_write_bytes: 0,
              attributed_process_write_bytes: 400000000,
              unattributed_write_bytes: 50000000,
              sample_count: 12,
            },
          ],
          alerts: [
            {
              id: 7,
              created_at_unix: 1796700060,
              metric_id: "temperature",
              severity: "Attention",
              title: "Warm SSD temperature",
              message: "61C recorded",
              acknowledged: false,
            },
          ],
        }}
      />
    );

    expect(screen.getByText("Service Running")).toBeInTheDocument();
    expect(screen.getByText(/Latest 61°C \(min 58°C \/ max 61°C/i)).toBeInTheDocument();
    expect(screen.getByText("2026-12-08")).toBeInTheDocument();
    expect(screen.getByText(/Rate: 600 MB\/min/i)).toBeInTheDocument();
    expect(screen.getByText("Warm SSD temperature")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Acknowledge/i }));
    expect(onAck).toHaveBeenCalledWith(7);
  });

  it("displays and dismisses first-run onboarding in App", async () => {
    const store = new Map<string, string>();
    vi.stubGlobal("localStorage", {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => {
        store.set(k, v);
      },
      removeItem: (k: string) => {
        store.delete(k);
      },
    });
    vi.stubGlobal(
      "fetch",
      vi.fn().mockRejectedValue(new Error("offline test"))
    );

    render(<App />);
    expect(screen.getByText("Welcome to SSD Guardian")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /Got it/i }));
    await waitFor(() => {
      expect(
        screen.queryByText("Welcome to SSD Guardian")
      ).not.toBeInTheDocument();
    });
    expect(store.get("ssd_guardian_onboarding_dismissed_v1")).toBe("true");
  });

  it("supports switching to live mode, manual refresh, and live updates", async () => {
    const liveReport: DriveIntelligenceReport = {
      ...fixtureReport,
      is_fixture_data: false,
      drive: {
        ...fixtureReport.drive,
        model: "LIVE-NVME-TEST",
      },
    };
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes("/api/scenarios")) {
        return new Response(
          JSON.stringify([
            { id: "crystaldiskinfo", label: "Fixture", description: "", is_fixture: true },
            { id: "live", label: "Live PC", description: "", is_fixture: false },
          ]),
          { status: 200 }
        );
      }
      if (url.includes("scenario=live")) {
        return new Response(JSON.stringify(liveReport), { status: 200 });
      }
      if (url.includes("/api/history")) {
        return new Response(
          JSON.stringify({ health_points: [], daily_writes: [], alerts: [] }),
          { status: 200 }
        );
      }
      if (url.includes("/api/service-status")) {
        return new Response(
          JSON.stringify({
            service_mode: "Background Daemon",
            running: true,
            uptime_secs: 12,
            db_path: "test.db",
            db_transactions_committed: 1,
            db_pending_items: 0,
            etw_status: "Active",
            etw_queue_depth: 0,
            etw_queue_capacity: 8192,
            etw_dropped_events: 0,
            polls_completed: 2,
            last_poll_utc: null,
            last_error: null,
          }),
          { status: 200 }
        );
      }
      return new Response(JSON.stringify(fixtureReport), { status: 200 });
    });
    vi.stubGlobal("fetch", fetchMock);

    render(<App />);
    const select = screen.getByLabelText(/Select drive telemetry source/i);
    fireEvent.change(select, { target: { value: "live" } });

    await waitFor(() => {
      expect(screen.getByText("LIVE-NVME-TEST")).toBeInTheDocument();
    });
    const refreshBtn = screen.getByRole("button", { name: /Refresh now/i });
    expect(refreshBtn).toBeInTheDocument();
    fireEvent.click(refreshBtn);
    await waitFor(() => {
      const liveCalls = fetchMock.mock.calls.filter(([u]) =>
        String(u).includes("scenario=live")
      );
      expect(liveCalls.length).toBeGreaterThanOrEqual(2);
    });
  });
});
