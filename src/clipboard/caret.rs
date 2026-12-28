//! Active text caret detection for positioning the `Alt+V` Clips popup right
//! where the user is typing. Strategy:
//! 1. UI Automation (`IUIAutomationTextPattern2::GetCaretRange`, then `TextPattern::GetSelection`)
//! 2. Win32 `GetGUIThreadInfo` caret rect
//! 3. Fallback to current mouse cursor (`GetCursorPos`)
//! Always clamped strictly inside the active monitor's work area.

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Ole::{SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationTextPattern, IUIAutomationTextPattern2,
    UIA_TextPattern2Id, UIA_TextPatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetCursorPos, GetGUIThreadInfo, GetSystemMetrics, GetWindowThreadProcessId,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};
use windows::core::BOOL;

thread_local! {
    static UIA: RefCell<Option<IUIAutomation>> = const { RefCell::new(None) };
}

/// Releases the thread-local UI Automation COM interface before shutdown so it
/// is never dropped inside `LdrShutdownProcess`.
pub fn clear_uia() {
    UIA.with_borrow_mut(|u| *u = None);
}

fn on_virtual_screen(x: i32, y: i32) -> bool {
    let left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let w = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
    let h = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);
    x >= left && x <= left + w && y >= top && y <= top + h
}

unsafe fn first_rect_bottom_left(arr: *mut windows::Win32::System::Com::SAFEARRAY) -> Option<(i32, i32)> {
    if arr.is_null() {
        return None;
    }
    let out = unsafe {
        let lb = SafeArrayGetLBound(arr, 1).ok()?;
        let ub = SafeArrayGetUBound(arr, 1).ok()?;
        if ub - lb + 1 < 4 {
            None
        } else {
            let mut vals = [0.0f64; 4];
            let mut ok = true;
            for (k, slot) in vals.iter_mut().enumerate() {
                let idx = lb + k as i32;
                if SafeArrayGetElement(arr, &idx, (slot as *mut f64).cast()).is_err() {
                    ok = false;
                    break;
                }
            }
            if ok && vals.iter().all(|v| v.is_finite()) {
                let x = vals[0].round() as i32;
                let y = (vals[1] + vals[3]).round() as i32;
                (on_virtual_screen(x, y) && (x != 0 || y != 0)).then_some((x, y))
            } else {
                None
            }
        }
    };
    unsafe {
        let _ = SafeArrayDestroy(arr);
    }
    out
}

fn uia_caret() -> Option<(i32, i32)> {
    UIA.with(|cell| {
        let mut guard = cell.borrow_mut();
        if guard.is_none() {
            *guard = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok() };
        }
        let uia = guard.as_ref()?;
        let el = unsafe { uia.GetFocusedElement().ok()? };

        // Prefer TextPattern2::GetCaretRange (supported by Chromium/Edge/VS Code/WPF/WinUI).
        if let Ok(pat2) = unsafe { el.GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id) } {
            let mut active = BOOL(0);
            if let Ok(range) = unsafe { pat2.GetCaretRange(&mut active) }
                && let Ok(arr) = unsafe { range.GetBoundingRectangles() }
                && let Some(pt) = unsafe { first_rect_bottom_left(arr) }
            {
                return Some(pt);
            }
        }

        // Fallback to TextPattern::GetSelection.
        if let Ok(pat) = unsafe { el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }
            && let Ok(sel) = unsafe { pat.GetSelection() }
            && unsafe { sel.Length().unwrap_or(0) } > 0
            && let Ok(range) = unsafe { sel.GetElement(0) }
            && let Ok(arr) = unsafe { range.GetBoundingRectangles() }
            && let Some(pt) = unsafe { first_rect_bottom_left(arr) }
        {
            return Some(pt);
        }

        None
    })
}

fn win32_caret(hwnd: HWND) -> Option<(i32, i32)> {
    if hwnd.is_invalid() {
        return None;
    }
    unsafe {
        let tid = GetWindowThreadProcessId(hwnd, None);
        if tid == 0 {
            return None;
        }
        let mut gui = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        GetGUIThreadInfo(tid, &mut gui).ok()?;
        if gui.hwndCaret.is_invalid() {
            return None;
        }
        if gui.rcCaret.right <= gui.rcCaret.left && gui.rcCaret.bottom <= gui.rcCaret.top {
            return None;
        }
        let mut pt = POINT { x: gui.rcCaret.left, y: gui.rcCaret.bottom };
        ClientToScreen(gui.hwndCaret, &mut pt).as_bool().then_some(())?;
        on_virtual_screen(pt.x, pt.y).then_some((pt.x, pt.y))
    }
}

fn cursor_pos() -> (i32, i32) {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}

/// Detects the best anchor point (physical screen px) near the active text caret,
/// falling back cleanly to the mouse cursor.
pub fn popup_anchor_px(prev_hwnd: HWND) -> (i32, i32) {
    uia_caret()
        .or_else(|| win32_caret(prev_hwnd))
        .unwrap_or_else(cursor_pos)
}

/// Returns the monitor work area containing screen point `pt`.
pub fn work_area_for_point(pt: (i32, i32)) -> RECT {
    unsafe {
        let mon = MonitorFromPoint(POINT { x: pt.0, y: pt.1 }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(mon, &mut info).as_bool() {
            info.rcWork
        } else {
            RECT { left: 0, top: 0, right: 1920, bottom: 1040 }
        }
    }
}

/// Places a `(w, h)` popup near `anchor`, flipping above/left when near screen edges
/// and strictly clamping within `work` (with a 10px margin).
pub fn place_popup_rect(anchor: (i32, i32), size_px: (i32, i32), work: RECT) -> (i32, i32, i32, i32) {
    let pad = 10;
    let ww = (work.right - work.left).max(160);
    let wh = (work.bottom - work.top).max(160);
    let pw = size_px.0.min(ww - pad * 2).max(120);
    let ph = size_px.1.min(wh - pad * 2).max(120);

    let mut x = anchor.0;
    let mut y = anchor.1 + 8;

    if y + ph > work.bottom - pad {
        y = anchor.1 - ph - 24;
    }
    if x + pw > work.right - pad {
        x = work.right - pw - pad;
    }

    let max_x = (work.right - pw - pad).max(work.left + pad);
    let max_y = (work.bottom - ph - pad).max(work.top + pad);
    x = x.clamp(work.left + pad, max_x);
    y = y.clamp(work.top + pad, max_y);

    (x, y, pw, ph)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_popup_positions_near_caret_and_flips_at_edges() {
        let work = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        let size = (364, 448);

        let (x, y, w, h) = place_popup_rect((400, 300), size, work);
        assert_eq!((x, y, w, h), (400, 308, 364, 448));

        // Near bottom-right: flips above and clamps left.
        let (x2, y2, _, _) = place_popup_rect((1850, 980), size, work);
        assert!(x2 + size.0 <= work.right - 10);
        assert!(y2 < 980 && y2 >= work.top + 10);

        // Outside top-left: clamped cleanly.
        let (x3, y3, _, _) = place_popup_rect((-50, -30), size, work);
        assert_eq!((x3, y3), (10, 10));

        // Tiny monitor: shrinks safely without panicking.
        let tiny = RECT { left: 0, top: 0, right: 300, bottom: 300 };
        let (xt, yt, wt, ht) = place_popup_rect((100, 100), size, tiny);
        assert!(xt >= 10 && xt + wt <= 290);
        assert!(yt >= 10 && yt + ht <= 290);
    }
}
