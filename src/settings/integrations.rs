//! Settings UI cards for Google Calendar OAuth 2.0 + PKCE (read & write),
//! Gmail read-only IMAP, and About & MIT Licenses.

use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog, SIGDN_FILESYSPATH};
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
pub const SHORTCUTS_H: f32 = 346.0;
pub const BACKUP_H: f32 = 136.0;
pub const HEALTH_H: f32 = 196.0;

pub fn shortcuts_height(w: f32) -> f32 {
    if w < 520.0 { SHORTCUTS_H + 68.0 } else { SHORTCUTS_H }
}

pub fn backup_height(w: f32) -> f32 {
    if w < 480.0 { BACKUP_H + 38.0 } else { BACKUP_H }
}

pub fn health_height(w: f32) -> f32 {
    if w < 480.0 { HEALTH_H + 24.0 } else { HEALTH_H }
}

/// Extra height for wrapped buttons when a card is narrow.
pub fn google_oauth_height(w: f32) -> f32 {
    if w < 520.0 { GOOGLE_OAUTH_H + 38.0 } else { GOOGLE_OAUTH_H }
}

pub fn gmail_imap_height(w: f32) -> f32 {
    if w < 460.0 { GMAIL_IMAP_H + 38.0 } else { GMAIL_IMAP_H }
}

pub fn about_height(w: f32) -> f32 {
    if w < 460.0 { ABOUT_H + 38.0 } else { ABOUT_H }
}

fn draw_wrapped_buttons(p: &mut Painter, ptr: &Pointer, x0: f32, max_w: f32, y0: f32, items: &[(&str, IntHit)], hits: &mut Vec<(RectF, IntHit)>) -> f32 {
    let mut x = x0;
    let mut y = y0;
    let right = x0 + max_w;
    let st = TextStyle { size: 13.0, ..TextStyle::default() };
    for &(label, hit) in items {
        let est_w = p.text_width(label, &st).ceil() + 32.0;
        if x > x0 && x + est_w > right {
            x = x0;
            y += 38.0;
        }
        let b = widgets::button(p, ptr, x, y, label);
        hits.push((b, hit));
        x = b.x + b.w + 8.0;
    }
    y + 30.0
}

pub const GOOGLE_CLOUD_CREDENTIALS_URL: &str = "https://console.cloud.google.com/apis/credentials";
pub const GOOGLE_APP_PASSWORDS_URL: &str = "https://myaccount.google.com/apppasswords";

/// Editable global shortcut slot in the Shortcuts card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeySlot {
    Search,
    Studio,
    ColorPicker,
    PixelRuler,
    Screenshot,
    Ocr,
    Pin,
    Clipboard,
}

impl HotkeySlot {
    pub fn table_key(self) -> (&'static str, &'static str) {
        match self {
            HotkeySlot::Search => ("search", "key"),
            HotkeySlot::Studio => ("hotkeys", "studio"),
            HotkeySlot::ColorPicker => ("hotkeys", "color_picker"),
            HotkeySlot::PixelRuler => ("hotkeys", "pixel_ruler"),
            HotkeySlot::Screenshot => ("screenshots", "key"),
            HotkeySlot::Ocr => ("hotkeys", "ocr"),
            HotkeySlot::Pin => ("hotkeys", "pin"),
            HotkeySlot::Clipboard => ("clipboard", "key"),
        }
    }
}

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
    ExportBackup,
    ImportBackup,
    RestoreDefaults,
    OpenNotifSettings,
    RecordHotkey(HotkeySlot),
    ClearHotkey(HotkeySlot),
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

/// Native Windows Open File dialog filtered to `.toml` (settings backup import).
pub fn pick_toml_open(hwnd: HWND) -> Option<PathBuf> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let filter = [COMDLG_FILTERSPEC { pszName: w!("Aurari Dock Config (TOML)"), pszSpec: w!("*.toml") }];
        let _ = dlg.SetFileTypes(&filter);
        dlg.Show(Some(hwnd)).ok()?;
        let item = dlg.GetResult().ok()?;
        let ptr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = ptr.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(ptr.0 as *const _));
        path
    }
}

/// Native Windows Save File dialog filtered to `.toml` (settings backup export).
pub fn pick_toml_save(hwnd: HWND) -> Option<PathBuf> {
    unsafe {
        let dlg: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let filter = [COMDLG_FILTERSPEC { pszName: w!("Aurari Dock Config (TOML)"), pszSpec: w!("*.toml") }];
        let _ = dlg.SetFileTypes(&filter);
        let _ = dlg.SetDefaultExtension(w!("toml"));
        let _ = dlg.SetFileName(w!("aurari-config-backup.toml"));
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
    let mut items: Vec<(&str, IntHit)> = Vec::new();
    if connected {
        items.push((tr("Sync now"), IntHit::GoogleSync));
        if !can_write {
            items.push((tr("Reconnect"), IntHit::GoogleConnect));
        }
        items.push((tr("Disconnect"), IntHit::GoogleDisconnect));
        items.push((tr("Import JSON"), IntHit::GoogleImportJson));
    } else if has_client {
        items.push((tr("Connect with Google"), IntHit::GoogleConnect));
        items.push((tr("Import JSON"), IntHit::GoogleImportJson));
        items.push((tr("Paste JSON"), IntHit::GooglePasteClient));
    } else {
        items.push((tr("Import JSON & connect"), IntHit::GoogleImportJson));
        items.push((tr("Paste JSON"), IntHit::GooglePasteClient));
        items.push((tr("Google Cloud"), IntHit::GoogleOpenConsole));
    }
    let btn_bottom = draw_wrapped_buttons(p, ptr, x0, w, by, &items, hits);

    let hint = note.unwrap_or_else(|| {
        if connected || has_client {
            tr("Sign in securely with Google to view, create, and edit events.")
        } else {
            tr("Import your Google sign-in file to connect your calendar.")
        }
    });
    let st_h = TextStyle { size: 11.5, color: faint(0x88), ellipsis: true, ..TextStyle::default() };
    p.text(hint, RectF { x: x0, y: (btn_bottom + 10.0).max(r.y + 128.0), w, h: 18.0 }, &st_h);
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
    let items: [(&str, IntHit); 2] = if email.is_some() {
        [(tr("Refresh"), IntHit::GmailRefresh), (tr("Disconnect"), IntHit::GmailDisconnect)]
    } else {
        [(tr("App Passwords"), IntHit::GmailOpenAppPasswords), (tr("Paste email & password"), IntHit::GmailPasteImap)]
    };
    let btn_bottom = draw_wrapped_buttons(p, ptr, x0, w, by, &items, hits);

    let hint = note.unwrap_or_else(|| tr("Copy your email and Google App Password, then click Paste email & password."));
    let st_h = TextStyle { size: 11.5, color: faint(0x88), ellipsis: true, ..TextStyle::default() };
    p.text(hint, RectF { x: x0, y: (btn_bottom + 8.0).max(r.y + 122.0), w, h: 18.0 }, &st_h);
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
    let items = [
        (tr("Welcome tour"), IntHit::OpenWelcome),
        (tr("What's new"), IntHit::OpenWhatsNew),
        (tr("Open licenses"), IntHit::OpenLicenses),
    ];
    draw_wrapped_buttons(p, ptr, x0, w, r.y + 102.0, &items, hits);
}

/// Draws the interactive global Shortcuts Guide card with editable keycap buttons.
pub fn draw_shortcuts(
    p: &mut Painter,
    ptr: &Pointer,
    r: RectF,
    cfg: &crate::config::Config,
    recording: Option<HotkeySlot>,
    hits: &mut Vec<(RectF, IntHit)>,
) {
    let x0 = r.x + INSET;
    let w = (r.w - 2.0 * INSET).max(160.0);
    let accent = p.theme.accent;
    let editable: [(HotkeySlot, String, &str); 8] = [
        (HotkeySlot::Search, cfg.search.key.to_string(), tr("Quick search")),
        (HotkeySlot::Studio, cfg.hotkeys.studio.to_string(), tr("Open Aurari Studio")),
        (HotkeySlot::ColorPicker, cfg.hotkeys.color_picker.to_string(), tr("Color picker")),
        (HotkeySlot::PixelRuler, cfg.hotkeys.pixel_ruler.to_string(), tr("Pixel ruler")),
        (HotkeySlot::Screenshot, cfg.screenshots.key.to_string(), tr("Screenshot capture")),
        (HotkeySlot::Ocr, cfg.hotkeys.ocr.to_string(), "Ler texto na tela (OCR)"),
        (HotkeySlot::Pin, cfg.hotkeys.pin.to_string(), "Fixar área na tela"),
        (HotkeySlot::Clipboard, cfg.clipboard.key.to_string(), "Histórico de Clips (Popup)"),
    ];
    let mut y = r.y + 58.0;
    let row_h = 30.0;
    let lbl_st = TextStyle { size: 12.5, color: faint(0xDE), ellipsis: true, ..TextStyle::default() };
    let key_st = TextStyle { size: 11.0, weight: 600, color: faint(0xF0), mono: true, align: crate::ui::painter::Align::Center, ..TextStyle::default() };
    for (slot, val, label) in editable {
        let is_rec = recording == Some(slot);
        let text = if is_rec { tr("Press keys…") } else { &val };
        let kw = (p.text_width(text, &key_st).ceil() + 22.0).clamp(64.0, 156.0);
        let clear_w = 24.0;
        let clear_r = RectF { x: x0 + w - clear_w, y: y + 2.0, w: clear_w, h: 24.0 };
        let cap = RectF { x: clear_r.x - 6.0 - kw, y: y + 2.0, w: kw, h: 24.0 };
        let look = ptr.look(cap);
        let bg = if is_rec {
            Rgba(accent.0, accent.1, accent.2, 0x38)
        } else if look != super::widgets::Look::Idle {
            faint(0x24)
        } else {
            faint(0x16)
        };
        let border = if is_rec { accent } else if look != super::widgets::Look::Idle { faint(0x46) } else { faint(0x2A) };
        p.text(label, RectF { x: x0, y, w: (cap.x - x0 - 10.0).max(40.0), h: 26.0 }, &lbl_st);
        p.round_rect(cap, 6.0, bg);
        p.round_rect_stroke(cap, 6.0, if is_rec { 1.3 } else { 0.9 }, border);
        p.text(text, cap, &key_st);
        hits.push((cap, IntHit::RecordHotkey(slot)));
        widgets::cross(p, ptr, clear_r, 8.5);
        hits.push((clear_r, IntHit::ClearHotkey(slot)));
        y += row_h;
    }
    let hint_st = TextStyle { size: 11.0, color: faint(0x8E), ellipsis: true, ..TextStyle::default() };
    let hint = if recording.is_some() {
        tr("Press Ctrl/Alt/Win + key to save · Backspace disables · Esc cancels")
    } else {
        tr("Click any shortcut to rebind it live · Space previews files · Win+1..9 opens Dock apps")
    };
    p.text(hint, RectF { x: x0, y: y + 8.0, w, h: 18.0 }, &hint_st);
}

/// Draws the Backup / Import / Restore defaults card.
pub fn draw_backup(p: &mut Painter, ptr: &Pointer, r: RectF, confirm_reset: bool, note: Option<&str>, hits: &mut Vec<(RectF, IntHit)>) {
    let x0 = r.x + INSET;
    let w = (r.w - 2.0 * INSET).max(160.0);
    let reset_lbl = if confirm_reset { tr("Click again to confirm") } else { tr("Restore defaults") };
    let items = [
        (tr("Export settings"), IntHit::ExportBackup),
        (tr("Import settings"), IntHit::ImportBackup),
        (reset_lbl, IntHit::RestoreDefaults),
    ];
    let btn_bottom = draw_wrapped_buttons(p, ptr, x0, w, r.y + 60.0, &items, hits);
    let hint = note.unwrap_or_else(|| {
        if confirm_reset {
            tr("This backs up your current config.toml to config.toml.bak and resets all settings.")
        } else {
            tr("Export your config.toml before switching PCs or trying new layouts.")
        }
    });
    let color = if confirm_reset { WARN } else { faint(0x90) };
    let st = TextStyle { size: 11.5, color, ellipsis: true, ..TextStyle::default() };
    p.text(hint, RectF { x: x0, y: (btn_bottom + 10.0).max(r.y + 102.0), w, h: 18.0 }, &st);
}

/// Draws the Health, Permissions & Privacy summary card.
pub fn draw_health(p: &mut Painter, ptr: &Pointer, r: RectF, cfg: &crate::config::Config, hits: &mut Vec<(RectF, IntHit)>) {
    let x0 = r.x + INSET;
    let w = (r.w - 2.0 * INSET).max(160.0);
    let notif_ok = cfg.notifications.enabled && crate::notifications::listener::has_package_identity();
    let dock_label = if cfg.taskbar.enabled {
        tr("Replacing Windows taskbar")
    } else if cfg.taskbar.preview {
        tr("Preview mode")
    } else {
        tr("Disabled")
    };
    let items: [(bool, &str, &str); 4] = [
        (
            notif_ok,
            tr("Windows Notifications"),
            if notif_ok { tr("Active") } else { tr("Action available") },
        ),
        (
            cfg.taskbar.enabled,
            tr("Windows Taskbar"),
            dock_label,
        ),
        (
            cfg.general.start_with_windows,
            tr("Start with Windows"),
            if cfg.general.start_with_windows { tr("On") } else { tr("Off") },
        ),
        (
            google_calendar::is_connected(),
            tr("Google Calendar"),
            if google_calendar::is_connected() { tr("Connected") } else { tr("Optional") },
        ),
    ];
    let mut y = r.y + 58.0;
    let name_st = TextStyle { size: 12.5, weight: 600, color: faint(0xE8), ellipsis: true, ..TextStyle::default() };
    let val_st = TextStyle { size: 11.5, color: faint(0xA6), align: crate::ui::painter::Align::Right, ellipsis: true, ..TextStyle::default() };
    for (ok, name, status) in items {
        let dot = if ok { GOOD } else { WARN };
        p.circle(x0 + 5.0, y + 10.0, 4.0, dot);
        p.text(name, RectF { x: x0 + 18.0, y, w: w * 0.56, h: 20.0 }, &name_st);
        p.text(status, RectF { x: x0 + w * 0.58, y, w: w * 0.42, h: 20.0 }, &val_st);
        y += 24.0;
    }
    let priv_st = TextStyle { size: 11.0, color: faint(0x8E), ellipsis: true, ..TextStyle::default() };
    p.text(tr("Privacy: all data stays on this PC, credentials use Windows DPAPI, zero telemetry."), RectF { x: x0, y: y + 4.0, w, h: 16.0 }, &priv_st);
    let b = widgets::button(p, ptr, x0, y + 24.0, tr("Notification settings"));
    hits.push((b, IntHit::OpenNotifSettings));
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
