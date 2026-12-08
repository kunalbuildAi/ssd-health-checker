<div align="center">
  <img src="assets/hero-banner.svg" alt="SSD Guardian — Human-Friendly NVMe &amp; SSD Health Intelligence" width="100%" />

  <br />
  <br />

  [![Latest Release](https://img.shields.io/github/v/release/kunalbuildAi/ssd-health-checker?style=for-the-badge&color=1f6e43&label=Download%20Release)](https://github.com/kunalbuildAi/ssd-health-checker/releases/latest)
  [![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-225c8a?style=for-the-badge&logo=windows)](https://github.com/kunalbuildAi/ssd-health-checker/releases/latest)
  [![Built With Rust](https://img.shields.io/badge/Core-Rust%20%2B%20Tauri%20v2-a33b14?style=for-the-badge&logo=rust)](Cargo.toml)
  [![SQLite WAL](https://img.shields.io/badge/History-SQLite%20WAL-4a5568?style=for-the-badge&logo=sqlite)](crates/ssd-guardian-storage/src/store.rs)
  [![Tests](https://img.shields.io/badge/Tests-21%20Rust%20%2B%2011%20UI%20Passing-1f6e43?style=for-the-badge)](#verification--test-suite)

  <p>
    <strong>Your SSD shouldn't speak hexadecimal.</strong><br />
    Meet the calm pixel-art capybara that reads real NVMe SMART telemetry and tells you what matters in 5 seconds — 100% locally, with zero cloud calls and zero fabricated lifespan countdowns.
  </p>

  <p>
    <a href="https://github.com/kunalbuildAi/ssd-health-checker/releases/latest"><strong>⬇️ Download Windows Installer (.exe)</strong></a> ·
    <a href="#why-ssd-guardian">Why SSD Guardian</a> ·
    <a href="#meet-the-capybara-companion">Mascot States</a> ·
    <a href="#real-hardware-validation">Hardware Benchmarks</a> ·
    <a href="#architecture">Architecture</a>
  </p>
</div>

---

## Screenshots — Real Hardware & Plain-English Clarity

<table>
  <tr>
    <td width="50%" align="center">
      <strong>Dark Theme — Live NVMe Hardware (<code>HFS512GEJ9X125N</code>)</strong><br /><br />
      <img src="assets/dashboard-dark.png" alt="SSD Guardian Dark Theme showing live NVMe SMART hardware telemetry" />
    </td>
    <td width="50%" align="center">
      <strong>Light Theme — CrystalDiskInfo Reference Fixture</strong><br /><br />
      <img src="assets/dashboard-light.png" alt="SSD Guardian Light Theme showing plain-English SSD health and action plan" />
    </td>
  </tr>
</table>

---

## Why SSD Guardian?

Traditional SMART tools hand ordinary users a wall of raw hex tables (`Percentage Used: 11`, `Unsafe Shutdowns: 370`, `Data Units Written: 180,421,193`) and leave them guessing whether their drive is dying tonight.

**SSD Guardian flips the experience around:**

1. **5-Second Hierarchy:** Overall drive condition → primary concern → concrete actions → app write activity → lifetime endurance → expandable raw diagnostics.
2. **5 Questions Answered for Every Metric:**
   - *What is happening?*
   - *What does it mean?*
   - *Is it concerning?*
   - *What should you do?*
   - *Do you need to do anything right now?*
3. **Radical Technical Honesty (Zero Fabrication):**
   - Never guesses a TBW rating when the drive/datasheet does not provide one.
   - Never treats missing or `0 K` unimplemented temperature sensors as `0°C` or `0`.
   - Never turns `Percentage Used` into a fake *"X months left"* countdown.
   - Never claims logical process I/O (`GetProcessIoCounters`) proves physical NAND flash writes.
4. **Drive-Specific Thermal Context:** Reads real `WCTEMP` and `CCTEMP` thresholds directly from `NVMe Identify Controller` (`CNS = 0x01`) rather than yelling *"overheating!"* at `60–64°C`.

---

## Meet the Capybara Companion

<div align="center">
  <img src="assets/capybara-states.svg" alt="Five pixel-art capybara states: Happy, Sleeping, Curious, Needs Attention, Urgent" width="100%" />
</div>

Every mascot state and message is generated directly from live Rust telemetry analysis — calm, reassuring, and respectful of `prefers-reduced-motion`:

| State | Triggered By Real Telemetry | Tone |
|---|---|---|
| **Happy** | Healthy endurance, normal temperature, zero media/warning errors | Reassuring & clear |
| **Sleeping** | Cool idle (`≤ 42°C`) and minimal background disk writes | Quiet, nothing to do |
| **Curious** | Elevated application write burst vs. historical baseline | Informative, non-alarming |
| **Needs Attention** | Warm temperature (check at idle), aging endurance, or increasing unsafe shutdowns | Actionable checklist |
| **Urgent** | Non-zero NVMe `Critical Warning` register or increasing `Media Errors` | Prompt backup guidance |

---

## Real Hardware Validation

Validated directly against a physical **SK hynix `HFS512GEJ9X125N` (512.1 GB NVMe PCIe 4.0 x4)** using documented Win32 `IOCTL_STORAGE_QUERY_PROPERTY` (`StorageAdapterProtocolSpecificProperty`) without requiring admin elevation for SMART reads:

| Metric | CrystalDiskInfo Reference | SSD Guardian (`NVMe Log 02h` / `Identify`) | Unit / Spec Verification |
|---|---|---|---|
| **Health / Used** | `89%` / `11%` | `89%` / `11%` | Exact `100 - Percentage Used` |
| **Composite Temp** | `64°C` | Live hardware (`58–71°C`) | Kelvin → Celsius (`0 K` = unsupported) |
| **Thermal Limits** | Not shown | **`WCTEMP = 86°C` / `CCTEMP = 87°C`** | Direct from `Identify Controller` bytes `266..269` |
| **Lifetime Writes** | `86,008 GB` | `92,376 GB` SI / **`86,032 GiB`** binary | Verified `1 Data Unit = 512,000 B` (CrystalDiskInfo uses GiB labeled GB) |
| **Unsafe Shutdowns** | `370` | `370` | Evaluated by delta over time, not lifetime panic |
| **Media Errors / Crit Warn** | `0` / `0` | `0` / `0` | Monitored for new increases & counter resets |
| **Available Spare** | `100%` (thresh `10%`) | `100%` (thresh `10%`) | Validated `0..=100%` bounds |

### Measured Resource Overhead (Release Build on Windows 11 x64)

| Component | Idle RAM (Working Set) | Active RAM | Idle CPU | Active CPU | Persistence |
|---|---|---|---|---|---|
| `ssd-guardian-service.exe` (`--daemon`) | **7.78–9.84 MB** | **8.45–11.09 MB** | **0.00%** | **0.06%** | SQLite WAL batched (~60 tx/hr) |
| `ssd-guardian-desktop.exe` (Tauri v2) | **16.68 MB** (tray) | **37.4–47.8 MB** (open) | — | — | Uses WebView2 + Named Pipe IPC |

---

## Architecture

<div align="center">
  <img src="assets/architecture.svg" alt="SSD Guardian architecture: NVMe IOCTL and ETW into Rust service, SQLite WAL, Named Pipe IPC, and Tauri v2 Desktop" width="100%" />
</div>

- **`crates/ssd-guardian-core`** — Spec-compliant 512-byte NVMe Log Page `02h` parser, 5-question explanation engine, contextual delta/reset analyzer, and Capybara message synthesizer.
- **`crates/ssd-guardian-etw`** — Windows ETW Kernel `DiskIo` consumer (`SsdGuardianDiskTrace` `SystemLogger` + `EnableTraceEx2` `Microsoft-Windows-Kernel-Disk`), bounded `8,192`-slot queue, IRP deduplication, PID reuse handling, and strict separation of `LogicalAppWrites`, `FileSystemIo`, `PhysicalDiskIo`, and `SsdReportedLifetimeWrites`.
- **`crates/ssd-guardian-storage`** — Bundled SQLite in `WAL` mode with versioned migrations, 60-second transaction batching, EMA application baselines, configurable retention pruning, and crash recovery.
- **`crates/ssd-guardian-service`** — Windows Service (`--service` via SCM with `sc.exe failure` crash recovery) & user-mode daemon (`--daemon`), serving typed read-only/ack requests over restricted local Named Pipe IPC (`\\.\pipe\SsdGuardianIpc`, `PIPE_REJECT_REMOTE_CLIENTS`, zero firewall prompts).
- **`src-tauri/`** — Tauri v2 desktop window, system tray, minimize/close-to-tray, native desktop notifications, and Start-with-Windows toggle.
- **`crates/ssd-guardian-server`** — Optional local HTTP bridge (`127.0.0.1:3478`) for browser access and CI/screenshot inspection.

---

## Installation & Quick Start

### Option 1: Windows Installer (Recommended)
1. Download **`SSDGuardianSetup-0.1.0.exe`** (or the portable `.zip`) from [**GitHub Releases**](https://github.com/kunalbuildAi/ssd-health-checker/releases/latest).
2. Run the installer — it installs **SSD Guardian Desktop**, registers the **`SsdGuardianMonitor`** background Windows Service (with automatic crash recovery and kernel ETW access), preserves your SQLite history in `%ProgramData%\SSDGuardian`, and minimizes cleanly to the system tray.

### Option 2: Build From Source
Prerequisites: [Rust](https://rustup.rs/) (`1.80+`), [Node.js](https://nodejs.org/) (`20+`), and Windows 10/11 (WebView2 is built into Windows 11).

```powershell
# 1. Install frontend dependencies & build UI
npm install
npm run build

# 2. Build all Rust binaries (desktop, background service, HTTP bridge)
cargo build --release --workspace

# 3. Launch the Tauri desktop app (automatically connects to or starts one background daemon)
.\target\release\ssd-guardian-desktop.exe
```

Optional elevated setup for full kernel ETW `DiskIo` attribution and Windows Service lifecycle validation:

```powershell
# Run in an Administrator PowerShell prompt
.\scripts\windows\install-service.ps1
```

---

## Verification & Test Suite

```powershell
# Frontend unit & UI accessibility tests (Vitest + React Testing Library)
npm test

# Full 5-crate Rust unit, NVMe spec, ETW burst, SQLite WAL crash-recovery, and Named Pipe IPC tests
cargo test --workspace

# Live hardware & controlled I/O validation suite
.\target\release\ssd-guardian-service.exe --validate-etw
```

- **Rust workspace:** 21/21 automated tests passing across `core`, `etw`, `storage`, `service`, and `server`.
- **Frontend UI:** 11/11 Vitest tests passing (fixture copy accuracy, no-fabrication checks, 5 capybara states, themes, reduced motion, onboarding, alerts, and history trends).

---

## Current Limitations & Transparency

- **Kernel ETW Privileges:** Windows restricts real-time kernel ETW sessions (`StartTraceW` / `EnableTraceEx2`) to `LocalSystem`, `Administrator`, or `Performance Log Users`. When running unprivileged (`--daemon`), SSD Guardian explicitly reports `ETW Access Denied (Win32 5)` and uses `GetProcessIoCounters` + `IOCTL_DISK_PERFORMANCE`, clearly labeling per-process numbers as **Logical process I/O** rather than claiming physical NAND causality.
- **Platform Scope:** Currently Windows 10/11 x64 only (Linux `nvme-cli` / `io_uring` / `eBPF` collector planned next).

---

<div align="center">
  Built with Rust, Tauri v2, SQLite WAL, and a very calm capybara. 🍊
</div>
