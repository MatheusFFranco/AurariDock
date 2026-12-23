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
use windows::UI::Composition::{CompositionDrawingSurface, CompositionStretch, SpriteVisual};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Dwm::{
    DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_NEXT, VK_PRIOR,
    VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
    GWLP_USERDATA, GetClientRect, GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, LoadCursorW, PostMessageW,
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

thread_local! {
    static OPEN: Cell<isize> = const { Cell::new(0) };
}

static AWAKE_STATE: AtomicBool = AtomicBool::new(false);

/// Quick actions executable straight from the Command Palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmdId {
    OpenStudio,
    NewNote,
    NewCanvas,
    ColorPicker,
    PixelRuler,
    Screenshot,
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
    LockPc,
    SleepPc,
    EmptyRecycleBin,
}

struct CmdMeta {
    id: CmdId,
    glyph: char,
    title: &'static str,
    keywords: &'static str,
}

const COMMANDS: &[CmdMeta] = &[
    CmdMeta { id: CmdId::OpenStudio, glyph: '\u{E81E}', title: k!("Open Aurari Studio"), keywords: "studio notes canvas graph vault notas" },
    CmdMeta { id: CmdId::NewNote, glyph: '\u{E70B}', title: k!("New note in Vault"), keywords: "new note markdown create nova nota" },
    CmdMeta { id: CmdId::NewCanvas, glyph: '\u{E8A9}', title: k!("New Canvas board"), keywords: "new canvas board diagram novo quadro" },
    CmdMeta { id: CmdId::ColorPicker, glyph: '\u{EF3C}', title: k!("Color picker"), keywords: "color picker hex rgb eyedropper conta gotas cor" },
    CmdMeta { id: CmdId::PixelRuler, glyph: '\u{ECC6}', title: k!("Pixel ruler"), keywords: "pixel ruler measure regua medir" },
    CmdMeta { id: CmdId::Screenshot, glyph: '\u{E722}', title: k!("Screenshot capture"), keywords: "screenshot capture snip print captura tela" },
    CmdMeta { id: CmdId::ToggleAwake, glyph: '\u{EC32}', title: k!("Keep awake"), keywords: "awake coffee sleep tela acesa" },
    CmdMeta { id: CmdId::ProfileNormal, glyph: '\u{E77B}', title: k!("Profile: Normal"), keywords: "profile normal perfil" },
    CmdMeta { id: CmdId::ProfileWork, glyph: '\u{E821}', title: k!("Profile: Work"), keywords: "profile work trabalho perfil" },
    CmdMeta { id: CmdId::ProfileGamer, glyph: '\u{E7FC}', title: k!("Profile: Gamer"), keywords: "profile gamer jogo perfil" },
    CmdMeta { id: CmdId::PlanSaver, glyph: '\u{EC0A}', title: k!("Power plan: Power saver"), keywords: "power saver battery energia economia" },
    CmdMeta { id: CmdId::PlanBalanced, glyph: '\u{E945}', title: k!("Power plan: Balanced"), keywords: "power balanced energia equilibrado" },
    CmdMeta { id: CmdId::PlanHigh, glyph: '\u{E945}', title: k!("Power plan: High performance"), keywords: "power high performance turbo energia desempenho" },
    CmdMeta { id: CmdId::ToggleTheme, glyph: '\u{E793}', title: k!("Toggle Dark / Light mode"), keywords: "dark light theme mode tema escuro claro" },
    CmdMeta { id: CmdId::ToggleDnd, glyph: '\u{E708}', title: k!("Toggle Do Not Disturb"), keywords: "dnd disturb silence mute nao perturbe" },
    CmdMeta { id: CmdId::OpenSettings, glyph: '\u{E713}', title: k!("Open Aurari Dock Settings"), keywords: "settings config preferences configuracoes" },
    CmdMeta { id: CmdId::LockPc, glyph: '\u{E72E}', title: k!("Lock PC"), keywords: "lock screen pc bloquear" },
    CmdMeta { id: CmdId::SleepPc, glyph: '\u{E708}', title: k!("Sleep PC"), keywords: "sleep suspend pc suspender" },
    CmdMeta { id: CmdId::EmptyRecycleBin, glyph: '\u{E74D}', title: k!("Empty Recycle Bin"), keywords: "empty recycle bin trash lixeira esvaziar" },
];

#[derive(Clone, Debug, PartialEq)]
enum PaletteTarget {
    Command(CmdId),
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

    // 1. Live Calculator answer at the very top
    if let Some(val) = calc::eval(trimmed) {
        let ans = calc::shown(val);
        out.push(PaletteItem {
            title: format!("= {ans}"),
            subtitle: tr("Press Enter to copy").to_string(),
            badge: tr("Calculator").to_string(),
            glyph: GLYPH_SUM,
            target: PaletteTarget::Search(Target::Answer(ans)),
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
    dev: RenderDevice,
    tx: EventSender,
    _target: DesktopWindowTarget,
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
    recent: Recent,
    items: Vec<PaletteItem>,
    row_hits: Vec<(RectF, usize)>,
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
    let Some(w) = state(HWND(raw as *mut _)) else { return };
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

fn state(hwnd: HWND) -> Option<&'static mut PaletteWin> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PaletteWin;
    unsafe { p.as_mut() }
}

fn create(dev: &RenderDevice, tx: EventSender, cfg: &Config) -> Result<()> {
    unsafe {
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

        // Dark mode + rounded corners + Mica backdrop
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const BOOL).cast(), size_of::<BOOL>() as u32);
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as *const std::ffi::c_void, size_of_val(&corner) as u32);
        let kind = DWMSBT_MAINWINDOW;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &kind as *const _ as *const std::ffi::c_void, size_of_val(&kind) as u32);
        let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &m);

        let c = &dev.compositor;
        let interop: ICompositorDesktopInterop = c.cast()?;
        let target = interop.CreateDesktopWindowTarget(hwnd, false)?;
        let root = c.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        target.SetRoot(&root)?;
        let content = c.CreateSpriteVisual()?;
        root.Children()?.InsertAtTop(&content)?;

        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let (cw, ch) = ((rc.right - rc.left).max(1) as f32, (rc.bottom - rc.top).max(1) as f32);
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
        let recent = Recent::load(data_dir().join("search.json"));

        let mut win = Box::new(PaletteWin {
            hwnd,
            dev: dev.clone(),
            tx,
            _target: target,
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
            recent,
            items: Vec::new(),
            row_hits: Vec::new(),
            icons: HashMap::new(),
            icons_asked: HashSet::new(),
            shell,
            index,
            opened_at: Instant::now(),
        });
        win.refresh();
        win.redraw();
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(win) as isize);
        OPEN.with(|o| o.set(hwnd.0 as isize));
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCDESTROY {
        let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut PaletteWin;
        if !p.is_null() {
            let win = unsafe { Box::from_raw(p) };
            let dev = win.dev.clone();
            drop(win);
            dev.trim_memory(true);
        }
        OPEN.with(|o| o.set(0));
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    match state(hwnd) {
        Some(w) => w.handle(msg, wparam, lparam).unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }),
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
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
            WM_CLOSE => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                match vk {
                    x if x == VK_ESCAPE.0 => {
                        if !self.query.is_empty() {
                            self.query.clear();
                            self.all_selected = false;
                            self.look();
                            self.redraw();
                        } else {
                            self.close_async();
                        }
                    }
                    x if x == VK_DOWN.0 => {
                        if !self.items.is_empty() {
                            self.selected = (self.selected + 1).min(self.items.len() - 1);
                            self.ensure_selected_visible();
                            self.redraw();
                        }
                    }
                    x if x == VK_UP.0 => {
                        self.selected = self.selected.saturating_sub(1);
                        self.ensure_selected_visible();
                        self.redraw();
                    }
                    x if x == VK_NEXT.0 => {
                        if !self.items.is_empty() {
                            self.selected = (self.selected + 7).min(self.items.len() - 1);
                            self.ensure_selected_visible();
                            self.redraw();
                        }
                    }
                    x if x == VK_PRIOR.0 => {
                        self.selected = self.selected.saturating_sub(7);
                        self.ensure_selected_visible();
                        self.redraw();
                    }
                    x if x == VK_RETURN.0 => self.run(self.selected, ctrl),
                    _ => return None,
                }
            }
            WM_CHAR => {
                let Some(ch) = char::from_u32(wparam.0 as u32) else { return None };
                match ch {
                    '\r' | '\n' | '\u{1b}' => {}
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
                            self.query.push_str(&one_line);
                            self.look();
                            self.redraw();
                        }
                    }
                    '\u{08}' => {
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
        self.items = build_items(&self.query, &self.apps, &self.files, &self.vault, &self.snippets, &self.recent);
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

    fn run(&mut self, i: usize, show_folder: bool) {
        let Some(item) = self.items.get(i).cloned() else { return };
        match item.target {
            PaletteTarget::Command(cmd) => self.run_command(cmd),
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
            CmdId::OpenSettings => self.tx.send(AppEvent::Run(TrayCommand::OpenSettings)),
            CmdId::LockPc => metrics::lock_workstation(),
            CmdId::SleepPc => metrics::sleep_pc(),
            CmdId::EmptyRecycleBin => metrics::empty_recycle_bin_async(|| {}),
        }
    }

    fn redraw(&mut self) {
        let mut hits = Vec::new();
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
        let blur = crate::render::transparency_enabled();

        let _ = draw_on(&surface, &dwrite, &self.text, &theme, self.scale, |p| {
            paint_palette(p, (w, h), &theme, query, all_sel, items, selected, scroll, icons, blur, &mut hits);
        });
        self.row_hits = hits;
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
    hits: &mut Vec<(RectF, usize)>,
) {
    let accent = theme.accent;
    let list_h = (h - LIST_TOP - FOOTER_H).max(ROW_H);

    // Frosted dark glass body
    let bg = if blur { Rgba(0x12, 0x13, 0x1A, 0xDC) } else { Rgba(0x14, 0x15, 0x1D, 0xFF) };
    p.round_rect(RectF { x: 0.0, y: 0.0, w, h }, 14.0, bg);
    p.sheen(RectF { x: 0.0, y: 0.0, w, h: 64.0 }, 14.0, Rgba(0xFF, 0xFF, 0xFF, 0xFF), 0x0C);
    p.round_rect_stroke(RectF { x: 0.5, y: 0.5, w: w - 1.0, h: h - 1.0 }, 14.0, 1.0, Rgba(0xFF, 0xFF, 0xFF, 0x24));

    // Search bar
    let bar = RectF { x: PAD_X, y: SEARCH_Y, w: w - 2.0 * PAD_X, h: SEARCH_H };
    p.round_rect(bar, 10.0, Rgba(0xFF, 0xFF, 0xFF, 0x0D));
    p.round_rect_stroke(bar, 10.0, 1.0, Rgba(accent.0, accent.1, accent.2, 0x60));
    p.icon(GLYPH_SEARCH, RectF { x: bar.x + 10.0, y: bar.y, w: 26.0, h: bar.h }, 16.0, accent);

    let tx = bar.x + 42.0;
    let tw = (bar.w - 54.0).max(40.0);
    if query.is_empty() {
        let st = TextStyle { size: 16.0, color: Rgba(0xFF, 0xFF, 0xFF, 0x6A), ellipsis: true, ..TextStyle::default() };
        p.text(tr("Search apps, notes, files, or type > for commands…"), RectF { x: tx, y: bar.y, w: tw, h: bar.h }, &st);
    } else {
        let st = TextStyle { size: 16.0, weight: 500, color: Rgba(0xFF, 0xFF, 0xFF, 0xFF), ellipsis: true, ..TextStyle::default() };
        if all_sel {
            let mw = p.text_width(query, &st).min(tw);
            p.round_rect(RectF { x: tx - 2.0, y: bar.y + 9.0, w: mw + 4.0, h: bar.h - 18.0 }, 4.0, Rgba(accent.0, accent.1, accent.2, 0x55));
        }
        p.text(query, RectF { x: tx, y: bar.y, w: tw, h: bar.h }, &st);
    }

    // Divider
    p.round_rect(RectF { x: PAD_X, y: LIST_TOP - 4.0, w: w - 2.0 * PAD_X, h: 1.0 }, 0.0, Rgba(0xFF, 0xFF, 0xFF, 0x12));

    // Results list
    let list = RectF { x: PAD_X - 4.0, y: LIST_TOP, w: w - 2.0 * PAD_X + 8.0, h: list_h };
    p.push_clip(list);
    if items.is_empty() {
        let st = TextStyle { size: 13.0, color: Rgba(0xFF, 0xFF, 0xFF, 0x7A), align: Align::Center, ..TextStyle::default() };
        p.text(tr("No matches"), list, &st);
    } else {
        let first = (scroll / ROW_H) as usize;
        let into = scroll - first as f32 * ROW_H;
        let vis = (list_h / ROW_H).ceil() as usize + 2;
        for (k, i) in (first..items.len()).take(vis).enumerate() {
            let item = &items[i];
            let r = RectF { x: list.x + 2.0, y: list.y + k as f32 * ROW_H - into, w: list.w - 4.0, h: ROW_H - 2.0 };
            let here = i == selected;
            if here {
                p.round_rect(r, 8.0, Rgba(accent.0, accent.1, accent.2, 0x26));
                p.round_rect_stroke(r, 8.0, 1.0, Rgba(accent.0, accent.1, accent.2, 0x65));
            }
            let icon_rect = RectF { x: r.x + 10.0, y: r.y + (r.h - ICON_DIP) / 2.0, w: ICON_DIP, h: ICON_DIP };
            match item.icon_key().and_then(|k| icons.get(&k)) {
                Some(bmp) => p.scaled_image(bmp, icon_rect),
                None => p.icon(item.glyph, icon_rect, 15.0, if here { accent } else { Rgba(0xFF, 0xFF, 0xFF, 0xB8) }),
            }

            let badge_st = TextStyle { size: 10.5, weight: 600, color: if here { accent } else { Rgba(0xFF, 0xFF, 0xFF, 0x8E) }, align: Align::Center, ..TextStyle::default() };
            let bw = (p.text_width(&item.badge, &badge_st).ceil() + 14.0).min(110.0);
            let badge_r = RectF { x: r.x + r.w - bw - 8.0, y: r.y + (r.h - 20.0) / 2.0, w: bw, h: 20.0 };
            p.round_rect(badge_r, 6.0, Rgba(0xFF, 0xFF, 0xFF, if here { 0x16 } else { 0x0C }));
            p.text(&item.badge, badge_r, &badge_st);

            let rx = icon_rect.x + ICON_DIP + 12.0;
            let rw = (badge_r.x - rx - 10.0).max(60.0);
            let title_st = TextStyle { size: 13.5, weight: if here { 600 } else { 400 }, color: Rgba(0xFF, 0xFF, 0xFF, 0xFF), ellipsis: true, ..TextStyle::default() };
            let title_w = (p.text_width(&item.title, &title_st).ceil() + 4.0).min(rw * 0.72);
            p.text(&item.title, RectF { x: rx, y: r.y, w: title_w, h: r.h }, &title_st);

            if !item.subtitle.is_empty() && rw > title_w + 16.0 {
                let sub_st = TextStyle { size: 11.5, color: Rgba(0xFF, 0xFF, 0xFF, 0x84), ellipsis: true, ..TextStyle::default() };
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

    // Footer hint strip
    let fy = h - FOOTER_H;
    p.round_rect(RectF { x: PAD_X, y: fy, w: w - 2.0 * PAD_X, h: 1.0 }, 0.0, Rgba(0xFF, 0xFF, 0xFF, 0x10));
    let fst = TextStyle { size: 11.0, color: Rgba(0xFF, 0xFF, 0xFF, 0x7A), ellipsis: true, ..TextStyle::default() };
    p.text(tr("↑↓ Navigate  ·  Enter Run  ·  > Commands  ·  Ctrl+Enter Folder  ·  Esc Close"), RectF { x: PAD_X, y: fy + 2.0, w: w - 2.0 * PAD_X, h: FOOTER_H - 4.0 }, &fst);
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
    paint_palette(p, (rect.w, rect.h), theme, "", false, &items, 0, 0.0, &HashMap::new(), true, &mut hits);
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
        let recent = Recent::default();
        let math = build_items("12*8", &[], &[], &vault, &snips, &recent);
        assert!(math.iter().any(|i| i.title == "= 96"));
        let sn = build_items("sig", &[], &[], &vault, &snips, &recent);
        assert!(sn.iter().any(|i| matches!(&i.target, PaletteTarget::Snippet(b) if b == "Best regards")));
    }

    #[test]
    fn palette_rect_clamps_to_small_monitor() {
        let work = RECT { left: 0, top: 0, right: 800, bottom: 600 };
        let (x, y, w, h) = palette_rect_px(work, 1.0);
        assert!(x >= 0 && x + w <= 800);
        assert!(y >= 0 && y + h <= 600);
    }
}
