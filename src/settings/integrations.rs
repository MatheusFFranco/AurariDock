//! Settings UI cards for Google Calendar OAuth 2.0 + PKCE (read & write),
//! Gmail read-only IMAP, and About & MIT Licenses.

use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
use windows::core::w;

use super::widgets::{self, INSET, Pointer, faint};
use crate::config::Rgba;
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::services::gmail;
use crate::services::google_calendar::{self, OAuthStatus};
use crate::ui::painter::{Painter, TextStyle};

const GOOD: Rgba = Rgba(0x5E, 0xD6, 0x7E, 0xFF);
const WARN: Rgba = Rgba(0xFF, 0xC4, 0x4D, 0xFF);

pub const GOOGLE_OAUTH_H: f32 = 166.0;
pub const GMAIL_IMAP_H: f32 = 152.0;
pub const ABOUT_H: f32 = 148.0;

pub const GOOGLE_CLOUD_CREDENTIALS_URL: &str = "https://console.cloud.google.com/apis/credentials";
pub const GOOGLE_APP_PASSWORDS_URL: &str = "https://myaccount.google.com/apppasswords";

/// Interactive hits inside the Integrations and About cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntHit {
    GoogleOpenConsole,
    GoogleImportJson,
    GooglePasteClient,
    GoogleConnect,
    GoogleSync,
    GoogleDisconnect,
    GmailOpenAppPasswords,
    GmailPasteImap,
    GmailRefresh,
    GmailDisconnect,
    OpenWelcome,
    OpenWhatsNew,
    OpenLicenses,
}

/// Native Windows Open File dialog filtered to `.json` (for downloaded Google OAuth client files).
pub fn pick_json_file(hwnd: HWND) -> Option<PathBuf> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let filter = [COMDLG_FILTERSPEC { pszName: w!("Google OAuth JSON"), pszSpec: w!("*.json") }];
        let _ = dlg.SetFileTypes(&filter);
        dlg.Show(Some(hwnd)).ok()?;
        let item = dlg.GetResult().ok()?;
        let ptr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = ptr.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(ptr.0 as *const _));
        path
    }
}

/// Draws the Google Calendar OAuth 2.0 + PKCE card body (read & write events).
pub fn draw_google_oauth(p: &mut Painter, ptr: &Pointer, r: RectF, note: Option<&str>, hits: &mut Vec<(RectF, IntHit)>) {
    let x0 = r.x + INSET;
    let w = r.w - 2.0 * INSET;
    let status = google_calendar::status();
    let connected = google_calendar::is_connected();
    let can_write = google_calendar::can_write();
    let has_client = google_calendar::has_client_id();

    let (status_line, colour) = match &status {
        OAuthStatus::Connected { events } if can_write => (trf("Connected (read & write) · {} events synced", &[events]), Some(GOOD)),
        OAuthStatus::Connected { events } => (trf("Connected (read-only) · {} events · Reconnect to enable writing", &[events]), Some(WARN)),
        OAuthStatus::WaitingBrowser => (tr("Waiting for sign-in in your browser…").into(), Some(WARN)),
        OAuthStatus::ReadyToConnect => (tr("Credentials ready — press Connect to sign in with Google.").into(), Some(GOOD)),
        OAuthStatus::Error(e) => (e.clone(), Some(WARN)),
        OAuthStatus::Disconnected => (tr("Sign in securely with Google to view, create, and edit events.").into(), None),
    };
    let st = TextStyle { size: 12.0, weight: if colour.is_some() { 600 } else { 400 }, color: colour.unwrap_or(faint(0xC8)), ellipsis: true, ..TextStyle::default() };
    p.text(&status_line, RectF { x: x0, y: r.y + 58.0, w, h: 18.0 }, &st);

    let by = r.y + 86.0;
    let mut x = x0;
    if connected {
        let sync = widgets::button(p, ptr, x, by, tr("Sync now"));
        hits.push((sync, IntHit::GoogleSync));
        x = sync.x + sync.w + 8.0;
        if !can_write {
            let reconn = widgets::button(p, ptr, x, by, tr("Reconnect"));
            hits.push((reconn, IntHit::GoogleConnect));
            x = reconn.x + reconn.w + 8.0;
        }
        let disc = widgets::button(p, ptr, x, by, tr("Disconnect"));
        hits.push((disc, IntHit::GoogleDisconnect));
        x = disc.x + disc.w + 8.0;
        let imp = widgets::button(p, ptr, x, by, tr("Import JSON"));
        hits.push((imp, IntHit::GoogleImportJson));
    } else if has_client {
        let conn = widgets::button(p, ptr, x, by, tr("Connect with Google"));
        hits.push((conn, IntHit::GoogleConnect));
        x = conn.x + conn.w + 8.0;
        let imp = widgets::button(p, ptr, x, by, tr("Import JSON"));
        hits.push((imp, IntHit::GoogleImportJson));
        x = imp.x + imp.w + 8.0;
        let paste = widgets::button(p, ptr, x, by, tr("Paste JSON"));
        hits.push((paste, IntHit::GooglePasteClient));
    } else {
        let imp = widgets::button(p, ptr, x, by, tr("Import JSON & connect"));
        hits.push((imp, IntHit::GoogleImportJson));
        x = imp.x + imp.w + 8.0;
        let paste = widgets::button(p, ptr, x, by, tr("Paste JSON"));
        hits.push((paste, IntHit::GooglePasteClient));
        x = paste.x + paste.w + 8.0;
        let console = widgets::button(p, ptr, x, by, tr("Google Cloud"));
        hits.push((console, IntHit::GoogleOpenConsole));
    }

    let hint = note.unwrap_or_else(|| {
        if connected || has_client {
            tr("Sign in securely with Google to view, create, and edit events.")
        } else {
            tr("Import your Google sign-in file to connect your calendar.")
        }
    });
    let st_h = TextStyle { size: 11.5, color: faint(0x88), ellipsis: true, ..TextStyle::default() };
    p.text(hint, RectF { x: x0, y: r.y + 128.0, w, h: 18.0 }, &st_h);
}

/// Draws the Gmail dual-mode (Windows Notifications + read-only IMAP App Password) card body.
pub fn draw_gmail_imap(p: &mut Painter, ptr: &Pointer, r: RectF, note: Option<&str>, hits: &mut Vec<(RectF, IntHit)>) {
    let x0 = r.x + INSET;
    let w = r.w - 2.0 * INSET;
    let email = gmail::configured_email();

    let (status_line, colour) = match &email {
        Some(addr) => (trf("Gmail connected · {}", &[addr]), Some(GOOD)),
        None => (tr("Using Windows notifications (no sign-in needed). Optional: connect Gmail directly.").into(), None),
    };
    let st = TextStyle { size: 12.0, weight: if colour.is_some() { 600 } else { 400 }, color: colour.unwrap_or(faint(0xC8)), ellipsis: true, ..TextStyle::default() };
    p.text(&status_line, RectF { x: x0, y: r.y + 58.0, w, h: 18.0 }, &st);

    let by = r.y + 84.0;
    let mut x = x0;
    if email.is_some() {
        let ref_b = widgets::button(p, ptr, x, by, tr("Refresh"));
        hits.push((ref_b, IntHit::GmailRefresh));
        x = ref_b.x + ref_b.w + 10.0;
        let disc = widgets::button(p, ptr, x, by, tr("Disconnect"));
        hits.push((disc, IntHit::GmailDisconnect));
    } else {
        let open = widgets::button(p, ptr, x, by, tr("App Passwords"));
        hits.push((open, IntHit::GmailOpenAppPasswords));
        x = open.x + open.w + 10.0;
        let paste = widgets::button(p, ptr, x, by, tr("Paste email & password"));
        hits.push((paste, IntHit::GmailPasteImap));
    }

    let hint = note.unwrap_or_else(|| tr("Copy your email and Google App Password, then click Paste email & password."));
    let st_h = TextStyle { size: 11.5, color: faint(0x88), ellipsis: true, ..TextStyle::default() };
    p.text(hint, RectF { x: x0, y: r.y + 122.0, w, h: 18.0 }, &st_h);
}

/// Draws the About & MIT Licenses card on the Data & about page.
pub fn draw_about(p: &mut Painter, ptr: &Pointer, r: RectF, hits: &mut Vec<(RectF, IntHit)>) {
    let x0 = r.x + INSET;
    let w = r.w - 2.0 * INSET;
    let logo_w = 116.0;
    if w > 300.0 {
        crate::ui::brand::draw_aurari_full(p, RectF { x: r.x + r.w - INSET - logo_w, y: r.y + 18.0, w: logo_w, h: 31.0 }, false);
    }
    let st1 = TextStyle { size: 12.5, weight: 600, color: faint(0xE8), ..TextStyle::default() };
    let st2 = TextStyle { size: 11.5, color: faint(0x98), ellipsis: true, ..TextStyle::default() };
    p.text(&format!("Aurari Dock v{} · MIT License", env!("CARGO_PKG_VERSION")), RectF { x: x0, y: r.y + 54.0, w, h: 18.0 }, &st1);
    p.text(tr("Independent fork of PixelPerch (MIT) © 2026 Rover1218 · Built with Rust & windows-rs"), RectF { x: x0, y: r.y + 74.0, w, h: 18.0 }, &st2);
    let b1 = widgets::button(p, ptr, x0, r.y + 102.0, tr("Welcome tour"));
    hits.push((b1, IntHit::OpenWelcome));
    let b2 = widgets::button(p, ptr, b1.x + b1.w + 8.0, r.y + 102.0, tr("What's new"));
    hits.push((b2, IntHit::OpenWhatsNew));
    let b3 = widgets::button(p, ptr, b2.x + b2.w + 8.0, r.y + 102.0, tr("Open licenses"));
    hits.push((b3, IntHit::OpenLicenses));
}

/// Locates `THIRD_PARTY_LICENSES.md` beside the executable or its parent folder.
pub fn licenses_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    for candidate in [
        dir.join("THIRD_PARTY_LICENSES.md"),
        dir.parent().map_or_else(PathBuf::new, |p| p.join("THIRD_PARTY_LICENSES.md")),
        crate::config::data_dir().join("THIRD_PARTY_LICENSES.md"),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}
