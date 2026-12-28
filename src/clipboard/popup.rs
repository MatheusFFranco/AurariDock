//! Floating global Clips popup (`Alt+V`) rendered with `Windows.UI.Composition` +
//! Mica + Direct2D in the Organic Obsidian aesthetic. Compact vertical layout (~364×448 DIP)
//! anchored right near the active text caret (UIA / `GetGUIThreadInfo` / cursor fallback).

use std::cell::Cell;
use std::collections::HashMap;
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
    GetKeyState, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL, VK_DOWN, VK_ESCAPE,
    VK_NEXT, VK_PRIOR, VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW,
    DestroyWindow, GWLP_USERDATA, GetClientRect, GetForegroundWindow, GetWindowLongPtrW,
    HWND_TOPMOST, IDC_ARROW, IsWindow, LoadCursorW, PostMessageW, RegisterClassExW, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, WA_INACTIVE,
    WM_ACTIVATE, WM_CHAR, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCDESTROY, WM_RBUTTONUP, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, Interface, PCWSTR, Result, w};

use super::caret;
use super::panel::{clear_confirmed, link_host, now_unix_ms, relative_time, tick_ms};
use super::service::{self, MenuOutcome};
use super::store::{ClipItem, ClipKind, parse_color_text};
use super::watch::read_text;
use crate::config::{ClipboardCfg, Rgba, Theme};
use crate::events::{AppEvent, EventSender};
use crate::layout::RectF;
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::image::{decode_art, exe_icon};
use crate::ui::painter::{Align, TextCache, TextStyle, draw_on};

const CLASS: PCWSTR = w!("AurariDockClipsPopup");
const POPUP_W: f32 = 364.0;
const POPUP_H: f32 = 448.0;
const PAD: f32 = 12.0;
const SEARCH_Y: f32 = 12.0;
const SEARCH_H: f32 = 36.0;
const TABS_Y: f32 = 54.0;
const TABS_H: f32 = 24.0;
const QUEUE_H: f32 = 26.0;
const FOOTER_H: f32 = 26.0;
const ROW_H: f32 = 58.0;
const ROW_GAP: f32 = 4.0;
const THUMB_PX: u32 = 96;
const MAX_THUMBS: usize = 32;
const WM_MOUSELEAVE: u32 = 0x02A3;
const VK_K: u16 = 0x4B;
const CTRL_A: char = '\u{1}';
const CTRL_V: char = '\u{16}';
const DANGER: Rgba = Rgba(0xFF, 0x52, 0x48, 0xFF);

const GLYPH_SEARCH: char = '\u{E721}';
const GLYPH_TEXT: char = '\u{E8A5}';
const GLYPH_LINK: char = '\u{E71B}';
const GLYPH_COLOR: char = '\u{E790}';
const GLYPH_IMAGE: char = '\u{EB9F}';
const GLYPH_FILES: char = '\u{E8B7}';
const GLYPH_PIN: char = '\u{E718}';
const GLYPH_PINNED: char = '\u{E840}';
const GLYPH_MORE: char = '\u{E712}';
const GLYPH_DELETE: char = '\u{E74D}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_RECORD: char = '\u{E768}';
const GLYPH_LOCK: char = '\u{E72E}';
const GLYPH_CLOSE: char = '\u{E711}';

const TABS: [(&str, Option<ClipKind>); 6] = [
    ("Todos", None),
    ("Texto", Some(ClipKind::Text)),
    ("Links", Some(ClipKind::Link)),
    ("Cores", Some(ClipKind::Color)),
    ("Imgs", Some(ClipKind::Image)),
    ("Arqs", Some(ClipKind::Files)),
];

#[derive(Clone, Debug)]
enum PopHit {
    Tab(Option<ClipKind>),
    Pause,
    ClearUnpinned,
    PasteNext,
    ClearQueue,
    Card(u64),
    Pin(u64, bool),
    Menu(u64),
    Delete(u64),
}

thread_local! {
    static OPEN: Cell<isize> = const { Cell::new(0) };
}

struct ClipPopup {
    hwnd: HWND,
    prev_hwnd: HWND,
    dev: RenderDevice,
    tx: EventSender,
    cfg: ClipboardCfg,
    _target: DesktopWindowTarget,
    clip_geo: CompositionRoundedRectangleGeometry,
    backdrop: SpriteVisual,
    last_blur: bool,
    _content: SpriteVisual,
    surface: CompositionDrawingSurface,
    text: TextCache,
    theme: Theme,
    scale: f32,
    size: (f32, f32),
    tab: Option<ClipKind>,
    query: String,
    all_selected: bool,
    selected: usize,
    hovered_card: Option<u64>,
    scroll: f32,
    tracking: bool,
    menu_open: bool,
    clear_armed: Option<u64>,
    items: Vec<ClipItem>,
    thumbs: HashMap<u64, ID2D1Bitmap1>,
    hits: Vec<(RectF, PopHit)>,
    opened_at: Instant,
}

/// Toggles the floating vertical `Alt+V` Clips popup near the active text caret.
pub fn toggle(dev: &RenderDevice, tx: EventSender, cfg: &crate::config::Config) {
    let existing = OPEN.with(Cell::get);
    if existing != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(existing as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        return;
    }
    if let Err(e) = create(dev, tx, cfg) {
        log::debug(&format!("clips popup open failed: {e}"));
    }
}

/// Refreshes the popup live if it is currently open.
pub fn refresh_if_open() {
    let raw = OPEN.with(Cell::get);
    if raw == 0 {
        return;
    }
    if let Some(cell) = state(HWND(raw as *mut _))
        && let Ok(mut w) = cell.try_borrow_mut()
    {
        w.reload_items();
        w.redraw();
    }
}

fn state(hwnd: HWND) -> Option<&'static std::cell::RefCell<ClipPopup>> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const std::cell::RefCell<ClipPopup>;
    unsafe { p.as_ref() }
}

fn create(dev: &RenderDevice, tx: EventSender, cfg: &crate::config::Config) -> Result<()> {
    // Capture the active window BEFORE creating/focusing our popup so we can locate its caret and paste back!
    let prev_hwnd = unsafe { GetForegroundWindow() };
    let anchor = caret::popup_anchor_px(prev_hwnd);
    let work = caret::work_area_for_point(anchor);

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

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            w!("Aurari Clips"),
            WS_POPUP,
            work.left,
            work.top,
            POPUP_W as i32,
            POPUP_H as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let scale = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let (x, y, pw, ph) = caret::place_popup_rect(
            anchor,
            ((POPUP_W * scale).round() as i32, (POPUP_H * scale).round() as i32),
            work,
        );
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, pw, ph, SWP_NOACTIVATE | SWP_SHOWWINDOW);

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
        let shell_r = crate::config::style::current_spec().island_radius.min(20.0);
        clip_geo.SetSize(Vector2 { x: cw, y: ch })?;
        clip_geo.SetCornerRadius(Vector2 { x: shell_r * scale, y: shell_r * scale })?;
        let surface = dev.create_surface(cw, ch)?;
        let brush = c.CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        content.SetBrush(&brush)?;
        content.SetSize(Vector2 { x: cw, y: ch })?;

        let t = cfg.active_theme();
        let theme = Theme {
            text: t.text,
            subtext: t.subtext,
            accent: Rgba(t.accent.0, t.accent.1, t.accent.2, 0xFF),
            ..t.clone()
        };

        let mut win = Box::new(ClipPopup {
            hwnd,
            prev_hwnd,
            dev: dev.clone(),
            tx,
            cfg: cfg.clipboard.clone(),
            _target: target,
            clip_geo,
            backdrop,
            last_blur: initial_blur,
            _content: content,
            surface,
            text: TextCache::default(),
            theme,
            scale,
            size: (cw / scale, ch / scale),
            tab: None,
            query: String::new(),
            all_selected: false,
            selected: 0,
            hovered_card: None,
            scroll: 0.0,
            tracking: false,
            menu_open: false,
            clear_armed: None,
            items: Vec::new(),
            thumbs: HashMap::new(),
            hits: Vec::new(),
            opened_at: Instant::now(),
        });
        win.reload_items();
        win.redraw();
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(std::cell::RefCell::new(*win))) as isize);
        OPEN.with(|o| o.set(hwnd.0 as isize));
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}

/// Closes the Clips popup if it is currently open.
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
        let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut std::cell::RefCell<ClipPopup>;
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

impl ClipPopup {
    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_ACTIVATE => {
                if !self.menu_open
                    && (wparam.0 & 0xFFFF) == WA_INACTIVE as usize
                    && self.opened_at.elapsed().as_millis() > 120
                {
                    self.close_async();
                }
                return None;
            }
            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                match vk {
                    x if ctrl && x == VK_K => {
                        if let Some(id) = self.items.get(self.selected).map(|i| i.id) {
                            self.open_menu(id);
                        }
                    }
                    x if x == VK_ESCAPE.0 => {
                        if !self.query.is_empty() {
                            self.query.clear();
                            self.all_selected = false;
                            self.selected = 0;
                            self.scroll = 0.0;
                            self.reload_items();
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
                            self.selected = (self.selected + 5).min(self.items.len() - 1);
                            self.ensure_selected_visible();
                            self.redraw();
                        }
                    }
                    x if x == VK_PRIOR.0 => {
                        self.selected = self.selected.saturating_sub(5);
                        self.ensure_selected_visible();
                        self.redraw();
                    }
                    x if x == VK_RETURN.0 => {
                        if let Some(id) = self.items.get(self.selected).map(|i| i.id) {
                            self.confirm_and_paste(id);
                        }
                    }
                    _ => return None,
                }
            }
            WM_CHAR => {
                let Some(ch) = char::from_u32(wparam.0 as u32) else { return None };
                match ch {
                    '\r' | '\n' | '\u{1b}' | '\u{0b}' => {}
                    CTRL_A => {
                        self.all_selected = !self.query.is_empty();
                        self.redraw();
                    }
                    CTRL_V => {
                        if let Some(txt) = read_text(self.hwnd) {
                            let one: String = txt.chars().filter(|c| !c.is_control()).take(80).collect();
                            if self.all_selected {
                                self.query.clear();
                                self.all_selected = false;
                            }
                            self.query.push_str(&one);
                            self.selected = 0;
                            self.scroll = 0.0;
                            self.reload_items();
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
                        self.selected = 0;
                        self.scroll = 0.0;
                        self.reload_items();
                        self.redraw();
                    }
                    c if !c.is_control() => {
                        if self.all_selected {
                            self.query.clear();
                            self.all_selected = false;
                        }
                        if self.query.chars().count() < 80 {
                            self.query.push(c);
                            self.selected = 0;
                            self.scroll = 0.0;
                            self.reload_items();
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
                let hit_card = self.hits.iter().rev().find(|(r, h)| matches!(h, PopHit::Card(_)) && r.contains(x, y)).and_then(|(_, h)| match h {
                    PopHit::Card(id) => Some(*id),
                    _ => None,
                });
                if hit_card != self.hovered_card {
                    self.hovered_card = hit_card;
                    if let Some(cid) = hit_card
                        && let Some(pos) = self.items.iter().position(|i| i.id == cid)
                    {
                        self.selected = pos;
                    }
                    self.redraw();
                }
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                if self.hovered_card.take().is_some() {
                    self.redraw();
                }
            }
            WM_LBUTTONDOWN => {
                let (x, y) = self.dip(lparam);
                if let Some((_, hit)) = self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).cloned() {
                    self.on_hit(hit);
                }
            }
            WM_RBUTTONUP => {
                let (x, y) = self.dip(lparam);
                if let Some((_, PopHit::Card(id))) = self.hits.iter().rev().find(|(r, h)| matches!(h, PopHit::Card(_)) && r.contains(x, y)).cloned() {
                    self.open_menu(id);
                }
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let max_s = self.max_scroll();
                self.scroll = (self.scroll - delta as f32 / 120.0 * (ROW_H + ROW_GAP)).clamp(0.0, max_s);
                self.redraw();
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn dip(&self, lparam: LPARAM) -> (f32, f32) {
        (((lparam.0 & 0xFFFF) as i16 as f32) / self.scale, (((lparam.0 >> 16) & 0xFFFF) as i16 as f32) / self.scale)
    }

    fn close_async(&self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    fn list_top(&self) -> f32 {
        let queue_len = service::with(|s| s.queue.len());
        TABS_Y + TABS_H + 8.0 + if queue_len > 0 { QUEUE_H + 6.0 } else { 0.0 }
    }

    fn list_h(&self) -> f32 {
        (self.size.1 - self.list_top() - FOOTER_H).max(ROW_H)
    }

    fn max_scroll(&self) -> f32 {
        let total = (self.items.len() as f32 * (ROW_H + ROW_GAP) - ROW_GAP).max(0.0);
        (total - self.list_h()).max(0.0)
    }

    fn ensure_selected_visible(&mut self) {
        let room = self.list_h();
        let top = self.selected as f32 * (ROW_H + ROW_GAP);
        let bottom = top + ROW_H;
        if top < self.scroll {
            self.scroll = top;
        } else if bottom > self.scroll + room {
            self.scroll = bottom - room;
        }
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    fn reload_items(&mut self) {
        let items: Vec<ClipItem> = service::with(|s| s.store.search(&self.query, self.tab).into_iter().cloned().collect());
        self.items = items;
        if self.selected >= self.items.len() {
            self.selected = self.items.len().saturating_sub(1);
        }
        let img_dir = service::data_dir().join("images");
        for it in self.items.iter().take(MAX_THUMBS) {
            if self.thumbs.contains_key(&it.id) {
                continue;
            }
            let bmp = match (&it.kind, &it.image_file, it.files.first()) {
                (ClipKind::Image, Some(f), _) => std::fs::read(img_dir.join(f))
                    .ok()
                    .and_then(|b| decode_art(&self.dev, &b, THUMB_PX).ok())
                    .map(|a| a.bitmap),
                (ClipKind::Files, _, Some(path)) => exe_icon(&self.dev, path).ok(),
                _ => None,
            };
            if let Some(b) = bmp {
                if self.thumbs.len() >= MAX_THUMBS {
                    self.thumbs.clear();
                }
                self.thumbs.insert(it.id, b);
            }
        }
    }

    fn on_hit(&mut self, hit: PopHit) {
        match hit {
            PopHit::Tab(kind) => {
                self.tab = kind;
                self.selected = 0;
                self.scroll = 0.0;
                self.reload_items();
                self.redraw();
            }
            PopHit::Pause => {
                service::with_mut(|s| s.paused = !s.paused);
                self.redraw();
            }
            PopHit::ClearUnpinned => {
                if !clear_confirmed(self.clear_armed, tick_ms()) {
                    self.clear_armed = Some(tick_ms());
                    self.redraw();
                    return;
                }
                self.clear_armed = None;
                service::with_mut(|s| {
                    s.clear_unpinned();
                });
                self.thumbs.clear();
                self.reload_items();
                self.redraw();
            }
            PopHit::PasteNext => {
                let prev = self.prev_hwnd.0 as isize;
                let ok = service::with_mut(|s| s.paste_next(self.hwnd, &self.cfg, &self.tx, Some(prev)));
                if ok {
                    self.close_async();
                } else {
                    self.reload_items();
                    self.redraw();
                }
            }
            PopHit::ClearQueue => {
                service::with_mut(|s| s.clear_queue());
                self.redraw();
            }
            PopHit::Card(id) => self.confirm_and_paste(id),
            PopHit::Pin(id, on) => {
                service::with_mut(|s| s.pin(id, on));
                self.reload_items();
                self.redraw();
            }
            PopHit::Menu(id) => self.open_menu(id),
            PopHit::Delete(id) => {
                service::with_mut(|s| {
                    s.remove(id);
                });
                self.thumbs.remove(&id);
                self.reload_items();
                self.redraw();
            }
        }
    }

    fn open_menu(&mut self, id: u64) {
        self.menu_open = true;
        let outcome = service::show_card_menu(id, self.hwnd, &self.cfg, &self.tx);
        self.menu_open = false;
        match outcome {
            MenuOutcome::PasteSelected(pid) => self.confirm_and_paste(pid),
            MenuOutcome::Changed => {
                self.reload_items();
                self.redraw();
            }
            MenuOutcome::None => {}
        }
    }

    fn confirm_and_paste(&mut self, id: u64) {
        let copied = service::with_mut(|s| s.copy_back(id, self.hwnd));
        if copied {
            let target = self.prev_hwnd.0 as isize;
            let paste = self.cfg.paste_on_click;
            self.tx.send(AppEvent::DeferredPaste { target, paste });
        }
        self.close_async();
    }

    fn redraw(&mut self) {
        let (w, h) = self.size;
        let surface = self.surface.clone();
        let dwrite = self.dev.dwrite.clone();
        let theme = self.theme.clone();
        let query = &self.query;
        let all_sel = self.all_selected;
        let tab = self.tab;
        let selected = self.selected;
        let hovered_card = self.hovered_card;
        let scroll = self.scroll;
        let items = &self.items;
        let thumbs = &self.thumbs;
        let list_top = self.list_top();
        let list_h = self.list_h();
        let (paused, queue_len) = service::with(|s| (s.paused, s.queue.len()));
        let queue_positions: HashMap<u64, usize> = service::with(|s| {
            s.queue.iter().enumerate().map(|(i, &id)| (id, i)).collect()
        });
        let clear_armed = clear_confirmed(self.clear_armed, tick_ms());
        let blur = crate::render::transparency_enabled();
        let shell_r = crate::config::style::current_spec().island_radius.min(20.0);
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
        let now = now_unix_ms();
        let mut hits = Vec::new();

        let _ = draw_on(&surface, &dwrite, &self.text, &theme, self.scale, |p| {
            paint_popup_body(
                p,
                RectF { x: 0.0, y: 0.0, w, h },
                &theme,
                query,
                all_sel,
                tab,
                selected,
                hovered_card,
                scroll,
                items,
                thumbs,
                list_top,
                list_h,
                paused,
                queue_len,
                &queue_positions,
                clear_armed,
                blur,
                now,
                &mut hits,
            );
        });
        self.hits = hits;
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_popup_body(
    p: &mut crate::ui::painter::Painter,
    bounds: RectF,
    theme: &Theme,
    query: &str,
    all_sel: bool,
    tab: Option<ClipKind>,
    selected: usize,
    hovered_card: Option<u64>,
    scroll: f32,
    items: &[ClipItem],
    thumbs: &HashMap<u64, ID2D1Bitmap1>,
    list_top: f32,
    list_h: f32,
    paused: bool,
    queue_len: usize,
    queue_positions: &HashMap<u64, usize>,
    clear_armed: bool,
    blur: bool,
    now: i64,
    hits: &mut Vec<(RectF, PopHit)>,
) {
    let ox = bounds.x;
    let oy = bounds.y;
    let w = bounds.w;
    let h = bounds.h;
    let accent = theme.accent;
    let spec = p.style();
    let shell_r = spec.island_radius.min(20.0);
    let ctrl_r = spec.control_radius.min(10.0);
    let tab_r = spec.pill_radius.min(TABS_H / 2.0);
    let alpha = if blur { spec.adaptive_opacity.unwrap_or(theme.tint.3.max(0xCC)) } else { 0xFF };
    let bg = Rgba(theme.tint.0, theme.tint.1, theme.tint.2, alpha);
    p.round_rect(bounds, shell_r, bg);
    p.draw_surface_chrome(bounds, shell_r, accent);

    // Search bar + pause + clear unpinned
    let clear_w = if clear_armed { 64.0 } else { 28.0 };
    let clear_r = RectF { x: ox + w - PAD - clear_w, y: oy + SEARCH_Y + 4.0, w: clear_w, h: SEARCH_H - 8.0 };
    if clear_armed {
        p.round_rect(clear_r, ctrl_r, Rgba(DANGER.0, DANGER.1, DANGER.2, 0x38));
        let st = TextStyle { size: 11.0, weight: 700, color: DANGER, align: Align::Center, ..TextStyle::default() };
        p.text("Limpar?", clear_r, &st);
    } else {
        p.round_rect(clear_r, ctrl_r, spec.well_bg);
        p.icon(GLYPH_DELETE, clear_r, 12.0, theme.subtext);
    }
    hits.push((clear_r, PopHit::ClearUnpinned));

    let pause_r = RectF { x: clear_r.x - 32.0, y: oy + SEARCH_Y + 4.0, w: 28.0, h: SEARCH_H - 8.0 };
    p.round_rect(pause_r, ctrl_r, if paused { p.active_fill() } else { p.well_bg() });
    p.icon(if paused { GLYPH_RECORD } else { GLYPH_PAUSE }, pause_r, 12.0, if paused { p.active_ink() } else { theme.subtext });
    hits.push((pause_r, PopHit::Pause));

    let bar = RectF { x: ox + PAD, y: oy + SEARCH_Y, w: (pause_r.x - (ox + PAD) - 6.0).max(80.0), h: SEARCH_H };
    p.round_rect(bar, ctrl_r, p.well_bg());
    p.round_rect_stroke(bar, ctrl_r, 1.0, Rgba(accent.0, accent.1, accent.2, 0x58));
    p.icon(GLYPH_SEARCH, RectF { x: bar.x + 8.0, y: bar.y, w: 22.0, h: bar.h }, 13.5, accent);
    let tx = bar.x + 32.0;
    let tw = (bar.w - 40.0).max(30.0);
    if query.is_empty() {
        let st = TextStyle { size: 13.0, color: theme.subtext, ellipsis: true, ..TextStyle::default() };
        p.text(if paused { "Captura pausada…" } else { "Filtrar histórico…" }, RectF { x: tx, y: bar.y, w: tw, h: bar.h }, &st);
    } else {
        let st = TextStyle { size: 13.5, weight: 500, color: theme.text, ellipsis: true, ..TextStyle::default() };
        if all_sel {
            let mw = p.text_width(query, &st).min(tw);
            p.round_rect(RectF { x: tx - 2.0, y: bar.y + 7.0, w: mw + 4.0, h: bar.h - 14.0 }, 4.0, Rgba(accent.0, accent.1, accent.2, 0x50));
        }
        p.text(query, RectF { x: tx, y: bar.y, w: tw, h: bar.h }, &st);
    }

    // Filter tabs
    let mut tx_tab = ox + PAD;
    for (lbl, kind) in TABS {
        let on = tab == kind;
        let st = TextStyle { size: 11.0, weight: 600, color: if on { p.active_ink() } else { theme.subtext }, align: Align::Center, ..TextStyle::default() };
        let tw_tab = (p.text_width(lbl, &st).ceil() + 14.0).max(40.0);
        let pill = RectF { x: tx_tab, y: oy + TABS_Y, w: tw_tab, h: TABS_H };
        if on {
            p.round_rect(pill, tab_r, p.active_fill());
        } else {
            p.round_rect(pill, tab_r, p.well_bg());
            p.round_rect_stroke(pill, tab_r, 0.8, p.inner_border());
        }
        p.text(lbl, pill, &st);
        hits.push((pill, PopHit::Tab(kind)));
        tx_tab += tw_tab + 5.0;
    }

    // Optional Sequential Queue banner
    if queue_len > 0 {
        let qy = oy + TABS_Y + TABS_H + 8.0;
        let clear_q = RectF { x: ox + w - PAD - 24.0, y: qy + 1.0, w: 24.0, h: QUEUE_H - 2.0 };
        let qp = RectF { x: ox + PAD, y: qy, w: clear_q.x - (ox + PAD) - 6.0, h: QUEUE_H };
        p.round_rect(qp, spec.control_radius.min(8.0), Rgba(accent.0, accent.1, accent.2, 0x26));
        p.round_rect_stroke(qp, spec.control_radius.min(8.0), 1.0, Rgba(accent.0, accent.1, accent.2, 0x62));
        let qst = TextStyle { size: 11.5, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
        p.text(&format!("Fila ({queue_len}) · Clique para colar próximo"), qp, &qst);
        p.round_rect(clear_q, spec.control_radius.min(8.0), p.well_bg());
        p.icon(GLYPH_CLOSE, clear_q, 9.5, theme.subtext);
        hits.push((qp, PopHit::PasteNext));
        hits.push((clear_q, PopHit::ClearQueue));
    }

    // Vertical cards list
    let list = RectF { x: ox + PAD, y: oy + list_top, w: w - 2.0 * PAD, h: list_h };
    p.push_clip(list);
    if items.is_empty() {
        let st = TextStyle { size: 12.5, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
        p.text(if query.is_empty() { "Nenhum item copiado ainda" } else { "Nenhum resultado" }, list, &st);
    } else {
        let card_r = spec.card_radius.clamp(4.0, 14.0);
        for (i, it) in items.iter().enumerate() {
            let ry = list.y + i as f32 * (ROW_H + ROW_GAP) - scroll;
            if ry + ROW_H < list.y || ry > list.y + list.h {
                continue;
            }
            let r = RectF { x: list.x, y: ry, w: list.w, h: ROW_H };
            let is_sel = i == selected;
            let is_hov = hovered_card == Some(it.id);
            if is_sel {
                p.round_rect(r, card_r, Rgba(accent.0, accent.1, accent.2, 0x22));
                p.round_rect_stroke(r, card_r, 1.0, Rgba(accent.0, accent.1, accent.2, 0x62));
            } else {
                p.panel_card(r);
                if is_hov {
                    p.round_rect(r, card_r, theme.text.with_alpha(0x0A));
                }
            }

            let cy = r.y.max(list.y);
            let ch = (r.y + r.h).min(list.y + list.h) - cy;
            if ch > 0.0 {
                hits.push((RectF { y: cy, h: ch, ..r }, PopHit::Card(it.id)));
            }

            let btn_y = r.y + (r.h - 22.0) / 2.0;
            let mut rx = r.x + r.w - 6.0;
            let del_r = RectF { x: rx - 22.0, y: btn_y, w: 22.0, h: 22.0 };
            if is_sel || is_hov {
                p.icon(GLYPH_DELETE, del_r, 10.5, theme.subtext);
                hits.push((del_r, PopHit::Delete(it.id)));
                rx = del_r.x - 2.0;
            }
            let more_r = RectF { x: rx - 22.0, y: btn_y, w: 22.0, h: 22.0 };
            p.icon(GLYPH_MORE, more_r, 11.5, if is_sel { theme.text } else { theme.subtext });
            hits.push((more_r, PopHit::Menu(it.id)));
            rx = more_r.x - 2.0;
            let pin_r = RectF { x: rx - 22.0, y: btn_y, w: 22.0, h: 22.0 };
            p.icon(if it.pinned { GLYPH_PINNED } else { GLYPH_PIN }, pin_r, 10.5, if it.pinned { accent } else { theme.subtext });
            hits.push((pin_r, PopHit::Pin(it.id, !it.pinned)));
            rx = pin_r.x - 6.0;

            if let Some(&qpos) = queue_positions.get(&it.id) {
                let tag = format!("#{}", qpos + 1);
                let bst = TextStyle { size: 9.5, weight: 700, color: p.ink_on(accent), align: Align::Center, ..TextStyle::default() };
                let bw = (p.text_width(&tag, &bst).ceil() + 8.0).max(20.0);
                let br = RectF { x: rx - bw, y: r.y + (r.h - 17.0) / 2.0, w: bw, h: 17.0 };
                p.round_rect(br, spec.pill_radius.min(8.5), accent);
                p.text(&tag, br, &bst);
                rx = br.x - 6.0;
            }

            let box_x = r.x + 8.0;
            let box_w = 38.0;
            let text_x = box_x + box_w + 10.0;
            let text_w = (rx - text_x).max(40.0);
            let age = relative_time(now, it.at_ms);

            match it.kind {
                ClipKind::Text | ClipKind::Link | ClipKind::Color if it.private => {
                    let ic = RectF { x: box_x, y: r.y + 10.0, w: 36.0, h: 36.0 };
                    p.round_rect(ic, 8.0, Rgba(accent.0, accent.1, accent.2, 0x20));
                    p.icon(GLYPH_LOCK, ic, 14.0, accent);
                    p.text(&"\u{2022}".repeat(10), RectF { x: text_x, y: r.y + 10.0, w: text_w, h: 19.0 }, &TextStyle { size: 14.0, weight: 700, color: theme.text, ..TextStyle::default() });
                    p.text(&format!("Senha oculta · {age}"), RectF { x: text_x, y: r.y + 30.0, w: text_w, h: 16.0 }, &TextStyle { size: 10.5, color: theme.subtext, ellipsis: true, ..TextStyle::default() });
                }
                ClipKind::Color => {
                    let raw = it.text.as_deref().unwrap_or("").trim();
                    let (cr, cg, cb) = parse_color_text(raw).unwrap_or((0x88, 0x88, 0x88));
                    let sw = RectF { x: box_x + 2.0, y: r.y + 12.0, w: 34.0, h: 34.0 };
                    p.round_rect(sw, 9.0, Rgba(cr, cg, cb, 0xFF));
                    p.round_rect_stroke(sw, 9.0, 1.0, Rgba(0xFF, 0xFF, 0xFF, 0x2E));
                    let hex = format!("#{cr:02X}{cg:02X}{cb:02X}");
                    p.text(&hex, RectF { x: text_x, y: r.y + 10.0, w: text_w, h: 19.0 }, &TextStyle { size: 13.0, weight: 700, color: theme.text, mono: true, ..TextStyle::default() });
                    p.text(&format!("rgb({cr}, {cg}, {cb}) · {age}"), RectF { x: text_x, y: r.y + 30.0, w: text_w, h: 16.0 }, &TextStyle { size: 10.5, color: theme.subtext, mono: true, ellipsis: true, ..TextStyle::default() });
                }
                ClipKind::Image => {
                    let img_r = RectF { x: box_x, y: r.y + 8.0, w: 42.0, h: 42.0 };
                    match thumbs.get(&it.id) {
                        Some(bmp) => p.image(bmp, img_r, 8.0),
                        None => {
                            p.round_rect(img_r, 8.0, Rgba(0xFF, 0xFF, 0xFF, 0x0E));
                            p.icon(GLYPH_IMAGE, img_r, 16.0, theme.subtext);
                        }
                    }
                    p.text("Imagem", RectF { x: text_x + 4.0, y: r.y + 11.0, w: text_w - 4.0, h: 18.0 }, &TextStyle { size: 12.5, weight: 600, color: theme.text, ..TextStyle::default() });
                    p.text(&age, RectF { x: text_x + 4.0, y: r.y + 30.0, w: text_w - 4.0, h: 16.0 }, &TextStyle { size: 10.5, color: theme.subtext, ..TextStyle::default() });
                }
                ClipKind::Link => {
                    let url = it.text.as_deref().unwrap_or("").trim();
                    let ic = RectF { x: box_x, y: r.y + 10.0, w: 36.0, h: 36.0 };
                    p.round_rect(ic, 8.0, Rgba(accent.0, accent.1, accent.2, 0x1A));
                    p.icon(GLYPH_LINK, ic, 14.0, accent);
                    p.text(link_host(url), RectF { x: text_x, y: r.y + 10.0, w: text_w, h: 18.0 }, &TextStyle { size: 12.5, weight: 600, color: theme.text, ellipsis: true, ..TextStyle::default() });
                    p.text(url, RectF { x: text_x, y: r.y + 30.0, w: text_w, h: 16.0 }, &TextStyle { size: 10.5, color: accent, ellipsis: true, ..TextStyle::default() });
                }
                ClipKind::Files => {
                    let ic = RectF { x: box_x + 2.0, y: r.y + 12.0, w: 34.0, h: 34.0 };
                    match thumbs.get(&it.id) {
                        Some(bmp) => p.image(bmp, ic, 4.0),
                        None => {
                            p.round_rect(ic, 8.0, Rgba(0xFF, 0xFF, 0xFF, 0x0E));
                            p.icon(GLYPH_FILES, ic, 15.0, accent);
                        }
                    }
                    let first = it.files.first().map_or("", |f| f.rsplit(['\\', '/']).next().unwrap_or(f));
                    let sub = if it.files.len() > 1 { format!("+{} arquivo(s) · {age}", it.files.len() - 1) } else { age };
                    p.text(first, RectF { x: text_x, y: r.y + 10.0, w: text_w, h: 18.0 }, &TextStyle { size: 12.2, weight: 600, color: theme.text, ellipsis: true, ..TextStyle::default() });
                    p.text(&sub, RectF { x: text_x, y: r.y + 30.0, w: text_w, h: 16.0 }, &TextStyle { size: 10.5, color: theme.subtext, ellipsis: true, ..TextStyle::default() });
                }
                ClipKind::Text => {
                    let ic = RectF { x: box_x, y: r.y + 11.0, w: 36.0, h: 36.0 };
                    p.round_rect(ic, 8.0, Rgba(0xFF, 0xFF, 0xFF, 0x0D));
                    p.icon(GLYPH_TEXT, ic, 14.0, theme.subtext);
                    let raw = it.text.as_deref().unwrap_or("").trim();
                    let first_line = raw.lines().find(|l| !l.trim().is_empty()).unwrap_or(raw).trim();
                    let second_line = raw.lines().skip(1).find(|l| !l.trim().is_empty()).map(str::trim);
                    p.text(first_line, RectF { x: text_x, y: r.y + 10.0, w: text_w, h: 19.0 }, &TextStyle { size: 12.2, weight: 500, color: theme.text, ellipsis: true, ..TextStyle::default() });
                    let sub = match second_line {
                        Some(s) => format!("{s} · {age}"),
                        None => age,
                    };
                    p.text(&sub, RectF { x: text_x, y: r.y + 30.0, w: text_w, h: 16.0 }, &TextStyle { size: 10.5, color: theme.subtext, ellipsis: true, ..TextStyle::default() });
                }
            }
            let _ = GLYPH_COLOR;
        }
    }
    p.pop_clip();

    // Footer
    let fy = oy + h - FOOTER_H;
    p.round_rect(RectF { x: ox + PAD, y: fy, w: w - 2.0 * PAD, h: 1.0 }, 0.0, Rgba(0xFF, 0xFF, 0xFF, 0x10));
    let fst = TextStyle { size: 10.5, color: Rgba(0xFF, 0xFF, 0xFF, 0x7A), align: Align::Center, ellipsis: true, ..TextStyle::default() };
    p.text("↑↓ Navegar · Enter Colar · Ctrl+K Ações · Esc Fechar", RectF { x: ox + PAD, y: fy + 2.0, w: w - 2.0 * PAD, h: FOOTER_H - 4.0 }, &fst);
}

#[cfg(feature = "design_lab")]
pub fn paint_preview(p: &mut crate::ui::painter::Painter, r: RectF, theme: &Theme) {
    let now = now_unix_ms();
    let sample = vec![
        ClipItem {
            id: 1,
            kind: ClipKind::Color,
            text: Some("#D9B9AE".into()),
            files: Vec::new(),
            image_file: None,
            pinned: true,
            at_ms: now - 45_000,
            private: false,
            app: Some("Figma".into()),
        },
        ClipItem {
            id: 2,
            kind: ClipKind::Text,
            text: Some("{\"theme\":\"aurari\",\"native\":true}".into()),
            files: Vec::new(),
            image_file: None,
            pinned: false,
            at_ms: now - 180_000,
            private: false,
            app: Some("VS Code".into()),
        },
        ClipItem {
            id: 3,
            kind: ClipKind::Link,
            text: Some("https://github.com/MatheusFFranco/AurariDock".into()),
            files: Vec::new(),
            image_file: None,
            pinned: false,
            at_ms: now - 420_000,
            private: false,
            app: Some("Edge".into()),
        },
        ClipItem {
            id: 4,
            kind: ClipKind::Text,
            text: Some("segredo".into()),
            files: Vec::new(),
            image_file: None,
            pinned: false,
            at_ms: now - 900_000,
            private: true,
            app: Some("Bitwarden".into()),
        },
        ClipItem {
            id: 5,
            kind: ClipKind::Files,
            text: None,
            files: vec!["D:\\Design\\Aurari-Spec.pdf".into(), "D:\\Design\\logo.svg".into()],
            image_file: None,
            pinned: false,
            at_ms: now - 1_500_000,
            private: false,
            app: Some("Explorer".into()),
        },
    ];
    let mut qpos = HashMap::new();
    qpos.insert(1, 0);
    qpos.insert(2, 1);
    let thumbs = HashMap::new();
    let list_top = TABS_Y + TABS_H + 8.0 + QUEUE_H + 8.0;
    let list_h = (r.h - list_top - FOOTER_H - 6.0).max(60.0);
    let mut hits = Vec::new();
    paint_popup_body(
        p,
        r,
        theme,
        "",
        false,
        None,
        0,
        None,
        0.0,
        &sample,
        &thumbs,
        list_top,
        list_h,
        false,
        2,
        &qpos,
        false,
        true,
        now,
        &mut hits,
    );
}
