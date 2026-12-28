//! Native Win32 + Direct2D Welcome setup wizard (5 steps) and post-update
//! "What's New" dialog for Aurari Dock.
//!
//! Persists `data\onboarding.json` so Setup, portable ZIP, and Store builds
//! all detect first launch vs. version upgrade reliably.

use std::cell::Cell;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use windows::Foundation::Numerics::Vector2;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionDrawingSurface, CompositionStretch, SpriteVisual};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect,
    GetSystemMetrics, GetWindowLongPtrW, HICON, IDC_ARROW, IMAGE_ICON, IsIconic, IsWindow, LR_DEFAULTCOLOR, LoadCursorW,
    LoadIconW, LoadImageW, PostMessageW, RegisterClassExW, SM_CXSMICON, SM_CYSMICON, SW_RESTORE,
    SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE, WM_CHAR, WM_CLOSE, WM_DPICHANGED, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_SIZE, WNDCLASSEXW, WS_CAPTION, WS_EX_NOREDIRECTIONBITMAP,
    WS_MINIMIZEBOX, WS_SYSMENU,
};
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, Result, w};

use crate::config::{self, Backdrop, BorderStyle, Config, Rgba, Theme, VisualStyle};
use crate::events::{AppEvent, EventSender};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::log;
use crate::render::device::RenderDevice;
use crate::settings::edit::{save_key, toml_string};
use crate::settings::window::{cursor_work_area, glass, raise};
use crate::ui::painter::{Align, Painter, TextCache, TextStyle, draw_on};
use crate::ui::textbox::TextBox;
use crate::vault::render_canvas::{opaque_board_bg, opaque_card_bg};
use crate::vault::{self, VaultConfig, default_vault_dir, vault_display_name};

const CLASS: PCWSTR = w!("AurariDockOnboarding");
const WELCOME_W: f32 = 680.0;
const WELCOME_H: f32 = 520.0;
const WHATS_NEW_W: f32 = 640.0;
const WHATS_NEW_H: f32 = 516.0;
const MODAL_STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0);
const MODAL_EX_STYLE: WINDOW_EX_STYLE = WS_EX_NOREDIRECTIONBITMAP;
const PAD: f32 = 28.0;
const TOTAL_STEPS: usize = 5;
const WM_MOUSELEAVE: u32 = 0x02A3;
const RELEASES_URL: &str = "https://github.com/MatheusFFranco/AurariDock/releases";
const THEME_SWATCHES: [&str; 6] = ["aurari", "midnight", "glass", "ocean", "violet", "white"];

thread_local! {
    static OPEN: Cell<isize> = const { Cell::new(0) };
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct OnboardingState {
    pub onboarded: bool,
    pub last_seen_version: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupModal {
    Welcome,
    WhatsNew,
}

fn state_path() -> PathBuf {
    config::data_dir().join("onboarding.json")
}

fn load_state() -> Option<OnboardingState> {
    let raw = std::fs::read_to_string(state_path()).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_state(state: &OnboardingState) {
    let path = state_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(state) {
        let _ = std::fs::write(path, json);
    }
}

/// Pure decision function: Welcome on brand-new installs, What's New on upgrades.
pub fn decide_startup_modal(
    state: Option<&OnboardingState>,
    has_existing_data: bool,
    current_version: &str,
) -> Option<StartupModal> {
    match state {
        None => Some(if has_existing_data { StartupModal::WhatsNew } else { StartupModal::Welcome }),
        Some(s) if !s.onboarded => Some(StartupModal::Welcome),
        Some(s) if s.last_seen_version != current_version => Some(StartupModal::WhatsNew),
        Some(_) => None,
    }
}

/// Checks `data\onboarding.json` and existing user files to decide what to open at launch.
pub fn startup_prompt() -> Option<StartupModal> {
    let data = config::data_dir();
    let has_existing = data.join("config.toml").exists()
        || data.join("todos.json").exists()
        || data.join("calendars.json").exists();
    let state = load_state();
    let modal = decide_startup_modal(state.as_ref(), has_existing, env!("CARGO_PKG_VERSION"));
    if state.is_none() && modal == Some(StartupModal::WhatsNew) {
        save_state(&OnboardingState {
            onboarded: true,
            last_seen_version: state.map_or_else(String::new, |s| s.last_seen_version),
        });
    }
    modal
}

/// Marks onboarding and the current version as seen so startup stays quiet until next upgrade.
pub fn mark_seen() {
    save_state(&OnboardingState {
        onboarded: true,
        last_seen_version: env!("CARGO_PKG_VERSION").to_string(),
    });
}

#[derive(Clone, Debug)]
enum Hit {
    PickStyle(VisualStyle),
    PickTheme(&'static str),
    Toggle(&'static str, &'static str, bool),
    PickVault,
    UseDefaultVault,
    Back,
    Skip,
    Next,
    Finish,
    OpenStudio,
    OpenReleases,
    CloseWhatsNew,
}

struct ModalWin {
    hwnd: HWND,
    dev: RenderDevice,
    tx: EventSender,
    _target: DesktopWindowTarget,
    content: SpriteVisual,
    surface: CompositionDrawingSurface,
    text: TextCache,
    scale: f32,
    size: (f32, f32),
    surface_px: (f32, f32),
    scroll: f32,
    tracking: bool,
    pointer: (f32, f32),
    cfg: Config,
    mode: StartupModal,
    step: usize,
    city: TextBox,
    vault_root: PathBuf,
    hits: Vec<(RectF, Hit)>,
}

/// Opens the 5-step guided Welcome wizard (single-instance).
pub fn open_welcome(dev: &RenderDevice, tx: EventSender) {
    open_mode(dev, tx, StartupModal::Welcome);
}

/// Opens the post-update "What's New" dialog (single-instance).
pub fn open_whats_new(dev: &RenderDevice, tx: EventSender) {
    open_mode(dev, tx, StartupModal::WhatsNew);
}

fn open_mode(dev: &RenderDevice, tx: EventSender, mode: StartupModal) {
    let existing = OPEN.with(Cell::get);
    if existing != 0 {
        let h = HWND(existing as *mut _);
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            raise(h);
        }
        if let Some(cell) = state(h)
            && let Ok(mut w) = cell.try_borrow_mut()
        {
            w.mode = mode;
            w.step = 0;
            w.retitle();
            w.resize_window_for_mode();
            w.redraw();
        }
        return;
    }
    if let Err(e) = create(dev, tx, mode) {
        log::debug(&format!("onboarding window failed: {e}"));
    }
}

fn state(hwnd: HWND) -> Option<&'static std::cell::RefCell<ModalWin>> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const std::cell::RefCell<ModalWin>;
    unsafe { p.as_ref() }
}

fn modal_title(mode: StartupModal) -> String {
    match mode {
        StartupModal::Welcome => tr("Welcome to Aurari Dock").to_string(),
        StartupModal::WhatsNew => trf("What's new in v{}", &[&env!("CARGO_PKG_VERSION")]),
    }
}

fn target_dims(mode: StartupModal) -> (f32, f32) {
    match mode {
        StartupModal::Welcome => (WELCOME_W, WELCOME_H),
        StartupModal::WhatsNew => (WHATS_NEW_W, WHATS_NEW_H),
    }
}

fn fitted_outer_and_pos(client_w: f32, client_h: f32, dpi: u32) -> (i32, i32, i32, i32) {
    let wa = cursor_work_area();
    let (ww, wh) = ((wa.right - wa.left).max(400), (wa.bottom - wa.top).max(300));
    let (raw_w, raw_h) = outer_size(client_w, client_h, dpi);
    let pw = raw_w.min((ww - 32).max(320));
    let ph = raw_h.min((wh - 32).max(260));
    let x = wa.left + (ww - pw) / 2;
    let y = wa.top + (wh - ph) / 2;
    (x.max(wa.left), y.max(wa.top), pw, ph)
}

fn outer_size(client_w: f32, client_h: f32, dpi: u32) -> (i32, i32) {
    let scale = (dpi as f32 / 96.0).max(1.0);
    let mut r = RECT { left: 0, top: 0, right: (client_w * scale).round() as i32, bottom: (client_h * scale).round() as i32 };
    let _ = unsafe { AdjustWindowRectExForDpi(&mut r, MODAL_STYLE, false, MODAL_EX_STYLE, dpi) };
    (r.right - r.left, r.bottom - r.top)
}

fn colorref(c: Rgba) -> u32 {
    u32::from(c.0) | (u32::from(c.1) << 8) | (u32::from(c.2) << 16)
}

fn create(dev: &RenderDevice, tx: EventSender, mode: StartupModal) -> Result<()> {
    let (lw, lh) = target_dims(mode);
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default(),
            hIconSm: LoadImageW(
                Some(instance.into()),
                PCWSTR(1 as _),
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_DEFAULTCOLOR,
            )
            .map(|h| HICON(h.0))
            .unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            MODAL_EX_STYLE,
            CLASS,
            &HSTRING::from(modal_title(mode)),
            MODAL_STYLE,
            100,
            100,
            lw as i32,
            lh as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let dpi = GetDpiForWindow(hwnd).max(96);
        let scale = (dpi as f32 / 96.0).max(1.0);
        let (cx, cy, pw, ph) = fitted_outer_and_pos(lw, lh, dpi);
        let _ = SetWindowPos(hwnd, None, cx, cy, pw, ph, SWP_NOZORDER | SWP_NOACTIVATE);
        glass(hwnd);
        let win = ModalWin::new(hwnd, dev.clone(), tx, scale, mode)?;
        win.sync_titlebar(win.cfg.active_theme());
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(std::cell::RefCell::new(win))) as isize);
        OPEN.with(|o| o.set(hwnd.0 as isize));
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        raise(hwnd);
        if let Some(cell) = state(hwnd)
            && let Ok(mut w) = cell.try_borrow_mut()
        {
            w.layout();
        }
    }
    Ok(())
}

/// Closes the Welcome / What's New dialog if it is currently open.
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
        let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut std::cell::RefCell<ModalWin>;
        if !p.is_null() {
            let win = unsafe { Box::from_raw(p).into_inner() };
            drop(win);
        }
        OPEN.with(|o| o.set(0));
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_CLOSE {
        mark_seen();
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

impl ModalWin {
    fn new(hwnd: HWND, dev: RenderDevice, tx: EventSender, scale: f32, mode: StartupModal) -> Result<Self> {
        let c = &dev.compositor;
        let interop: ICompositorDesktopInterop = c.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
        let root_v = c.CreateContainerVisual()?;
        root_v.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        target.SetRoot(&root_v)?;
        let content = c.CreateSpriteVisual()?;
        root_v.Children()?.InsertAtTop(&content)?;
        let surface = dev.create_surface(1.0, 1.0)?;

        let cfg = crate::config::load_or_default();
        let mut city = TextBox::default();
        city.set(&cfg.widgets.place);
        let vault_root = VaultConfig::load().active_root();
        let (lw, lh) = target_dims(mode);

        Ok(Self {
            hwnd,
            dev,
            tx,
            _target: target,
            content,
            surface,
            text: TextCache::default(),
            scale,
            size: (lw, lh),
            surface_px: (1.0, 1.0),
            scroll: 0.0,
            tracking: false,
            pointer: (0.0, 0.0),
            cfg,
            mode,
            step: 0,
            city,
            vault_root,
            hits: Vec::new(),
        })
    }

    fn retitle(&self) {
        unsafe {
            let _ = SetWindowTextW(self.hwnd, &HSTRING::from(modal_title(self.mode)));
        }
    }

    fn sync_titlebar(&self, theme: &Theme) {
        let dark = BOOL(i32::from(!theme.tint.is_light()));
        let cap = colorref(opaque_board_bg(theme));
        let txt = colorref(theme.text);
        unsafe {
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const BOOL).cast(), size_of::<BOOL>() as u32);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, (&cap as *const u32).cast(), size_of::<u32>() as u32);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_TEXT_COLOR, (&txt as *const u32).cast(), size_of::<u32>() as u32);
        }
    }

    fn resize_window_for_mode(&mut self) {
        let (lw, lh) = target_dims(self.mode);
        let dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96);
        let (cx, cy, pw, ph) = fitted_outer_and_pos(lw, lh, dpi);
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, cx, cy, pw, ph, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        self.scroll = 0.0;
        self.layout();
    }

    fn save_toggle(&mut self, table: &str, key: &str, on: bool) {
        if let Ok(cfg) = save_key(table, key, &on.to_string()) {
            self.cfg = cfg;
        }
    }

    fn save_city_if_set(&mut self) {
        let trimmed = self.city.text().trim().to_string();
        if !trimmed.is_empty() {
            if let Ok(cfg) = save_key("widgets", "place", &toml_string(&trimmed)) {
                self.cfg = cfg;
            }
            crate::widgets::weather::fetch(trimmed, self.tx.clone());
        }
    }

    fn close_marking_seen(&self) {
        mark_seen();
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    fn dip(&self, lparam: LPARAM) -> (f32, f32) {
        let x = (lparam.0 & 0xFFFF) as i16 as f32;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        (x / self.scale, y / self.scale)
    }

    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_SIZE => self.layout(),
            WM_DPICHANGED => {
                self.scale = ((wparam.0 & 0xFFFF) as f32 / 96.0).max(1.0);
                let r = unsafe { &*(lparam.0 as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(self.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                self.layout();
            }
            WM_ACTIVATE => {
                self.cfg = crate::config::load_or_default();
                self.redraw();
                return None;
            }
            WM_LBUTTONDOWN => {
                let at = self.dip(lparam);
                self.pointer = at;
                if let Some((_, hit)) = self.hits.iter().rev().find(|(r, _)| r.contains(at.0, at.1)).cloned() {
                    if !self.activate(hit) {
                        self.redraw();
                    }
                    return Some(LRESULT(0));
                }
                if self.mode == StartupModal::Welcome && self.step == 2 && self.city.press(at.0, at.1) {
                    self.city.keys.focus(self.hwnd);
                    self.redraw();
                }
            }
            WM_MOUSEMOVE => {
                self.pointer = self.dip(lparam);
                if !self.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    self.tracking = unsafe { TrackMouseEvent(&mut t).is_ok() };
                }
                self.redraw();
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.pointer = (-1.0, -1.0);
                self.redraw();
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let max_s = (self.content_height() - (self.size.1 - 70.0)).max(0.0);
                self.scroll = (self.scroll - delta / 120.0 * 48.0).clamp(0.0, max_s);
                self.redraw();
            }
            WM_KEYDOWN => {
                let key = VIRTUAL_KEY(wparam.0 as u16);
                if key == VK_ESCAPE {
                    self.close_marking_seen();
                    return Some(LRESULT(0));
                }
                if key == VK_RETURN {
                    if self.mode == StartupModal::WhatsNew {
                        self.close_marking_seen();
                    } else if self.step + 1 < TOTAL_STEPS {
                        if self.step == 2 {
                            self.save_city_if_set();
                        }
                        self.step += 1;
                        self.update_city_focus();
                        self.redraw();
                    } else {
                        self.close_marking_seen();
                    }
                    return Some(LRESULT(0));
                }
                if self.mode == StartupModal::Welcome && self.step == 2 && self.city.on_key(key) {
                    self.redraw();
                    return Some(LRESULT(0));
                }
                return None;
            }
            WM_CHAR => {
                if self.mode == StartupModal::Welcome
                    && self.step == 2
                    && let Some(c) = char::from_u32(wparam.0 as u32)
                    && !matches!(c, '\r' | '\n' | '\u{1B}')
                {
                    self.city.on_char(c, self.hwnd);
                    self.redraw();
                    return Some(LRESULT(0));
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn update_city_focus(&mut self) {
        if self.mode == StartupModal::Welcome && self.step == 2 {
            self.city.keys.focus(self.hwnd);
        } else {
            self.city.keys.release();
        }
    }

    /// Handles a clicked UI control. Returns `true` when closing the window.
    fn activate(&mut self, hit: Hit) -> bool {
        match hit {
            Hit::PickStyle(style) => {
                let sig = style.signature_theme();
                let _ = save_key("", "style", &toml_string(style.code()));
                if let Ok(cfg) = save_key("", "theme", &toml_string(sig)) {
                    self.cfg = cfg;
                }
                crate::config::style::refresh_windows_light_mode();
                crate::config::style::set_current(style);
                self.sync_titlebar(self.cfg.active_theme());
            }
            Hit::PickTheme(name) => {
                if let Ok(cfg) = save_key("", "theme", &toml_string(name)) {
                    self.cfg = cfg;
                    self.sync_titlebar(self.cfg.active_theme());
                }
            }
            Hit::Toggle(table, key, on) => self.save_toggle(table, key, on),
            Hit::PickVault => {
                if let Some(dir) = vault::pick_vault_folder(self.hwnd) {
                    let mut vc = VaultConfig::load();
                    vc.set_root(dir.clone());
                    self.vault_root = dir;
                    self.tx.send(AppEvent::VaultChanged);
                }
            }
            Hit::UseDefaultVault => {
                let mut vc = VaultConfig::load();
                vc.custom_root = None;
                vc.save();
                self.vault_root = default_vault_dir();
                self.tx.send(AppEvent::VaultChanged);
            }
            Hit::Back => {
                self.step = self.step.saturating_sub(1);
                self.update_city_focus();
            }
            Hit::Skip => {
                if self.step + 1 < TOTAL_STEPS {
                    self.step += 1;
                    self.update_city_focus();
                } else {
                    self.close_marking_seen();
                    return true;
                }
            }
            Hit::Next => {
                if self.step == 2 {
                    self.save_city_if_set();
                }
                if self.step + 1 < TOTAL_STEPS {
                    self.step += 1;
                    self.update_city_focus();
                }
            }
            Hit::Finish | Hit::CloseWhatsNew => {
                self.close_marking_seen();
                return true;
            }
            Hit::OpenStudio => {
                self.tx.send(AppEvent::OpenVaultStudio { rel_path: None });
                self.close_marking_seen();
                return true;
            }
            Hit::OpenReleases => unsafe {
                ShellExecuteW(None, w!("open"), &HSTRING::from(RELEASES_URL), None, None, SW_SHOWNORMAL);
            },
        }
        false
    }

    fn layout(&mut self) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
        }
        let pw = (r.right - r.left).max(1) as f32;
        let ph = (r.bottom - r.top).max(1) as f32;
        if (pw, ph) != self.surface_px {
            if let Ok(surf) = self.dev.create_surface(pw, ph) {
                self.surface = surf;
                if let Ok(brush) = self.dev.compositor.CreateSurfaceBrushWithSurface(&self.surface) {
                    let _ = brush.SetStretch(CompositionStretch::None);
                    let _ = brush.SetHorizontalAlignmentRatio(0.0);
                    let _ = brush.SetVerticalAlignmentRatio(0.0);
                    let _ = self.content.SetBrush(&brush);
                    let _ = self.content.SetSize(Vector2 { x: pw, y: ph });
                }
                self.surface_px = (pw, ph);
            }
        }
        self.size = (pw / self.scale, ph / self.scale);
        self.redraw();
    }

    fn redraw(&mut self) {
        let active = self.cfg.active_theme().clone();
        let theme = Theme {
            backdrop: Backdrop::Solid,
            tint: Rgba(active.tint.0, active.tint.1, active.tint.2, 0xFF),
            ..active
        };
        let surface = self.surface.clone();
        let dwrite = self.dev.dwrite.clone();
        let mut hits = Vec::new();
        let text_cache = std::mem::take(&mut self.text);
        let res = draw_on(&surface, &dwrite, &text_cache, &theme, self.scale, |p| {
            self.draw(p, &theme, &mut hits);
        });
        self.text = text_cache;
        self.hits = hits;
        if let Err(e) = res {
            log::debug(&format!("onboarding draw failed: {e}"));
        }
    }

    fn draw(&mut self, p: &mut Painter, theme: &Theme, hits: &mut Vec<(RectF, Hit)>) {
        let (w, h) = self.size;
        let bg = opaque_board_bg(theme);
        p.round_rect(RectF { x: 0.0, y: 0.0, w, h }, 0.0, bg);
        match self.mode {
            StartupModal::Welcome => self.draw_welcome(p, w, h, theme, hits),
            StartupModal::WhatsNew => self.draw_whats_new(p, w, h, theme, hits),
        }
    }

    fn content_height(&self) -> f32 {
        match self.mode {
            StartupModal::Welcome => 466.0,
            StartupModal::WhatsNew => 436.0,
        }
    }

    fn draw_card_border(p: &mut Painter, r: RectF, rad: f32, default_stroke: Rgba) {
        let spec = p.style();
        match spec.border {
            BorderStyle::Crisp(c) => p.round_rect_stroke(r, rad, 1.0, Rgba(c.0, c.1, c.2, 0xA8)),
            BorderStyle::RimGradient { top, mid, bottom } => {
                p.round_rect_gradient_stroke(r, rad, 1.0, top, mid, bottom);
            }
            BorderStyle::Hairline(c) => {
                let col = if spec.style == VisualStyle::Zen { c } else { default_stroke };
                p.round_rect_stroke(r, rad, 1.0, col);
            }
        }
    }

    fn btn_width(p: &Painter, label: &str) -> f32 {
        let st = TextStyle { size: 12.2, weight: 600, ..TextStyle::default() };
        (p.text_width(label, &st).ceil() + 28.0).max(86.0)
    }

    fn draw_welcome(&mut self, p: &mut Painter, w: f32, h: f32, theme: &Theme, hits: &mut Vec<(RectF, Hit)>) {
        let cw = w - 2.0 * PAD;
        let light = theme.tint.is_light();
        let fy = h - 56.0;
        let body_clip = RectF { x: 0.0, y: 0.0, w, h: (fy - 14.0).max(80.0) };
        let max_s = (self.content_height() - body_clip.h).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max_s);
        let sy = -self.scroll;

        p.push_clip(body_clip);
        crate::ui::brand::draw_aurari_full(p, RectF { x: PAD, y: 20.0 + sy, w: 126.0, h: 32.0 }, !light);

        // Step dots at top right
        let dot_x0 = w - PAD - (TOTAL_STEPS as f32 * 16.0 - 8.0);
        for i in 0..TOTAL_STEPS {
            let cx = dot_x0 + i as f32 * 16.0;
            let active = i == self.step;
            let col = if active {
                theme.accent
            } else if i < self.step {
                Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x77)
            } else {
                Rgba(theme.text.0, theme.text.1, theme.text.2, 0x2A)
            };
            p.circle(cx, 36.0 + sy, if active { 4.5 } else { 3.2 }, col);
        }

        let spec = p.style();
        let card_r = spec.card_radius.max(4.0);
        let card_bg = opaque_card_bg(theme);
        let stroke = Rgba(theme.text.0, theme.text.1, theme.text.2, 0x22);

        match self.step {
            0 => {
                p.text(
                    tr("Welcome to Aurari Dock"),
                    RectF { x: PAD, y: 68.0 + sy, w: cw, h: 32.0 },
                    &TextStyle { size: 22.0, weight: 700, color: theme.text, ..TextStyle::default() },
                );
                p.text(
                    tr("Your Island, Dock, and Aurari Studio in one lightweight native app."),
                    RectF { x: PAD, y: 102.0 + sy, w: cw, h: 22.0 },
                    &TextStyle { size: 13.0, color: theme.subtext, ..TextStyle::default() },
                );

                p.text(
                    tr("Choose your theme"),
                    RectF { x: PAD, y: 140.0 + sy, w: cw, h: 20.0 },
                    &TextStyle { size: 12.5, weight: 600, color: theme.text, ..TextStyle::default() },
                );
                // Compact 4-pill Visual Style row (Orthogonal to colour palettes).
                let sgap = 8.0;
                let spw = (cw - sgap * 3.0) / 4.0;
                let pill_r = spec.control_radius.min(15.0);
                for (i, vs) in VisualStyle::ALL.into_iter().enumerate() {
                    let sr = RectF { x: PAD + i as f32 * (spw + sgap), y: 164.0 + sy, w: spw, h: 30.0 };
                    let sel = self.cfg.style == vs;
                    let hov = sr.contains(self.pointer.0, self.pointer.1);
                    if sel {
                        p.round_rect(sr, pill_r, p.active_fill());
                        if spec.style == VisualStyle::Spatial {
                            p.round_rect_stroke(sr, pill_r, 1.0, Rgba(0xFF, 0xFF, 0xFF, 0x58));
                        } else if spec.style == VisualStyle::Zen {
                            p.round_rect_stroke(sr, pill_r, 1.0, Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x58));
                        }
                    } else {
                        p.round_rect(sr, pill_r, if hov { Rgba(theme.text.0, theme.text.1, theme.text.2, 0x16) } else { card_bg });
                        Self::draw_card_border(p, sr, pill_r, stroke);
                    }
                    let raw_lbl = vs.label();
                    let disp = if spec.uppercase_labels { raw_lbl.to_ascii_uppercase() } else { raw_lbl.to_string() };
                    let fg = if sel {
                        p.active_ink()
                    } else {
                        theme.subtext
                    };
                    p.text(
                        &disp,
                        sr,
                        &TextStyle { size: 11.8, weight: if sel { 700 } else { 500 }, color: fg, align: Align::Center, ..TextStyle::default() },
                    );
                    hits.push((sr, Hit::PickStyle(vs)));
                }

                let gap = 10.0;
                let sw = (cw - gap * 5.0) / 6.0;
                for (i, name) in THEME_SWATCHES.into_iter().enumerate() {
                    let t = self.cfg.themes.get(name).cloned().unwrap_or_default();
                    let r = RectF { x: PAD + i as f32 * (sw + gap), y: 204.0 + sy, w: sw, h: 70.0 };
                    let sel = self.cfg.theme == name;
                    p.round_rect(r, card_r, Rgba(t.tint.0, t.tint.1, t.tint.2, 0xFF));
                    if sel {
                        p.round_rect_stroke(r, card_r, 2.2, theme.accent);
                    } else {
                        Self::draw_card_border(p, r, card_r, stroke);
                    }
                    p.circle(r.x + r.w / 2.0, r.y + 25.0, 9.0, Rgba(t.accent.0, t.accent.1, t.accent.2, 0xFF));
                    let lbl = match name {
                        "aurari" => "Aurari",
                        "midnight" => tr("Midnight"),
                        "glass" => tr("Glass"),
                        "ocean" => tr("Ocean"),
                        "violet" => tr("Violet"),
                        "white" => tr("White"),
                        _ => name,
                    };
                    p.text(
                        lbl,
                        RectF { x: r.x + 4.0, y: r.y + 42.0, w: r.w - 8.0, h: 18.0 },
                        &TextStyle { size: 11.2, weight: if sel { 700 } else { 500 }, color: t.text, align: Align::Center, ..TextStyle::default() },
                    );
                    hits.push((r, Hit::PickTheme(name)));
                }

                let tr_card = RectF { x: PAD, y: 290.0 + sy, w: cw, h: 76.0 };
                self.draw_toggle_card(
                    p,
                    tr_card,
                    tr("Replace Windows taskbar with the Dock"),
                    tr("You can restore the Windows taskbar anytime by right-clicking the Dock or tray icon."),
                    self.cfg.taskbar.enabled,
                    theme,
                    Hit::Toggle("taskbar", "enabled", !self.cfg.taskbar.enabled),
                    hits,
                );
            }
            1 => {
                p.text(
                    tr("Meet your new workspace"),
                    RectF { x: PAD, y: 68.0 + sy, w: cw, h: 32.0 },
                    &TextStyle { size: 22.0, weight: 700, color: theme.text, ..TextStyle::default() },
                );
                p.text(
                    tr("Three integrated tools designed to stay fast and out of your way."),
                    RectF { x: PAD, y: 102.0 + sy, w: cw, h: 22.0 },
                    &TextStyle { size: 13.0, color: theme.subtext, ..TextStyle::default() },
                );
                let items = [
                    ('\u{E700}', tr("Island (top of screen)"), tr("Hover the top edge to access music, weather, calendar, notifications, files, and quick notes.")),
                    ('\u{E75C}', tr("The Dock (bottom)"), tr("Pin your favorite apps and add live widgets. Drag widgets directly on the Dock to reorder them.")),
                    ('\u{E8A9}', tr("Aurari Studio (Ctrl+Alt+N)"), tr("Write Markdown notes, build visual Canvas boards, and explore your Graph — Obsidian-compatible.")),
                ];
                let mut y = 144.0 + sy;
                let icon_r = spec.control_radius.min(10.0);
                for (glyph, title, desc) in items {
                    let r = RectF { x: PAD, y, w: cw, h: 76.0 };
                    p.round_rect(r, card_r, card_bg);
                    Self::draw_card_border(p, r, card_r, stroke);
                    p.round_rect(RectF { x: r.x + 16.0, y: r.y + 18.0, w: 40.0, h: 40.0 }, icon_r, Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x28));
                    p.icon(glyph, RectF { x: r.x + 16.0, y: r.y + 18.0, w: 40.0, h: 40.0 }, 18.0, theme.accent);
                    p.text(title, RectF { x: r.x + 70.0, y: r.y + 14.0, w: r.w - 86.0, h: 22.0 }, &TextStyle { size: 14.0, weight: 700, color: theme.text, ellipsis: true, ..TextStyle::default() });
                    p.text(desc, RectF { x: r.x + 70.0, y: r.y + 38.0, w: r.w - 86.0, h: 32.0 }, &TextStyle { size: 11.8, color: theme.subtext, ellipsis: true, ..TextStyle::default() });
                    y += 88.0;
                }
            }
            2 => {
                p.text(
                    tr("Live weather (optional)"),
                    RectF { x: PAD, y: 68.0 + sy, w: cw, h: 32.0 },
                    &TextStyle { size: 22.0, weight: 700, color: theme.text, ..TextStyle::default() },
                );
                p.text(
                    tr("Type your city to show the forecast in the Island and Dock, or skip for now."),
                    RectF { x: PAD, y: 102.0 + sy, w: cw, h: 22.0 },
                    &TextStyle { size: 13.0, color: theme.subtext, ..TextStyle::default() },
                );
                let box_r = RectF { x: PAD, y: 162.0 + sy, w: cw, h: 48.0 };
                p.round_rect(box_r, card_r, card_bg);
                p.round_rect_stroke(box_r, card_r, 1.4, theme.accent);
                self.city.draw(p, box_r.inset(12.0), tr("e.g. São Paulo, Lisbon, London"), 14.0);
                p.text(
                    tr("You can change your city anytime in the Island's Widgets tab."),
                    RectF { x: PAD, y: 224.0 + sy, w: cw, h: 20.0 },
                    &TextStyle { size: 12.0, color: theme.subtext, ..TextStyle::default() },
                );
            }
            3 => {
                p.text(
                    tr("Your notes folder (optional)"),
                    RectF { x: PAD, y: 68.0 + sy, w: cw, h: 32.0 },
                    &TextStyle { size: 22.0, weight: 700, color: theme.text, ..TextStyle::default() },
                );
                p.text(
                    tr("Notes are saved as standard Markdown files on your PC. Connect an Obsidian folder anytime."),
                    RectF { x: PAD, y: 102.0 + sy, w: cw, h: 22.0 },
                    &TextStyle { size: 13.0, color: theme.subtext, ..TextStyle::default() },
                );
                let card = RectF { x: PAD, y: 158.0 + sy, w: cw, h: 86.0 };
                p.round_rect(card, card_r, card_bg);
                Self::draw_card_border(p, card, card_r, stroke);
                p.icon('\u{E8B7}', RectF { x: card.x + 18.0, y: card.y + 20.0, w: 32.0, h: 32.0 }, 22.0, theme.accent);
                p.text(
                    &vault_display_name(&self.vault_root),
                    RectF { x: card.x + 58.0, y: card.y + 18.0, w: card.w - 76.0, h: 22.0 },
                    &TextStyle { size: 14.5, weight: 700, color: theme.text, ellipsis: true, ..TextStyle::default() },
                );
                p.text(
                    &self.vault_root.to_string_lossy(),
                    RectF { x: card.x + 58.0, y: card.y + 44.0, w: card.w - 76.0, h: 20.0 },
                    &TextStyle { size: 11.5, mono: true, color: theme.subtext, ellipsis: true, ..TextStyle::default() },
                );
                let w1 = Self::btn_width(p, tr("Choose Obsidian folder"));
                let w2 = Self::btn_width(p, tr("Use default folder"));
                let b1 = RectF { x: PAD, y: 262.0 + sy, w: w1, h: 38.0 };
                let b2 = RectF { x: PAD + w1 + 12.0, y: 262.0 + sy, w: w2, h: 38.0 };
                self.draw_btn(p, b1, tr("Choose Obsidian folder"), true, theme, Hit::PickVault, hits);
                self.draw_btn(p, b2, tr("Use default folder"), false, theme, Hit::UseDefaultVault, hits);
            }
            _ => {
                p.text(
                    tr("You're all set!"),
                    RectF { x: PAD, y: 68.0 + sy, w: cw, h: 32.0 },
                    &TextStyle { size: 22.0, weight: 700, color: theme.text, ..TextStyle::default() },
                );
                p.text(
                    tr("Choose how Aurari Dock starts and stays up to date."),
                    RectF { x: PAD, y: 102.0 + sy, w: cw, h: 22.0 },
                    &TextStyle { size: 13.0, color: theme.subtext, ..TextStyle::default() },
                );
                self.draw_toggle_card(
                    p,
                    RectF { x: PAD, y: 152.0 + sy, w: cw, h: 72.0 },
                    tr("Start with Windows"),
                    tr("Open Aurari Dock when you sign in"),
                    self.cfg.general.start_with_windows,
                    theme,
                    Hit::Toggle("general", "start_with_windows", !self.cfg.general.start_with_windows),
                    hits,
                );
                self.draw_toggle_card(
                    p,
                    RectF { x: PAD, y: 236.0 + sy, w: cw, h: 72.0 },
                    tr("Check for updates automatically"),
                    tr("Stay up to date with new features and fixes from GitHub"),
                    self.cfg.general.updates,
                    theme,
                    Hit::Toggle("general", "updates", !self.cfg.general.updates),
                    hits,
                );
                p.text(
                    tr("Tip: Press Ctrl+Alt+N anytime to open Aurari Studio, or Alt+Space for quick search."),
                    RectF { x: PAD, y: 332.0 + sy, w: cw, h: 22.0 },
                    &TextStyle { size: 12.0, color: theme.subtext, ..TextStyle::default() },
                );
            }
        }
        p.pop_clip();
        hits.retain(|(r, _)| r.y + r.h > body_clip.y && r.y < body_clip.y + body_clip.h);

        // Bottom navigation bar (always visible & measured to fit every locale)
        p.round_rect(RectF { x: 0.0, y: fy - 14.0, w, h: 1.0 }, 0.0, stroke);
        if self.step > 0 {
            let bw = Self::btn_width(p, tr("Back"));
            self.draw_btn(p, RectF { x: PAD, y: fy, w: bw, h: 36.0 }, tr("Back"), false, theme, Hit::Back, hits);
        }
        if self.step + 1 < TOTAL_STEPS {
            let next_w = Self::btn_width(p, tr("Next"));
            self.draw_btn(p, RectF { x: w - PAD - next_w, y: fy, w: next_w, h: 36.0 }, tr("Next"), true, theme, Hit::Next, hits);
            if self.step == 2 || self.step == 3 {
                let skip_w = Self::btn_width(p, tr("Skip"));
                self.draw_btn(p, RectF { x: w - PAD - next_w - 12.0 - skip_w, y: fy, w: skip_w, h: 36.0 }, tr("Skip"), false, theme, Hit::Skip, hits);
            }
        } else {
            let fin_w = Self::btn_width(p, tr("Get started"));
            let st_w = Self::btn_width(p, tr("Open Aurari Studio"));
            self.draw_btn(p, RectF { x: w - PAD - fin_w, y: fy, w: fin_w, h: 36.0 }, tr("Get started"), true, theme, Hit::Finish, hits);
            self.draw_btn(p, RectF { x: w - PAD - fin_w - 12.0 - st_w, y: fy, w: st_w, h: 36.0 }, tr("Open Aurari Studio"), false, theme, Hit::OpenStudio, hits);
        }
    }

    fn draw_whats_new(&mut self, p: &mut Painter, w: f32, h: f32, theme: &Theme, hits: &mut Vec<(RectF, Hit)>) {
        let cw = w - 2.0 * PAD;
        let light = theme.tint.is_light();
        let fy = h - 52.0;
        let body_clip = RectF { x: 0.0, y: 0.0, w, h: (h - 68.0).max(80.0) };
        let max_s = (self.content_height() - body_clip.h).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max_s);
        let sy = -self.scroll;

        p.push_clip(body_clip);
        crate::ui::brand::draw_aurari_full(p, RectF { x: PAD, y: 18.0 + sy, w: 118.0, h: 30.0 }, !light);
        p.text(
            &trf("What's new in v{}", &[&env!("CARGO_PKG_VERSION")]),
            RectF { x: PAD, y: 58.0 + sy, w: cw, h: 32.0 },
            &TextStyle { size: 22.0, weight: 700, color: theme.text, ..TextStyle::default() },
        );

        let card_r = p.style().card_radius.max(4.0);
        let card_bg = opaque_card_bg(theme);
        let stroke = Rgba(theme.text.0, theme.text.1, theme.text.2, 0x22);
        let items = [
            ('\u{E77F}', tr("Floating Clips (Alt+V)"), tr("Vertical history near your text cursor with Colors, Format JSON, HTML→MD, Send to Note/Canvas, and Sequential Queue.")),
            ('\u{E8B7}', tr("Aurari Studio: Virtual Groups & Flow"), tr("Drag-and-drop virtual subsections in the sidebar, Daily Note (Today), Meeting Notes, and 10-min alerts with Join/Note.")),
            ('\u{E8C1}', tr("Native OCR Capture & Pin to Screen"), tr("Read text on screen (Ctrl+Shift+T) with Windows.Media.Ocr + Daily Note, and pin floating snips (Ctrl+Shift+P).")),
            ('\u{E72E}', tr("Peek & Lock + Supercharged Palette"), tr("Quick Preview in Shelf/Alt+Space, File Locksmith, Always on Top + opacity on Dock, Quicklinks, n <note>, pc, and Ctrl+K.")),
        ];
        let mut y = 100.0 + sy;
        for (glyph, title, desc) in items {
            let r = RectF { x: PAD, y, w: cw, h: 74.0 };
            p.round_rect(r, card_r, card_bg);
            Self::draw_card_border(p, r, card_r, stroke);
            p.icon(glyph, RectF { x: r.x + 14.0, y: r.y + 20.0, w: 32.0, h: 32.0 }, 18.0, theme.accent);
            p.text(title, RectF { x: r.x + 56.0, y: r.y + 11.0, w: r.w - 70.0, h: 20.0 }, &TextStyle { size: 13.5, weight: 700, color: theme.text, ellipsis: true, ..TextStyle::default() });
            p.text(desc, RectF { x: r.x + 56.0, y: r.y + 34.0, w: r.w - 70.0, h: 34.0 }, &TextStyle { size: 11.6, color: theme.subtext, ellipsis: true, ..TextStyle::default() });
            y += 82.0;
        }
        p.pop_clip();

        p.round_rect(RectF { x: 0.0, y: h - 68.0, w, h: 1.0 }, 0.0, stroke);
        let rel_w = Self::btn_width(p, tr("Release notes on GitHub"));
        let cont_w = Self::btn_width(p, tr("Continue"));
        let st_w = Self::btn_width(p, tr("Open Aurari Studio"));
        self.draw_btn(p, RectF { x: PAD, y: fy, w: rel_w, h: 34.0 }, tr("Release notes on GitHub"), false, theme, Hit::OpenReleases, hits);
        self.draw_btn(p, RectF { x: w - PAD - cont_w, y: fy, w: cont_w, h: 34.0 }, tr("Continue"), true, theme, Hit::CloseWhatsNew, hits);
        self.draw_btn(p, RectF { x: w - PAD - cont_w - 10.0 - st_w, y: fy, w: st_w, h: 34.0 }, tr("Open Aurari Studio"), false, theme, Hit::OpenStudio, hits);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_toggle_card(
        &self,
        p: &mut Painter,
        r: RectF,
        title: &str,
        desc: &str,
        on: bool,
        theme: &Theme,
        hit: Hit,
        hits: &mut Vec<(RectF, Hit)>,
    ) {
        let spec = p.style();
        let card_r = spec.card_radius.max(4.0);
        let hw = spec.style == VisualStyle::Hardware;
        let hov = r.contains(self.pointer.0, self.pointer.1);
        p.round_rect(r, card_r, opaque_card_bg(theme));
        if hov {
            p.round_rect_stroke(r, card_r, 1.0, theme.accent);
        } else {
            Self::draw_card_border(p, r, card_r, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x22));
        }
        p.text(title, RectF { x: r.x + 18.0, y: r.y + 14.0, w: r.w - 92.0, h: 20.0 }, &TextStyle { size: 13.5, weight: 600, color: theme.text, ..TextStyle::default() });
        p.text(desc, RectF { x: r.x + 18.0, y: r.y + 38.0, w: r.w - 92.0, h: 22.0 }, &TextStyle { size: 11.8, color: theme.subtext, ..TextStyle::default() });
        let sw = RectF { x: r.x + r.w - 60.0, y: r.y + (r.h - 22.0) / 2.0, w: 42.0, h: 22.0 };
        let sw_r = if hw { 4.0 } else { 11.0 };
        p.round_rect(sw, sw_r, if on { theme.accent } else { Rgba(theme.text.0, theme.text.1, theme.text.2, 0x2E) });
        let knob_col = if on && (spec.solid_active || theme.accent.is_light()) {
            Rgba(0x0E, 0x10, 0x17, 0xFF)
        } else {
            Rgba(0xFF, 0xFF, 0xFF, 0xFF)
        };
        if hw {
            let kx = if on { sw.x + sw.w - 18.0 } else { sw.x + 4.0 };
            p.round_rect(RectF { x: kx, y: sw.y + 4.0, w: 14.0, h: 14.0 }, 2.0, knob_col);
        } else {
            let knob_x = if on { sw.x + sw.w - 11.0 } else { sw.x + 11.0 };
            p.circle(knob_x, sw.y + 11.0, 7.5, knob_col);
        }
        hits.push((r, hit));
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_btn(&self, p: &mut Painter, r: RectF, label: &str, primary: bool, theme: &Theme, hit: Hit, hits: &mut Vec<(RectF, Hit)>) {
        let spec = p.style();
        let rad = spec.control_radius.min(r.h / 2.0);
        let hov = r.contains(self.pointer.0, self.pointer.1);
        let bg = if primary {
            if hov {
                Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0xFF)
            } else {
                Rgba(theme.accent.0, theme.accent.1, theme.accent.2, if spec.solid_active { 0xFF } else { 0xDC })
            }
        } else if hov {
            theme.text.with_alpha(0x1A)
        } else if matches!(spec.style, VisualStyle::Hardware | VisualStyle::Zen) {
            p.well_bg()
        } else {
            theme.text.with_alpha(0x12)
        };
        let fg = if primary { p.ink_on(theme.accent) } else { theme.text };
        p.round_rect(r, rad, bg);
        if !primary {
            let bcol = match spec.style {
                VisualStyle::Hardware | VisualStyle::Zen => Some(p.inner_border()),
                VisualStyle::Spatial => Some(p.inner_border()),
                VisualStyle::Obsidian => None,
            };
            if let Some(c) = bcol {
                p.round_rect_stroke(r, rad, 1.0, c);
            }
        }
        let disp = if spec.uppercase_labels { label.to_uppercase() } else { label.to_string() };
        p.text(&disp, r, &TextStyle { size: 12.2, weight: 600, color: fg, align: Align::Center, ..TextStyle::default() });
        hits.push((r, hit));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decides_welcome_vs_whats_new_cleanly() {
        assert_eq!(decide_startup_modal(None, false, "1.1.0"), Some(StartupModal::Welcome));
        assert_eq!(decide_startup_modal(None, true, "1.1.0"), Some(StartupModal::WhatsNew));
        let not_done = OnboardingState { onboarded: false, last_seen_version: "".into() };
        assert_eq!(decide_startup_modal(Some(&not_done), true, "1.1.0"), Some(StartupModal::Welcome));
        let old = OnboardingState { onboarded: true, last_seen_version: "1.0.1".into() };
        assert_eq!(decide_startup_modal(Some(&old), true, "1.1.0"), Some(StartupModal::WhatsNew));
        let current = OnboardingState { onboarded: true, last_seen_version: "1.1.0".into() };
        assert_eq!(decide_startup_modal(Some(&current), true, "1.1.0"), None);
    }
}
