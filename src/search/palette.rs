//! Raycast-style instant Command Palette (`Alt+Space`).
//!
//! Lightweight native Win32 + `Windows.UI.Composition` + Direct2D floating overlay
//! centered in the upper portion of the active monitor. Searches apps, Windows
//! settings, files, Vault notes & canvases, saved snippets, calculator sums,
//! quick system commands, and Aurari Studio actions. Zero CPU when closed.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::Foundation::Numerics::Vector2;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBrush, CompositionDrawingSurface, CompositionRoundedRectangleGeometry, CompositionStretch, SpriteVisual,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Dwm::{
    DWMWA_USE_HOSTBACKDROPBRUSH, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_NEXT, VK_PRIOR,
    VK_RETURN, VK_SPACE, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
    GWLP_USERDATA, GetClientRect, GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, IsWindow, LoadCursorW, PostMessageW,
    RegisterClassExW, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, WA_INACTIVE, WM_ACTIVATE, WM_CHAR, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCDESTROY, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, Interface, PCWSTR, Result, w};

use super::calc;
use super::index::Files;
use super::recent::Recent;
use super::shell::{Shell, show_in_folder};
use super::{AppItem, Found, News, Target, rank};
use crate::clipboard::snippets::{self, Snippet};
use crate::clipboard::watch::{Payload, read_text, write as clip_write};
use crate::config::{self, Config, Rgba, Theme, data_dir};
use crate::controls::system;
use crate::events::{AppEvent, EventSender};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::log;
use crate::net::url_encode;
use crate::render::device::RenderDevice;
use crate::render::image::upload_pbgra;
use crate::settings::edit::{set_value, toml_string};
use crate::taskbar::metrics::{self, PowerPlanKind};
use crate::taskbar::pins;
use crate::ui::painter::{Align, TextCache, TextStyle, draw_on};
use crate::vault::{self, FileKind, VaultConfig, VaultEntry, VaultIndex};
use crate::window::tray::TrayCommand;

const CLASS: PCWSTR = w!("AurariDockPalette");
const PALETTE_W: f32 = 640.0;
const PALETTE_H: f32 = 448.0;
const PAD_X: f32 = 16.0;
const SEARCH_Y: f32 = 14.0;
const SEARCH_H: f32 = 44.0;
const LIST_TOP: f32 = 68.0;
const FOOTER_H: f32 = 34.0;
const ROW_H: f32 = 40.0;
const ICON_PX: i32 = 32;
const ICON_DIP: f32 = 20.0;
const MOST_ICONS: usize = 200;
const MAX_RESULTS: usize = 24;
const WEB_SEARCH: &str = "https://www.google.com/search?q=";
const WM_MOUSELEAVE: u32 = 0x02A3;
const CTRL_A: char = '\u{1}';
const CTRL_V: char = '\u{16}';

const GLYPH_SEARCH: char = '\u{E721}';
const GLYPH_APP: char = '\u{ECAA}';
const GLYPH_SETTINGS: char = '\u{E713}';
const GLYPH_FILE: char = '\u{E8A5}';
const GLYPH_WEB: char = '\u{E774}';
const GLYPH_SUM: char = '\u{E8EF}';
const GLYPH_NOTE: char = '\u{E70B}';
const GLYPH_CANVAS: char = '\u{E81E}';
const GLYPH_SNIPPET: char = '\u{E8C8}';
const GLYPH_CMD: char = '\u{E756}';
const GLYPH_DAILY: char = '\u{E787}';
const GLYPH_POWER: char = '\u{E7E8}';
const VK_K: u16 = 0x4B;
const VK_F3: u16 = 0x72;

thread_local! {
    static OPEN: Cell<isize> = const { Cell::new(0) };
}

static AWAKE_STATE: AtomicBool = AtomicBool::new(false);

/// Quick actions executable straight from the Command Palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmdId {
    OpenStudio,
    DailyNote,
    NewNote,
    NewCanvas,
    ColorPicker,
    PixelRuler,
    Screenshot,
    OcrCapture,
    PinCapture,
    OpenClipsPopup,
    ClipPasteNext,
    ToggleAwake,
    ProfileNormal,
    ProfileWork,
    ProfileGamer,
    PlanSaver,
    PlanBalanced,
    PlanHigh,
    ToggleTheme,
    ToggleDnd,
    OpenSettings,
    SnapLeft,
    SnapRight,
    SnapCenter,
    SnapMax,
    LockPc,
    SleepPc,
    CloseAllApps,
    RestartPc,
    ShutdownPc,
    EmptyRecycleBin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PcCmd {
    Lock,
    Sleep,
    CloseAllApps,
    Restart,
    Shutdown,
}

impl PcCmd {
    fn all() -> &'static [PcCmd] {
        &[PcCmd::Lock, PcCmd::Sleep, PcCmd::CloseAllApps, PcCmd::Restart, PcCmd::Shutdown]
    }

    fn label(self) -> &'static str {
        match self {
            PcCmd::Lock => "Bloquear computador",
            PcCmd::Sleep => "Suspender computador",
            PcCmd::CloseAllApps => "Fechar todos os apps abertos",
            PcCmd::Restart => "Reiniciar computador",
            PcCmd::Shutdown => "Desligar computador",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            PcCmd::Lock => "pc lock",
            PcCmd::Sleep => "pc sleep",
            PcCmd::CloseAllApps => "pc close · pede confirmação",
            PcCmd::Restart => "pc restart · pede confirmação",
            PcCmd::Shutdown => "pc shutdown · pede confirmação",
        }
    }

    fn keywords(self) -> &'static str {
        match self {
            PcCmd::Lock => "lock bloquear tela",
            PcCmd::Sleep => "sleep suspender dormir",
            PcCmd::CloseAllApps => "close fechar apps janelas tudo",
            PcCmd::Restart => "restart reiniciar reboot",
            PcCmd::Shutdown => "shutdown desligar power off",
        }
    }

    fn glyph(self) -> char {
        match self {
            PcCmd::Lock => '\u{E72E}',
            PcCmd::Sleep => '\u{E708}',
            PcCmd::CloseAllApps => '\u{E8BB}',
            PcCmd::Restart => '\u{E777}',
            PcCmd::Shutdown => GLYPH_POWER,
        }
    }

    fn needs_confirm(self) -> bool {
        matches!(self, PcCmd::CloseAllApps | PcCmd::Restart | PcCmd::Shutdown)
    }

    fn execute(self) {
        match self {
            PcCmd::Lock => metrics::lock_workstation(),
            PcCmd::Sleep => metrics::sleep_pc(),
            PcCmd::CloseAllApps => {
                let _ = metrics::close_all_user_apps();
            }
            PcCmd::Restart => metrics::restart_pc(),
            PcCmd::Shutdown => metrics::shutdown_pc(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum CtrlKAction {
    RunPrimary,
    ShowInFolder(String),
    PreviewFile(String),
    CheckFileLock(std::path::PathBuf),
    CopyText(String),
    AddToShelf(std::path::PathBuf),
    OpenStudioRel(Option<String>),
    OpenUrl(String),
    CaptureToDaily(String),
}

struct ActionMenu {
    item_idx: usize,
    selected: usize,
    entries: Vec<(String, char, CtrlKAction)>,
}

struct CmdMeta {
    id: CmdId,
    glyph: char,
    title: &'static str,
    keywords: &'static str,
}

const COMMANDS: &[CmdMeta] = &[
    CmdMeta { id: CmdId::OpenStudio, glyph: '\u{E81E}', title: k!("Open Aurari Studio"), keywords: "studio notes canvas graph vault notas" },
    CmdMeta { id: CmdId::DailyNote, glyph: GLYPH_DAILY, title: k!("Today's daily note"), keywords: "daily note today hoje diario nota" },
    CmdMeta { id: CmdId::NewNote, glyph: '\u{E70B}', title: k!("New note in Vault"), keywords: "new note markdown create nova nota" },
    CmdMeta { id: CmdId::NewCanvas, glyph: '\u{E8A9}', title: k!("New Canvas board"), keywords: "new canvas board diagram novo quadro" },
    CmdMeta { id: CmdId::ColorPicker, glyph: '\u{EF3C}', title: k!("Color picker"), keywords: "color picker hex rgb eyedropper conta gotas cor" },
    CmdMeta { id: CmdId::PixelRuler, glyph: '\u{ECC6}', title: k!("Pixel ruler"), keywords: "pixel ruler measure regua medir" },
    CmdMeta { id: CmdId::Screenshot, glyph: '\u{E722}', title: k!("Screenshot capture"), keywords: "screenshot capture snip print captura tela" },
    CmdMeta { id: CmdId::OcrCapture, glyph: '\u{E8C1}', title: k!("Read text on screen (OCR)"), keywords: "ocr text read copy ler texto captura" },
    CmdMeta { id: CmdId::PinCapture, glyph: '\u{E718}', title: k!("Pin screen region"), keywords: "pin float topmost fixar captura tela" },
    CmdMeta { id: CmdId::OpenClipsPopup, glyph: '\u{E77F}', title: k!("Clipboard history (Alt+V)"), keywords: "clipboard clips historico colar alt+v" },
    CmdMeta { id: CmdId::ClipPasteNext, glyph: '\u{E77F}', title: k!("Paste next in queue"), keywords: "paste queue next fila colar sequencial clipboard" },
    CmdMeta { id: CmdId::ToggleAwake, glyph: '\u{EC32}', title: k!("Keep awake"), keywords: "awake coffee sleep tela acesa" },
    CmdMeta { id: CmdId::ProfileNormal, glyph: '\u{E77B}', title: k!("Profile: Normal"), keywords: "profile normal perfil" },
    CmdMeta { id: CmdId::ProfileWork, glyph: '\u{E821}', title: k!("Profile: Work"), keywords: "profile work trabalho perfil" },
    CmdMeta { id: CmdId::ProfileGamer, glyph: '\u{E7FC}', title: k!("Profile: Gamer"), keywords: "profile gamer jogo perfil" },
    CmdMeta { id: CmdId::PlanSaver, glyph: '\u{EC0A}', title: k!("Power plan: Power saver"), keywords: "power saver battery energia economia" },
    CmdMeta { id: CmdId::PlanBalanced, glyph: '\u{E945}', title: k!("Power plan: Balanced"), keywords: "power balanced energia equilibrado" },
    CmdMeta { id: CmdId::PlanHigh, glyph: '\u{E945}', title: k!("Power plan: High performance"), keywords: "power high performance turbo energia desempenho" },
    CmdMeta { id: CmdId::ToggleTheme, glyph: '\u{E793}', title: k!("Toggle Dark / Light mode"), keywords: "dark light theme mode tema escuro claro" },
    CmdMeta { id: CmdId::ToggleDnd, glyph: '\u{E708}', title: k!("Toggle Do Not Disturb"), keywords: "dnd disturb silence mute nao perturbe" },
    CmdMeta { id: CmdId::SnapLeft, glyph: '\u{E737}', title: k!("Left"), keywords: "snap left half window janela esquerda metade" },
    CmdMeta { id: CmdId::SnapRight, glyph: '\u{E737}', title: k!("Right"), keywords: "snap right half window janela direita metade" },
    CmdMeta { id: CmdId::SnapCenter, glyph: '\u{E737}', title: k!("Center"), keywords: "snap center window janela centro" },
    CmdMeta { id: CmdId::SnapMax, glyph: '\u{E740}', title: k!("Maximize"), keywords: "snap maximize window janela maximizar" },
    CmdMeta { id: CmdId::OpenSettings, glyph: '\u{E713}', title: k!("Open Aurari Dock Settings"), keywords: "settings config preferences configuracoes" },
    CmdMeta { id: CmdId::LockPc, glyph: '\u{E72E}', title: k!("Lock PC"), keywords: "lock screen pc bloquear" },
    CmdMeta { id: CmdId::SleepPc, glyph: '\u{E708}', title: k!("Sleep PC"), keywords: "sleep suspend pc suspender" },
    CmdMeta { id: CmdId::CloseAllApps, glyph: '\u{E8BB}', title: k!("Close all open apps"), keywords: "close all apps fechar janelas pc" },
    CmdMeta { id: CmdId::RestartPc, glyph: '\u{E777}', title: k!("Restart PC"), keywords: "restart reboot reiniciar pc" },
    CmdMeta { id: CmdId::ShutdownPc, glyph: GLYPH_POWER, title: k!("Shut down PC"), keywords: "shutdown desligar power pc" },
    CmdMeta { id: CmdId::EmptyRecycleBin, glyph: '\u{E74D}', title: k!("Empty Recycle Bin"), keywords: "empty recycle bin trash lixeira esvaziar" },
];

#[derive(Clone, Debug, PartialEq)]
enum PaletteTarget {
    Command(CmdId),
    QuickCapture(String),
    Quicklink { title: String, url: String },
    PcAction(PcCmd),
    Vault { rel_path: String, kind: FileKind },
    Snippet(String),
    Search(Target),
}

#[derive(Clone, Debug, PartialEq)]
struct PaletteItem {
    title: String,
    subtitle: String,
    badge: String,
    glyph: char,
    target: PaletteTarget,
}

impl PaletteItem {
    fn icon_key(&self) -> Option<String> {
        match &self.target {
            PaletteTarget::Search(Target::App(id)) => Some(format!("shell:AppsFolder\\{id}")),
            PaletteTarget::Search(Target::File(path)) => Some(path.clone()),
            _ => None,
        }
    }
}

/// Computes the clamped physical window rectangle for the palette on `work`.
pub fn palette_rect_px(work: RECT, scale: f32) -> (i32, i32, i32, i32) {
    let ww = (work.right - work.left).max(320);
    let wh = (work.bottom - work.top).max(240);
    let pw = ((PALETTE_W * scale).round() as i32).min(ww - 24).max(280);
    let ph = ((PALETTE_H * scale).round() as i32).min(wh - 24).max(220);
    let x = work.left + (ww - pw) / 2;
    let y = (work.top + ((wh as f32 * 0.18).round() as i32)).clamp(work.top + 12, (work.bottom - ph - 12).max(work.top + 12));
    (x, y, pw, ph)
}

/// Filters quick commands for `query`. Leading `>` forces command mode and lists all commands.
fn match_commands(query: &str) -> Vec<&'static CmdMeta> {
    let trimmed = query.trim();
    if let Some(rest) = trimmed.strip_prefix('>') {
        let q = rest.trim().to_lowercase();
        if q.is_empty() {
            return COMMANDS.iter().collect();
        }
        return COMMANDS
            .iter()
            .filter(|c| tr(c.title).to_lowercase().contains(&q) || c.title.to_lowercase().contains(&q) || c.keywords.contains(&q))
            .collect();
    }
    let q = trimmed.to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    COMMANDS
        .iter()
        .filter(|c| tr(c.title).to_lowercase().contains(&q) || c.title.to_lowercase().contains(&q) || (q.chars().count() >= 3 && c.keywords.contains(&q)))
        .collect()
}

/// Builds the ranked unified list shown by the Command Palette.
fn build_items(
    query: &str,
    apps: &[AppItem],
    files: &[String],
    vault_index: &VaultIndex,
    snippets_list: &[Snippet],
    quicklinks: &[super::quicklinks::Quicklink],
    recent: &Recent,
) -> Vec<PaletteItem> {
    let trimmed = query.trim();
    let mut out = Vec::new();

    // Empty query: show top quick commands + recent items
    if trimmed.is_empty() {
        for cmd in COMMANDS.iter().take(6) {
            out.push(PaletteItem {
                title: tr(cmd.title).to_string(),
                subtitle: tr("Command").to_string(),
                badge: tr("Action").to_string(),
                glyph: cmd.glyph,
                target: PaletteTarget::Command(cmd.id),
            });
        }
        for f in recent.list().iter().take(8) {
            out.push(found_to_item(f));
        }
        out.truncate(MAX_RESULTS);
        return out;
    }

    // Explicit command mode (`>...`)
    if trimmed.starts_with('>') {
        for cmd in match_commands(trimmed) {
            out.push(PaletteItem {
                title: tr(cmd.title).to_string(),
                subtitle: tr("Command").to_string(),
                badge: tr("Action").to_string(),
                glyph: cmd.glyph,
                target: PaletteTarget::Command(cmd.id),
            });
        }
        out.truncate(MAX_RESULTS);
        return out;
    }

    // Quick capture into today's Daily Note (`n <texto>`)
    if let Some(rest) = trimmed.strip_prefix("n ").or_else(|| trimmed.strip_prefix("N ")) {
        let note_text = rest.trim();
        if !note_text.is_empty() {
            out.push(PaletteItem {
                title: format!("Capturar: {note_text}"),
                subtitle: "Diário de hoje (## Capturas)".to_string(),
                badge: "Nota".to_string(),
                glyph: GLYPH_DAILY,
                target: PaletteTarget::QuickCapture(note_text.to_string()),
            });
            return out;
        }
    }

    // System actions (`pc` or `pc <filtro>`)
    let lower = trimmed.to_lowercase();
    if lower == "pc" || lower.starts_with("pc ") {
        let filter = lower.strip_prefix("pc").unwrap_or("").trim();
        for cmd in PcCmd::all() {
            if filter.is_empty()
                || cmd.label().to_lowercase().contains(filter)
                || cmd.keywords().contains(filter)
            {
                out.push(PaletteItem {
                    title: cmd.label().to_string(),
                    subtitle: cmd.subtitle().to_string(),
                    badge: if cmd.needs_confirm() { "Confirmar".to_string() } else { "Sistema".to_string() },
                    glyph: cmd.glyph(),
                    target: PaletteTarget::PcAction(*cmd),
                });
            }
        }
        if !out.is_empty() || filter.is_empty() {
            out.truncate(MAX_RESULTS);
            return out;
        }
    }

    // Quicklinks (`g ...`, `gh ...`, `yt ...`, `mdn ...`, `maps ...`, `tr ...`, or user JSON)
    if let Some((link, arg, resolved)) = super::quicklinks::match_query(trimmed, quicklinks) {
        out.push(PaletteItem {
            title: format!("{}: {arg}", link.title),
            subtitle: resolved.clone(),
            badge: "Quicklink".to_string(),
            glyph: GLYPH_WEB,
            target: PaletteTarget::Quicklink { title: link.title, url: resolved },
        });
    }

    // 1. Live Calculator answer (or Smart Converter fallback) at the very top
    if let Some(val) = calc::eval(trimmed) {
        let ans = calc::shown(val);
        out.push(PaletteItem {
            title: format!("= {ans}"),
            subtitle: tr("Press Enter to copy").to_string(),
            badge: tr("Calculator").to_string(),
            glyph: GLYPH_SUM,
            target: PaletteTarget::Search(Target::Answer(ans)),
        });
    } else if let Some(conv) = calc::convert(trimmed, crate::services::currency::latest().as_ref()) {
        out.push(PaletteItem {
            title: format!("= {}", conv.display),
            subtitle: if conv.detail.is_empty() { tr("Press Enter to copy").to_string() } else { conv.detail },
            badge: tr("Calculator").to_string(),
            glyph: GLYPH_SUM,
            target: PaletteTarget::Search(Target::Answer(conv.copy_value)),
        });
    }

    // 2. Quick Commands & Studio Actions
    for cmd in match_commands(trimmed).into_iter().take(5) {
        out.push(PaletteItem {
            title: tr(cmd.title).to_string(),
            subtitle: tr("Command").to_string(),
            badge: tr("Action").to_string(),
            glyph: cmd.glyph,
            target: PaletteTarget::Command(cmd.id),
        });
    }

    // 3. Vault Notes & Canvases
    let q_chars = trimmed.chars().count();
    if q_chars >= 2 {
        for entry in vault_index.search(trimmed).into_iter().take(5) {
            if !matches!(entry.kind, FileKind::Markdown | FileKind::Canvas) {
                continue;
            }
            out.push(vault_to_item(entry));
        }
    }

    // 4. Saved Snippets
    if q_chars >= 2 {
        for s in snippets::search(snippets_list, trimmed).into_iter().take(4) {
            out.push(PaletteItem {
                title: s.title.clone(),
                subtitle: s.body.lines().next().unwrap_or("").to_string(),
                badge: tr("Quick snippets").to_string(),
                glyph: GLYPH_SNIPPET,
                target: PaletteTarget::Snippet(s.body.clone()),
            });
        }
    }

    // 5. Apps, Windows Settings & Files (defer Web fallback to the bottom)
    let ranked = rank(apps, files, trimmed);
    let mut web_item = None;
    for f in ranked {
        if matches!(f.target, Target::Web(_)) {
            web_item = Some(found_to_item(&f));
        } else {
            out.push(found_to_item(&f));
        }
    }
    if let Some(w) = web_item {
        out.push(w);
    }

    out.truncate(MAX_RESULTS);
    out
}

fn vault_to_item(e: &VaultEntry) -> PaletteItem {
    let (glyph, badge) = match e.kind {
        FileKind::Canvas => (GLYPH_CANVAS, tr("Canvas")),
        _ => (GLYPH_NOTE, tr("Note")),
    };
    PaletteItem {
        title: e.title.clone(),
        subtitle: e.rel_path.clone(),
        badge: badge.to_string(),
        glyph,
        target: PaletteTarget::Vault { rel_path: e.rel_path.clone(), kind: e.kind },
    }
}

fn found_to_item(f: &Found) -> PaletteItem {
    let (glyph, badge) = match &f.target {
        Target::App(_) => (GLYPH_APP, tr("App")),
        Target::Page(_) => (GLYPH_SETTINGS, tr("Settings")),
        Target::File(_) => (GLYPH_FILE, tr("File")),
        Target::Web(_) => (GLYPH_WEB, tr("Web")),
        Target::Answer(_) => (GLYPH_SUM, tr("Copy")),
    };
    PaletteItem {
        title: f.shown_name().to_string(),
        subtitle: f.shown_detail().to_string(),
        badge: badge.to_string(),
        glyph,
        target: PaletteTarget::Search(f.target.clone()),
    }
}

struct PaletteWin {
    hwnd: HWND,
    prev_hwnd: isize,
    dev: RenderDevice,
    tx: EventSender,
    _target: DesktopWindowTarget,
    clip_geo: CompositionRoundedRectangleGeometry,
    backdrop: SpriteVisual,
    last_blur: bool,
    content: SpriteVisual,
    surface: CompositionDrawingSurface,
    text: TextCache,
    theme: Theme,
    scale: f32,
    size: (f32, f32),
    query: String,
    all_selected: bool,
    selected: usize,
    hovered: Option<usize>,
    scroll: f32,
    tracking: bool,
    asked: u64,
    apps: Vec<AppItem>,
    files: Vec<String>,
    vault: VaultIndex,
    snippets: Vec<Snippet>,
    quicklinks: Vec<super::quicklinks::Quicklink>,
    recent: Recent,
    items: Vec<PaletteItem>,
    row_hits: Vec<(RectF, usize)>,
    menu_hits: Vec<(RectF, usize)>,
    confirm_pc: Option<PcCmd>,
    action_menu: Option<ActionMenu>,
    icons: HashMap<String, ID2D1Bitmap1>,
    icons_asked: HashSet<String>,
    shell: Shell,
    index: Files,
    opened_at: Instant,
}

/// Opens the instant Command Palette, or closes it if already open.
pub fn toggle(dev: &RenderDevice, tx: EventSender, cfg: &Config) {
    let existing = OPEN.with(Cell::get);
    if existing != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(existing as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        return;
    }
    if let Err(e) = create(dev, tx, cfg) {
        log::debug(&format!("palette open failed: {e}"));
    }
}

/// Delivers background `Shell`/`Files` results while the palette is open.
pub fn on_search_news(news: &News) {
    let raw = OPEN.with(Cell::get);
    if raw == 0 {
        return;
    }
    let Some(cell) = state(HWND(raw as *mut _)) else { return };
    let Ok(mut w) = cell.try_borrow_mut() else { return };
    match news {
        News::Apps(list) => {
            w.apps = list.clone();
            w.refresh();
            w.redraw();
        }
        News::Files { asked, paths } => {
            if *asked != w.asked {
                return;
            }
            w.files = paths.clone().unwrap_or_default();
            w.refresh();
            w.redraw();
        }
        News::Icon { of, size, pixels } => {
            if let Ok(bmp) = upload_pbgra(&w.dev, size.0, size.1, pixels) {
                w.icons.insert(of.clone(), bmp);
                w.redraw();
            }
        }
    }
}

fn state(hwnd: HWND) -> Option<&'static std::cell::RefCell<PaletteWin>> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const std::cell::RefCell<PaletteWin>;
    unsafe { p.as_ref() }
}

fn create(dev: &RenderDevice, tx: EventSender, cfg: &Config) -> Result<()> {
    unsafe {
        let prev_hwnd = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize;
        let instance = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let work = crate::settings::window::cursor_work_area();
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            w!("Aurari Search"),
            WS_POPUP,
            work.left,
            work.top,
            PALETTE_W as i32,
            PALETTE_H as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let scale = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let (x, y, pw, ph) = palette_rect_px(work, scale);
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, pw, ph, SWP_NOACTIVATE | SWP_SHOWWINDOW);

        // Dark mode + host backdrop opt-in; rounded clip is driven by Composition to match VisualStyle.
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const BOOL).cast(), size_of::<BOOL>() as u32);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&dark as *const BOOL).cast(), size_of::<BOOL>() as u32);

        let c = &dev.compositor;
        let interop: ICompositorDesktopInterop = c.cast()?;
        let target = interop.CreateDesktopWindowTarget(hwnd, false)?;
        let root = c.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        let clip_geo = c.CreateRoundedRectangleGeometry()?;
        let clip = c.CreateGeometricClipWithGeometry(&clip_geo)?;
        root.SetClip(&clip)?;
        target.SetRoot(&root)?;
        let backdrop = c.CreateSpriteVisual()?;
        backdrop.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        let initial_blur = crate::render::transparency_enabled();
        if initial_blur {
            let back: CompositionBrush = c.CreateHostBackdropBrush()?.cast()?;
            backdrop.SetBrush(&back)?;
        }
        root.Children()?.InsertAtTop(&backdrop)?;
        let content = c.CreateSpriteVisual()?;
        root.Children()?.InsertAtTop(&content)?;

        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let (cw, ch) = ((rc.right - rc.left).max(1) as f32, (rc.bottom - rc.top).max(1) as f32);
        let shell_r = crate::config::style::current_spec().island_radius.min(22.0);
        clip_geo.SetSize(Vector2 { x: cw, y: ch })?;
        clip_geo.SetCornerRadius(Vector2 { x: shell_r * scale, y: shell_r * scale })?;
        let surface = dev.create_surface(cw, ch)?;
        let brush = c.CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        content.SetBrush(&brush)?;
        content.SetSize(Vector2 { x: cw, y: ch })?;

        let accent = cfg.active_theme().accent;
        let theme = Theme {
            text: Rgba(0xFF, 0xFF, 0xFF, 0xFF),
            subtext: Rgba(0xFF, 0xFF, 0xFF, 0xA0),
            accent: Rgba(accent.0, accent.1, accent.2, 0xFF),
            ..Theme::default()
        };

        let shell = Shell::start(tx.clone());
        shell.apps();
        let index = Files::start(tx.clone());
        let vault_root = VaultConfig::load().active_root();
        let vault = VaultIndex::scan(&vault_root);
        let snippets = snippets::load();
        let quicklinks = super::quicklinks::load();
        let recent = Recent::load(data_dir().join("search.json"));

        let mut win = Box::new(PaletteWin {
            hwnd,
            prev_hwnd,
            dev: dev.clone(),
            tx,
            _target: target,
            clip_geo,
            backdrop,
            last_blur: initial_blur,
            content,
            surface,
            text: TextCache::default(),
            theme,
            scale,
            size: (cw / scale, ch / scale),
            query: String::new(),
            all_selected: false,
            selected: 0,
            hovered: None,
            scroll: 0.0,
            tracking: false,
            asked: 0,
            apps: Vec::new(),
            files: Vec::new(),
            vault,
            snippets,
            quicklinks,
            recent,
            items: Vec::new(),
            row_hits: Vec::new(),
            menu_hits: Vec::new(),
            confirm_pc: None,
            action_menu: None,
            icons: HashMap::new(),
            icons_asked: HashSet::new(),
            shell,
            index,
            opened_at: Instant::now(),
        });
        win.refresh();
        win.redraw();
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(std::cell::RefCell::new(*win))) as isize);
        OPEN.with(|o| o.set(hwnd.0 as isize));
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}

/// Closes the Command Palette if it is currently open.
pub fn close() {
    let open = OPEN.with(|o| o.get());
    if open != 0 {
        let h = HWND(open as *mut _);
        unsafe {
            if IsWindow(Some(h)).as_bool() {
                let _ = DestroyWindow(h);
            }
        }
        OPEN.with(|o| o.set(0));
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCDESTROY {
        let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut std::cell::RefCell<PaletteWin>;
        if !p.is_null() {
            let win = unsafe { Box::from_raw(p).into_inner() };
            drop(win);
        }
        OPEN.with(|o| o.set(0));
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_CLOSE {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return LRESULT(0);
    }
    if let Some(cell) = state(hwnd)
        && let Ok(mut w) = cell.try_borrow_mut()
    {
        return w.handle(msg, wparam, lparam).unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) });
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

impl PaletteWin {
    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_ACTIVATE => {
                // Close when focus leaves after opening (grace window avoids instant close on hotkey bounce).
                if (wparam.0 & 0xFFFF) == WA_INACTIVE as usize && self.opened_at.elapsed().as_millis() > 120 {
                    self.close_async();
                }
                return None;
            }
            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                if let Some(menu) = self.action_menu.as_mut() {
                    match vk {
                        x if x == VK_ESCAPE.0 => {
                            self.action_menu = None;
                            self.redraw();
                        }
                        x if x == VK_DOWN.0 => {
                            if !menu.entries.is_empty() {
                                menu.selected = (menu.selected + 1).min(menu.entries.len() - 1);
                                self.redraw();
                            }
                        }
                        x if x == VK_UP.0 => {
                            menu.selected = menu.selected.saturating_sub(1);
                            self.redraw();
                        }
                        x if x == VK_RETURN.0 => {
                            let idx = menu.selected;
                            if let Some((_, _, act)) = menu.entries.get(idx).cloned() {
                                let item_idx = menu.item_idx;
                                self.action_menu = None;
                                self.run_ctrl_k(item_idx, act);
                            }
                        }
                        x if ctrl && x == VK_K => {
                            self.action_menu = None;
                            self.redraw();
                        }
                        _ => {}
                    }
                    return Some(LRESULT(0));
                }
                match vk {
                    x if ctrl && x == VK_K => {
                        self.open_action_menu();
                        self.redraw();
                    }
                    x if x == VK_F3 || (ctrl && x == VK_SPACE.0) => {
                        if let Some(PaletteItem { target: PaletteTarget::Search(Target::File(path)), .. }) = self.items.get(self.selected) {
                            self.tx.send(AppEvent::PreviewFile(path.clone()));
                            self.close_async();
                        }
                    }
                    x if x == VK_ESCAPE.0 => {
                        if self.confirm_pc.take().is_some() {
                            self.redraw();
                        } else if !self.query.is_empty() {
                            self.query.clear();
                            self.all_selected = false;
                            self.look();
                            self.redraw();
                        } else {
                            self.close_async();
                        }
                    }
                    x if x == VK_DOWN.0 => {
                        self.confirm_pc = None;
                        if !self.items.is_empty() {
                            self.selected = (self.selected + 1).min(self.items.len() - 1);
                            self.ensure_selected_visible();
                            self.redraw();
                        }
                    }
                    x if x == VK_UP.0 => {
                        self.confirm_pc = None;
                        self.selected = self.selected.saturating_sub(1);
                        self.ensure_selected_visible();
                        self.redraw();
                    }
                    x if x == VK_NEXT.0 => {
                        self.confirm_pc = None;
                        if !self.items.is_empty() {
                            self.selected = (self.selected + 7).min(self.items.len() - 1);
                            self.ensure_selected_visible();
                            self.redraw();
                        }
                    }
                    x if x == VK_PRIOR.0 => {
                        self.confirm_pc = None;
                        self.selected = self.selected.saturating_sub(7);
                        self.ensure_selected_visible();
                        self.redraw();
                    }
                    x if x == VK_RETURN.0 => self.run(self.selected, ctrl),
                    _ => return None,
                }
            }
            WM_CHAR => {
                if self.action_menu.is_some() {
                    return Some(LRESULT(0));
                }
                let Some(ch) = char::from_u32(wparam.0 as u32) else { return None };
                match ch {
                    '\r' | '\n' | '\u{1b}' | '\u{0b}' => {}
                    CTRL_A => {
                        self.all_selected = !self.query.is_empty();
                        self.redraw();
                    }
                    CTRL_V => {
                        if let Some(txt) = read_text(self.hwnd) {
                            let one_line: String = txt.chars().filter(|c| !c.is_control()).take(80).collect();
                            if self.all_selected {
                                self.query.clear();
                                self.all_selected = false;
                            }
                            self.confirm_pc = None;
                            self.query.push_str(&one_line);
                            self.look();
                            self.redraw();
                        }
                    }
                    '\u{08}' => {
                        self.confirm_pc = None;
                        if self.all_selected {
                            self.query.clear();
                            self.all_selected = false;
                        } else {
                            self.query.pop();
                        }
                        self.look();
                        self.redraw();
                    }
                    c if !c.is_control() => {
                        self.confirm_pc = None;
                        if self.all_selected {
                            self.query.clear();
                            self.all_selected = false;
                        }
                        if self.query.chars().count() < 80 {
                            self.query.push(c);
                            self.look();
                            self.redraw();
                        }
                    }
                    _ => return None,
                }
            }
            WM_MOUSEMOVE => {
                let (x, y) = self.dip(lparam);
                if !self.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    self.tracking = unsafe { TrackMouseEvent(&mut t).is_ok() };
                }
                let hit = self.row_hits.iter().find(|(r, _)| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h).map(|(_, i)| *i);
                if hit != self.hovered {
                    self.hovered = hit;
                    if let Some(i) = hit {
                        self.selected = i;
                    }
                    self.redraw();
                }
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                if self.hovered.take().is_some() {
                    self.redraw();
                }
            }
            WM_LBUTTONDOWN => {
                let (x, y) = self.dip(lparam);
                if let Some(menu) = self.action_menu.take() {
                    if let Some((_, mi)) = self.menu_hits.iter().find(|(r, _)| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h).copied()
                        && let Some((_, _, act)) = menu.entries.get(mi).cloned()
                    {
                        self.run_ctrl_k(menu.item_idx, act);
                    } else {
                        self.redraw();
                    }
                    return Some(LRESULT(0));
                }
                if let Some((_, idx)) = self.row_hits.iter().find(|(r, _)| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h).copied() {
                    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                    self.run(idx, ctrl);
                }
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let max_s = self.max_scroll();
                self.scroll = (self.scroll - delta as f32 / 120.0 * ROW_H * 2.0).clamp(0.0, max_s);
                self.redraw();
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn dip(&self, lparam: LPARAM) -> (f32, f32) {
        let x = (lparam.0 & 0xFFFF) as i16 as f32;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        (x / self.scale, y / self.scale)
    }

    fn close_async(&self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    fn list_h(&self) -> f32 {
        (self.size.1 - LIST_TOP - FOOTER_H).max(ROW_H)
    }

    fn max_scroll(&self) -> f32 {
        (self.items.len() as f32 * ROW_H - self.list_h()).max(0.0)
    }

    fn ensure_selected_visible(&mut self) {
        let room = self.list_h();
        let top = self.selected as f32 * ROW_H;
        let bottom = top + ROW_H;
        if top < self.scroll {
            self.scroll = top;
        } else if bottom > self.scroll + room {
            self.scroll = bottom - room;
        }
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    fn look(&mut self) {
        self.asked += 1;
        let q = self.query.trim();
        if !q.is_empty() && !q.starts_with('>') {
            self.index.ask(self.asked, q);
        }
        let text = self.query.clone();
        self.files.retain(|p| super::score(super::split_path(p).0, &text).is_some());
        self.selected = 0;
        self.scroll = 0.0;
        self.refresh();
    }

    fn refresh(&mut self) {
        self.items = build_items(&self.query, &self.apps, &self.files, &self.vault, &self.snippets, &self.quicklinks, &self.recent);
        if self.selected >= self.items.len() {
            self.selected = 0;
        }
        if self.icons.len() > MOST_ICONS {
            self.icons.clear();
            self.icons_asked.clear();
        }
        for of in self.items.iter().filter_map(PaletteItem::icon_key) {
            if self.icons_asked.insert(of.clone()) {
                self.shell.icon(&of, ICON_PX);
            }
        }
    }

    fn open_action_menu(&mut self) {
        let Some(item) = self.items.get(self.selected) else { return };
        let mut entries: Vec<(String, char, CtrlKAction)> = vec![
            ("Executar / Abrir".to_string(), '\u{E768}', CtrlKAction::RunPrimary),
        ];
        match &item.target {
            PaletteTarget::Search(Target::File(path)) => {
                entries.push(("Prévia rápida (F3 / Ctrl+Espaço)".to_string(), '\u{E890}', CtrlKAction::PreviewFile(path.clone())));
                entries.push(("Quem trava este arquivo?".to_string(), '\u{E72E}', CtrlKAction::CheckFileLock(std::path::PathBuf::from(path))));
                entries.push(("Mostrar na pasta".to_string(), '\u{E8B7}', CtrlKAction::ShowInFolder(path.clone())));
                entries.push(("Copiar caminho".to_string(), '\u{E8C8}', CtrlKAction::CopyText(path.clone())));
                entries.push(("Adicionar à Estante".to_string(), '\u{E8A5}', CtrlKAction::AddToShelf(std::path::PathBuf::from(path))));
            }
            PaletteTarget::Search(Target::Answer(ans)) => {
                entries.push(("Copiar resultado".to_string(), '\u{E8C8}', CtrlKAction::CopyText(ans.clone())));
                entries.push(("Enviar para Nota do Dia".to_string(), GLYPH_DAILY, CtrlKAction::CaptureToDaily(ans.clone())));
            }
            PaletteTarget::Search(Target::Web(words)) => {
                let url = format!("{WEB_SEARCH}{}", url_encode(words));
                entries.push(("Copiar link".to_string(), '\u{E8C8}', CtrlKAction::CopyText(url)));
            }
            PaletteTarget::Quicklink { url, .. } => {
                entries.push(("Abrir no navegador".to_string(), GLYPH_WEB, CtrlKAction::OpenUrl(url.clone())));
                entries.push(("Copiar URL".to_string(), '\u{E8C8}', CtrlKAction::CopyText(url.clone())));
            }
            PaletteTarget::Vault { rel_path, .. } => {
                entries.push(("Abrir no Aurari Studio".to_string(), '\u{E81E}', CtrlKAction::OpenStudioRel(Some(rel_path.clone()))));
                entries.push(("Copiar caminho relativo".to_string(), '\u{E8C8}', CtrlKAction::CopyText(rel_path.clone())));
            }
            PaletteTarget::Snippet(body) => {
                entries.push(("Copiar snippet".to_string(), '\u{E8C8}', CtrlKAction::CopyText(body.clone())));
                entries.push(("Enviar para Nota do Dia".to_string(), GLYPH_DAILY, CtrlKAction::CaptureToDaily(body.clone())));
            }
            PaletteTarget::QuickCapture(txt) => {
                entries.push(("Copiar texto".to_string(), '\u{E8C8}', CtrlKAction::CopyText(txt.clone())));
            }
            PaletteTarget::Command(_) | PaletteTarget::PcAction(_) | PaletteTarget::Search(Target::App(_)) | PaletteTarget::Search(Target::Page(_)) => {
                entries.push(("Copiar título".to_string(), '\u{E8C8}', CtrlKAction::CopyText(item.title.clone())));
            }
        }
        self.action_menu = Some(ActionMenu { item_idx: self.selected, selected: 0, entries });
    }

    fn run_ctrl_k(&mut self, item_idx: usize, act: CtrlKAction) {
        match act {
            CtrlKAction::RunPrimary => self.run(item_idx, false),
            CtrlKAction::ShowInFolder(path) => {
                show_in_folder(&path);
                self.close_async();
            }
            CtrlKAction::PreviewFile(path) => {
                self.tx.send(AppEvent::PreviewFile(path));
                self.close_async();
            }
            CtrlKAction::CheckFileLock(path) => {
                self.tx.send(AppEvent::CheckFileLock(path));
                self.close_async();
            }
            CtrlKAction::CopyText(txt) => {
                let _ = clip_write(self.hwnd, Payload::Text(&txt));
                self.close_async();
            }
            CtrlKAction::AddToShelf(path) => {
                self.tx.send(AppEvent::AddToShelf(path));
                self.close_async();
            }
            CtrlKAction::OpenStudioRel(rel_path) => {
                self.tx.send(AppEvent::OpenVaultStudio { rel_path });
                self.close_async();
            }
            CtrlKAction::OpenUrl(url) => {
                system::open(&url);
                self.close_async();
            }
            CtrlKAction::CaptureToDaily(txt) => {
                let root = VaultConfig::load().active_root();
                vault::ensure_default_vault(&root);
                if vault::append_quick_capture(&root, &txt).is_ok() {
                    self.tx.send(AppEvent::VaultChanged);
                }
                self.close_async();
            }
        }
    }

    fn run(&mut self, i: usize, show_folder: bool) {
        let Some(item) = self.items.get(i).cloned() else { return };
        match item.target {
            PaletteTarget::Command(cmd) => {
                let pc_opt = match cmd {
                    CmdId::CloseAllApps => Some(PcCmd::CloseAllApps),
                    CmdId::RestartPc => Some(PcCmd::Restart),
                    CmdId::ShutdownPc => Some(PcCmd::Shutdown),
                    _ => None,
                };
                if let Some(pc) = pc_opt {
                    if self.confirm_pc == Some(pc) {
                        self.confirm_pc = None;
                        pc.execute();
                        self.close_async();
                    } else {
                        self.confirm_pc = Some(pc);
                        self.redraw();
                    }
                    return;
                }
                self.run_command(cmd);
            }
            PaletteTarget::PcAction(pc) => {
                if pc.needs_confirm() && self.confirm_pc != Some(pc) {
                    self.confirm_pc = Some(pc);
                    self.redraw();
                    return;
                }
                self.confirm_pc = None;
                pc.execute();
            }
            PaletteTarget::QuickCapture(note_text) => {
                let root = VaultConfig::load().active_root();
                vault::ensure_default_vault(&root);
                if vault::append_quick_capture(&root, &note_text).is_ok() {
                    self.tx.send(AppEvent::VaultChanged);
                }
            }
            PaletteTarget::Quicklink { url, .. } => {
                system::open(&url);
            }
            PaletteTarget::Vault { rel_path, .. } => {
                self.tx.send(AppEvent::OpenVaultStudio { rel_path: Some(rel_path) });
            }
            PaletteTarget::Snippet(body) => {
                let _ = clip_write(self.hwnd, Payload::Text(&body));
            }
            PaletteTarget::Search(t) => {
                unsafe {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                }
                let ok = match &t {
                    Target::File(path) if show_folder => {
                        show_in_folder(path);
                        true
                    }
                    Target::Answer(ans) => clip_write(self.hwnd, Payload::Text(ans)).is_ok(),
                    Target::App(id) => pins::launch_app(id),
                    Target::File(path) => pins::launch(path),
                    Target::Page(addr) => {
                        system::open(addr);
                        true
                    }
                    Target::Web(words) => {
                        system::open(&format!("{WEB_SEARCH}{}", url_encode(words)));
                        true
                    }
                };
                if ok {
                    self.recent.add(&Found {
                        name: item.title,
                        detail: item.subtitle,
                        target: t,
                    });
                }
            }
        }
        self.close_async();
    }

    fn run_command(&self, cmd: CmdId) {
        match cmd {
            CmdId::OpenStudio => self.tx.send(AppEvent::OpenVaultStudio { rel_path: None }),
            CmdId::DailyNote => {
                let root = VaultConfig::load().active_root();
                vault::ensure_default_vault(&root);
                if let Ok((_, rel)) = vault::ensure_daily_note(&root) {
                    self.tx.send(AppEvent::VaultChanged);
                    self.tx.send(AppEvent::OpenVaultStudio { rel_path: Some(rel) });
                }
            }
            CmdId::NewNote => {
                let root = VaultConfig::load().active_root();
                vault::ensure_default_vault(&root);
                let rel = vault::unique_note_name(&root, tr("Untitled note"));
                if vault::write_note(&root, &rel, "# \n").is_ok() {
                    self.tx.send(AppEvent::VaultChanged);
                    self.tx.send(AppEvent::OpenVaultStudio { rel_path: Some(rel) });
                }
            }
            CmdId::NewCanvas => {
                let root = VaultConfig::load().active_root();
                vault::ensure_default_vault(&root);
                let rel = vault::unique_canvas_name(&root, tr("Untitled canvas"));
                if vault::write_note(&root, &rel, "{\n  \"nodes\": [],\n  \"edges\": []\n}\n").is_ok() {
                    self.tx.send(AppEvent::VaultChanged);
                    self.tx.send(AppEvent::OpenVaultStudio { rel_path: Some(rel) });
                }
            }
            CmdId::ColorPicker => self.tx.send(AppEvent::OpenColorPicker),
            CmdId::PixelRuler => self.tx.send(AppEvent::OpenPixelRuler),
            CmdId::Screenshot => self.tx.send(AppEvent::Screenshot { whole: false }),
            CmdId::OcrCapture => self.tx.send(AppEvent::Capture(crate::tools::CaptureMode::Ocr)),
            CmdId::PinCapture => self.tx.send(AppEvent::Capture(crate::tools::CaptureMode::Pin)),
            CmdId::OpenClipsPopup => self.tx.send(AppEvent::OpenClipsPopup),
            CmdId::ClipPasteNext => self.tx.send(AppEvent::ClipPasteNext),
            CmdId::ToggleAwake => {
                let next = !AWAKE_STATE.load(Ordering::Relaxed);
                AWAKE_STATE.store(next, Ordering::Relaxed);
                metrics::set_awake(next);
            }
            CmdId::ProfileNormal => write_config_key("profiles", "active", &toml_string("normal")),
            CmdId::ProfileWork => write_config_key("profiles", "active", &toml_string("work")),
            CmdId::ProfileGamer => write_config_key("profiles", "active", &toml_string("gamer")),
            CmdId::PlanSaver => {
                metrics::set_power_plan(PowerPlanKind::PowerSaver);
            }
            CmdId::PlanBalanced => {
                metrics::set_power_plan(PowerPlanKind::Balanced);
            }
            CmdId::PlanHigh => {
                metrics::set_power_plan(PowerPlanKind::HighPerformance);
            }
            CmdId::ToggleTheme => {
                metrics::toggle_windows_theme();
            }
            CmdId::ToggleDnd => {
                metrics::toggle_dnd();
            }
            CmdId::SnapLeft => {
                if self.prev_hwnd != 0 {
                    crate::tools::snap::snap_window(HWND(self.prev_hwnd as _), crate::tools::snap::SnapZone::LeftHalf);
                }
            }
            CmdId::SnapRight => {
                if self.prev_hwnd != 0 {
                    crate::tools::snap::snap_window(HWND(self.prev_hwnd as _), crate::tools::snap::SnapZone::RightHalf);
                }
            }
            CmdId::SnapCenter => {
                if self.prev_hwnd != 0 {
                    crate::tools::snap::snap_window(HWND(self.prev_hwnd as _), crate::tools::snap::SnapZone::Center75);
                }
            }
            CmdId::SnapMax => {
                if self.prev_hwnd != 0 {
                    crate::tools::snap::snap_window(HWND(self.prev_hwnd as _), crate::tools::snap::SnapZone::Maximize);
                }
            }
            CmdId::OpenSettings => self.tx.send(AppEvent::Run(TrayCommand::OpenSettings)),
            CmdId::LockPc => metrics::lock_workstation(),
            CmdId::SleepPc => metrics::sleep_pc(),
            CmdId::CloseAllApps => {
                let _ = metrics::close_all_user_apps();
            }
            CmdId::RestartPc => metrics::restart_pc(),
            CmdId::ShutdownPc => metrics::shutdown_pc(),
            CmdId::EmptyRecycleBin => metrics::empty_recycle_bin_async(|| {}),
        }
    }

    fn redraw(&mut self) {
        let mut hits = Vec::new();
        let mut menu_hits = Vec::new();
        let (w, h) = self.size;
        let surface = self.surface.clone();
        let dwrite = self.dev.dwrite.clone();
        let theme = self.theme.clone();
        let query = &self.query;
        let all_sel = self.all_selected;
        let items = &self.items;
        let selected = self.selected;
        let scroll = self.scroll;
        let icons = &self.icons;
        let confirm_pc = self.confirm_pc;
        let action_menu = self.action_menu.as_ref();
        let blur = crate::render::transparency_enabled();
        let shell_r = crate::config::style::current_spec().island_radius.min(22.0);
        let _ = self.clip_geo.SetSize(Vector2 { x: w * self.scale, y: h * self.scale });
        let _ = self.clip_geo.SetCornerRadius(Vector2 { x: shell_r * self.scale, y: shell_r * self.scale });
        if blur != self.last_blur {
            self.last_blur = blur;
            if blur {
                if let Ok(back) = self.dev.compositor.CreateHostBackdropBrush()
                    && let Ok(b) = back.cast::<CompositionBrush>()
                {
                    let _ = self.backdrop.SetBrush(&b);
                }
            } else {
                let _ = self.backdrop.SetBrush(None::<&CompositionBrush>);
            }
        }

        let _ = draw_on(&surface, &dwrite, &self.text, &theme, self.scale, |p| {
            paint_palette(p, (w, h), &theme, query, all_sel, items, selected, scroll, icons, blur, confirm_pc, action_menu, &mut hits, &mut menu_hits);
        });
        self.row_hits = hits;
        self.menu_hits = menu_hits;
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_palette(
    p: &mut crate::ui::painter::Painter,
    (w, h): (f32, f32),
    theme: &Theme,
    query: &str,
    all_sel: bool,
    items: &[PaletteItem],
    selected: usize,
    scroll: f32,
    icons: &HashMap<String, ID2D1Bitmap1>,
    blur: bool,
    confirm_pc: Option<PcCmd>,
    action_menu: Option<&ActionMenu>,
    hits: &mut Vec<(RectF, usize)>,
    menu_hits: &mut Vec<(RectF, usize)>,
) {
    let accent = theme.accent;
    let spec = p.style();
    let list_h = (h - LIST_TOP - FOOTER_H).max(ROW_H);
    let shell_r = spec.island_radius.min(22.0);
    let ctrl_r = spec.control_radius.min(10.0);

    // Styled glass body respecting VisualStyle + Theme
    let alpha = if blur { spec.adaptive_opacity.unwrap_or(theme.tint.3.max(0xCC)) } else { 0xFF };
    let bg = Rgba(theme.tint.0, theme.tint.1, theme.tint.2, alpha);
    p.round_rect(RectF { x: 0.0, y: 0.0, w, h }, shell_r, bg);
    p.draw_surface_chrome(RectF { x: 0.0, y: 0.0, w, h }, shell_r, accent);

    // Search bar
    let bar = RectF { x: PAD_X, y: SEARCH_Y, w: w - 2.0 * PAD_X, h: SEARCH_H };
    p.round_rect(bar, ctrl_r, p.well_bg());
    p.round_rect_stroke(bar, ctrl_r, 1.0, Rgba(accent.0, accent.1, accent.2, 0x60));
    p.icon(GLYPH_SEARCH, RectF { x: bar.x + 10.0, y: bar.y, w: 26.0, h: bar.h }, 16.0, accent);

    let tx = bar.x + 42.0;
    let tw = (bar.w - 54.0).max(40.0);
    if query.is_empty() {
        let st = TextStyle { size: 16.0, color: theme.subtext, ellipsis: true, ..TextStyle::default() };
        p.text(tr("Search apps, notes, files, or type > for commands…"), RectF { x: tx, y: bar.y, w: tw, h: bar.h }, &st);
    } else {
        let st = TextStyle { size: 16.0, weight: 500, color: theme.text, ellipsis: true, ..TextStyle::default() };
        if all_sel {
            let mw = p.text_width(query, &st).min(tw);
            p.round_rect(RectF { x: tx - 2.0, y: bar.y + 9.0, w: mw + 4.0, h: bar.h - 18.0 }, 4.0, Rgba(accent.0, accent.1, accent.2, 0x55));
        }
        p.text(query, RectF { x: tx, y: bar.y, w: tw, h: bar.h }, &st);
    }

    // Divider
    p.round_rect(RectF { x: PAD_X, y: LIST_TOP - 4.0, w: w - 2.0 * PAD_X, h: 1.0 }, 0.0, p.inner_border());

    // Results list
    let list = RectF { x: PAD_X - 4.0, y: LIST_TOP, w: w - 2.0 * PAD_X + 8.0, h: list_h };
    p.push_clip(list);
    if items.is_empty() {
        let st = TextStyle { size: 13.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
        p.text(tr("No matches"), list, &st);
    } else {
        let first = (scroll / ROW_H) as usize;
        let into = scroll - first as f32 * ROW_H;
        let vis = (list_h / ROW_H).ceil() as usize + 2;
        let row_r = spec.control_radius.min(8.0);
        for (k, i) in (first..items.len()).take(vis).enumerate() {
            let item = &items[i];
            let r = RectF { x: list.x + 2.0, y: list.y + k as f32 * ROW_H - into, w: list.w - 4.0, h: ROW_H - 2.0 };
            let here = i == selected;
            if here {
                p.round_rect(r, row_r, p.active_fill());
                if !spec.solid_active {
                    p.round_rect_stroke(r, row_r, 1.0, Rgba(accent.0, accent.1, accent.2, 0x65));
                }
            }
            let row_fg = if here { p.active_ink() } else { theme.text };
            let row_sub = if here && spec.solid_active { row_fg.with_alpha(0xC8) } else { theme.subtext };
            let icon_rect = RectF { x: r.x + 10.0, y: r.y + (r.h - ICON_DIP) / 2.0, w: ICON_DIP, h: ICON_DIP };
            match item.icon_key().and_then(|k| icons.get(&k)) {
                Some(bmp) => p.scaled_image(bmp, icon_rect),
                None => p.icon(item.glyph, icon_rect, 15.0, if here && spec.solid_active { row_fg } else if here { accent } else { theme.subtext }),
            }

            let badge_fg = if here && spec.solid_active { row_fg } else if here { accent } else { theme.subtext };
            let badge_st = TextStyle { size: 10.5, weight: 600, color: badge_fg, align: Align::Center, ..TextStyle::default() };
            let bw = (p.text_width(&item.badge, &badge_st).ceil() + 14.0).min(110.0);
            let badge_r = RectF { x: r.x + r.w - bw - 8.0, y: r.y + (r.h - 20.0) / 2.0, w: bw, h: 20.0 };
            p.round_rect(badge_r, spec.control_radius.min(6.0), row_fg.with_alpha(if here { 0x1A } else { 0x0E }));
            p.text(&item.badge, badge_r, &badge_st);

            let rx = icon_rect.x + ICON_DIP + 12.0;
            let rw = (badge_r.x - rx - 10.0).max(60.0);
            let title_st = TextStyle { size: 13.5, weight: if here { 600 } else { 400 }, color: row_fg, ellipsis: true, ..TextStyle::default() };
            let title_w = (p.text_width(&item.title, &title_st).ceil() + 4.0).min(rw * 0.72);
            p.text(&item.title, RectF { x: rx, y: r.y, w: title_w, h: r.h }, &title_st);

            if !item.subtitle.is_empty() && rw > title_w + 16.0 {
                let sub_st = TextStyle { size: 11.5, color: row_sub, ellipsis: true, ..TextStyle::default() };
                p.text(&item.subtitle, RectF { x: rx + title_w + 8.0, y: r.y, w: rw - title_w - 8.0, h: r.h }, &sub_st);
            }

            if r.y + r.h > list.y && r.y < list.y + list.h {
                let cy = r.y.max(list.y);
                let ch = (r.y + r.h).min(list.y + list.h) - cy;
                hits.push((RectF { y: cy, h: ch, ..r }, i));
            }
        }
    }
    p.pop_clip();

    // Confirmation banner for destructive PC actions
    if let Some(pc) = confirm_pc {
        let br = RectF { x: PAD_X, y: h - FOOTER_H - 36.0, w: w - 2.0 * PAD_X, h: 30.0 };
        p.round_rect(br, spec.control_radius.min(8.0), Rgba(0xC8, 0x3C, 0x32, 0xE6));
        p.round_rect_stroke(br, spec.control_radius.min(8.0), 1.0, Rgba(0xFF, 0x8A, 0x80, 0xB0));
        let msg = format!("Pressione Enter novamente para: {} (Esc cancela)", pc.label());
        let st = TextStyle { size: 12.0, weight: 600, color: Rgba(0xFF, 0xFF, 0xFF, 0xFF), align: Align::Center, ellipsis: true, ..TextStyle::default() };
        p.text(&msg, br, &st);
    }

    // Ctrl+K contextual Action Menu overlay
    if let Some(menu) = action_menu {
        draw_action_menu(p, (w, h), theme, menu, menu_hits);
    }

    // Footer hint strip
    let fy = h - FOOTER_H;
    p.round_rect(RectF { x: PAD_X, y: fy, w: w - 2.0 * PAD_X, h: 1.0 }, 0.0, p.inner_border());
    let fst = TextStyle { size: 11.0, color: theme.subtext, ellipsis: true, ..TextStyle::default() };
    p.text(tr("↑↓ Navigate  ·  Enter Run  ·  Ctrl+K Actions  ·  n Note  ·  pc System  ·  > Commands  ·  Esc Close"), RectF { x: PAD_X, y: fy + 2.0, w: w - 2.0 * PAD_X, h: FOOTER_H - 4.0 }, &fst);
}

fn draw_action_menu(
    p: &mut crate::ui::painter::Painter,
    (w, h): (f32, f32),
    theme: &Theme,
    menu: &ActionMenu,
    menu_hits: &mut Vec<(RectF, usize)>,
) {
    let accent = theme.accent;
    let mw = 264.0_f32;
    let row_h = 34.0_f32;
    let head_h = 26.0_f32;
    let mh = head_h + menu.entries.len() as f32 * row_h + 10.0;
    let mx = (w - mw - PAD_X).max(PAD_X);
    let my = (h - FOOTER_H - mh - 8.0).max(LIST_TOP);
    let box_r = RectF { x: mx, y: my, w: mw, h: mh };

    let spec = p.style();
    let menu_r = spec.card_radius.clamp(4.0, 10.0);
    let row_r = spec.control_radius.min(7.0);
    p.round_rect(RectF { x: mx + 2.0, y: my + 4.0, w: mw, h: mh }, menu_r, Rgba(0, 0, 0, 0x78));
    p.round_rect(box_r, menu_r, Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xF5));
    p.draw_surface_chrome(box_r, menu_r, accent);

    let hst = TextStyle { size: 10.5, weight: 600, color: theme.subtext, ..TextStyle::default() };
    p.text("Ações rápidas (Ctrl+K)", RectF { x: mx + 12.0, y: my + 6.0, w: mw - 24.0, h: 16.0 }, &hst);

    for (i, (label, glyph, _)) in menu.entries.iter().enumerate() {
        let r = RectF { x: mx + 6.0, y: my + head_h + i as f32 * row_h, w: mw - 12.0, h: row_h - 2.0 };
        let on = i == menu.selected;
        if on {
            p.round_rect(r, row_r, p.active_fill());
        }
        let fg = if on { p.active_ink() } else { theme.text };
        let gcol = if on && spec.solid_active {
            fg
        } else if on {
            accent
        } else {
            theme.subtext
        };
        p.icon(*glyph, RectF { x: r.x + 8.0, w: 18.0, ..r }, 13.0, gcol);
        let st = TextStyle { size: 12.5, weight: if on { 600 } else { 400 }, color: fg, ellipsis: true, ..TextStyle::default() };
        p.text(label, RectF { x: r.x + 30.0, w: r.w - 36.0, ..r }, &st);
        menu_hits.push((r, i));
    }
}

/// Renders the real `Alt+Space` Command Palette into `rect` for the Design Lab
/// and offscreen WIC PNG exporter.
#[cfg(feature = "design_lab")]
pub fn paint_preview(p: &mut crate::ui::painter::Painter, rect: RectF, theme: &Theme) {
    use windows::Foundation::Numerics::Matrix3x2;
    let items = [
        PaletteItem {
            title: tr("Open Aurari Studio").into(),
            subtitle: "Notas, Canvas e Grafo".into(),
            badge: "Ação".into(),
            glyph: '\u{E81E}',
            target: PaletteTarget::Command(CmdId::OpenStudio),
        },
        PaletteItem {
            title: tr("Color picker").into(),
            subtitle: "Capturar HEX/RGB da tela".into(),
            badge: "Ação".into(),
            glyph: '\u{EF3C}',
            target: PaletteTarget::Command(CmdId::ColorPicker),
        },
        PaletteItem {
            title: "Notas de Design.md".into(),
            subtitle: "Vault / Aurari".into(),
            badge: "Nota".into(),
            glyph: GLYPH_NOTE,
            target: PaletteTarget::Command(CmdId::OpenStudio),
        },
        PaletteItem {
            title: "Arquitetura.canvas".into(),
            subtitle: "JSON Canvas 1.0".into(),
            badge: "Canvas".into(),
            glyph: GLYPH_CANVAS,
            target: PaletteTarget::Command(CmdId::NewCanvas),
        },
        PaletteItem {
            title: "= 360".into(),
            subtitle: "24 * 15".into(),
            badge: "Cálculo".into(),
            glyph: GLYPH_SUM,
            target: PaletteTarget::Snippet("360".into()),
        },
        PaletteItem {
            title: tr("Settings").into(),
            subtitle: "Preferências do Aurari Dock".into(),
            badge: "Ação".into(),
            glyph: GLYPH_SETTINGS,
            target: PaletteTarget::Command(CmdId::OpenSettings),
        },
    ];
    p.push_clip(rect);
    let prev = p.push_transform(Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: rect.x, m32: rect.y });
    let mut hits = Vec::new();
    let mut menu_hits = Vec::new();
    paint_palette(p, (rect.w, rect.h), theme, "", false, &items, 0, 0.0, &HashMap::new(), true, None, None, &mut hits, &mut menu_hits);
    p.pop_transform(prev);
    p.pop_clip();
}

fn write_config_key(table: &str, key: &str, value: &str) {
    let path = config::config_path();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let next = set_value(&text, table, key, value);
    let _ = std::fs::write(path, next);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_prefix_lists_all_commands_and_filters() {
        let all = match_commands(">");
        assert_eq!(all.len(), COMMANDS.len());
        let studio = match_commands(">studio");
        assert!(studio.iter().any(|c| c.id == CmdId::OpenStudio));
        let normal = match_commands("color picker");
        assert!(normal.iter().any(|c| c.id == CmdId::ColorPicker));
    }

    #[test]
    fn build_items_includes_calc_vault_snippets_and_commands() {
        let vault = VaultIndex::default();
        let snips = vec![Snippet { id: 1, title: "Email sig".into(), keyword: "sig".into(), body: "Best regards".into() }];
        let links = super::super::quicklinks::defaults();
        let recent = Recent::default();
        let math = build_items("12*8", &[], &[], &vault, &snips, &links, &recent);
        assert!(math.iter().any(|i| i.title == "= 96"));
        let sn = build_items("sig", &[], &[], &vault, &snips, &links, &recent);
        assert!(sn.iter().any(|i| matches!(&i.target, PaletteTarget::Snippet(b) if b == "Best regards")));
        let cap = build_items("n comprar café", &[], &[], &vault, &snips, &links, &recent);
        assert!(matches!(&cap[0].target, PaletteTarget::QuickCapture(t) if t == "comprar café"));
        let pc = build_items("pc", &[], &[], &vault, &snips, &links, &recent);
        assert_eq!(pc.len(), 5);
        assert!(pc.iter().any(|i| matches!(i.target, PaletteTarget::PcAction(PcCmd::CloseAllApps))));
        let ql = build_items("gh aurari", &[], &[], &vault, &snips, &links, &recent);
        assert!(ql.iter().any(|i| matches!(&i.target, PaletteTarget::Quicklink { url, .. } if url.contains("github.com/search?q=aurari"))));
    }

    #[test]
    fn palette_rect_clamps_to_small_monitor() {
        let work = RECT { left: 0, top: 0, right: 800, bottom: 600 };
        let (x, y, w, h) = palette_rect_px(work, 1.0);
        assert!(x >= 0 && x + w <= 800);
        assert!(y >= 0 && y + h <= 600);
    }
}
