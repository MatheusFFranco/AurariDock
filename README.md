<div align="center">

<img src="Logo/logo-FULLNAME.svg" width="300" alt="Aurari Dock">

### Lightweight native Smart Dock & Dynamic Island for Windows 11

**Written in Rust · Direct2D & Windows.UI.Composition · ~3 MB single binary · No Electron, no WebView2**

[![Latest Release](https://img.shields.io/github/v/release/MatheusFFranco/AurariDock)](https://github.com/MatheusFFranco/AurariDock/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
![Windows 11](https://img.shields.io/badge/Windows-11-0078D4)

### [Download AurariDock-Setup.exe](https://github.com/MatheusFFranco/AurariDock/releases/latest/download/AurariDock-Setup.exe) · [Portable ZIP](https://github.com/MatheusFFranco/AurariDock/releases/latest/download/AurariDock-portable-x64.zip)

</div>

---

**Aurari Dock** replaces the Windows 11 taskbar with a hardware-accelerated glass **Smart Dock** featuring **62 built-in widgets** and pairs it with a top **Dynamic Island** — built natively with Rust 2024, `windows-rs`, `Direct2D`, `DirectWrite`, and `Windows.UI.Composition`.

## Highlights

- **Ultra-lightweight (~3 MB binary):** Native Win32/Direct2D rendering with idle GPU/working-set trimming and automatic pause during fullscreen games.
- **Smart Dock with 62 built-in widgets:** System telemetry (CPU, GPU, RAM, Disk, Network, Battery, Fan/Temp), Media & Audio controls, Apps & Recent Files, Clocks & World Time, Productivity (Pomodoro, Timer, Stopwatch, Todo, Notes, Clipboard, Calendar), Weather (Open-Meteo), and Gmail unread badge.
- **Visual Widget Gallery:** Browse, search, filter by category, and toggle widgets from a visual settings gallery — plus drag-and-drop app reordering and Start Menu positioning above the dock.
- **Dynamic Island:** Top-edge pill that expands into Music (with synced lyrics), Search (`Alt+Space`), Calendar & Reminders, Notes, File Shelf, Widgets (Weather, Drives, Timer), Tools (Screenshots & File Converter), Task Manager, Clipboard History, Notifications, Quick Controls, and Todo.
- **Google Calendar OAuth 2.0 (Read & Write):** Syncs events directly with your phone and lets you create or delete calendar events with quick date/time selectors and a manual Sync button right inside the Island.
- **Signature "Aurari" Theme & Glass Effects:** Layered acrylic/glass depth, smooth spring animations, customizable accents, and Windows 11 24H2/25H2 native shell integration.
- **Local-first Privacy:** No tracking, no telemetry, no cloud account required. Tokens and sensitive clipboard items are encrypted per Windows user with DPAPI. See [PRIVACY.md](PRIVACY.md).

## Installation (Windows 11)

### Setup Installer (Recommended)
1. Download [AurariDock-Setup.exe](https://github.com/MatheusFFranco/AurariDock/releases/latest/download/AurariDock-Setup.exe) from the [latest release](https://github.com/MatheusFFranco/AurariDock/releases/latest).
2. If Windows SmartScreen warns about an unsigned binary, click **More info** → **Run anyway**.
3. Pick an installation folder and click **Install**.
4. Approve the one-time Windows prompt if you want native notification mirroring inside the Dynamic Island (you can skip it and enable later in **Settings → Notifications**).

### Portable ZIP
Download [AurariDock-portable-x64.zip](https://github.com/MatheusFFranco/AurariDock/releases/latest/download/AurariDock-portable-x64.zip), extract it anywhere, and launch `aurari-dock.exe`. All settings stay in a local `data\` folder beside the executable.

## Signed Auto-Updates

Non-Store installations check [GitHub Releases](https://github.com/MatheusFFranco/AurariDock/releases/latest) for `update.json` and verify its **ECDSA P-256 + SHA-256** signature against the embedded public key in [res/update-key.txt](res/update-key.txt) before offering an update. Nothing is installed without your confirmation.

## Building from Source

Requirements: Windows 11, [Rust](https://rustup.rs) (MSVC toolchain), and Visual Studio C++ Build Tools.

```powershell
git clone https://github.com/MatheusFFranco/AurariDock.git
cd AurariDock
cargo test
cargo build --release
powershell -ExecutionPolicy Bypass -File scripts\package-aurari.ps1
```

Outputs:
- `app\aurari-dock.exe` — ready-to-run app with `AurariDock.Personal` manifest identity
- `dist\AurariDock-Setup.exe` — single-file installer
- `dist\AurariDock-portable-x64.zip` — portable bundle

## License & Attribution

Licensed under the [MIT License](LICENSE).

Aurari Dock is an independent fork of [PixelPerch](https://github.com/Rover1218/PixelPerch) (MIT License, Copyright © 2026 Rover1218). See [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) for full attributions.
