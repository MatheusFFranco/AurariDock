//! The Settings window: a normal app window with Windows 11 acrylic glass,
//! a sidebar of pages with coloured icons, and rows of switches, choices
//! and sliders grouped into glass cards. Every change is
//! written straight into config.toml, which the island already watches, so
//! it applies live.

use std::cell::Cell;
use std::ops::Range;
use std::time::{Duration, Instant};

use windows::Foundation::Numerics::Vector2;
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBatchTypes, CompositionClip, CompositionDrawingSurface, CompositionStretch, ContainerVisual,
    SpriteVisual,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow};
use windows::Win32::Graphics::Dwm::{
    DWMSBT_MAINWINDOW, DWMWA_CAPTION_COLOR, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DwmExtendFrameIntoClientArea,
    DwmSetWindowAttribute,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, VK_BACK, VK_CONTROL, VK_DELETE, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, KillTimer, PostMessageW, SetTimer, WM_APP, WM_CHAR, WM_KEYDOWN, WM_TIMER, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect, GetCursorPos,
    GetSystemMetrics, GetWindowLongPtrW, HICON, IDC_ARROW, IMAGE_ICON, IsIconic, IsWindow, LR_DEFAULTCOLOR, LoadCursorW, LoadIconW, LoadImageW, MINMAXINFO,
    SM_CXSMICON, SM_CYSMICON, RegisterClassExW, SW_RESTORE, SW_SHOWNORMAL,
    SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, WM_ACTIVATE, WM_CAPTURECHANGED,
    WM_CLOSE, WM_DPICHANGED, WM_GETMINMAXINFO, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY,
    WM_SIZE, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW,
};
#[cfg(feature = "design_lab")]
use windows::Win32::UI::WindowsAndMessaging::{WM_KEYUP, WM_MBUTTONDOWN, WM_MBUTTONUP};
#[cfg(feature = "design_lab")]
use crate::design_lab_ui::{LabState, LabTab};
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, Result, w};

use super::apps::{self, AppsHit};
use super::calendars::{self, CalHit, PROVIDERS};
use super::edit::{toml_array, toml_string};
use super::gallery::{self, GalleryFilter, GalleryHit};
use super::integrations::{self, IntHit};
use crate::calendar::feeds::{self, Check};
use super::model::{Control, Page, Row, cards, chosen_language, languages, pages, slider_toml, slider_value, toggle_panel};
use super::widgets::{self, INSET, Look, Pointer, R_CARD, R_CONTROL, WHITE, faint, lit};
use crate::config::{self, Config, Rgba, Theme};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::log;
use crate::render::device::RenderDevice;
use crate::update::Status;
use crate::ui::glide::{Frames, Glide};
use crate::ui::painter::{Align, Painter, TextCache, TextStyle, draw_on};
use crate::ui::touch;

const CLASS: PCWSTR = w!("AurariDockSettings");
const START_W: f32 = 940.0;
const START_H: f32 = 660.0;
const MIN_W: f32 = 640.0;
const MIN_H: f32 = 420.0;
const WM_APP_FRAME: u32 = WM_APP + 51;
const WM_APP_REVEAL_DONE: u32 = WM_APP + 52;
#[cfg(feature = "design_lab")]
const LAB_BAR_H: f32 = 44.0;
const TOP_BAR_H: f32 = 0.0;
const SIDEBAR_W: f32 = 236.0;
const PAD: f32 = 32.0;
/// Where the page's title and the line under it sit.
const TITLE_Y: f32 = 26.0 + TOP_BAR_H;
const SUBTITLE_Y: f32 = 64.0 + TOP_BAR_H;
/// Where the page's cards start to show (they scroll under the title).
const TOP: f32 = 104.0 + TOP_BAR_H;
/// Pages get no wider than this, however wide the window.
const CONTENT_MAX_W: f32 = 1400.0;
/// Between two cards.
const CARD_GAP: f32 = 18.0;
/// Room left under the last card when scrolled to the end.
const BOTTOM_ROOM: f32 = 28.0;
const WHEEL_STEP: f32 = 60.0;
/// The sidebar's pages: where the first is, how far apart, how tall.
const NAV_TOP: f32 = 118.0 + TOP_BAR_H;
const NAV_STEP: f32 = 36.0;
const NAV_H: f32 = 32.0;
const SIDE_SEARCH_Y: f32 = 78.0 + TOP_BAR_H;
const SIDE_SEARCH_H: f32 = 30.0;
/// From the window's side to a sidebar line.
const NAV_X: f32 = 8.0;
/// A sidebar line's icon, and the accent bar of the chosen one.
const NAV_ICON: f32 = 16.0;
const NAV_BAR_W: f32 = 3.0;
const NAV_BAR_H: f32 = 16.0;
/// The Support link's gap from the sidebar's foot, and its heart's colour.
const SUPPORT_FOOT: f32 = 16.0;
const SUPPORT_PINK: Rgba = Rgba(0xE0, 0x4F, 0x8A, 0xFF);
/// The island preview at the top of Appearance.
const PREVIEW_H: f32 = 122.0;
/// Windows' message when the pointer leaves the window.
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Set in a mouse message's wparam while the left button is down.
const MK_LBUTTON: usize = 0x0001;

thread_local! {
    /// The open window, so the tray brings it forward instead of opening a second.
    static OPEN: Cell<isize> = const { Cell::new(0) };
}

#[derive(Clone, Debug)]
enum Hit {
    Nav(usize),
    #[cfg(feature = "design_lab")]
    TabGeneral,
    #[cfg(feature = "design_lab")]
    Lab(LabTab),
    Toggle(&'static str, &'static str, bool),
    Choice(&'static str, &'static str, &'static str),
    Language(&'static str),
    Slider(usize, RectF),
    Panel(&'static str, bool),
    Gallery(GalleryHit),
    Style(crate::config::VisualStyle),
    Theme(String),
    Unmute(String),
    /// Keep the clipboard copies of this app again.
    Unskip(String),
    OpenData,
    OpenConfig,
    Project,
    Support,
    CheckUpdate,
    InstallUpdate,
    Cal(CalHit),
    Apps(AppsHit),
    Int(IntHit),
    FocusSettingsSearch,
    ClearSettingsSearch,
    FocusCity,
    SaveCity,
    ClearCity,
    JumpPage(usize),
    Scrollbar(RectF, f32, f32),
}

/// Looks again while a calendar link is being checked.
const TIMER_CHECK: usize = 1;
const CHECK_MS: u32 = 250;
/// Redraws a switch while it slides.
const TIMER_SLIDE: usize = 3;
const SLIDE_FRAME_MS: u32 = 15;

struct Win {
    hwnd: HWND,
    dev: RenderDevice,
    tx: crate::events::EventSender,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    content: SpriteVisual,
    surface: CompositionDrawingSurface,
    reveal_old: Option<(SpriteVisual, CompositionDrawingSurface)>,
    reveal_wave: Option<SpriteVisual>,
    reveal_gen: u64,
    last_click_dip: (f32, f32),
    text: TextCache,
    view: View,
    hits: Vec<(RectF, Hit)>,
    /// A finger down: where, its last height, and whether it has dragged.
    finger: Option<((f32, f32), f32, bool)>,
    /// Windows will say when the mouse leaves.
    tracking: bool,
    scale: f32,
    /// Actual backing surface pixel size (separate from DIP `view.size` for mixed-DPI).
    surface_px: (f32, f32),
    glide: Glide,
    frames: Option<Frames>,
    last_frame: Option<Instant>,
    #[cfg(feature = "design_lab")]
    lab: LabState,
}

/// Which inline text input currently receives keyboard typing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TextFocus {
    #[default]
    None,
    GallerySearch,
    SettingsSearch,
    WeatherCity,
}

/// What the window shows, and everything needed to draw it.
struct View {
    pages: Vec<Page>,
    page: usize,
    cfg: Config,
    scroll: f32,
    nav_scroll: f32,
    /// Slider being dragged: (row index, track, value shown).
    drag: Option<(usize, RectF, f32)>,
    /// Scrollbar thumb being dragged: (start_y, start_scroll, track_h, max_scroll).
    scroll_drag: Option<(f32, f32, f32, f32)>,
    /// Whose steps "Your calendars" shows.
    provider: usize,
    /// The mouse, for what lights up under it.
    ptr: Pointer,
    /// The client area in DIPs.
    size: (f32, f32),
    /// The switch flipped last: its table, key, the side it went to, and when.
    flip: Option<(&'static str, &'static str, bool, Instant)>,
    /// Short feedback line for Google Calendar OAuth paste/connect.
    google_note: Option<String>,
    /// Short feedback line for Gmail IMAP paste.
    gmail_note: Option<String>,
    /// Short feedback line for Backup / Import / Restore defaults.
    backup_note: Option<String>,
    /// 2-step confirmation armed for Restore defaults.
    confirm_reset: bool,
    /// Selected category filter in the Visual Widget Gallery.
    gallery_filter: GalleryFilter,
    /// Instant search query inside the Visual Widget Gallery.
    gallery_query: String,
    /// Sidebar search query filtering rows across all pages.
    settings_query: String,
    /// Editable Weather city input (`widgets.place`).
    city_input: String,
    /// Active inline text input focus.
    text_focus: TextFocus,
    /// Shortcut slot currently waiting for a key combination.
    recording_hotkey: Option<integrations::HotkeySlot>,
}

/// Opens the Settings window, or brings it forward if it is already open.
pub fn open(dev: &RenderDevice, tx: crate::events::EventSender) {
    let open = OPEN.with(|o| o.get());
    if open != 0 {
        let h = HWND(open as *mut _);
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            raise(h);
        }
        return;
    }
    if let Err(e) = create(dev, tx) {
        log::debug(&format!("settings window failed: {e}"));
    }
}

/// Closes the Settings window if it is currently open.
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

/// Something it shows has changed elsewhere.
pub fn refresh() {
    if let Some(cell) = state(HWND(OPEN.get() as *mut _))
        && let Ok(mut w) = cell.try_borrow_mut()
    {
        w.redraw();
    }
}

/// The settings themselves mean something else now.
pub fn reread() {
    if let Some(cell) = state(HWND(OPEN.get() as *mut _))
        && let Ok(mut w) = cell.try_borrow_mut()
    {
        w.view.cfg = crate::config::load_or_default();
        w.retitle();
        w.redraw();
    }
}

fn create(dev: &RenderDevice, tx: crate::events::EventSender) -> Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            // The app icon (resource 1) on the title bar and taskbar button.
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default(),
            hIconSm: LoadImageW(Some(instance.into()), PCWSTR(1 as _), IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_DEFAULTCOLOR)
                .map(|h| HICON(h.0))
                .unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            &HSTRING::from(tr("Aurari Dock Settings")),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            START_W as i32,
            START_H as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let scale = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let work = cursor_work_area();
        let (ww, wh) = ((work.right - work.left).max(400), (work.bottom - work.top).max(300));
        let pw = ((START_W * scale).round() as i32).min(ww - 32).max(320);
        let ph = ((START_H * scale).round() as i32).min(wh - 32).max(240);
        let x = work.left + (ww - pw) / 2;
        let y = work.top + (wh - ph) / 2;
        let _ = SetWindowPos(hwnd, None, x, y, pw, ph, SWP_NOZORDER | SWP_NOACTIVATE);
        glass(hwnd);
        let win = Win::new(hwnd, dev.clone(), tx, scale)?;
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

/// Brings the window to the front. Windows may refuse focus to a process
/// the user isn't using, so it is also lifted in the z-order directly.
pub fn raise(h: HWND) {
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = SetWindowPos(h, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = SetForegroundWindow(h);
    }
}

/// The title bar and its title: Windows' own, so the Mica behind the window
/// runs up through it as in Windows' Settings.
const CAPTION: u32 = 0xFFFF_FFFF;
const CAPTION_TEXT: u32 = 0xFFFF_FFFF;

/// The window's colour where Windows shows no Mica (transparency off).
const SOLID: Rgba = Rgba(0x20, 0x20, 0x20, 0xFF);

/// Dark title bar and Windows 11's Mica behind the whole window.
pub fn glass(hwnd: HWND) {
    unsafe {
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const BOOL).cast(), size_of::<BOOL>() as u32);
        // Older Windows 11 builds ignore these and keep the dark title bar.
        for (attr, color) in [(DWMWA_CAPTION_COLOR, CAPTION), (DWMWA_TEXT_COLOR, CAPTION_TEXT)] {
            let _ = DwmSetWindowAttribute(hwnd, attr, (&color as *const u32).cast(), size_of::<u32>() as u32);
        }
        let kind = DWMSBT_MAINWINDOW;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &kind as *const _ as *const std::ffi::c_void, size_of_val(&kind) as u32);
        let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
    }
}

fn state(hwnd: HWND) -> Option<&'static std::cell::RefCell<Win>> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const std::cell::RefCell<Win>;
    // SAFETY: set from Box::into_raw in `create`, cleared in WM_NCDESTROY; only
    // this window's procedure (one UI thread) touches it, guarded by RefCell.
    unsafe { p.as_ref() }
}

pub(crate) fn cursor_work_area() -> RECT {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            return mi.rcWork;
        }
    }
    RECT { left: 0, top: 0, right: 1280, bottom: 720 }
}

pub(crate) fn window_work_area(hwnd: HWND) -> RECT {
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            return mi.rcWork;
        }
    }
    cursor_work_area()
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCDESTROY {
        let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut std::cell::RefCell<Win>;
        if !p.is_null() {
            let mut win = unsafe { Box::from_raw(p).into_inner() };
            win.finish_reveal();
            win.frames = None;
            let _ = win._target.SetRoot(None::<&windows::UI::Composition::Visual>);
            drop(win);
        }
        OPEN.with(|o| o.set(0));
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_CLOSE {
        if let Some(cell) = state(hwnd)
            && let Ok(mut w) = cell.try_borrow_mut()
        {
            #[cfg(feature = "design_lab")]
            w.lab.leave();
            w.finish_reveal();
            w.frames = None;
            let _ = w._target.SetRoot(None::<&windows::UI::Composition::Visual>);
        }
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return LRESULT(0);
    }
    if msg == WM_GETMINMAXINFO {
        let scale = (unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0).max(1.0);
        let work = window_work_area(hwnd);
        let max_min_w = (work.right - work.left - 16).max(320);
        let max_min_h = (work.bottom - work.top - 16).max(240);
        let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
        info.ptMinTrackSize.x = ((MIN_W * scale) as i32).min(max_min_w);
        info.ptMinTrackSize.y = ((MIN_H * scale) as i32).min(max_min_h);
        return LRESULT(0);
    }
    if let Some(cell) = state(hwnd)
        && let Ok(mut w) = cell.try_borrow_mut()
    {
        return w.handle(msg, wparam, lparam).unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) });
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

impl Win {
    fn new(hwnd: HWND, dev: RenderDevice, tx: crate::events::EventSender, scale: f32) -> Result<Win> {
        let c = &dev.compositor;
        let interop: ICompositorDesktopInterop = c.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
        let root = c.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        target.SetRoot(&root)?;
        let content = c.CreateSpriteVisual()?;
        root.Children()?.InsertAtTop(&content)?;
        let surface = dev.create_surface(1.0, 1.0)?;
        Ok(Win {
            hwnd,
            dev,
            tx,
            _target: target,
            root,
            content,
            surface,
            reveal_old: None,
            reveal_wave: None,
            reveal_gen: 0,
            last_click_dip: (START_W * 0.5, START_H * 0.5),
            text: TextCache::default(),
            view: {
                let cfg = crate::config::load_or_default();
                let city_input = cfg.widgets.place.clone();
                View {
                    pages: pages(),
                    page: 0,
                    cfg,
                    scroll: 0.0,
                    nav_scroll: 0.0,
                    drag: None,
                    scroll_drag: None,
                    provider: 0,
                    ptr: Pointer::default(),
                    size: (0.0, 0.0),
                    flip: None,
                    google_note: None,
                    gmail_note: None,
                    backup_note: None,
                    confirm_reset: false,
                    gallery_filter: GalleryFilter::All,
                    gallery_query: String::new(),
                    settings_query: String::new(),
                    city_input,
                    text_focus: TextFocus::None,
                    recording_hotkey: None,
                }
            },
            hits: Vec::new(),
            finger: None,
            tracking: false,
            scale,
            surface_px: (1.0, 1.0),
            glide: Glide::default(),
            frames: None,
            last_frame: None,
            #[cfg(feature = "design_lab")]
            lab: LabState::default(),
        })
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
                // Pick up edits made in the file or the island meanwhile.
                self.view.cfg = crate::config::load_or_default();
                self.redraw();
                return None;
            }
            WM_LBUTTONDOWN => {
                let at = self.dip(lparam);
                self.last_click_dip = at;
                #[cfg(feature = "design_lab")]
                if self.view.cfg.general.dev_mode && self.lab.active.is_some() && at.1 >= LAB_BAR_H {
                    let area = RectF { x: 0.0, y: LAB_BAR_H, w: self.view.size.0.max(160.0), h: (self.view.size.1 - LAB_BAR_H).max(160.0) };
                    let canvas = LabState::canvas_rect(area);
                    let action = self.lab.on_left_down(at.0, at.1, &self.view.cfg, canvas);
                    if action.reload_cfg {
                        self.view.cfg = crate::config::load_or_default();
                    }
                    if action.capture {
                        unsafe {
                            SetCapture(self.hwnd);
                        }
                    }
                    self.redraw();
                    return Some(LRESULT(0));
                }
                // A finger lost on the way never lifted: start afresh.
                self.finger = None;
                self.view.ptr = Pointer { at: Some(at), down: true };
                // A finger may be scrolling: its tap counts when it lifts.
                if touch::from_finger() && !matches!(self.hit_at(at), Some(Hit::Slider(..))) {
                    self.finger = Some((at, at.1, false));
                    unsafe {
                        SetCapture(self.hwnd);
                    }
                    self.redraw();
                } else {
                    self.on_down(at);
                }
            }
            #[cfg(feature = "design_lab")]
            WM_MBUTTONDOWN if self.view.cfg.general.dev_mode && self.lab.active == Some(LabTab::Canvas) => {
                let at = self.dip(lparam);
                if at.1 >= LAB_BAR_H {
                    self.lab.on_middle_down(at.0, at.1);
                    unsafe {
                        SetCapture(self.hwnd);
                    }
                    self.redraw();
                }
            }
            #[cfg(feature = "design_lab")]
            WM_MBUTTONUP if self.lab.active == Some(LabTab::Canvas) => {
                if self.lab.on_up() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    self.redraw();
                }
            }
            WM_MOUSEMOVE if self.finger.is_some() => {
                let (x, y) = self.dip(lparam);
                if let Some(((sx, sy), last, moved)) = self.finger.as_mut() {
                    *moved = *moved || touch::is_drag(x - *sx, y - *sy);
                    if *moved {
                        // The page follows the finger, and nothing stays pressed.
                        self.view.scroll -= y - *last;
                        *last = y;
                        self.view.ptr = Pointer::default();
                        self.redraw();
                    }
                }
            }
            WM_LBUTTONUP if self.finger.is_some() => {
                // Taken first: letting go of the mouse sends WM_CAPTURECHANGED
                // straight away, and that clears it.
                let finger = self.finger.take();
                unsafe {
                    let _ = ReleaseCapture();
                }
                self.view.ptr = Pointer::default();
                match finger {
                    Some((at, _, false)) => self.on_down(at),
                    _ => self.redraw(),
                }
            }
            // Taken away (Alt+Tab, a dialog): no button-up follows.
            WM_CAPTURECHANGED => {
                self.finger = None;
                self.view.scroll_drag = None;
                #[cfg(feature = "design_lab")]
                {
                    let _ = self.lab.on_up();
                }
                if self.view.drag.is_some() {
                    self.on_drag_end();
                }
            }
            WM_MOUSEMOVE if self.view.scroll_drag.is_some() => {
                let y = self.dip(lparam).1;
                if let Some((start_y, start_scroll, track_h, max_s)) = self.view.scroll_drag {
                    let delta = (y - start_y) / track_h.max(1.0) * max_s;
                    self.view.scroll = (start_scroll + delta).clamp(0.0, max_s);
                    self.glide.jump(self.view.scroll);
                    self.redraw();
                }
            }
            WM_LBUTTONUP if self.view.scroll_drag.is_some() => {
                self.view.scroll_drag = None;
                unsafe {
                    let _ = ReleaseCapture();
                }
                self.view.ptr.down = false;
                self.redraw();
            }
            WM_MOUSEMOVE if self.view.drag.is_some() => self.on_drag(self.dip(lparam).0),
            WM_LBUTTONUP if self.view.drag.is_some() => self.on_drag_end(),
            WM_MOUSEMOVE => {
                let at = self.dip(lparam);
                #[cfg(feature = "design_lab")]
                if self.lab.active.is_some() && self.lab.on_move(at.0, at.1, self.view.cfg.active_theme()) {
                    self.redraw();
                    return Some(LRESULT(0));
                }
                self.on_hover(at, wparam.0 & MK_LBUTTON != 0);
            }
            WM_LBUTTONUP => {
                #[cfg(feature = "design_lab")]
                if self.lab.on_up() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    self.redraw();
                }
                if self.view.ptr.down {
                    self.view.ptr.down = false;
                    self.redraw();
                }
            }
            WM_MOUSELEAVE => self.on_leave(),
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let over_sidebar = self.view.ptr.at.is_some_and(|(x, _)| x < SIDEBAR_W);
                #[cfg(feature = "design_lab")]
                if self.view.cfg.general.dev_mode && self.lab.active == Some(LabTab::Canvas) {
                    let area = RectF { x: 0.0, y: LAB_BAR_H, w: self.view.size.0.max(160.0), h: (self.view.size.1 - LAB_BAR_H).max(160.0) };
                    let canvas = LabState::canvas_rect(area);
                    let (mx, my) = self.view.ptr.at.unwrap_or((canvas.x + canvas.w * 0.5, canvas.y + canvas.h * 0.5));
                    if my >= LAB_BAR_H {
                        if mx >= canvas.x + canvas.w {
                            self.lab.on_inspector_wheel(delta);
                        } else {
                            self.lab.on_wheel(mx, my, delta);
                        }
                        self.redraw();
                        return Some(LRESULT(0));
                    }
                }
                if over_sidebar {
                    let step = nav_step(self.view.size.1);
                    let max_nav = (self.view.pages.len() as f32 * step - (self.view.size.1 - NAV_TOP - 16.0)).max(0.0);
                    self.view.nav_scroll = (self.view.nav_scroll - delta as f32 / 120.0 * step).clamp(0.0, max_nav);
                    self.redraw();
                } else {
                    let max_s = self.view.max_scroll();
                    if self.frames.is_none() {
                        self.glide.jump(self.view.scroll);
                    }
                    self.glide.wheel(delta, WHEEL_STEP, max_s);
                    self.start_frames();
                }
            }
            WM_APP_REVEAL_DONE => {
                if wparam.0 as u64 == self.reveal_gen {
                    self.finish_reveal();
                }
            }
            WM_APP_FRAME => {
                let now = Instant::now();
                let dt = self.last_frame.map_or(1.0 / 60.0, |t| now.duration_since(t).as_secs_f32());
                self.last_frame = Some(now);
                self.view.scroll = self.glide.step(dt);
                self.redraw();
                if self.glide.moving() {
                    if let Some(f) = &self.frames {
                        f.done();
                    }
                } else {
                    self.frames = None;
                    self.last_frame = None;
                }
            }
            WM_TIMER if wparam.0 == TIMER_SLIDE => {
                let done = self.view.flip.is_none_or(|(.., at)| at.elapsed() >= Duration::from_millis(widgets::SWITCH_MS));
                if done {
                    self.view.flip = None;
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), TIMER_SLIDE);
                    }
                }
                self.redraw();
            }
            WM_TIMER if wparam.0 == TIMER_CHECK => {
                if feeds::check() != Check::Checking {
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), TIMER_CHECK);
                    }
                }
                self.redraw();
            }
            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                #[cfg(feature = "design_lab")]
                if self.lab.active == Some(LabTab::Canvas) && self.view.text_focus == TextFocus::None {
                    if self.lab.is_typing() {
                        if vk == VK_ESCAPE.0 {
                            self.lab.unfocus();
                            self.redraw();
                            return Some(LRESULT(0));
                        }
                        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
                        if ctrl && vk == 0x56 {
                            let text = crate::clipboard::watch::read_text(self.hwnd).unwrap_or_default();
                            if self.lab.on_paste(&text, self.view.cfg.active_theme()) {
                                self.redraw();
                            }
                            return Some(LRESULT(0));
                        }
                    } else {
                        if vk == 0x20 {
                            // VK_SPACE: hold to pan the infinite canvas.
                            self.lab.space_down = true;
                            return Some(LRESULT(0));
                        }
                        if vk == 0x30 || vk == 0x60 {
                            // '0' or Numpad 0: fit all artboards.
                            let area = RectF { x: 0.0, y: LAB_BAR_H, w: self.view.size.0.max(160.0), h: (self.view.size.1 - LAB_BAR_H).max(160.0) };
                            self.lab.fit_all(LabState::canvas_rect(area));
                            self.redraw();
                            return Some(LRESULT(0));
                        }
                    }
                }
                if let Some(slot) = self.view.recording_hotkey {
                    if vk == VK_ESCAPE.0 {
                        self.view.recording_hotkey = None;
                        self.redraw();
                        return Some(LRESULT(0));
                    }
                    if vk == VK_BACK.0 || vk == VK_DELETE.0 {
                        let (table, key) = slot.table_key();
                        self.write(table, key, &toml_string("off"));
                        self.view.recording_hotkey = None;
                        self.redraw();
                        return Some(LRESULT(0));
                    }
                    if vk == VK_CONTROL.0 || vk == VK_MENU.0 || vk == VK_SHIFT.0 || vk == VK_LWIN.0 || vk == VK_RWIN.0 {
                        return Some(LRESULT(0));
                    }
                    let mut mods = 0u32;
                    unsafe {
                        if GetKeyState(VK_CONTROL.0 as i32) < 0 {
                            mods |= MOD_CONTROL.0;
                        }
                        if GetKeyState(VK_MENU.0 as i32) < 0 {
                            mods |= MOD_ALT.0;
                        }
                        if GetKeyState(VK_SHIFT.0 as i32) < 0 {
                            mods |= MOD_SHIFT.0;
                        }
                        if GetKeyState(VK_LWIN.0 as i32) < 0 || GetKeyState(VK_RWIN.0 as i32) < 0 {
                            mods |= MOD_WIN.0;
                        }
                    }
                    if let Some(hk) = crate::window::hotkeys::Hotkey::from_vk_mods(mods, vk) {
                        let (table, key) = slot.table_key();
                        self.write(table, key, &toml_string(&hk.to_config_str()));
                        self.view.recording_hotkey = None;
                        self.redraw();
                    }
                    return Some(LRESULT(0));
                }
                if vk == VK_ESCAPE.0 {
                    match self.view.text_focus {
                        TextFocus::GallerySearch if !self.view.gallery_query.is_empty() => {
                            self.view.gallery_query.clear();
                            self.view.scroll = 0.0;
                            self.redraw();
                        }
                        TextFocus::SettingsSearch if !self.view.settings_query.is_empty() => {
                            self.view.settings_query.clear();
                            self.view.scroll = 0.0;
                            self.redraw();
                        }
                        TextFocus::GallerySearch | TextFocus::SettingsSearch | TextFocus::WeatherCity => {
                            self.view.text_focus = TextFocus::None;
                            self.redraw();
                        }
                        TextFocus::None if !self.view.settings_query.is_empty() => {
                            self.view.settings_query.clear();
                            self.view.scroll = 0.0;
                            self.redraw();
                        }
                        TextFocus::None => unsafe {
                            let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                        },
                    }
                    return Some(LRESULT(0));
                }
                return None;
            }
            WM_CHAR => {
                let Some(ch) = char::from_u32(wparam.0 as u32) else { return None };
                #[cfg(feature = "design_lab")]
                if self.lab.active == Some(LabTab::Canvas) && self.lab.is_typing() {
                    let action = self.lab.on_char(ch, &self.view.cfg);
                    if action.reload_cfg {
                        self.view.cfg = crate::config::load_or_default();
                    }
                    self.redraw();
                    return Some(LRESULT(0));
                }
                match self.view.text_focus {
                    TextFocus::GallerySearch => {
                        if ch == '\u{08}' {
                            self.view.gallery_query.pop();
                            self.view.scroll = 0.0;
                        } else if ch == '\r' || ch == '\u{1b}' {
                            self.view.text_focus = TextFocus::None;
                        } else if !ch.is_control() && self.view.gallery_query.chars().count() < 40 {
                            self.view.gallery_query.push(ch);
                            self.view.scroll = 0.0;
                        }
                        self.redraw();
                        return Some(LRESULT(0));
                    }
                    TextFocus::SettingsSearch => {
                        if ch == '\u{08}' {
                            self.view.settings_query.pop();
                            self.view.scroll = 0.0;
                        } else if ch == '\r' || ch == '\u{1b}' {
                            self.view.text_focus = TextFocus::None;
                        } else if !ch.is_control() && self.view.settings_query.chars().count() < 40 {
                            self.view.settings_query.push(ch);
                            self.view.scroll = 0.0;
                        }
                        self.redraw();
                        return Some(LRESULT(0));
                    }
                    TextFocus::WeatherCity => {
                        if ch == '\u{08}' {
                            self.view.city_input.pop();
                        } else if ch == '\r' {
                            let val = self.view.city_input.trim().to_string();
                            self.write("widgets", "place", &toml_string(&val));
                            self.view.text_focus = TextFocus::None;
                        } else if ch == '\u{1b}' {
                            self.view.text_focus = TextFocus::None;
                        } else if !ch.is_control() && self.view.city_input.chars().count() < 60 {
                            self.view.city_input.push(ch);
                        }
                        self.redraw();
                        return Some(LRESULT(0));
                    }
                    TextFocus::None => return None,
                }
            }
            #[cfg(feature = "design_lab")]
            WM_KEYUP => {
                if (wparam.0 as u16) == 0x20 {
                    self.lab.space_down = false;
                }
                return None;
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

    /// The mouse moved: redraws only when it is over something else now.
    fn on_hover(&mut self, at: (f32, f32), down: bool) {
        if touch::from_finger() {
            return;
        }
        self.track_leave();
        let was = (under(&self.hits, self.view.ptr.at), self.view.ptr.down);
        self.view.ptr = Pointer { at: Some(at), down };
        if (under(&self.hits, self.view.ptr.at), down) != was {
            self.redraw();
        }
    }

    fn on_leave(&mut self) {
        self.tracking = false;
        let was = under(&self.hits, self.view.ptr.at);
        self.view.ptr = Pointer::default();
        if was.is_some() {
            self.redraw();
        }
    }

    /// Asks Windows for WM_MOUSELEAVE, once each time the mouse comes in.
    fn track_leave(&mut self) {
        if self.tracking {
            return;
        }
        let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
        self.tracking = unsafe { TrackMouseEvent(&mut t).is_ok() };
    }

    /// Matches the drawing surface to the client area and redraws.
    fn layout(&mut self) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
        }
        let (pw, ph) = ((r.right - r.left).max(1) as f32, (r.bottom - r.top).max(1) as f32);
        if (pw, ph) != self.surface_px {
            self.finish_reveal();
            if let Err(e) = self.resize(pw, ph) {
                log::debug(&format!("settings resize failed: {e}"));
                return;
            }
            self.surface_px = (pw, ph);
        }
        self.view.size = (pw / self.scale, ph / self.scale);
        self.redraw();
    }

    fn start_frames(&mut self) {
        if self.frames.is_none() {
            self.last_frame = Some(Instant::now());
            self.frames = Some(Frames::start(self.hwnd.0 as isize, WM_APP_FRAME));
        }
    }

    fn finish_reveal(&mut self) {
        let _ = self.content.SetClip(None::<&CompositionClip>);
        if let Ok(kids) = self.root.Children() {
            if let Some(wave_vis) = self.reveal_wave.take() {
                let _ = kids.Remove(&wave_vis);
            }
            if let Some((old_vis, _old_surf)) = self.reveal_old.take() {
                let _ = kids.Remove(&old_vis);
            }
        } else {
            self.reveal_wave = None;
            self.reveal_old = None;
        }
    }

    /// Applies a theme or visual style change with a 2-layer GPU-accelerated
    /// organic ("Venom" symbiote) clip reveal expanding from the last click point.
    fn apply_with_venom_reveal(&mut self, mutate: impl FnOnce(&mut Self)) {
        let (pw, ph) = self.surface_px;
        if !crate::ui::hover::animations_on() || pw < 4.0 || ph < 4.0 {
            mutate(self);
            return;
        }
        self.finish_reveal();
        let c = self.dev.compositor.clone();
        let Ok(new_surf) = self.dev.create_surface(pw, ph) else {
            mutate(self);
            return;
        };
        let Ok(new_brush) = c.CreateSurfaceBrushWithSurface(&new_surf) else {
            mutate(self);
            return;
        };
        let _ = new_brush.SetStretch(CompositionStretch::None);
        let _ = new_brush.SetHorizontalAlignmentRatio(0.0);
        let _ = new_brush.SetVerticalAlignmentRatio(0.0);
        let old_surf = std::mem::replace(&mut self.surface, new_surf);
        let _ = self.content.SetBrush(&new_brush);

        let Ok(old_vis) = c.CreateSpriteVisual() else {
            mutate(self);
            return;
        };
        let Ok(old_brush) = c.CreateSurfaceBrushWithSurface(&old_surf) else {
            mutate(self);
            return;
        };
        let _ = old_brush.SetStretch(CompositionStretch::None);
        let _ = old_brush.SetHorizontalAlignmentRatio(0.0);
        let _ = old_brush.SetVerticalAlignmentRatio(0.0);
        let _ = old_vis.SetBrush(&old_brush);
        let _ = old_vis.SetSize(Vector2 { x: pw, y: ph });
        if let Ok(kids) = self.root.Children() {
            let _ = kids.InsertAtBottom(&old_vis);
        }

        // Paint the new theme/style onto `self.content` while `old_vis` holds the previous frame underneath.
        mutate(self);
        let wave_accent = self.view.cfg.active_theme().accent;

        let cx = (self.last_click_dip.0 * self.scale).clamp(0.0, pw);
        let cy = (self.last_click_dip.1 * self.scale).clamp(0.0, ph);
        let max_r = [(0.0f32, 0.0f32), (pw, 0.0), (0.0, ph), (pw, ph)]
            .into_iter()
            .map(|(px, py)| (px - cx).hypot(py - cy))
            .fold(0.0f32, f32::max)
            * 2.15;

        let mut created_wave: Option<SpriteVisual> = None;
        let setup = (|| -> Result<()> {
            let blob = crate::render::shoulder::venom_blob_points(72);
            let path = crate::render::shoulder::composition_path(&self.dev.d2d_factory, &blob)?;

            let geo = c.CreatePathGeometryWithPath(&path)?;
            let clip = c.CreateGeometricClipWithGeometry(&geo)?;
            clip.SetCenterPoint(Vector2 { x: 0.0, y: 0.0 })?;
            clip.SetOffset(Vector2 { x: cx, y: cy })?;
            clip.SetScale(Vector2 { x: 0.01, y: 0.01 })?;
            clip.SetRotationAngleInDegrees(-24.0)?;
            self.content.SetClip(&clip)?;

            // Luminous leading-edge symbiote wave slightly ahead of the new theme reveal.
            let wave_vis = c.CreateSpriteVisual()?;
            let wave_col = windows::UI::Color { A: 0x90, R: wave_accent.0, G: wave_accent.1, B: wave_accent.2 };
            wave_vis.SetBrush(&c.CreateColorBrushWithColor(wave_col)?)?;
            wave_vis.SetSize(Vector2 { x: pw, y: ph })?;
            let wave_geo = c.CreatePathGeometryWithPath(&path)?;
            let wave_clip = c.CreateGeometricClipWithGeometry(&wave_geo)?;
            wave_clip.SetCenterPoint(Vector2 { x: 0.0, y: 0.0 })?;
            wave_clip.SetOffset(Vector2 { x: cx, y: cy })?;
            wave_clip.SetScale(Vector2 { x: 0.015, y: 0.015 })?;
            wave_clip.SetRotationAngleInDegrees(-28.0)?;
            wave_vis.SetClip(&wave_clip)?;
            self.root.Children()?.InsertBelow(&wave_vis, &self.content)?;
            created_wave = Some(wave_vis.clone());

            let ease = c.CreateCubicBezierEasingFunction(Vector2 { x: 0.42, y: 0.0 }, Vector2 { x: 0.16, y: 1.0 })?;
            let dur = TimeSpan { duration: 620 * 10_000 };

            let scale_anim = c.CreateVector2KeyFrameAnimation()?;
            scale_anim.InsertKeyFrame(0.0, Vector2 { x: 0.01, y: 0.01 })?;
            scale_anim.InsertKeyFrameWithEasingFunction(1.0, Vector2 { x: max_r, y: max_r }, &ease)?;
            scale_anim.SetDuration(dur)?;

            let rot_anim = c.CreateScalarKeyFrameAnimation()?;
            rot_anim.InsertKeyFrame(0.0, -24.0)?;
            rot_anim.InsertKeyFrameWithEasingFunction(1.0, 36.0, &ease)?;
            rot_anim.SetDuration(dur)?;

            let wscale_anim = c.CreateVector2KeyFrameAnimation()?;
            wscale_anim.InsertKeyFrame(0.0, Vector2 { x: 0.015, y: 0.015 })?;
            wscale_anim.InsertKeyFrameWithEasingFunction(1.0, Vector2 { x: max_r * 1.09, y: max_r * 1.09 }, &ease)?;
            wscale_anim.SetDuration(dur)?;

            let wrot_anim = c.CreateScalarKeyFrameAnimation()?;
            wrot_anim.InsertKeyFrame(0.0, -28.0)?;
            wrot_anim.InsertKeyFrameWithEasingFunction(1.0, 42.0, &ease)?;
            wrot_anim.SetDuration(dur)?;

            let wop_anim = c.CreateScalarKeyFrameAnimation()?;
            wop_anim.InsertKeyFrame(0.0, 0.95)?;
            wop_anim.InsertKeyFrame(0.65, 0.85)?;
            wop_anim.InsertKeyFrame(1.0, 0.0)?;
            wop_anim.SetDuration(dur)?;

            self.reveal_gen = self.reveal_gen.wrapping_add(1);
            let reveal_id = self.reveal_gen;
            let hwnd = self.hwnd.0 as isize;

            let batch = c.CreateScopedBatch(CompositionBatchTypes::Animation)?;
            clip.StartAnimation(&HSTRING::from("Scale"), &scale_anim)?;
            clip.StartAnimation(&HSTRING::from("RotationAngleInDegrees"), &rot_anim)?;
            wave_clip.StartAnimation(&HSTRING::from("Scale"), &wscale_anim)?;
            wave_clip.StartAnimation(&HSTRING::from("RotationAngleInDegrees"), &wrot_anim)?;
            wave_vis.StartAnimation(&HSTRING::from("Opacity"), &wop_anim)?;
            batch.End()?;
            batch.Completed(&TypedEventHandler::new(move |_, _| {
                unsafe {
                    let _ = PostMessageW(Some(HWND(hwnd as _)), WM_APP_REVEAL_DONE, WPARAM(reveal_id as usize), LPARAM(0));
                }
                Ok(())
            }))?;
            Ok(())
        })();

        if setup.is_ok() {
            self.reveal_old = Some((old_vis, old_surf));
            self.reveal_wave = created_wave;
        } else {
            let _ = self.content.SetClip(None::<&CompositionClip>);
            if let Ok(kids) = self.root.Children() {
                if let Some(wv) = created_wave {
                    let _ = kids.Remove(&wv);
                }
                let _ = kids.Remove(&old_vis);
            }
        }
    }

    fn resize(&mut self, pw: f32, ph: f32) -> Result<()> {
        self.surface = self.dev.create_surface(pw, ph)?;
        let brush = self.dev.compositor.CreateSurfaceBrushWithSurface(&self.surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        self.content.SetBrush(&brush)?;
        self.content.SetSize(Vector2 { x: pw, y: ph })
    }

    /// Slides the switch for `table`.`key` over to `on`.
    fn start_slide(&mut self, table: &'static str, key: &'static str, on: bool) {
        self.view.flip = Some((table, key, on, Instant::now()));
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_SLIDE, SLIDE_FRAME_MS, None);
        }
    }

    fn redraw(&mut self) {
        if self.view.size.0 < 1.0 || self.view.size.1 < 1.0 {
            return;
        }
        let active_t = self.view.cfg.active_theme().clone();
        let accent = active_t.accent;
        let theme = Theme { text: WHITE, subtext: faint(0x9E), accent: Rgba(accent.0, accent.1, accent.2, 0xFF), ..Theme::default() };
        let mut hits = Vec::new();
        let surface = self.surface.clone();
        let dwrite = self.dev.dwrite.clone();
        self.view.clamp_scroll();
        let blur = crate::render::transparency_enabled();
        let view = &self.view;
        #[cfg(feature = "design_lab")]
        let lab = &mut self.lab;
        let res = draw_on(&surface, &dwrite, &self.text, &theme, self.scale, |p| {
            let (w, h) = view.size;
            if !blur {
                p.round_rect(RectF { x: 0.0, y: 0.0, w, h }, 0.0, SOLID);
            }
            // Atmosphere wash so switching themes/styles visibly transforms the Settings window.
            let tint_a = if active_t.tint.is_light() {
                0x20
            } else if blur {
                0x66
            } else {
                0xE8
            };
            p.round_rect(RectF { x: 0.0, y: 0.0, w, h }, 0.0, active_t.tint.with_alpha(tint_a));
            p.glow(w * 0.86, 0.0, w.max(h) * 0.65, accent.with_alpha(0x28));
            #[cfg(feature = "design_lab")]
            {
                let dev_mode = view.cfg.general.dev_mode;
                if !dev_mode && lab.active.is_some() {
                    lab.leave();
                }
                if dev_mode {
                    draw_top_tabs(p, w, lab.active, &view.ptr, &mut hits);
                }
                if dev_mode && lab.active.is_some() {
                    let area = RectF { x: 0.0, y: LAB_BAR_H, w: w.max(160.0), h: (h - LAB_BAR_H).max(160.0) };
                    lab.draw(p, area, &view.cfg);
                } else if dev_mode {
                    let prev = p.push_transform(windows::Foundation::Numerics::Matrix3x2::translation(0.0, LAB_BAR_H));
                    let mut inner_hits = Vec::new();
                    view.draw_sidebar(p, (h - LAB_BAR_H).max(0.0), &mut inner_hits);
                    view.draw_page(p, RectF { x: SIDEBAR_W, y: 0.0, w: w - SIDEBAR_W, h: (h - LAB_BAR_H).max(0.0) }, &mut inner_hits);
                    p.pop_transform(prev);
                    for (r, hit) in inner_hits {
                        hits.push((RectF { y: r.y + LAB_BAR_H, ..r }, hit));
                    }
                } else {
                    view.draw(p, !blur, &mut hits);
                }
            }
            #[cfg(not(feature = "design_lab"))]
            view.draw(p, !blur, &mut hits);
        });
        if let Err(e) = res {
            log::debug(&format!("settings draw failed: {e}"));
        }
        self.hits = hits;
    }

    /// What is under (`x`, `y`): the topmost hit.
    fn hit_at(&self, (x, y): (f32, f32)) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h).map(|(_, h)| h.clone())
    }

    fn on_down(&mut self, (x, y): (f32, f32)) {
        let Some(hit) = self.hit_at((x, y)) else {
            if self.view.text_focus != TextFocus::None {
                self.view.text_focus = TextFocus::None;
                self.redraw();
            }
            return;
        };
        if !matches!(
            hit,
            Hit::Gallery(GalleryHit::FocusSearch) | Hit::FocusSettingsSearch | Hit::FocusCity
        ) {
            self.view.text_focus = TextFocus::None;
        }
        if !matches!(hit, Hit::Int(IntHit::RestoreDefaults)) {
            self.view.confirm_reset = false;
        }
        if !matches!(hit, Hit::Int(IntHit::RecordHotkey(_))) {
            self.view.recording_hotkey = None;
        }
        match hit {
            #[cfg(feature = "design_lab")]
            Hit::TabGeneral => {
                self.lab.leave();
            }
            #[cfg(feature = "design_lab")]
            Hit::Lab(tab) => {
                self.view.settings_query.clear();
                self.lab.enter(tab);
            }
            Hit::Nav(i) => {
                #[cfg(feature = "design_lab")]
                self.lab.leave();
                self.view.page = i;
                self.view.settings_query.clear();
                self.view.scroll = 0.0;
                self.glide.jump(0.0);
                self.frames = None;
                self.last_frame = None;
            }
            Hit::JumpPage(i) => {
                #[cfg(feature = "design_lab")]
                self.lab.leave();
                self.view.page = i;
                self.view.settings_query.clear();
                self.view.scroll = 0.0;
                self.glide.jump(0.0);
                self.frames = None;
                self.last_frame = None;
            }
            Hit::FocusSettingsSearch => {
                self.view.text_focus = TextFocus::SettingsSearch;
            }
            Hit::ClearSettingsSearch => {
                self.view.settings_query.clear();
                self.view.scroll = 0.0;
                self.view.text_focus = TextFocus::SettingsSearch;
            }
            Hit::FocusCity => {
                self.view.text_focus = TextFocus::WeatherCity;
            }
            Hit::SaveCity => {
                let val = self.view.city_input.trim().to_string();
                self.write("widgets", "place", &toml_string(&val));
            }
            Hit::ClearCity => {
                self.view.city_input.clear();
                self.write("widgets", "place", &toml_string(""));
            }
            Hit::Scrollbar(track, thumb_h, max_s) => {
                let travel = (track.h - thumb_h).max(1.0);
                let frac = ((y - track.y - thumb_h / 2.0) / travel).clamp(0.0, 1.0);
                self.view.scroll = frac * max_s;
                self.glide.jump(self.view.scroll);
                self.view.scroll_drag = Some((y, self.view.scroll, travel, max_s));
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.redraw();
                return;
            }
            Hit::Toggle(t, k, on) => {
                self.start_slide(t, k, on);
                self.write(t, k, &on.to_string());
            }
            Hit::Choice(t, k, v) => self.write(t, k, &toml_string(v)),
            Hit::Panel(name, on) => {
                let list = toggle_panel(&self.view.cfg.panels, name, on);
                if list.is_empty() {
                    // At least one tab stays.
                    self.redraw();
                    return;
                }
                self.start_slide("panels", name, on);
                self.write_all("", &[("panels", &toml_array(&list)), ("panels_version", &config::PANELS_VERSION.to_string())]);
            }
            Hit::Gallery(gh) => match gh {
                GalleryHit::FocusSearch => {
                    self.view.text_focus = TextFocus::GallerySearch;
                }
                GalleryHit::ClearSearch => {
                    self.view.gallery_query.clear();
                    self.view.scroll = 0.0;
                    self.view.text_focus = TextFocus::GallerySearch;
                }
                GalleryHit::SetProfile(mode) => {
                    let v = match mode {
                        crate::config::ProfileMode::Normal => "normal",
                        crate::config::ProfileMode::Work => "work",
                        crate::config::ProfileMode::Gamer => "gamer",
                    };
                    self.write("profiles", "active", &toml_string(v));
                }
                GalleryHit::ApplyPreset(slots) => {
                    let (table, field) = match self.view.cfg.profiles.active {
                        crate::config::ProfileMode::Normal => ("taskbar", "slots"),
                        crate::config::ProfileMode::Work => ("profiles", "work_slots"),
                        crate::config::ProfileMode::Gamer => ("profiles", "gamer_slots"),
                    };
                    let list: Vec<String> = slots.iter().map(|s| (*s).to_string()).collect();
                    self.write(table, field, &toml_array(&list));
                }
                GalleryHit::Filter(f) => {
                    self.view.gallery_filter = f;
                    self.view.scroll = 0.0;
                }
                GalleryHit::Toggle(key, on) => {
                    let (table, field, current) = match self.view.cfg.profiles.active {
                        crate::config::ProfileMode::Normal => ("taskbar", "slots", &self.view.cfg.taskbar.slots),
                        crate::config::ProfileMode::Work => ("profiles", "work_slots", &self.view.cfg.profiles.work_slots),
                        crate::config::ProfileMode::Gamer => ("profiles", "gamer_slots", &self.view.cfg.profiles.gamer_slots),
                    };
                    let gid = gallery::GROUPS
                        .iter()
                        .find(|g| g.variants.iter().any(|v| v.key == key))
                        .map_or(key, |g| g.id);
                    let list = gallery::toggle_group(current, gid, key, on);
                    self.write(table, field, &toml_array(&list));
                }
                GalleryHit::SelectVariant(group_id, key) => {
                    let (table, field, current) = match self.view.cfg.profiles.active {
                        crate::config::ProfileMode::Normal => ("taskbar", "slots", &self.view.cfg.taskbar.slots),
                        crate::config::ProfileMode::Work => ("profiles", "work_slots", &self.view.cfg.profiles.work_slots),
                        crate::config::ProfileMode::Gamer => ("profiles", "gamer_slots", &self.view.cfg.profiles.gamer_slots),
                    };
                    let list = gallery::swap_group_variant(current, group_id, key);
                    self.write(table, field, &toml_array(&list));
                }
                GalleryHit::JumpPage(title) => {
                    if let Some(idx) = self.view.pages.iter().position(|p| p.title == title) {
                        self.view.page = idx;
                        self.view.scroll = 0.0;
                        self.glide.jump(0.0);
                        self.frames = None;
                        self.last_frame = None;
                    }
                }
            },
            Hit::Style(s) => {
                self.apply_with_venom_reveal(|w| {
                    crate::config::style::set_current(s);
                    let sig = s.signature_theme();
                    if let Err(e) = super::edit::save_keys("", &[("style", &toml_string(s.code())), ("theme", &toml_string(sig))]) {
                        log::debug(&format!("save style failed: {e}"));
                    }
                    w.view.cfg = crate::config::load_or_default();
                    w.redraw();
                });
            }
            Hit::Theme(name) => {
                self.apply_with_venom_reveal(|w| w.write("", "theme", &toml_string(&name)));
            }
            Hit::Language(code) => self.write("general", "language", &toml_string(code)),
            Hit::Unmute(app) => {
                let list: Vec<String> = self.view.cfg.notifications.muted_apps.iter().filter(|a| **a != app).cloned().collect();
                self.write("notifications", "muted_apps", &toml_array(&list));
            }
            Hit::Unskip(app) => {
                let list: Vec<String> = self.view.cfg.clipboard.skip_apps.iter().filter(|a| **a != app).cloned().collect();
                self.write("clipboard", "skip_apps", &toml_array(&list));
            }
            Hit::OpenData => shell_open(&config::data_dir().to_string_lossy()),
            Hit::OpenConfig => shell_open(&config::config_path().to_string_lossy()),
            Hit::Project => shell_open(crate::update::PAGE),
            Hit::Support => shell_open(crate::update::SPONSOR),
            Hit::CheckUpdate => crate::update::check_now(),
            Hit::InstallUpdate => crate::update::ask_install(),
            Hit::Slider(i, track) => {
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.view.drag = Some((i, track, 0.0));
                self.on_drag(x);
                return;
            }
            Hit::Cal(h) => self.on_calendar(h),
            Hit::Apps(h) => self.on_apps(h),
            Hit::Int(h) => self.on_integration(h),
        }
        self.redraw();
    }

    fn on_integration(&mut self, h: IntHit) {
        match h {
            IntHit::GoogleOpenConsole => shell_open(integrations::GOOGLE_CLOUD_CREDENTIALS_URL),
            IntHit::GoogleImportJson => {
                if let Some(path) = integrations::pick_json_file(self.hwnd) {
                    match crate::services::google_calendar::save_client_from_file(&path) {
                        Ok(()) => {
                            if !crate::services::google_calendar::is_connected() {
                                self.view.google_note = Some(tr("JSON imported — opening browser for Google sign-in…").into());
                                crate::services::google_calendar::begin_oauth_default();
                            } else {
                                self.view.google_note = Some(tr("Client JSON updated (DPAPI).").into());
                            }
                        }
                        Err(e) => self.view.google_note = Some(e),
                    }
                }
            }
            IntHit::GooglePasteClient => {
                let text = crate::clipboard::watch::read_text(self.hwnd).unwrap_or_default();
                let files = crate::clipboard::watch::read_files(self.hwnd).unwrap_or_default();
                self.view.google_note = match crate::services::google_calendar::save_client_from_clipboard(&text, &files) {
                    Ok(()) => {
                        if !crate::services::google_calendar::is_connected() {
                            crate::services::google_calendar::begin_oauth_default();
                            Some(tr("JSON saved (DPAPI) — opening browser for Google sign-in…").into())
                        } else {
                            Some(tr("Client credentials saved (DPAPI).").into())
                        }
                    }
                    Err(e) => Some(e),
                };
            }
            IntHit::GoogleConnect => {
                self.view.google_note = Some(tr("Opening browser for Google Calendar sign-in…").into());
                crate::services::google_calendar::begin_oauth_default();
            }
            IntHit::GoogleSync => {
                self.view.google_note = Some(tr("Syncing Google Calendar…").into());
                crate::services::google_calendar::sync_now();
            }
            IntHit::GoogleDisconnect => {
                crate::services::google_calendar::disconnect_default();
                self.view.google_note = Some(tr("Disconnected from Google Calendar.").into());
            }
            IntHit::GmailOpenAppPasswords => shell_open(integrations::GOOGLE_APP_PASSWORDS_URL),
            IntHit::GmailPasteImap => {
                let text = crate::clipboard::watch::read_text(self.hwnd).unwrap_or_default();
                self.view.gmail_note = match crate::services::gmail::save_imap_from_paste(&text) {
                    Ok(addr) => Some(trf("Saved {} securely — checking inbox…", &[&addr])),
                    Err(e) => Some(e),
                };
            }
            IntHit::GmailRefresh => {
                self.view.gmail_note = Some(tr("Checking Gmail inbox…").into());
                crate::services::gmail::sync_now();
            }
            IntHit::GmailDisconnect => {
                crate::services::gmail::disconnect_default();
                self.view.gmail_note = Some(tr("Reverted to Windows notifications mode.").into());
            }
            IntHit::OpenWelcome => self.tx.send(crate::events::AppEvent::OpenWelcome),
            IntHit::OpenWhatsNew => self.tx.send(crate::events::AppEvent::OpenWhatsNew),
            IntHit::OpenLicenses => {
                if let Some(path) = integrations::licenses_path() {
                    shell_open(&path.to_string_lossy());
                } else {
                    shell_open(&config::data_dir().to_string_lossy());
                }
            }
            IntHit::OpenNotifSettings => shell_open("ms-settings:notifications"),
            IntHit::RecordHotkey(slot) => {
                self.view.recording_hotkey = if self.view.recording_hotkey == Some(slot) { None } else { Some(slot) };
            }
            IntHit::ClearHotkey(slot) => {
                let (table, key) = slot.table_key();
                self.write(table, key, &toml_string("off"));
                self.view.recording_hotkey = None;
            }
            IntHit::ExportBackup => {
                if let Some(dest) = integrations::pick_toml_save(self.hwnd) {
                    let src = config::config_path();
                    self.view.backup_note = match std::fs::copy(&src, &dest) {
                        Ok(_) => Some(tr("Settings exported successfully.").into()),
                        Err(e) => Some(trf("Export failed: {}", &[&e])),
                    };
                }
            }
            IntHit::ImportBackup => {
                if let Some(src) = integrations::pick_toml_open(self.hwnd) {
                    match std::fs::read_to_string(&src) {
                        Ok(text) => match config::parse(&text) {
                            Ok(parsed) => {
                                let dest = config::config_path();
                                match std::fs::write(&dest, &text) {
                                    Ok(()) => {
                                        self.view.cfg = parsed;
                                        self.view.city_input = self.view.cfg.widgets.place.clone();
                                        self.view.backup_note = Some(tr("Settings imported successfully.").into());
                                    }
                                    Err(e) => self.view.backup_note = Some(trf("Import failed: {}", &[&e])),
                                }
                            }
                            Err(e) => self.view.backup_note = Some(trf("Invalid backup file: {}", &[&e.message])),
                        },
                        Err(e) => self.view.backup_note = Some(trf("Import failed: {}", &[&e])),
                    }
                }
            }
            IntHit::RestoreDefaults => {
                if !self.view.confirm_reset {
                    self.view.confirm_reset = true;
                } else {
                    self.view.confirm_reset = false;
                    let path = config::config_path();
                    let bak = path.with_extension("toml.bak");
                    let _ = std::fs::copy(&path, &bak);
                    match std::fs::write(&path, "") {
                        Ok(()) => {
                            self.view.cfg = Config::default();
                            self.view.city_input.clear();
                            self.view.backup_note = Some(tr("Defaults restored (backup saved as config.toml.bak).").into());
                        }
                        Err(e) => self.view.backup_note = Some(trf("Reset failed: {}", &[&e])),
                    }
                }
            }
        }
    }

    fn on_apps(&mut self, h: AppsHit) {
        match h {
            AppsHit::Player(id) => self.write("music", "player", &toml_string(&id)),
        }
    }

    fn on_calendar(&mut self, h: CalHit) {
        match h {
            CalHit::Provider(i) => self.view.provider = i,
            CalHit::Open(i) => shell_open(PROVIDERS[i.min(PROVIDERS.len() - 1)].page),
            CalHit::Paste => {
                // Only on a press: the clipboard is read once and not kept.
                let text = crate::clipboard::watch::read_text(self.hwnd).unwrap_or_default();
                feeds::add(&text);
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_CHECK, CHECK_MS, None);
                }
            }
            CalHit::Remove(i) => feeds::remove(i),
        }
    }

    fn on_drag(&mut self, x: f32) {
        let Some((i, track, _)) = self.view.drag else { return };
        let Some((_, _, min, max, step)) = self.view.slider_of(i) else { return };
        let v = slider_value((x - track.x) / track.w, min, max, step);
        self.view.drag = Some((i, track, v));
        self.redraw();
    }

    fn on_drag_end(&mut self) {
        // Taken before letting go, which runs WM_CAPTURECHANGED at once.
        let drag = self.view.drag.take();
        unsafe {
            let _ = ReleaseCapture();
        }
        // A finger leaves nothing under it to light up.
        self.view.ptr = if touch::from_finger() { Pointer::default() } else { Pointer { down: false, ..self.view.ptr } };
        let Some((i, _, v)) = drag else { return };
        if let Some((t, k, _, _, step)) = self.view.slider_of(i) {
            self.write(t, k, &slider_toml(v, step));
        }
        self.redraw();
    }

    /// Sets one key in config.toml (the island reloads it by itself).
    fn write(&mut self, table: &str, key: &str, value: &str) {
        self.write_all(table, &[(key, value)]);
    }

    /// The title bar, in the current language.
    fn retitle(&self) {
        unsafe {
            let _ = SetWindowTextW(self.hwnd, &HSTRING::from(tr("Aurari Dock Settings")));
        }
    }

    fn write_all(&mut self, table: &str, keys: &[(&str, &str)]) {
        match super::edit::save_keys(table, keys) {
            Ok(c) => {
                // The words change at once; the island follows when it reads the file.
                if crate::i18n::apply(&c.general.language) {
                    self.retitle();
                }
                self.view.cfg = c;
            }
            Err(e) => log::debug(&format!("settings: {e}")),
        }
    }
}

impl View {
    /// The whole window; `backdrop` when Windows paints no glass behind it.
    #[cfg_attr(feature = "design_lab", allow(dead_code))]
    fn draw(&self, p: &mut Painter, backdrop: bool, hits: &mut Vec<(RectF, Hit)>) {
        let (w, h) = self.size;
        if backdrop {
            p.round_rect(RectF { x: 0.0, y: 0.0, w, h }, 0.0, SOLID);
        }
        self.draw_sidebar(p, h, hits);
        self.draw_page(p, RectF { x: SIDEBAR_W, y: 0.0, w: w - SIDEBAR_W, h }, hits);
    }

    fn draw_sidebar(&self, p: &mut Painter, h: f32, hits: &mut Vec<(RectF, Hit)>) {
        draw_brand(p);
        // Sidebar Settings Search Bar
        let sb = RectF { x: 12.0, y: SIDE_SEARCH_Y, w: SIDEBAR_W - 24.0, h: SIDE_SEARCH_H };
        let focused = self.text_focus == TextFocus::SettingsSearch;
        p.round_rect(sb, R_CONTROL, faint(if focused { 0x1E } else { 0x10 }));
        p.round_rect_stroke(sb, R_CONTROL, if focused { 1.25 } else { 1.0 }, if focused { p.theme.accent } else { faint(0x1E) });
        p.icon('\u{E721}', RectF { x: sb.x + 8.0, y: sb.y, w: 18.0, h: sb.h }, 12.0, faint(0xAA));
        let q_text = if self.settings_query.is_empty() { tr("Search settings…") } else { &self.settings_query };
        let q_st = TextStyle { size: 12.0, color: if self.settings_query.is_empty() { faint(0x7E) } else { WHITE }, ellipsis: true, ..TextStyle::default() };
        let clear_room = if self.settings_query.is_empty() { 8.0 } else { 24.0 };
        p.text(q_text, RectF { x: sb.x + 28.0, y: sb.y, w: (sb.w - 28.0 - clear_room).max(20.0), h: sb.h }, &q_st);
        hits.push((sb, Hit::FocusSettingsSearch));
        if !self.settings_query.is_empty() {
            let cb = RectF { x: sb.x + sb.w - 24.0, y: sb.y + 3.0, w: 22.0, h: 24.0 };
            p.icon('\u{E711}', cb, 9.5, faint(0xB8));
            hits.push((cb, Hit::ClearSettingsSearch));
        }

        let step = nav_step(h);
        let nav_h = (step - 4.0).clamp(28.0, NAV_H);
        let view_h = (h - NAV_TOP - 8.0).max(0.0);
        let total_h = self.pages.len() as f32 * step;
        let max_scroll = (total_h - view_h).max(0.0);
        let scroll = self.view_nav_scroll(max_scroll);
        let clip = RectF { x: 0.0, y: NAV_TOP, w: SIDEBAR_W, h: view_h };
        p.push_clip(clip);
        let searching = !self.settings_query.trim().is_empty();
        for (i, page) in self.pages.iter().enumerate() {
            let r = RectF { x: NAV_X, y: NAV_TOP + i as f32 * step - scroll, w: SIDEBAR_W - 2.0 * NAV_X, h: nav_h };
            if r.y + r.h > clip.y && r.y < clip.y + clip.h {
                self.draw_nav(p, r, page, !searching && i == self.page);
                hits.push((r, Hit::Nav(i)));
            }
        }
        p.pop_clip();
        // Upstream Rover1218 sponsor button removed in Aurari Dock fork.
    }

    fn view_nav_scroll(&self, max_scroll: f32) -> f32 {
        self.nav_scroll.clamp(0.0, max_scroll)
    }

    /// One page in the sidebar: its icon in its colour and its name, on a
    /// lighter layer with the accent's bar beside it when chosen.
    fn draw_nav(&self, p: &mut Painter, r: RectF, page: &Page, on: bool) {
        nav_item(p, r, self.ptr.look(r), on, page.colour, page.glyph, tr(page.title));
    }

    fn row_height(&self, r: &Row) -> f32 {
        row_height(r, self.content_w(), &self.cfg, self.gallery_filter, &self.gallery_query)
    }

    /// How wide the page's cards are.
    fn content_w(&self) -> f32 {
        (self.size.0 - SIDEBAR_W - 2.0 * PAD).min(CONTENT_MAX_W)
    }

    /// The preview's height and the gap under it, on the page that has one
    /// (the one with the themes).
    fn preview_room(page: &Page) -> f32 {
        if page.rows.iter().any(|r| matches!(r.control, Control::Themes)) { PREVIEW_H + CARD_GAP } else { 0.0 }
    }

    /// How tall each row of the page is.
    fn row_heights(&self) -> Vec<f32> {
        self.pages[self.page].rows.iter().map(|r| self.row_height(r)).collect()
    }

    /// Matching `(page_idx, row_idx)` pairs for the sidebar search query.
    fn search_matches(&self) -> Vec<(usize, usize)> {
        let q = self.settings_query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (pi, page) in self.pages.iter().enumerate() {
            let page_hit = tr(page.title).to_lowercase().contains(&q) || page.title.to_lowercase().contains(&q);
            for (ri, r) in page.rows.iter().enumerate() {
                if page_hit
                    || tr(r.label).to_lowercase().contains(&q)
                    || tr(r.desc).to_lowercase().contains(&q)
                    || r.label.to_lowercase().contains(&q)
                {
                    out.push((pi, ri));
                }
            }
        }
        out
    }

    /// Maximum scroll distance for the current page (or search results).
    fn max_scroll(&self) -> f32 {
        let view_h = self.size.1 - TOP;
        if !self.settings_query.trim().is_empty() {
            let count = self.search_matches().len();
            let total = count as f32 * (ROW_DESC_H + 8.0);
            return (total - view_h + BOTTOM_ROOM).max(0.0);
        }
        let page = &self.pages[self.page];
        let (_, rows) = stack(&self.row_heights(), &cards(&page.rows));
        let total = Self::preview_room(page) + rows;
        (total - view_h + BOTTOM_ROOM).max(0.0)
    }

    fn draw_scrollbar(&self, p: &mut Painter, area: RectF, hits: &mut Vec<(RectF, Hit)>) {
        let max_s = self.max_scroll();
        if max_s <= 0.5 {
            return;
        }
        let view_h = area.h - TOP - 12.0;
        if view_h < 24.0 {
            return;
        }
        let content_h = view_h + max_s;
        let max_thumb = (view_h * 0.7).max(16.0);
        let min_thumb = 32.0_f32.min(max_thumb);
        let thumb_h = ((view_h / content_h) * view_h).clamp(min_thumb, max_thumb);
        let travel = (view_h - thumb_h).max(1.0);
        let frac = (self.scroll / max_s).clamp(0.0, 1.0);
        let track = RectF { x: area.x + area.w - 13.0, y: TOP + 6.0, w: 12.0, h: view_h };
        let active = self.scroll_drag.is_some() || self.ptr.look(track) != Look::Idle;
        let bar_w = if active { 7.0 } else { 5.0 };
        let bx = track.x + (track.w - bar_w) / 2.0;
        let thumb = RectF { x: bx, y: track.y + frac * travel, w: bar_w, h: thumb_h };
        if active {
            p.round_rect(RectF { x: bx, y: track.y, w: bar_w, h: view_h }, bar_w / 2.0, faint(0x10));
        }
        p.round_rect(thumb, bar_w / 2.0, faint(if active { 0x68 } else { 0x3A }));
        hits.push((track, Hit::Scrollbar(track, thumb_h, max_s)));
    }

    fn draw_search_results(&self, p: &mut Painter, area: RectF, hits: &mut Vec<(RectF, Hit)>) {
        let (x, w) = (area.x + PAD, self.content_w());
        let matches = self.search_matches();
        let title_st = TextStyle { size: 28.0, weight: 600, color: WHITE, ..TextStyle::default() };
        p.text(tr("Search results"), RectF { x, y: TITLE_Y, w, h: 38.0 }, &title_st);
        let sub_text = trf("{} matching settings", &[&matches.len()]);
        let sub_st = TextStyle { size: 13.0, color: faint(0xA8), ..TextStyle::default() };
        p.text(&sub_text, RectF { x, y: SUBTITLE_Y, w, h: 20.0 }, &sub_st);

        let view = RectF { x: area.x, y: TOP, w: area.w, h: area.h - TOP };
        if self.scroll > 0.0 {
            widgets::hairline(p, area.x, TOP - 1.0, area.w);
        }
        p.push_clip(view);
        if matches.is_empty() {
            let st = TextStyle { size: 13.5, color: faint(0x90), align: Align::Center, ..TextStyle::default() };
            p.text(tr("No matching settings found."), RectF { x, y: TOP + 30.0, w, h: 40.0 }, &st);
        } else {
            let mut y = TOP - self.scroll;
            let row_h = ROW_DESC_H;
            let shows = |r: RectF| r.y + r.h > view.y && r.y < view.y + view.h;
            for (pi, ri) in matches {
                let r = RectF { x, y, w, h: row_h };
                if shows(r) {
                    let page = &self.pages[pi];
                    let row = &page.rows[ri];
                    widgets::card(p, r);
                    let jump_lbl = format!("{} ›", tr(page.title));
                    let jst = TextStyle { size: 11.0, weight: 600, color: p.theme.accent, align: Align::Center, ..TextStyle::default() };
                    let jw = (p.text_width(&jump_lbl, &jst).ceil() + 16.0).min(150.0);
                    let jump_r = RectF { x: r.x + r.w - INSET - jw, y: r.y + (r.h - 24.0) / 2.0, w: jw, h: 24.0 };
                    p.round_rect(jump_r, 12.0, Rgba(p.theme.accent.0, p.theme.accent.1, p.theme.accent.2, 0x22));
                    p.round_rect_stroke(jump_r, 12.0, 0.9, p.theme.accent);
                    p.text(&jump_lbl, jump_r, &jst);

                    let lbl_w = (r.w - 2.0 * INSET - jw - 14.0).max(40.0);
                    let lt = TextStyle { size: 14.0, color: WHITE, ellipsis: true, ..TextStyle::default() };
                    p.text(tr(row.label), RectF { x: r.x + INSET, y: r.y + 12.0, w: lbl_w, h: 20.0 }, &lt);
                    if !row.desc.is_empty() {
                        let dt = TextStyle { size: 12.0, color: faint(0xA4), ellipsis: true, ..TextStyle::default() };
                        p.text(tr(row.desc), RectF { x: r.x + INSET, y: r.y + 33.0, w: lbl_w, h: 18.0 }, &dt);
                    }
                    match &row.control {
                        Control::Toggle { table, key, get } => {
                            let on = get(&self.cfg);
                            hits.push((r, Hit::Toggle(table, key, !on)));
                            hits.push((jump_r, Hit::JumpPage(pi)));
                        }
                        _ => {
                            hits.push((r, Hit::JumpPage(pi)));
                        }
                    }
                }
                y += row_h + 8.0;
            }
        }
        p.pop_clip();
        self.draw_scrollbar(p, area, hits);
    }

    /// Keeps the page's scroll within its content.
    fn clamp_scroll(&mut self) {
        let max_s = self.max_scroll();
        self.scroll = self.scroll.clamp(0.0, max_s);
        let step = nav_step(self.size.1);
        let max_nav = (self.pages.len() as f32 * step - (self.size.1 - NAV_TOP - 8.0)).max(0.0);
        self.nav_scroll = self.nav_scroll.clamp(0.0, max_nav);
    }

    fn draw_page(&self, p: &mut Painter, area: RectF, hits: &mut Vec<(RectF, Hit)>) {
        if !self.settings_query.trim().is_empty() {
            self.draw_search_results(p, area, hits);
            return;
        }
        let page = &self.pages[self.page];
        let (x, w) = (area.x + PAD, self.content_w());
        draw_head(p, page, x, w);
        let view = RectF { x: area.x, y: TOP, w: area.w, h: area.h - TOP };
        if self.scroll > 0.0 {
            // A fine line where the cards slide under the title.
            widgets::hairline(p, area.x, TOP - 1.0, area.w);
        }
        p.push_clip(view);
        let mut y = TOP - self.scroll;
        if Self::preview_room(page) > 0.0 {
            self.draw_preview(p, RectF { x, y, w, h: PREVIEW_H });
            y += Self::preview_room(page);
        }
        let heights = self.row_heights();
        let groups = cards(&page.rows);
        let (ys, _) = stack(&heights, &groups);
        let shows = |r: RectF| r.y + r.h > view.y && r.y < view.y + view.h;
        for g in groups {
            let last = g.end - 1;
            for i in g.clone() {
                let r = RectF { x, y: y + ys[i], w, h: heights[i] };
                if !shows(r) {
                    continue;
                }
                // Each setting on a card of its own, a little apart.
                let c = row_card(r, i == g.start, i == last);
                widgets::card(p, c);
                if page.rows[i].control.flips() {
                    widgets::card_lit(p, c, self.ptr.look(r));
                }
                self.draw_row(p, r, i, &page.rows[i], hits);
            }
        }
        p.pop_clip();
        hits.retain(|(r, h)| {
            #[cfg(feature = "design_lab")]
            if matches!(h, Hit::TabGeneral | Hit::Lab(_)) {
                return true;
            }
            matches!(h, Hit::Nav(_) | Hit::FocusSettingsSearch | Hit::ClearSettingsSearch) || shows(*r)
        });
        self.draw_scrollbar(p, area, hits);
    }

    /// The island as it will look: closed and open, in the current theme.
    fn draw_preview(&self, p: &mut Painter, r: RectF) {
        widgets::card(p, r);
        let theme = self.cfg.active_theme();
        let isl = &self.cfg.island;
        let fill = Rgba(theme.tint.0, theme.tint.1, theme.tint.2, theme.tint.3.max(0xC0));
        let cw = isl.collapsed_w.min(r.w / 2.0 - 40.0);
        let closed = RectF { x: r.x + r.w * 0.25 - cw / 2.0, y: r.y + r.h / 2.0 - isl.collapsed_h / 2.0, w: cw, h: isl.collapsed_h };
        p.round_rect(closed, isl.radius_collapsed.min(closed.h / 2.0), fill);
        p.circle(closed.x + closed.w - 18.0, closed.y + closed.h / 2.0, 3.5, theme.accent);
        let k = ((r.h - 24.0) / isl.expanded_h.max(1.0)).min((r.w * 0.48) / isl.expanded_w.max(1.0));
        let open = RectF { w: isl.expanded_w * k, h: isl.expanded_h * k, x: r.x + r.w * 0.72 - isl.expanded_w * k / 2.0, y: r.y + (r.h - isl.expanded_h * k) / 2.0 };
        p.round_rect(open, isl.radius_expanded * k, fill);
        let st = TextStyle { size: 11.0, align: Align::Center, ..TextStyle::default() };
        p.text(&format!("{} · {} · {}", tr("Music"), tr("Tasks"), tr("Clipboard")), RectF { y: open.y + 8.0, h: 16.0, ..open }, &TextStyle { color: theme.text, ..st });
        p.progress(RectF { x: open.x + 16.0, y: open.y + open.h - 22.0, w: open.w - 32.0, h: 4.0 }, 0.4, theme.accent);
    }

    /// How wide a row's control is, so its words stop short of it.
    fn control_w(&self, p: &Painter, row: &Row) -> f32 {
        match &row.control {
            Control::Toggle { .. } | Control::Panel(_) => {
                let st = TextStyle { size: 14.0, ..TextStyle::default() };
                let words = p.text_width(tr("On"), &st).max(p.text_width(tr("Off"), &st)).ceil();
                widgets::SWITCH_W + widgets::SWITCH_WORDS_GAP + words
            }
            Control::Choice { options, .. } => widgets::segments_width(p, &labels(options)),
            Control::Slider { .. } => SLIDER_W + VALUE_W,
            _ => 0.0,
        }
    }

    /// How far on the switch for `table`.`key` is drawn, from 0 to 1: `on`,
    /// unless it was just flipped there and is still sliding.
    fn slid(&self, table: &str, key: &str, on: bool) -> f32 {
        let settled = if on { 1.0 } else { 0.0 };
        match self.flip {
            Some((t, k, to, at)) if t == table && k == key && to == on => {
                let s = widgets::slide(at.elapsed().as_millis() as u64);
                if on { s } else { 1.0 - s }
            }
            _ => settled,
        }
    }

    fn draw_row(&self, p: &mut Painter, r: RectF, i: usize, row: &Row, hits: &mut Vec<(RectF, Hit)>) {
        // A switch's whole card is pressed to flip it, so the whole card lights up.
        let look = if row.control.flips() { self.ptr.look(r) } else { Look::Idle };
        self.draw_label(p, r, row);
        let cy = r.y + r.h / 2.0;
        let right = r.x + r.w - INSET;
        match &row.control {
            Control::Toggle { table, key, get } => {
                let on = get(&self.cfg);
                widgets::switch_at(p, right, cy, self.slid(table, key, on), look);
                widgets::switch_words(p, right, cy, tr(if on { "On" } else { "Off" }));
                hits.push((r, Hit::Toggle(table, key, !on)));
            }
            Control::Panel(name) => {
                let on = self.cfg.panels.iter().any(|p| p == name);
                widgets::switch_at(p, right, cy, self.slid("panels", name, on), look);
                widgets::switch_words(p, right, cy, tr(if on { "On" } else { "Off" }));
                hits.push((r, Hit::Panel(name, !on)));
            }
            Control::WidgetGallery => {
                let mut got = Vec::new();
                gallery::draw(p, &self.ptr, r, &self.cfg, self.gallery_filter, &self.gallery_query, self.text_focus == TextFocus::GallerySearch, &mut got);
                hits.extend(got.into_iter().map(|(r, h)| (r, Hit::Gallery(h))));
            }
            Control::Choice { table, key, options, get } => {
                let names = labels(options);
                let cur = get(&self.cfg);
                let chosen = options.iter().position(|(v, _)| *v == cur);
                let seg_w = widgets::segments_width(p, &names);
                let inner_w = r.w - 2.0 * INSET;
                let (x, seg_cy) = if seg_w > inner_w * 0.62 {
                    (r.x + INSET, r.y + r.h - 26.0)
                } else {
                    (right - seg_w, cy)
                };
                let segs = widgets::segments(p, &self.ptr, x, seg_cy, &names, chosen);
                hits.extend(segs.into_iter().zip(options.iter()).map(|(s, (v, _))| (s, Hit::Choice(table, key, v))));
            }
            Control::Slider { .. } => self.draw_slider(p, right, cy, i, row, hits),
            Control::Styles => self.draw_styles(p, r, hits),
            Control::Themes => self.draw_themes(p, r, hits),
            Control::Muted => {
                let hint = tr("None. Use the bell-off button on a notification to mute its app.");
                self.draw_chips(p, r, &self.cfg.notifications.muted_apps, hint, Hit::Unmute, hits);
            }
            Control::Skipped => {
                let hint = tr("None. Use the button on a clipboard item to skip its app.");
                self.draw_chips(p, r, &self.cfg.clipboard.skip_apps, hint, Hit::Unskip, hits);
            }
            Control::DataFolder => draw_data(p, &self.ptr, r, hits),
            Control::Updates => draw_updates(p, &self.ptr, r, &crate::update::status(), hits),
            Control::Language => self.draw_languages(p, r, hits),
            Control::Calendars => {
                let mut cal = Vec::new();
                calendars::draw(p, &self.ptr, r, self.provider, &mut cal);
                hits.extend(cal.into_iter().map(|(r, h)| (r, Hit::Cal(h))));
            }
            Control::GoogleOAuth => {
                let mut got = Vec::new();
                integrations::draw_google_oauth(p, &self.ptr, r, self.google_note.as_deref(), &mut got);
                hits.extend(got.into_iter().map(|(r, h)| (r, Hit::Int(h))));
            }
            Control::GmailImap => {
                let mut got = Vec::new();
                integrations::draw_gmail_imap(p, &self.ptr, r, self.gmail_note.as_deref(), &mut got);
                hits.extend(got.into_iter().map(|(r, h)| (r, Hit::Int(h))));
            }
            Control::About => {
                let mut got = Vec::new();
                integrations::draw_about(p, &self.ptr, r, &mut got);
                hits.extend(got.into_iter().map(|(r, h)| (r, Hit::Int(h))));
            }
            Control::Player => {
                let mut got = Vec::new();
                apps::draw_player(p, &self.ptr, r, &self.cfg, &mut got);
                hits.extend(got.into_iter().map(|(r, h)| (r, Hit::Apps(h))));
            }
            Control::WeatherCity => {
                let x0 = r.x + INSET;
                let w = (r.w - 2.0 * INSET).max(160.0);
                let field_w = (w - 180.0).clamp(110.0, 320.0);
                let field = RectF { x: x0, y: r.y + 58.0, w: field_w, h: 30.0 };
                let focused = self.text_focus == TextFocus::WeatherCity;
                p.round_rect(field, R_CONTROL, faint(if focused { 0x1E } else { 0x10 }));
                p.round_rect_stroke(field, R_CONTROL, if focused { 1.3 } else { 1.0 }, if focused { p.theme.accent } else { faint(0x20) });
                let text = if self.city_input.is_empty() { tr("City name (blank = Auto)…") } else { &self.city_input };
                let st = TextStyle { size: 12.5, color: if self.city_input.is_empty() { faint(0x7E) } else { WHITE }, ellipsis: true, ..TextStyle::default() };
                p.text(text, RectF { x: field.x + 10.0, y: field.y, w: field.w - 20.0, h: field.h }, &st);
                hits.push((field, Hit::FocusCity));
                let save_b = widgets::button(p, &self.ptr, field.x + field.w + 8.0, field.y, tr("Save"));
                hits.push((save_b, Hit::SaveCity));
                let clear_b = widgets::button(p, &self.ptr, save_b.x + save_b.w + 8.0, field.y, tr("Auto"));
                hits.push((clear_b, Hit::ClearCity));
            }
            Control::Shortcuts => {
                let mut got = Vec::new();
                integrations::draw_shortcuts(p, &self.ptr, r, &self.cfg, self.recording_hotkey, &mut got);
                hits.extend(got.into_iter().map(|(r, h)| (r, Hit::Int(h))));
            }
            Control::Backup => {
                let mut got = Vec::new();
                integrations::draw_backup(p, &self.ptr, r, self.confirm_reset, self.backup_note.as_deref(), &mut got);
                hits.extend(got.into_iter().map(|(r, h)| (r, Hit::Int(h))));
            }
            Control::Health => {
                let mut got = Vec::new();
                integrations::draw_health(p, &self.ptr, r, &self.cfg, &mut got);
                hits.extend(got.into_iter().map(|(r, h)| (r, Hit::Int(h))));
            }
        }
    }

    /// The row's name, and what it does under it; a block's sit at its top.
    fn draw_label(&self, p: &mut Painter, r: RectF, row: &Row) {
        let inner_w = (r.w - 2.0 * INSET).max(0.0);
        let stacked_choice = matches!(&row.control, Control::Choice { options, .. } if widgets::segments_width(p, &labels(options)) > inner_w * 0.62);
        let room = if stacked_choice { 0.0 } else { self.control_w(p, row) };
        let w = (inner_w - if room > 0.0 { room + 16.0 } else { 0.0 }).max(0.0);
        let has_desc = !row.desc.is_empty();
        let top = if row.control.is_block() || has_desc || stacked_choice { r.y + 12.0 } else { r.y + (r.h - 20.0) / 2.0 };
        let label = TextStyle { size: 14.0, color: WHITE, ellipsis: true, ..TextStyle::default() };
        p.text(tr(row.label), RectF { x: r.x + INSET, y: top, w, h: 20.0 }, &label);
        if has_desc {
            let d = TextStyle { size: 12.0, color: faint(0xA8), ellipsis: true, ..TextStyle::default() };
            p.text(tr(row.desc), RectF { x: r.x + INSET, y: top + 21.0, w, h: 18.0 }, &d);
        }
    }

    fn draw_slider(&self, p: &mut Painter, right: f32, cy: f32, i: usize, row: &Row, hits: &mut Vec<(RectF, Hit)>) {
        let Control::Slider { min, max, step, unit, get, .. } = &row.control else { return };
        let dragged = matches!(self.drag, Some((di, _, _)) if di == i);
        let v = match self.drag {
            Some((di, _, dv)) if di == i => dv,
            _ => get(&self.cfg),
        };
        let track = RectF { x: right - SLIDER_W, y: cy - 10.0, w: SLIDER_W, h: 20.0 };
        let hit = RectF { x: track.x - 10.0, y: cy - 14.0, w: track.w + 20.0, h: 28.0 };
        let look = if dragged { Look::Pressed } else { self.ptr.look(hit) };
        widgets::slider(p, track, (v - min) / (max - min), look);
        let st = TextStyle { size: 12.0, color: faint(0xC8), align: Align::Right, mono: true, ..TextStyle::default() };
        p.text(&format!("{}{unit}", slider_toml(v, *step)), RectF { x: track.x - VALUE_W, y: cy - 9.0, w: VALUE_W - 16.0, h: 18.0 }, &st);
        hits.push((hit, Hit::Slider(i, track)));
    }

    fn draw_styles(&self, p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
        let gap = 10.0;
        let inner_w = (r.w - 2.0 * INSET).max(200.0);
        let cols = if inner_w >= 520.0 { 4 } else { 2 };
        let cw = (inner_w - (cols - 1) as f32 * gap) / cols as f32;
        let ch = 76.0;
        let win_light = crate::config::style::windows_is_light_mode();
        for (i, st_kind) in crate::config::VisualStyle::ALL.into_iter().enumerate() {
            let x = r.x + INSET + (i % cols) as f32 * (cw + gap);
            let y = r.y + 60.0 + (i / cols) as f32 * (ch + gap);
            let card = RectF { x, y, w: cw, h: ch };
            let spec = st_kind.spec(win_light);
            let on = self.cfg.style == st_kind;
            let look = self.ptr.look(card);
            if on {
                let ring = RectF { x: card.x - 3.5, y: card.y - 3.5, w: card.w + 7.0, h: card.h + 7.0 };
                p.round_rect_stroke(ring, spec.island_radius.min(16.0) + 2.0, 2.0, p.theme.accent);
            } else if look != Look::Idle {
                let ring = RectF { x: card.x - 2.5, y: card.y - 2.5, w: card.w + 5.0, h: card.h + 5.0 };
                p.round_rect_stroke(ring, spec.island_radius.min(16.0) + 1.0, 1.2, lit(0x40, look));
            }
            let sig_th = self.cfg.themes.get(st_kind.signature_theme()).unwrap_or(self.cfg.active_theme());
            let cr = spec.island_radius.min(14.0);
            let fill = Rgba(sig_th.tint.0, sig_th.tint.1, sig_th.tint.2, spec.adaptive_opacity.unwrap_or(sig_th.tint.3).max(0xC0));
            p.round_rect(card, cr, fill);
            match spec.border {
                crate::config::BorderStyle::Hairline(c) | crate::config::BorderStyle::Crisp(c) => p.round_rect_stroke(card, cr, 1.0, c),
                crate::config::BorderStyle::RimGradient { top, mid, bottom } => p.round_rect_gradient_stroke(card, cr, 1.0, top, mid, bottom),
            }
            if spec.corner_halos {
                p.push_clip(card);
                p.glow(card.x + 8.0, card.y + 8.0, 42.0, Rgba(sig_th.accent.0, sig_th.accent.1, sig_th.accent.2, 0x3A));
                if let Some(sec) = spec.accent_secondary {
                    p.glow(card.x + card.w - 8.0, card.y + 8.0, 42.0, Rgba(sec.0, sec.1, sec.2, 0x34));
                }
                p.pop_clip();
            }
            let pill_r = spec.control_radius.min(6.0);
            p.round_rect(RectF { x: card.x + 12.0, y: card.y + 12.0, w: 34.0, h: 10.0 }, pill_r, sig_th.accent);
            let t_st = TextStyle { size: 12.5, weight: 600, color: sig_th.text, ..TextStyle::default() };
            let s_st = TextStyle { size: 10.5, color: sig_th.subtext, ellipsis: true, ..TextStyle::default() };
            p.text(st_kind.label(), RectF { x: card.x + 12.0, y: card.y + 30.0, w: card.w - 24.0, h: 18.0 }, &t_st);
            p.text(st_kind.subtitle(), RectF { x: card.x + 12.0, y: card.y + 49.0, w: card.w - 24.0, h: 16.0 }, &s_st);
            hits.push((card, Hit::Style(st_kind)));
        }
    }

    fn draw_themes(&self, p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
        let in_row = themes_in_row(r.w);
        for (i, name) in self.cfg.theme_names().into_iter().enumerate() {
            let Some(t) = self.cfg.themes.get(name) else { continue };
            let x = r.x + INSET + (i % in_row) as f32 * (SWATCH_W + SWATCH_GAP);
            let card = RectF { x, y: r.y + 60.0 + (i / in_row) as f32 * SWATCH_STEP, w: SWATCH_W, h: 62.0 };
            let look = self.ptr.look(card);
            let ring = RectF { x: card.x - 3.5, y: card.y - 3.5, w: card.w + 7.0, h: card.h + 7.0 };
            if *name == self.cfg.theme {
                p.round_rect_stroke(ring, R_CARD + 2.0, 2.0, p.theme.accent);
            } else if look != Look::Idle {
                p.round_rect_stroke(ring, R_CARD + 2.0, 1.5, lit(0x40, look));
            }
            let fill = Rgba(t.tint.0, t.tint.1, t.tint.2, t.tint.3.max(0xD0));
            p.round_rect(card, R_CARD - 1.0, fill);
            p.sheen(card, R_CARD - 1.0, WHITE, 0x14);
            p.round_rect_stroke(card, R_CARD - 1.0, 1.0, faint(0x18));
            p.round_rect(RectF { x: card.x + 14.0, y: card.y + 14.0, w: 44.0, h: 10.0 }, 5.0, Rgba(t.text.0, t.text.1, t.text.2, 0xE0));
            p.circle(card.x + card.w - 18.0, card.y + 19.0, 5.0, t.accent);
            let st = TextStyle { size: 12.0, weight: 600, color: t.text, ..TextStyle::default() };
            p.text(&theme_name(name), RectF { x: card.x + 14.0, y: card.y + 34.0, w: card.w - 20.0, h: 18.0 }, &st);
            if look == Look::Pressed {
                p.round_rect(card, R_CARD - 1.0, Rgba(0, 0, 0, 0x30));
            }
            hits.push((card, Hit::Theme(name.to_string())));
        }
    }

    /// Every language as a chip; "Same as Windows" says which one that is.
    fn draw_languages(&self, p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
        let in_row = languages_in_row(r.w);
        // The chips share the card's width.
        let w = (r.w - 2.0 * INSET - (in_row - 1) as f32 * LANG_GAP) / in_row as f32;
        let chosen = chosen_language(&self.cfg.general.language);
        for (i, (code, name)) in languages().into_iter().enumerate() {
            let x = r.x + INSET + (i % in_row) as f32 * (w + LANG_GAP);
            let chip = RectF { x, y: r.y + LANG_TOP + (i / in_row) as f32 * LANG_STEP, w, h: LANG_H };
            let system = code == crate::i18n::SYSTEM;
            let sub = system.then(|| crate::i18n::windows_lang().native_name());
            widgets::chip(p, &self.ptr, chip, if system { tr(name) } else { name }, sub, code == chosen);
            hits.push((chip, Hit::Language(code)));
        }
    }

    /// A list of apps as chips, each with × to take it off; `hint` when empty.
    fn draw_chips(&self, p: &mut Painter, r: RectF, list: &[String], hint: &str, off: fn(String) -> Hit, hits: &mut Vec<(RectF, Hit)>) {
        let x0 = r.x + INSET;
        let max_x = r.x + r.w - INSET;
        let mut y = r.y + 58.0;
        if list.is_empty() {
            let st = TextStyle { size: 12.0, color: faint(0x80), ellipsis: true, ..TextStyle::default() };
            p.text(hint, RectF { x: x0, y, w: (r.w - 2.0 * INSET).max(0.0), h: 20.0 }, &st);
            return;
        }
        let st = TextStyle { size: 12.0, color: WHITE, ellipsis: true, ..TextStyle::default() };
        let mut x = x0;
        for app in list {
            let w = (p.text_width(app, &st).ceil() + 40.0).min((max_x - x0).max(60.0));
            if x > x0 && x + w > max_x {
                x = x0;
                y += 36.0;
            }
            let chip = RectF { x, y, w, h: 28.0 };
            p.round_rect(chip, R_CONTROL, faint(0x14));
            p.round_rect_stroke(chip, R_CONTROL, 1.0, faint(0x14));
            p.text(app, RectF { x: chip.x + 12.0, w: (chip.w - 34.0).max(0.0), ..chip }, &st);
            let x_btn = RectF { x: chip.x + chip.w - 26.0, w: 24.0, ..chip };
            widgets::cross(p, &self.ptr, x_btn, 9.0);
            hits.push((x_btn, off(app.clone())));
            x += w + 8.0;
        }
    }

    fn slider_of(&self, i: usize) -> Option<(&'static str, &'static str, f32, f32, f32)> {
        match self.pages[self.page].rows.get(i)?.control {
            Control::Slider { table, key, min, max, step, .. } => Some((table, key, min, max, step)),
            _ => None,
        }
    }
}

/// A tiny island as the logo, the app's name and "Settings".
/// Where the Support link sits: at the sidebar's foot, when that is
/// clear of the pages above it; otherwise only the About card has it.
fn support_spot(h: f32, pages: usize) -> Option<RectF> {
    let y = h - SUPPORT_FOOT - NAV_H;
    let below_pages = NAV_TOP + pages as f32 * NAV_STEP;
    (y >= below_pages).then_some(RectF { x: NAV_X, y, w: SIDEBAR_W - 2.0 * NAV_X, h: NAV_H })
}

/// A sidebar line, as Windows' navigation draws it: lit under the pointer;
/// when chosen, on a lighter layer with a short accent bar at its start.
fn nav_item(p: &mut Painter, r: RectF, look: Look, on: bool, colour: Rgba, glyph: char, name: &str) {
    let fill = match (on, look) {
        (true, Look::Pressed) | (false, Look::Hover) => 0x0A,
        (true, _) => 0x0F,
        (false, Look::Pressed) => 0x06,
        (false, Look::Idle) => 0x00,
    };
    if fill > 0 {
        p.round_rect(r, R_CONTROL, faint(fill));
    }
    if on {
        let bar = RectF { x: r.x, y: r.y + (r.h - NAV_BAR_H) / 2.0, w: NAV_BAR_W, h: NAV_BAR_H };
        p.round_rect(bar, NAV_BAR_W / 2.0, p.theme.accent);
    }
    p.icon(glyph, RectF { x: r.x + 14.0, w: NAV_ICON, ..r }, NAV_ICON, colour);
    let st = TextStyle { size: 14.0, color: WHITE, ..TextStyle::default() };
    p.text(name, RectF { x: r.x + 44.0, w: r.w - 50.0, ..r }, &st);
}

/// Fixed 44 DIP top tab bar for unified Settings + Design Lab + Asset Exporter.
#[cfg(feature = "design_lab")]
fn draw_top_tabs(p: &mut Painter, w: f32, active: Option<LabTab>, ptr: &Pointer, hits: &mut Vec<(RectF, Hit)>) {
    let spec = p.style();
    let bar = RectF { x: 0.0, y: 0.0, w, h: LAB_BAR_H };
    p.round_rect(bar, 0.0, Rgba(0x0E, 0x10, 0x17, 0xEE));
    widgets::hairline(p, 0.0, LAB_BAR_H - 1.0, w);

    let tabs = [
        ("Configurações Gerais", None, Hit::TabGeneral),
        ("Design Lab", Some(LabTab::Canvas), Hit::Lab(LabTab::Canvas)),
        ("Exportador de Assets", Some(LabTab::Exporter), Hit::Lab(LabTab::Exporter)),
    ];
    let mut x = 16.0;
    for (label, target, hit) in tabs {
        let on = active == target;
        let fg = if on {
            match spec.style {
                crate::config::VisualStyle::Hardware => Rgba(0x0E, 0x10, 0x17, 0xFF),
                crate::config::VisualStyle::Zen => p.theme.accent,
                _ => WHITE,
            }
        } else {
            faint(0xA8)
        };
        let st = TextStyle {
            size: 12.5,
            weight: if on { 600 } else { 500 },
            color: fg,
            align: Align::Center,
            ..TextStyle::default()
        };
        let tw = (p.text_width(label, &st).ceil() + 28.0).max(110.0);
        let r = RectF { x, y: 6.0, w: tw, h: LAB_BAR_H - 12.0 };
        let tab_r = match spec.style {
            crate::config::VisualStyle::Hardware => 4.0,
            crate::config::VisualStyle::Zen => 6.0,
            crate::config::VisualStyle::Spatial => r.h * 0.5,
            crate::config::VisualStyle::Obsidian => 8.0,
        };
        let look = ptr.look(r);
        if on {
            let a = p.theme.accent;
            match spec.style {
                crate::config::VisualStyle::Hardware => {
                    p.round_rect(r, tab_r, a);
                }
                crate::config::VisualStyle::Spatial => {
                    p.round_rect(r, tab_r, Rgba(0xFF, 0xFF, 0xFF, 0x36));
                    p.round_rect_stroke(r, tab_r, 1.0, Rgba(0xFF, 0xFF, 0xFF, 0x58));
                }
                crate::config::VisualStyle::Zen => {
                    p.round_rect(r, tab_r, Rgba(a.0, a.1, a.2, 0x22));
                    p.round_rect_stroke(r, tab_r, 1.0, Rgba(a.0, a.1, a.2, 0x55));
                }
                crate::config::VisualStyle::Obsidian => {
                    p.round_rect(r, tab_r, Rgba(a.0, a.1, a.2, 0x20));
                    let line = RectF { x: r.x + 12.0, y: LAB_BAR_H - 3.0, w: r.w - 24.0, h: 2.5 };
                    p.round_rect(line, 1.25, a);
                }
            }
        } else if look != Look::Idle {
            p.round_rect(r, tab_r, faint(if look == Look::Pressed { 0x18 } else { 0x0E }));
        }
        p.text(label, r, &st);
        hits.push((r, hit));
        x += tw + 8.0;
    }
}

/// The full Aurari wordmark logo over "Settings" at the top-left of the sidebar.
fn draw_brand(p: &mut Painter) {
    crate::ui::brand::draw_aurari_full(p, RectF { x: 20.0, y: 18.0 + TOP_BAR_H, w: 146.0, h: 38.0 }, true);
    let sub = TextStyle { size: 12.0, color: faint(0xA8), ..TextStyle::default() };
    p.text(tr("Settings"), RectF { x: 22.0, y: 56.0 + TOP_BAR_H, w: 160.0, h: 16.0 }, &sub);
}

/// The page's title, large as Windows' Settings has it, with its one line under it.
fn draw_head(p: &mut Painter, page: &Page, x: f32, w: f32) {
    let title = TextStyle { size: 28.0, weight: 600, color: WHITE, ..TextStyle::default() };
    p.text(tr(page.title), RectF { x, y: TITLE_Y, w, h: 38.0 }, &title);
    let sub = TextStyle { size: 13.0, color: faint(0xA8), ..TextStyle::default() };
    p.text(tr(page.subtitle), RectF { x, y: SUBTITLE_Y, w, h: 20.0 }, &sub);
}

/// Between two settings' cards in a group.
const ROW_GAP: f32 = 4.0;

/// A row's card: its rect, a little in from the next row on each side it has one.
fn row_card(r: RectF, first: bool, last: bool) -> RectF {
    let top = if first { 0.0 } else { ROW_GAP / 2.0 };
    let bottom = if last { 0.0 } else { ROW_GAP / 2.0 };
    RectF { y: r.y + top, h: r.h - top - bottom, ..r }
}

/// A row: without a description, and with one.
const ROW_H: f32 = 50.0;
const ROW_DESC_H: f32 = 64.0;

/// A slider's track, and the room for its value to its left.
const SLIDER_W: f32 = 220.0;
const VALUE_W: f32 = 80.0;

/// Theme cards.
const SWATCH_W: f32 = 104.0;
const SWATCH_GAP: f32 = 14.0;
const SWATCH_STEP: f32 = 76.0;

/// Language chips: from the row's top to the first, their least width and
/// their height, and the step from one line of them to the next.
const LANG_TOP: f32 = 60.0;
const LANG_W: f32 = 130.0;
const LANG_H: f32 = 42.0;
const LANG_GAP: f32 = 10.0;
const LANG_STEP: f32 = LANG_H + LANG_GAP;

fn languages_in_row(w: f32) -> usize {
    ((w - 2.0 * INSET + LANG_GAP) / (LANG_W + LANG_GAP)).max(1.0) as usize
}

/// The language row's height in a card this wide.
fn language_height(w: f32) -> f32 {
    LANG_TOP + languages().len().div_ceil(languages_in_row(w)) as f32 * LANG_STEP - LANG_GAP + 20.0
}

/// How many fit side by side in a row this wide.
fn themes_in_row(w: f32) -> usize {
    ((w - 2.0 * INSET + SWATCH_GAP) / (SWATCH_W + SWATCH_GAP)).max(1.0) as usize
}

fn nav_step(h: f32) -> f32 {
    if h < 570.0 { 34.0 } else { NAV_STEP }
}

fn choice_stacked_estimate(options: &[(&'static str, &'static str)], inner_w: f32) -> bool {
    let est_w: f32 = options.iter().map(|(_, l)| tr(l).chars().count() as f32 * 7.8 + 28.0).sum::<f32>() + 6.0;
    est_w > inner_w * 0.62
}

fn row_height(r: &Row, w: f32, cfg: &Config, filter: GalleryFilter, gallery_query: &str) -> f32 {
    match r.control {
        Control::Styles => {
            let inner_w = (w - 2.0 * INSET).max(200.0);
            let rows = if inner_w >= 520.0 { 1 } else { 2 };
            68.0 + rows as f32 * 86.0
        }
        Control::Themes => 66.0 + cfg.themes.len().div_ceil(themes_in_row(w)) as f32 * SWATCH_STEP,
        Control::WidgetGallery => gallery::height(w, filter, gallery_query, cfg),
        Control::Player => apps::player_height(cfg, w),
        Control::Muted => {
            let list = &cfg.notifications.muted_apps;
            if list.len() > 2 && w < 560.0 { 136.0 } else { 100.0 }
        }
        Control::Skipped => {
            let list = &cfg.clipboard.skip_apps;
            if list.len() > 2 && w < 560.0 { 136.0 } else { 100.0 }
        }
        Control::DataFolder => 150.0,
        Control::Updates => 112.0,
        Control::Calendars => calendars::height(feeds::feeds().len()),
        Control::GoogleOAuth => integrations::google_oauth_height(w),
        Control::GmailImap => integrations::gmail_imap_height(w),
        Control::About => integrations::about_height(w),
        Control::WeatherCity => 106.0,
        Control::Shortcuts => integrations::shortcuts_height(w),
        Control::Backup => integrations::backup_height(w),
        Control::Health => integrations::health_height(w),
        Control::Language => language_height(w),
        Control::Choice { options, .. } if choice_stacked_estimate(options, (w - 2.0 * INSET).max(1.0)) => {
            if r.desc.is_empty() { 82.0 } else { 96.0 }
        }
        _ if r.desc.is_empty() => ROW_H,
        _ => ROW_DESC_H,
    }
}

/// The words of a choice's options, in the current language.
fn labels(options: &[(&'static str, &'static str)]) -> Vec<&'static str> {
    options.iter().map(|(_, l)| tr(l)).collect()
}

/// With Windows' transparency off there is no acrylic: paint a deep
/// background with soft colour glows so the frosted cards still read as glass.
pub fn aurora(p: &mut Painter, w: f32, h: f32) {
    p.round_rect(RectF { x: 0.0, y: 0.0, w, h }, 0.0, Rgba(0x0E, 0x0E, 0x14, 0xFF));
    let a = p.theme.accent;
    for (cx, cy, r, c) in [
        (w * 0.85, h * 0.10, h * 0.70, Rgba(a.0, a.1, a.2, 0x40)),
        (w * 0.30, h * 1.00, h * 0.80, Rgba(0x8A, 0x3F, 0xFC, 0x55)),
        (w * 0.02, h * 0.15, h * 0.45, Rgba(0xFF, 0x3D, 0x9A, 0x38)),
    ] {
        p.glow(cx, cy, r, c);
    }
}

fn draw_data(p: &mut Painter, ptr: &Pointer, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
    let mono = TextStyle { size: 12.0, color: faint(0xD8), mono: true, ..TextStyle::default() };
    let dir = config::data_dir();
    p.text(&dir.to_string_lossy(), RectF { x: r.x + INSET, y: r.y + 58.0, w: r.w - 2.0 * INSET, h: 18.0 }, &mono);
    draw_buttons(p, ptr, r.x + INSET, r.y + 86.0, [(tr("Open data folder"), Hit::OpenData), (tr("Open config file"), Hit::OpenConfig)], hits);
    let ident = if crate::notifications::listener::has_package_identity() { tr("Notifications: set up") } else { tr("Notifications: not set up yet: see the Notifications tab") };
    let st = TextStyle { size: 11.5, color: faint(0x88), ..TextStyle::default() };
    p.text(ident, RectF { x: r.x + INSET, y: r.y + 124.0, w: r.w - 2.0 * INSET, h: 18.0 }, &st);
}

fn draw_buttons<const N: usize>(p: &mut Painter, ptr: &Pointer, mut x: f32, y: f32, all: [(&str, Hit); N], hits: &mut Vec<(RectF, Hit)>) {
    for (label, hit) in all {
        let b = widgets::button(p, ptr, x, y, label);
        hits.push((b, hit));
        x += b.w + 10.0;
    }
}

/// Where things stand (if there is anything to say), and what the button is for.
fn update_words(s: &Status) -> (Option<String>, &'static str, Hit) {
    let check = |words: &str| ((!words.is_empty()).then(|| words.to_string()), tr("Check for updates"), Hit::CheckUpdate);
    match s {
        Status::Unknown if crate::store::STORE => check(tr("Updates come from the Microsoft Store")),
        Status::Unknown => check(""),
        Status::Looking => check(tr("Looking…")),
        Status::Latest => check(tr("This is the newest")),
        Status::Trouble => check(tr("Couldn't check for updates")),
        Status::Ready(o) => (Some(trf("{} is ready", &[&o.version])), tr("Install and restart"), Hit::InstallUpdate),
    }
}

fn draw_updates(p: &mut Painter, ptr: &Pointer, r: RectF, status: &Status, hits: &mut Vec<(RectF, Hit)>) {
    let (words, label, hit) = update_words(status);
    let st = TextStyle { size: 12.0, color: faint(0xD8), ..TextStyle::default() };
    let version = trf("Version {}", &[&env!("CARGO_PKG_VERSION")]);
    let line = match words {
        Some(w) => format!("{version} · {w}"),
        None => version,
    };
    p.text(&line, RectF { x: r.x + INSET, y: r.y + 40.0, w: r.w - 2.0 * INSET, h: 18.0 }, &st);
    draw_buttons(p, ptr, r.x + INSET, r.y + 68.0, [(label, hit)], hits);
}

/// What a theme card says: the built-in ones in the current language,
/// one of the user's own as it is named.
fn theme_name(name: &str) -> String {
    let builtin = match name {
        "aurari" => return "Aurari".into(),
        "glass" => k!("Glass"),
        "midnight" => k!("Midnight"),
        "black" => k!("Black"),
        "white" => k!("White"),
        "mono" => k!("Mono"),
        "graphite" => k!("Graphite"),
        "ocean" => k!("Ocean"),
        "forest" => k!("Forest"),
        "sunset" => k!("Sunset"),
        "rose" => k!("Rose"),
        "violet" => k!("Violet"),
        _ => return capitalise(name),
    };
    tr(builtin).to_string()
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn shell_open(path: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(path), None, None, SW_SHOWNORMAL);
    }
}

/// Where each row starts below the top of the page's content, and how tall
/// it all is: the rows of a card touch, and cards stand `CARD_GAP` apart.
fn stack(heights: &[f32], cards: &[Range<usize>]) -> (Vec<f32>, f32) {
    let mut ys = vec![0.0; heights.len()];
    let mut y = 0.0;
    for (k, card) in cards.iter().enumerate() {
        if k > 0 {
            y += CARD_GAP;
        }
        for i in card.clone() {
            ys[i] = y;
            y += heights[i];
        }
    }
    (ys, y)
}

/// The place of the topmost thing under the pointer, if any.
fn under(hits: &[(RectF, Hit)], at: Option<(f32, f32)>) -> Option<RectF> {
    let (x, y) = at?;
    hits.iter().rev().map(|(r, _)| *r).find(|r| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window at its first size, less the title bar.
    const W: f32 = START_W;
    const H: f32 = START_H - 32.0;

    fn view(title: &str, ptr: Pointer) -> View {
        let pages = pages();
        let page = pages.iter().position(|p| p.title == title).expect("page");
        let mut v = View {
            pages,
            page,
            cfg: Config::default(),
            scroll: 0.0,
            nav_scroll: 0.0,
            drag: None,
            scroll_drag: None,
            provider: 0,
            ptr,
            size: (W, H),
            flip: None,
            google_note: None,
            gmail_note: None,
            backup_note: None,
            confirm_reset: false,
            gallery_filter: GalleryFilter::All,
            gallery_query: String::new(),
            settings_query: String::new(),
            city_input: String::new(),
            text_focus: TextFocus::None,
            recording_hotkey: None,
        };
        v.clamp_scroll();
        v
    }

    fn drawn(name: &str, v: &View) -> Vec<(RectF, Hit)> {
        let mut hits = Vec::new();
        crate::ui::painter::shot::take(name, W as u32, H as u32, |p| v.draw(p, true, &mut hits));
        hits
    }

    #[test]
    fn support_sits_at_the_sidebar_foot_only_when_it_fits_under_the_pages() {
        let n = pages().len();
        let r = support_spot(H, n).expect("room at the first size");
        assert!(r.y >= NAV_TOP + n as f32 * NAV_STEP, "under the last page");
        assert!(r.y + r.h <= H, "inside the window");
        assert_eq!(support_spot(NAV_TOP + n as f32 * NAV_STEP, n), None, "no room, no link");
    }

    #[test]
    fn every_page_draws_inside_the_window() {
        for page in pages() {
            let hits = drawn("settings-any", &view(page.title, Pointer::default()));
            assert!(hits.iter().any(|(_, h)| !matches!(h, Hit::Nav(_))), "{}", page.title);
            for (r, h) in &hits {
                assert!(r.x >= 0.0 && r.x + r.w <= W && r.y + r.h > 0.0, "{}: {h:?} at {r:?}", page.title);
            }
        }
    }

    #[test]
    fn draw_does_not_panic_at_zero_or_tiny_sizes() {
        for (tw, th) in [(0.0_f32, 0.0_f32), (240.0, 140.0)] {
            let mut v = view("General", Pointer::default());
            v.size = (tw, th);
            v.clamp_scroll();
            let mut hits = Vec::new();
            crate::ui::painter::shot::take("settings-tiny", tw.max(1.0) as u32, th.max(1.0) as u32, |p| v.draw(p, true, &mut hits));
        }
    }

    #[test]
    fn a_flipped_switch_slides_from_its_old_side() {
        let mut v = view("General", Pointer::default());
        v.flip = Some(("general", "start_with_windows", true, Instant::now()));
        assert!(v.slid("general", "start_with_windows", true) < 0.2, "just flipped: still near off");
        assert_eq!(v.slid("general", "other", true), 1.0, "other switches stay put");
        assert_eq!(v.slid("general", "start_with_windows", false), 0.0, "the change did not take: no slide");
        v.flip = Some(("general", "start_with_windows", false, Instant::now() - Duration::from_secs(1)));
        assert_eq!(v.slid("general", "start_with_windows", false), 0.0, "settled off");
    }

    #[test]
    fn a_switch_flips_from_anywhere_on_its_row() {
        let hits = drawn("settings-general", &view("General", Pointer::default()));
        let (r, _) = hits.iter().find(|(_, h)| matches!(h, Hit::Toggle("general", "start_with_windows", _))).expect("switch row");
        assert!(r.w > W - SIDEBAR_W - 2.0 * PAD - 1.0 && r.h >= ROW_H, "{r:?}");
    }

    /// Run with NP_SHOTS set to look at them.
    /// Long and non-Latin text in the Settings window. Run alone with NP_SHOTS
    /// set: it changes the app's language while it draws.
    #[test]
    #[ignore]
    fn picture_settings_languages() {
        use crate::i18n::{Lang, set};
        for (lang, name) in [(Lang::Ja, "ja"), (Lang::Hi, "hi"), (Lang::De, "de"), (Lang::Ru, "ru"), (Lang::ZhCn, "zh"), (Lang::Ko, "ko"), (Lang::Es, "es"), (Lang::He, "he")] {
            set(lang);
            drawn(&format!("settings-taskbar-{name}"), &view("Taskbar", Pointer::default()));
        }
        set(Lang::En);
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn picture_settings_about() {
        drawn("settings-about", &view("Data & about", Pointer::default()));
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn picture_settings() {
        let at = |x: f32, y: f32| Pointer { at: Some((x, y)), down: false };
        drawn("settings-general", &view("General", at(600.0, 140.0)));
        let mut language = view("General", at(560.0, 560.0));
        language.scroll = f32::MAX;
        language.clamp_scroll();
        drawn("settings-language", &language);
        drawn("settings-appearance", &view("Appearance", at(120.0, 98.0)));
        drawn("settings-taskbar", &view("Taskbar", Pointer { at: Some((697.0, 282.0)), down: true }));
        drawn("settings-tabs", &view("Tabs", at(780.0, 190.0)));
        drawn("settings-data", &view("Data & about", at(330.0, 205.0)));
        drawn("settings-calendar", &view("Calendar", Pointer::default()));
        let mut narrow = view("Taskbar", at(330.0, 210.0));
        narrow.size = (MIN_W, MIN_H - 32.0);
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("settings-narrow", MIN_W as u32, (MIN_H - 32.0) as u32, |p| narrow.draw(p, true, &mut hits));
    }

    #[test]
    fn rows_of_a_card_touch_and_cards_stand_apart() {
        let (ys, total) = stack(&[50.0, 64.0, 50.0, 120.0], &[0..2, 2..3, 3..4]);
        assert_eq!(ys, [0.0, 50.0, 114.0 + CARD_GAP, 164.0 + 2.0 * CARD_GAP]);
        assert_eq!(total, 284.0 + 2.0 * CARD_GAP);
        assert_eq!(stack(&[], &[]), (vec![], 0.0));
    }

    #[test]
    fn the_pointer_is_over_the_topmost_thing() {
        let a = RectF { x: 0.0, y: 0.0, w: 100.0, h: 40.0 };
        let b = RectF { x: 60.0, y: 10.0, w: 20.0, h: 20.0 };
        let hits = [(a, Hit::Nav(0)), (b, Hit::OpenData)];
        assert_eq!(under(&hits, Some((70.0, 20.0))), Some(b));
        assert_eq!(under(&hits, Some((10.0, 20.0))), Some(a));
        assert_eq!(under(&hits, Some((10.0, 50.0))), None);
        assert_eq!(under(&hits, None), None);
    }
}
