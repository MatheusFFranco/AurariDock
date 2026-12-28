//! Reads windows for the task list and watches them change: Windows'
//! shell hook (created, destroyed, activated, title changes, flashing) and
//! a cloak/uncloak event hook (virtual desktops, suspended apps). Nothing
//! polls.

use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{COLORREF, CloseHandle, ERROR_SUCCESS, HWND, LPARAM, PROPERTYKEY, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, HWINEVENTHOOK, IUIAutomation, IUIAutomationElement, IUIAutomationTreeWalker, SetWinEventHook, UnhookWinEvent,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_LWIN};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    DeregisterShellHookWindow, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, EnumWindows, FindWindowExW, GA_ROOT,
    GW_OWNER, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetForegroundWindow, GetPropW, GetWindow, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, OBJID_WINDOW, PostMessageW,
    IsIconic, IsZoomed, RegisterShellHookWindow, RegisterWindowMessageW, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SetForegroundWindow, ShowWindow,
    GetWindowRect, GetLayeredWindowAttributes, HWND_NOTOPMOST, HWND_TOPMOST, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, SwitchToThisWindow, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_CLOSE, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use windows::core::{BOOL, PWSTR, w};

use super::tasks::{TaskWindow, WinFacts, counts_as_task};
use crate::events::WM_APP_TASKS;
use crate::layout::RectI;
use crate::taskmgr::sys::exe_path;

/// `PKEY_AppUserModel_ID` (propkey.h), the app a window belongs to.
pub(super) const PKEY_APP_USER_MODEL_ID: PROPERTYKEY =
    PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };

thread_local! {
    /// The cloak hook and the window it reports to.
    static CLOAK_HOOK: Cell<isize> = const { Cell::new(0) };
    static TARGET: Cell<isize> = const { Cell::new(0) };
}

pub fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn facts(hwnd: HWND) -> WinFacts {
    unsafe {
        let mut cloaked = 0u32;
        let cloaked_ok = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), size_of::<u32>() as u32);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        WinFacts {
            visible: IsWindowVisible(hwnd).as_bool(),
            cloaked: cloaked_ok.is_ok() && cloaked != 0,
            owned: GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid()),
            tool: ex & WS_EX_TOOLWINDOW.0 != 0,
            app_window: ex & WS_EX_APPWINDOW.0 != 0,
            no_activate: ex & WS_EX_NOACTIVATE.0 != 0,
            deleted: !GetPropW(hwnd, w!("ITaskList_Deleted")).is_invalid(),
            class: class_of(hwnd),
        }
    }
}

fn title_of(hwnd: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(hwnd);
        if n <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; n as usize + 1];
        let got = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..got.max(0) as usize])
    }
}

fn aumid_of(hwnd: HWND) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        let v = store.GetValue(&PKEY_APP_USER_MODEL_ID).ok()?;
        Some(v.to_string()).filter(|s| !s.is_empty())
    }
}

/// The process behind a window and its program. A Store app's frame
/// belongs to ApplicationFrameHost; the app itself runs the frame's
/// CoreWindow child.
pub fn process_of(hwnd: HWND) -> (u32, String) {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let exe = exe_path(pid).unwrap_or_default();
    if exe.to_lowercase().ends_with("\\applicationframehost.exe")
        && let Ok(core) = unsafe { FindWindowExW(Some(hwnd), None, w!("Windows.UI.Core.CoreWindow"), None) }
    {
        let mut app_pid = 0u32;
        unsafe { GetWindowThreadProcessId(core, Some(&mut app_pid)) };
        if let Some(app) = exe_path(app_pid) {
            return (app_pid, app);
        }
    }
    (pid, exe)
}

/// A packaged (Store) process's app id; desktop programs have none.
fn process_aumid(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let r = GetApplicationUserModelId(h, &mut len, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(h);
        if r != ERROR_SUCCESS || len == 0 {
            return None;
        }
        // len counts the terminating null.
        Some(String::from_utf16_lossy(&buf[..(len as usize - 1).min(buf.len())]))
    }
}

pub fn describe(hwnd: HWND) -> Option<TaskWindow> {
    if hwnd.is_invalid() {
        return None;
    }
    let (pid, exe) = process_of(hwnd);
    let aumid = aumid_of(hwnd).or_else(|| process_aumid(pid));
    Some(TaskWindow { hwnd: hwnd.0 as isize, title: title_of(hwnd), aumid, exe })
}

/// The window as a task, or `None` when it shouldn't have a button.
pub fn task(hwnd: HWND) -> Option<TaskWindow> {
    counts_as_task(&facts(hwnd)).then(|| describe(hwnd)).flatten()
}

/// Every window that has a button right now, in Z order.
pub fn enum_tasks() -> Vec<TaskWindow> {
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: lp is the &mut Vec passed below, alive for the call.
        let out = unsafe { &mut *(lp.0 as *mut Vec<TaskWindow>) };
        out.extend(task(hwnd));
        BOOL(1)
    }
    let mut out: Vec<TaskWindow> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut out as *mut Vec<TaskWindow> as isize));
    }
    out
}

/// The windows that have a button right now: cheaper than `enum_tasks`.
pub fn task_handles() -> Vec<isize> {
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: lp is the &mut Vec passed below, alive for the call.
        let out = unsafe { &mut *(lp.0 as *mut Vec<isize>) };
        if counts_as_task(&facts(hwnd)) {
            out.push(hwnd.0 as isize);
        }
        BOOL(1)
    }
    let mut out: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut out as *mut Vec<isize> as isize));
    }
    out
}

/// Whether the window is minimised.
pub fn is_minimised(h: isize) -> bool {
    unsafe { IsIconic(HWND(h as *mut _)).as_bool() }
}

/// Where Windows puts minimised windows.
const PARKED_AT: i32 = -32000;

/// Whether a window is where the minimised ones are without being minimised:
/// Visual Studio can end up there maximised, out of every screen (#131).
fn is_parked(hwnd: HWND) -> bool {
    let mut r = RECT::default();
    unsafe { !IsIconic(hwnd).as_bool() && GetWindowRect(hwnd, &mut r).is_ok() && parked_at(r.left, r.top) }
}

fn parked_at(left: i32, top: i32) -> bool {
    left <= PARKED_AT && top <= PARKED_AT
}

/// Brings a window forward, restoring it if minimised or left off-screen. The dock just took
/// the user's click, so Windows lets us set the foreground.
pub fn activate(h: isize) {
    let hwnd = HWND(h as *mut _);
    unsafe {
        let parked = is_parked(hwnd);
        if IsIconic(hwnd).as_bool() || parked {
            let maximised = parked && IsZoomed(hwnd).as_bool();
            let _ = ShowWindow(hwnd, SW_RESTORE);
            if maximised {
                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            }
        }
        if SetForegroundWindow(hwnd).as_bool() {
            return;
        }
        // With Start or Search open Windows refuses to hand the foreground
        // over (nothing else gets past that), and SwitchToThisWindow then only
        // flashes the button. Closing the panel first lets the switch through.
        let Some(panel) = shell_panel_in_front() else {
            SwitchToThisWindow(hwnd, true);
            return;
        };
        let front = GetForegroundWindow();
        crate::controls::system::send_keys(&[VK_ESCAPE.0]);
        let closed = wait_until(|| GetForegroundWindow() != front);
        let done = SetForegroundWindow(hwnd).as_bool();
        crate::log::debug(&format!("taskbar: activate past {panel:?}; closed {closed}; done {done}"));
        if !done {
            SwitchToThisWindow(hwnd, true);
        }
    }
}

/// Start and Search, Windows' own panels that hold on to the foreground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellPanel {
    Start,
    Search,
}

/// The panel a program path belongs to.
fn panel_of_exe(path: &str) -> Option<ShellPanel> {
    let name = path.rsplit(['\\', '/']).next()?.to_ascii_lowercase();
    match name.as_str() {
        "startmenuexperiencehost.exe" => Some(ShellPanel::Start),
        "searchhost.exe" => Some(ShellPanel::Search),
        _ => None,
    }
}

/// Start or Search, when one of them is the window in front.
pub fn shell_panel_in_front() -> Option<ShellPanel> {
    let front = unsafe { GetForegroundWindow() };
    if front.is_invalid() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(front, Some(&mut pid)) };
    panel_of_exe(&exe_path(pid)?)
}

/// Opens Windows' Search straight away, as Windows' own button does. Placed
/// for Windows' hidden taskbar it would cover the dock; the dock moves it
/// clear when it comes to the front (`lift_search`).
pub fn open_search() {
    crate::controls::system::send_keys(&[VK_LWIN.0, u16::from(b'S')]);
}

/// Whether `hwnd` is visible and not DWM-cloaked (i.e. actually on screen).
fn is_uncloaked(hwnd: HWND) -> bool {
    if hwnd.is_invalid() || !unsafe { IsWindowVisible(hwnd).as_bool() } {
        return false;
    }
    let mut cloaked = 0u32;
    let ok = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), size_of::<u32>() as u32) };
    ok.is_ok() && cloaked == 0
}

/// Finds the currently visible (uncloaked) CoreWindow for `which`.
/// On Windows 11 25H2 (build 26300), opening Start can briefly give foreground
/// focus to `SearchHost.exe` while `StartMenuExperienceHost.exe` is already
/// uncloaked, so checking `GetForegroundWindow()` alone misses Start.
pub fn open_panel_hwnd(which: ShellPanel) -> Option<HWND> {
    let front = unsafe { GetForegroundWindow() };
    if !front.is_invalid() && is_uncloaked(front) {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(front, Some(&mut pid)) };
        if exe_path(pid).and_then(|p| panel_of_exe(&p)) == Some(which) {
            return Some(front);
        }
    }
    let mut after: Option<HWND> = None;
    loop {
        let Ok(h) = (unsafe { FindWindowExW(None, after, w!("Windows.UI.Core.CoreWindow"), None) }) else {
            return None;
        };
        if h.is_invalid() {
            return None;
        }
        after = Some(h);
        if !is_uncloaked(h) {
            continue;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if exe_path(pid).and_then(|p| panel_of_exe(&p)) == Some(which) {
            return Some(h);
        }
    }
}

/// Returns the first currently open (uncloaked) shell panel (Start or Search).
pub fn open_shell_panel() -> Option<(ShellPanel, HWND)> {
    open_panel_hwnd(ShellPanel::Start)
        .map(|h| (ShellPanel::Start, h))
        .or_else(|| open_panel_hwnd(ShellPanel::Search).map(|h| (ShellPanel::Search, h)))
}

pub fn search_is_open() -> bool {
    open_panel_hwnd(ShellPanel::Search).is_some()
}

pub fn start_is_open() -> bool {
    open_panel_hwnd(ShellPanel::Start).is_some()
}

/// Closes Search, if the press on its button hasn't already (#132). Escape
/// goes to it alone: nothing else is in front.
pub fn close_search() {
    if search_is_open() {
        crate::controls::system::send_keys(&[VK_ESCAPE.0]);
    }
}

/// Closes Start, if it is still open when its button is clicked again.
pub fn close_start() {
    if start_is_open() {
        crate::controls::system::send_keys(&[VK_ESCAPE.0]);
    }
}

/// Whether Windows' own taskbar alignment is centred (the Windows 11 default:
/// `TaskbarAl` absent or != 0) rather than left-aligned (`TaskbarAl == 0`).
pub fn windows_start_centered() -> bool {
    crate::controls::registry::read_number(
        w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"),
        w!("TaskbarAl"),
    ) != Some(0)
}

/// Live geometry of Windows' open Start menu CoreWindow.
#[derive(Clone, Copy, Debug)]
pub struct StartPanelInfo {
    pub rect: RectI,
    /// Actual DPI scale of the Start CoreWindow (`GetDpiForWindow / 96.0`).
    pub scale: f32,
    /// Live visual Start card bounding rect inside `rect`, measured via UI Automation when available.
    pub card: Option<RectI>,
}

/// Cached relative Start card offsets `(off_x, off_y, card_w, card_h)` for a given
/// `(hwnd, panel_w, panel_h, dpi)` so repeated 40ms positioning ticks don't re-walk UIA.
#[derive(Clone, Copy)]
struct CachedStartCard {
    key: (isize, i32, i32, u32),
    offsets: (i32, i32, i32, i32),
}

thread_local! {
    static UIA: RefCell<Option<IUIAutomation>> = const { RefCell::new(None) };
    static START_CARD_CACHE: Cell<Option<CachedStartCard>> = const { Cell::new(None) };
}

/// Releases the thread-local UI Automation COM interface before shutdown so it
/// is never dropped inside `LdrShutdownProcess`.
pub fn clear_uia() {
    UIA.with_borrow_mut(|u| *u = None);
    START_CARD_CACHE.set(None);
}

/// Responsive fallback Start card width in DIPs when UIA hasn't populated yet:
/// Windows 11 24H2/25H2 (build 26100+) switches between the 8-column (~836 DIP)
/// layout on wide displays and the 6-column (~640 DIP) layout on narrower/scaled
/// displays; earlier Windows 11 builds use 640 DIP.
pub fn windows_start_card_width_dip(panel_w_dip: f32, panel_h_dip: f32) -> f32 {
    static BUILD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let build = *BUILD.get_or_init(|| {
        use windows::Wdk::System::SystemServices::RtlGetVersion;
        use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
        let mut v = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
        let _ = unsafe { RtlGetVersion(&mut v) };
        v.dwBuildNumber
    });
    let base: f32 = if build >= 26100 && panel_w_dip >= 1500.0 && panel_h_dip >= 820.0 { 836.0 } else { 640.0 };
    base.min((panel_w_dip - 24.0).max(320.0))
}

/// Fast bounded UIA scan (depth <= 4, max 36 nodes) to measure the visible Start
/// card frame inside `StartMenuExperienceHost`'s full-width transparent `CoreWindow`.
fn measure_start_card(hwnd: HWND, panel: RectI, dpi: u32) -> Option<RectI> {
    let key = (hwnd.0 as isize, panel.width(), panel.height(), dpi);
    if let Some(hit) = START_CARD_CACHE.get().filter(|c| c.key == key) {
        let (ox, oy, cw, ch) = hit.offsets;
        return Some(RectI { left: panel.left + ox, top: panel.top + oy, right: panel.left + ox + cw, bottom: panel.top + oy + ch });
    }
    let scale = (dpi as f32 / 96.0).max(0.5);
    let min_w = (340.0 * scale).round() as i32;
    let max_w = panel.width() - (40.0 * scale).round() as i32;
    let min_h = (320.0 * scale).round() as i32;
    if max_w <= min_w || panel.height() < min_h {
        return None;
    }

    let card = UIA.with_borrow_mut(|slot| {
        if slot.is_none() {
            *slot = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok() };
        }
        let uia = slot.as_ref()?;
        let root = unsafe { uia.ElementFromHandle(hwnd).ok()? };
        let walker: IUIAutomationTreeWalker = unsafe { uia.ControlViewWalker().ok()? };
        let mut best: Option<(i64, RectI)> = None;
        let mut budget = 36u32;

        fn scan(
            walker: &IUIAutomationTreeWalker,
            el: &IUIAutomationElement,
            depth: u8,
            panel: RectI,
            min_w: i32,
            max_w: i32,
            min_h: i32,
            budget: &mut u32,
            best: &mut Option<(i64, RectI)>,
        ) {
            if depth > 4 || *budget == 0 {
                return;
            }
            let Ok(mut child) = (unsafe { walker.GetFirstChildElement(el) }) else {
                return;
            };
            let mut siblings = 0u8;
            while siblings < 12 && *budget > 0 {
                *budget -= 1;
                siblings += 1;
                if let Ok(r) = unsafe { child.CurrentBoundingRectangle() } {
                    let rect = RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
                    let w = rect.width();
                    let h = rect.height();
                    let inside = rect.left >= panel.left && rect.right <= panel.right && rect.top >= panel.top && rect.bottom <= panel.bottom;
                    if inside && w >= min_w && w <= max_w && h >= min_h && h <= panel.height() {
                        let area = i64::from(w) * i64::from(h);
                        if best.is_none_or(|(ba, _)| area > ba) {
                            *best = Some((area, rect));
                        }
                    } else if inside && w > max_w && h >= min_h {
                        // Still at full-canvas wrapper level; descend one level to reach the card.
                        scan(walker, &child, depth + 1, panel, min_w, max_w, min_h, budget, best);
                    }
                }
                match unsafe { walker.GetNextSiblingElement(&child) } {
                    Ok(next) => child = next,
                    Err(_) => break,
                }
            }
        }

        scan(&walker, &root, 0, panel, min_w, max_w, min_h, &mut budget, &mut best);
        best.map(|(_, r)| r)
    })?;

    START_CARD_CACHE.set(Some(CachedStartCard {
        key,
        offsets: (card.left - panel.left, card.top - panel.top, card.width(), card.height()),
    }));
    Some(card)
}

/// Moves `which` (Start or Search), when its CoreWindow is open (uncloaked),
/// to `spot` (its new top-left, physical px) without resizing it (`SWP_NOSIZE`).
/// Returns `true` while `which` is open.
fn move_shell_panel(which: ShellPanel, spot: impl FnOnce(RectI) -> Option<(i32, i32)>) -> bool {
    let Some(hwnd) = open_panel_hwnd(which) else {
        return false;
    };
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return true;
        }
        let Some((x, y)) = spot(RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom }) else { return true };
        if let Err(e) = SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) {
            crate::log::debug(&format!("taskbar: {which:?} stays where it is: {e}"));
        }
    }
    true
}

/// Moves Search, when it is in front, to `spot` (its new top-left, physical
/// px). Windows keeps it there the next times it opens.
pub fn move_search(spot: impl FnOnce(RectI) -> Option<(i32, i32)>) -> bool {
    move_shell_panel(ShellPanel::Search, spot)
}

/// Moves Windows' Start menu, when it is in front, to `spot` (its new
/// top-left, physical px) so its base aligns cleanly with the left edge of the
/// dock across any monitor size or DPI.
pub fn move_start(spot: impl FnOnce(StartPanelInfo) -> Option<(i32, i32)>) -> bool {
    let Some(hwnd) = open_panel_hwnd(ShellPanel::Start) else {
        START_CARD_CACHE.set(None);
        return false;
    };
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return true;
        }
        let rect = RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
        let dpi = GetDpiForWindow(hwnd);
        let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
        let card = measure_start_card(hwnd, rect, if dpi > 0 { dpi } else { 96 });
        let Some((x, y)) = spot(StartPanelInfo { rect, scale, card }) else { return true };
        if let Err(e) = SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) {
            crate::log::debug(&format!("taskbar: Start stays where it is: {e}"));
        }
    }
    true
}

/// Polls `done` for a short while; true once it holds.
fn wait_until(mut done: impl FnMut() -> bool) -> bool {
    const STEP: std::time::Duration = std::time::Duration::from_millis(15);
    const TRIES: u32 = 40;
    for _ in 0..TRIES {
        if done() {
            return true;
        }
        std::thread::sleep(STEP);
    }
    done()
}

pub fn minimize(h: isize) {
    unsafe {
        let _ = ShowWindow(HWND(h as *mut _), SW_MINIMIZE);
    }
}

/// Asks a window to close, as its own close button would.
pub fn close(h: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(h as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// Converts a user-facing opacity percentage (`100`, `85`, `70`, `50`, ...) into a Win32 alpha byte.
pub fn opacity_pct_to_alpha(pct: u8) -> u8 {
    match pct {
        100 => 255,
        85 => 217,
        70 => 179,
        50 => 128,
        other => ((other.clamp(20, 100) as f32 / 100.0) * 255.0).round() as u8,
    }
}

/// Returns true when window `h` currently has `WS_EX_TOPMOST`.
pub fn is_topmost(h: isize) -> bool {
    let hwnd = HWND(h as *mut _);
    unsafe { (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as isize) != 0 }
}

/// Pins or unpins window `h` above normal windows without stealing focus.
pub fn set_topmost(h: isize, on: bool) -> bool {
    let hwnd = HWND(h as *mut _);
    let insert = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    unsafe { SetWindowPos(hwnd, Some(insert), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE).is_ok() }
}

/// Reads the current layered alpha of window `h` (defaults to `255`).
pub fn get_opacity(h: isize) -> u8 {
    let hwnd = HWND(h as *mut _);
    unsafe {
        if (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_LAYERED.0 as isize) == 0 {
            return 255;
        }
        let mut alpha = 255u8;
        if GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), None).is_ok() {
            alpha
        } else {
            255
        }
    }
}

/// Applies layered transparency (`alpha` in `51..=255`) to window `h`.
pub fn set_opacity(h: isize, alpha: u8) -> bool {
    let hwnd = HWND(h as *mut _);
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if alpha == 255 {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as isize));
            return true;
        }
        if (ex & WS_EX_LAYERED.0 as isize) == 0 {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
        }
        SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha.max(51), LWA_ALPHA).is_ok()
    }
}

/// The foreground window, as a raw handle.
pub fn foreground() -> Option<isize> {
    let h = unsafe { GetForegroundWindow() };
    (!h.is_invalid()).then_some(h.0 as isize)
}

unsafe extern "system" fn on_cloak(_hook: HWINEVENTHOOK, _event: u32, hwnd: HWND, id_object: i32, id_child: i32, _thread: u32, _time: u32) {
    // Top-level windows only.
    if id_object != OBJID_WINDOW.0 || id_child != 0 || hwnd.is_invalid() || unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd {
        return;
    }
    let target = TARGET.get();
    if target != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(target as *mut _)), WM_APP_TASKS, WPARAM(hwnd.0 as usize), LPARAM(0));
        }
    }
}

/// Starts watching windows for `hwnd`: shell hook messages, and
/// `WM_APP_TASKS` (wParam = the window) when a window is cloaked or
/// uncloaked. Returns the shell hook's message id.
pub fn start(hwnd: HWND) -> u32 {
    TARGET.set(hwnd.0 as isize);
    unsafe {
        let _ = RegisterShellHookWindow(hwnd);
        if CLOAK_HOOK.get() == 0 {
            let h = SetWinEventHook(
                EVENT_OBJECT_CLOAKED,
                EVENT_OBJECT_UNCLOAKED,
                None,
                Some(on_cloak),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            CLOAK_HOOK.set(h.0 as isize);
        }
        RegisterWindowMessageW(w!("SHELLHOOK"))
    }
}

pub fn stop(hwnd: HWND) {
    unsafe {
        let _ = DeregisterShellHookWindow(hwnd);
        let h = CLOAK_HOOK.replace(0);
        if h != 0 {
            let _ = UnhookWinEvent(HWINEVENTHOOK(h as *mut _));
        }
    }
    TARGET.set(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::taskbar::tasks::TaskList;

    #[test]
    fn only_a_window_where_minimised_ones_go_is_parked() {
        assert!(parked_at(-32000, -32000));
        // Maximised on this screen, and on ones left of and above it.
        assert!(!parked_at(-8, -8) && !parked_at(-1928, -56) && !parked_at(-32000, 0));
    }

    /// A maximised window of ours put off-screen comes back maximised.
    #[test]
    #[ignore = "opens a window for a moment"]
    fn live_a_parked_window_comes_back() {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_MAXIMIZE, WS_OVERLAPPEDWINDOW, WS_VISIBLE};
        unsafe {
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("PixelPerch test"), WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_MAXIMIZE, 100, 100, 400, 300, None, None, None, None).unwrap();
            let _ = ShowWindow(h, SW_MAXIMIZE);
            let _ = SetWindowPos(h, None, PARKED_AT, PARKED_AT, 160, 28, SWP_NOZORDER | SWP_NOACTIVATE);
            assert!(is_parked(h) && IsZoomed(h).as_bool(), "set up as reported");
            activate(h.0 as isize);
            let (parked, zoomed) = (is_parked(h), IsZoomed(h).as_bool());
            let _ = DestroyWindow(h);
            assert!(!parked && zoomed, "parked {parked}, maximised {zoomed}");
        }
    }

    /// Live check on this PC (run with --ignored): counts only, never titles
    /// or program names.
    #[test]
    #[ignore]
    fn live_windows_group_into_buttons() {
        let all = enum_tasks();
        let mut t = TaskList::new();
        for w in all.clone() {
            t.upsert(w);
        }
        let with_id = all.iter().filter(|w| w.aumid.is_some()).count();
        let with_exe = all.iter().filter(|w| !w.exe.is_empty()).count();
        println!("windows {} (app id {with_id}, program {with_exe}), buttons {}", all.len(), t.groups().len());
        assert!(!all.is_empty());

        // Windows' own packaged shell processes always run: their windows
        // must report an app id through the process lookup.
        unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
            // SAFETY: lp is the &mut usize passed below, alive for the call.
            let n = unsafe { &mut *(lp.0 as *mut usize) };
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            if process_aumid(pid).is_some() {
                *n += 1;
            }
            BOOL(1)
        }
        let mut packaged = 0usize;
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut packaged as *mut usize as isize));
        }
        println!("top-level windows of packaged apps: {packaged}");
        assert!(packaged > 0);
    }

    #[test]
    fn a_process_that_cannot_be_opened_has_no_app_id() {
        // PixelPerch itself has a package identity on the owner's PC (for
        // notifications), so only processes that can't be opened are
        // certain to have none.
        assert_eq!(process_aumid(0), None);
        assert_eq!(process_aumid(u32::MAX), None);
    }

    #[test]
    fn start_and_search_are_told_apart_by_their_program() {
        assert_eq!(panel_of_exe(r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe"), Some(ShellPanel::Start));
        assert_eq!(panel_of_exe(r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe"), Some(ShellPanel::Search));
        assert_eq!(panel_of_exe(r"C:\Windows\explorer.exe"), None);
    }

    #[test]
    fn opacity_pct_maps_to_expected_alpha() {
        assert_eq!(opacity_pct_to_alpha(100), 255);
        assert_eq!(opacity_pct_to_alpha(85), 217);
        assert_eq!(opacity_pct_to_alpha(70), 179);
        assert_eq!(opacity_pct_to_alpha(50), 128);
        assert_eq!(opacity_pct_to_alpha(0), 51);
    }

}
