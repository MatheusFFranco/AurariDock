# Privacy Policy — Aurari Dock

**Last updated:** December 17, 2026  
**Repository:** https://github.com/MatheusFFranco/AurariDock

**Summary:** Aurari Dock has no telemetry, no analytics, no advertising, and no developer-operated backend servers. Everything the app stores stays locally on your Windows PC.

---

## 1. Data Stored Locally on Your PC

All application data stays inside the `data\` folder next to `aurari-dock.exe` (by default `%LOCALAPPDATA%\Programs\AurariDock\data`):

| Data | Purpose | Protection & Retention |
|---|---|---|
| Settings (`config.toml`) | Theme, dock widgets, shortcuts, weather city | Stored locally until you change or delete it |
| Clipboard history (`clipboard\`) | Quick paste, search, and pinning | Up to 200 items by default; entries from password managers are DPAPI-encrypted or excluded |
| Notes, Todo, Reminders, Search history | Dynamic Island & Smart Dock productivity widgets | Stored locally until you delete them |
| Screenshots & File Shelf references | Tools & File Shelf tabs | Stored locally until you delete them (File Shelf keeps paths only, not copies) |
| Calendar feeds (`calendars.json`) | iCal / ICS subscription URLs | Encrypted with Windows DPAPI for your Windows account |
| Google Calendar OAuth tokens (`google_calendar.json`) | Syncing & creating events in Google Calendar | Refresh token and optional client secret encrypted with Windows DPAPI (`CryptProtectData`); deleted immediately on **Disconnect** |
| Gmail IMAP credentials (`gmail_imap.json`) | Unread count badge for the Gmail widget | App Password encrypted with Windows DPAPI; deleted immediately on **Disconnect** |
| Notifications & Media info | Dynamic Island display | Held in memory only — never written to disk |

---

## 2. Optional Online Services

Aurari Dock only connects to the internet for features you explicitly enable:

| Service | When it connects | Data sent |
|---|---|---|
| **GitHub Releases** (`github.com/MatheusFFranco/AurariDock`) | When "Look for updates" is enabled | Checks `update.json` for a newer signed release |
| **Google Calendar API** (`oauth2.googleapis.com`, `www.googleapis.com/calendar/v3`) | Only after you authorize via Google OAuth 2.0 | Standard OAuth 2.0 PKCE token exchange and requests to read, create, or delete events on your primary Google Calendar |
| **Gmail IMAP** (`imap.gmail.com:993`) | Only if you configure an App Password | Read-only `STATUS INBOX (UNSEEN)` check for unread badge count |
| **Open-Meteo** (`open-meteo.com`) | When Weather widgets are used | The city name or coordinates you configured |
| **ExchangeRate-API** (`open.er-api.com`) | Only when currency conversion is used | Anonymous request for public exchange rates |
| **LRCLIB** (`lrclib.net`) | Only when "Synced lyrics" is enabled (off by default) | Current song title and artist |
| **Web search** | Only when you choose "Search the web" | The search query you typed, opened in your default browser |

No data is ever sent to the Aurari Dock developer or sold, shared, or transferred to third parties.

---

## 3. Google API Services User Data Policy (Limited Use Disclosure)

When you connect Google Calendar, Aurari Dock requests only the `https://www.googleapis.com/auth/calendar.events` scope so the app can display your calendar events in the Dynamic Island / Smart Dock and let you create or delete events directly from the desktop.

- **Direct device-to-Google communication:** Aurari Dock is a local desktop application. OAuth tokens and calendar events are transmitted directly between your PC and Google's servers — never through any intermediary server.
- **No sharing or advertising:** Google Calendar data is never transferred to third parties, never used for advertising, and never used to train AI/ML models.
- **Revocation & deletion:** You can click **Disconnect** in **Settings → Calendar** at any time to immediately erase stored tokens from your PC, and you can also revoke access from your [Google Account Permissions](https://myaccount.google.com/permissions).

Aurari Dock's use and transfer to any other app of information received from Google APIs will adhere to the [Google API Services User Data Policy](https://developers.google.com/terms/api-services-user-data-policy), including the Limited Use requirements.

---

## 4. Your Controls & Contact

- Disable any widget, tab, clipboard tracking, or auto-update check at any time in **Settings**.
- Revoke Windows notification access under **Windows Settings → Privacy & security → Notifications**.
- Uninstall via **Windows Settings → Apps → Installed apps → Aurari Dock**, with the option to remove all local data.
- For privacy questions or requests, open an issue at https://github.com/MatheusFFranco/AurariDock/issues (do not include personal secrets in public issues).
