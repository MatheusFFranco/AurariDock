<div align="center">

<img src="Logo/logo-FULLNAME.svg" width="300" alt="Aurari Dock">

### Lightweight native Smart Dock, Dynamic Island & Aurari Studio for Windows 11

**Written in Rust · Direct2D & Windows.UI.Composition · ~3.87 MB single binary · No Electron, no WebView2**

[![Latest Release](https://img.shields.io/github/v/release/MatheusFFranco/AurariDock)](https://github.com/MatheusFFranco/AurariDock/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
![Windows 11](https://img.shields.io/badge/Windows-11-0078D4)

### [Download AurariDock-Setup.exe](https://github.com/MatheusFFranco/AurariDock/releases/latest/download/AurariDock-Setup.exe) · [Portable ZIP](https://github.com/MatheusFFranco/AurariDock/releases/latest/download/AurariDock-portable-x64.zip)

</div>

---

**Aurari Dock** brings together three native desktop tools in one lightweight binary: a hardware-accelerated **Smart Dock** with **68 catalog widgets**, a top **Dynamic Island**, and **Aurari Studio** (an Obsidian-compatible Markdown, Canvas & Graph workspace) — plus a Raycast-style **Instant Search Palette** (`Alt+Space`) — built with Rust 2024, `windows-rs`, `Direct2D`, `DirectWrite`, and `Windows.UI.Composition`.

## 4 Differentiated Visual Styles

Choose your desktop personality in **Settings → Appearance** (each rendered natively in Direct2D with embedded **Inter**, **Space Grotesk**, **Space Mono**, and crisp vector **5×7 dot-matrix** digits):

| **Obsidian** *(Glass + Rose-Gold)* | **Zen** *(Calm Minimal)* |
| :---: | :---: |
| <img src="docs/assets/styles/obsidian-island.png" width="420" alt="Obsidian style Dynamic Island"> | <img src="docs/assets/styles/zen-island.png" width="420" alt="Zen style Dynamic Island"> |
| **Spatial** *(Frosted Acrylic)* | **Hardware** *(Brutalist + Dot-Matrix)* |
| <img src="docs/assets/styles/spatial-island.png" width="420" alt="Spatial style Dynamic Island"> | <img src="docs/assets/styles/hardware-island.png" width="420" alt="Hardware style Dynamic Island"> |

## Highlights

- **Ultra-lightweight (~3.87 MB binary):** Native Win32/Direct2D rendering with idle GPU/working-set trimming, multi-DPI responsiveness, smooth spring animations, **zero idle polling**, and automatic pause during fullscreen games.
- **Compressed Pure-Rust i18n Pack:** All 13 language tables are deduplicated and LZ-compressed at build time in pure Rust (zero extra crates) and loaded lazily on demand — keeping the single executable compact even with the full Design Lab embedded.
- **Aurari Studio (`Ctrl+Alt+N`):** Standalone Obsidian-compatible workspace with:
  - **Notes (Read / Edit / Split):** **Interactive clickable `- [ ]` / `- [x]` checkboxes** saved directly back to disk, inline images (`![[image.png]]` and `![alt](image.png)` even mid-paragraph), clickable `[[wikilinks]]`, `#tags`, PDF cards, Backlinks, **Daily Notes (`Hoje`)**, and **Meeting Notes** with 10-minute interactive **Join / Note** alerts.
  - **Virtual Subsections (Groups):** Collapsible sidebar groups stored locally in `data\studio_groups.json` (zero extra files in your Obsidian vault) with inline rename, drag-and-drop moving/reordering, and right-click context menu — deleting a group safely keeps every file on disk.
  - **Canvas (`.canvas` JSON 1.0):** Infinite pan/zoom dot grid, zoom-invariant crisp borders, opaque app-themed cards with live Markdown formatting, right-click menu (Heading, Bold, Italic, List, Add/Remove arrows, Colors, Duplicate, Delete), `Ctrl+Z` / `Ctrl+Y` undo/redo, and collapsible sidebar (`Ctrl+B`).
  - **Graph View:** Local & Global force-directed graph with `#tag` filtering and auto-sleep physics.
  - **Drop to Notes Folder:** Drag images, PDFs, or `.md`/`.canvas` files onto the Island File Shelf to save them directly into your active notes folder or existing Obsidian vault.
- **Floating Clips Popup (`Alt+V`):** Dedicated compact vertical Organic Obsidian popup anchored directly beside your active text caret (UI Automation / `GetGUIThreadInfo` with cursor fallback) — instant type-to-filter, `Enter`/click plain paste returning focus to the previous app, **Colors** tab with swatch cards (`#RGB`/`#RRGGBB`/`rgb`), **Format JSON**, **HTML → Markdown**, **Send to Daily Note / Canvas**, `Ctrl+K` / `···` menu, and **Sequential Paste Queue** (`#1`, `#2`, …). Clicking the Dock Clipboard widget opens it directly, while the Island Clipboard tab remains available as an optional toggle in **Settings → Tabs**.
- **Native Capture & Peek & Lock:** **Windows.Media.Ocr** text recognition (`Ctrl+Shift+T`) with interactive **Send to Daily Note** toast, floating always-on-top **Pin to Screen** captures (`Ctrl+Shift+P` with scroll zoom and `Ctrl+Scroll` opacity), **File Locksmith** (`Restart Manager` lock inspector with one-click terminate), **`Space` / `F3`** quick file preview in Explorer, File Shelf & `Alt+Space`, **`Ctrl` + middle-click** to close app windows on the Dock, and **Always on Top + 4 Opacity Presets (`100%/85%/70%/50%`)** in the Dock right-click menu.
- **Smart Dock with 68 catalog widgets & native utilities:** System telemetry (CPU, GPU, RAM, Disk, Network, Battery, Keep Awake, Power Plan, Bluetooth Battery, Ping Latency), Media & Audio controls with **per-app volume mixer**, Apps & Tools (**Window Snapper**, **Color Picker `Ctrl+Alt+C`**, **Pixel Ruler `Ctrl+Alt+R`**, Screenshot / OCR / Pin, Aurari Studio launcher, Divider), Clocks & World Time, Productivity (**Pomodoro with Focus Shield**, Timer, Stopwatch, Todo, Notes, WhatsApp, Currency, Calendar, **Clipboard & Snippets**), Weather, and Gmail unread badge.
- **Window Snapper (`window_snap` widget + `Alt+Space`):** Snap the active window into halves, centered 75%, maximize, or 4 screen quadrants with automatic Windows 11 invisible DWM border compensation — 0% idle CPU.
- **Pomodoro Focus Shield:** Automatically enables *Keep Awake* + *Do Not Disturb* during active Pomodoro focus sessions and restores your previous state on pause, skip, finish, or exit.
- **Widget Gallery 2.0 & Presets:** Browse **46 grouped cards** covering all 68 catalog widgets with inline style pickers (Battery, Media, Clock, Date, World Time, Weather, Time Progress), instant search, **Active** filter tab, `Normal` / `Work` / `Gamer` profile switcher, one-click **Presets** (*Minimalist, Work, Designer, Gamer*), setup-needed badges, and drag-and-drop reordering directly on the dock.
- **Instant Search Palette (`Alt+Space`) & Smart Converter:** Floating Raycast-style overlay centered on the active monitor searching apps, Windows settings, files, Vault notes & canvases, saved snippets, live calculator sums, **inline conversions** (length/mass/temperature/CSS `px↔rem/em/pt`/data/speed, live currency via cached rates, `#HEX/RGB/HSL`, `hex/bin/dec`, and `uuid` v4), **`n <text>`** quick capture into today's Daily Note, **6 built-in Quicklinks** (`g`, `gh`, `yt`, `mdn`, `maps`, `tr` + `data\quicklinks.json`), **`pc`** system actions with 2-step confirmation, **`Ctrl+K`** contextual Action Menu, and quick Studio/capture/Window Snap commands (type `>` to list all commands).
- **Settings 2.0:** Sidebar search bar with unified results view, visible draggable scrollbar, `Esc` to close, inline **Weather city** setting, **interactive Shortcuts guide** (click any shortcut to rebind live), **Backup / Import / Restore defaults** (`.toml` export/import + 2-step reset with `.bak`), and **Health & permissions** panel.
- **Dynamic Island:** Top-edge pill with Caps Lock & **Num Lock** notices that expands into Music (with synced lyrics), Search, Calendar & Reminders, Notes (synced with your vault), File Shelf, Widgets (Weather, Drives, Timer), Tools (Screenshots & File Converter), Task Manager, Clipboard History, Notifications, Quick Controls, and Todo.
- **Guided Welcome & What's New:** 5-step first-run setup wizard (live theme picker, taskbar toggle, optional weather city, optional Obsidian folder, startup & updates) plus a post-update **What's New** summary on every upgrade (Setup, Portable, or Store). Re-open both anytime in **Settings → Data & about**.
- **13 Languages & Clear Copy:** Localized across 13 languages with clean, jargon-free wording — English, Portuguese (BR), Spanish, French, German, Chinese (Simplified), Japanese, Korean, Hindi, Russian, Vietnamese, Turkish, and Hebrew.
- **Signature "Aurari" Theme:** Enabled by default with layered glass effects on the Island and Dock, solid theme-matched surfaces in Aurari Studio, smooth spring animations, and customizable accents.
- **Google Calendar (Read & Write):** Syncs events directly with your phone and lets you create or delete events with quick date/time selectors and a manual Sync button right inside the Island.
- **Local-first Privacy:** No tracking, no telemetry, no cloud account required. Tokens and sensitive clipboard items are encrypted per Windows user with DPAPI. See [PRIVACY.md](PRIVACY.md).

## Keyboard Shortcuts

All 8 global shortcuts can be customized live in **Settings → Data & about → Shortcuts guide** (or in `config.toml` under `[search]`, `[clipboard]`, `[screenshots]`, and `[hotkeys]`).

| Shortcut (default) | Action |
| --- | --- |
| `Alt+Space` | Toggle the **Instant Search Palette** (`n`, `pc`, Quicklinks, `Ctrl+K`) |
| `Alt+V` | Toggle the **Floating Clips Popup** near the active text caret |
| `Ctrl+Alt+N` | Open **Aurari Studio** (Notes, Virtual Groups, Canvas & Graph) |
| `Ctrl+Alt+C` | Open the **Color Picker** (HEX / Shift: RGB) |
| `Ctrl+Alt+R` | Open the **Pixel Ruler** |
| `Ctrl+Print Screen` | Capture a region or window screenshot |
| `Ctrl+Shift+T` | Capture & copy screen text via native **Windows.Media.Ocr** |
| `Ctrl+Shift+P` | Pin a selected screen region (**Pin to Screen**, `HWND_TOPMOST`) |
| `Space` / `F3` | Quick file preview in Explorer, File Shelf (`Space`), or `Alt+Space` (`F3` / `Ctrl+Space`) |
| `Win+1..9` | Switch or launch pinned apps on the Dock |
| `Ctrl+E` | Toggle Read / Edit mode inside Aurari Studio Notes |
| `Ctrl+B` | Collapse or expand the Aurari Studio sidebar |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo in Aurari Studio Canvas and editors |

## Installation (Windows 11)

### Setup Installer (Recommended)
1. Download [AurariDock-Setup.exe](https://github.com/MatheusFFranco/AurariDock/releases/latest/download/AurariDock-Setup.exe) from the [latest release](https://github.com/MatheusFFranco/AurariDock/releases/latest).
2. If Windows SmartScreen warns about an unsigned binary, click **More info** → **Run anyway**.
3. Pick an installation folder and click **Install**.
4. Approve the one-time Windows prompt if you want native notification mirroring inside the Dynamic Island (you can skip it and enable later in **Settings → Notifications**).

### Portable ZIP
Download [AurariDock-portable-x64.zip](https://github.com/MatheusFFranco/AurariDock/releases/latest/download/AurariDock-portable-x64.zip), extract it anywhere, and launch `aurari-dock.exe`. All settings stay in a local `data\` folder beside the executable.

## Signed Auto-Updates

Non-Store installations automatically check [GitHub Releases](https://github.com/MatheusFFranco/AurariDock/releases/latest) for `update.json` (enabled by default; toggleable in **Welcome** or **Settings → General**) and verify its **ECDSA P-256 + SHA-256** signature against the embedded public key in [res/update-key.txt](res/update-key.txt) before offering an update. Nothing is installed without your confirmation.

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
