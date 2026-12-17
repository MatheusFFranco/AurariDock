# Accessibility — Aurari Dock

## What Works Today

- **Display scaling (DPI):** The Smart Dock, Dynamic Island, and Settings follow Windows DPI scaling across monitors.
- **Languages:** Supports 13 languages including Portuguese (Brazil) and English, following Windows locale or manual selection in **Settings → General**.
- **Themes & contrast:** Light and dark themes (including the signature Aurari theme) plus customizable accent colors and opacity.
- **Keyboard shortcuts:** `Alt+Space` for Search, `Ctrl+Print Screen` for Screenshots, and `Win+1..9` for Dock apps.
- **Touch support:** Works with both mouse and touch input.

## Known Limitations

- Custom Direct2D surfaces do not yet expose full UI Automation trees for screen readers (Narrator/NVDA).
- You can re-enable the native Windows taskbar at any time via **Settings → Taskbar** or by right-clicking the dock.

## Feedback

Please [open an issue](https://github.com/MatheusFFranco/AurariDock/issues/new/choose) with **Accessibility** in the title to report any barrier.
