//! Native Win32 Window Snapper (0% idle CPU): snaps the active user window
//! into halves, centered 75%, maximize, or screen quadrants while compensating
//! Windows 11 invisible DWM resize borders.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
    SW_MAXIMIZE, SW_RESTORE, SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos, ShowWindow,
};

/// Target screen layout zone inside the monitor work area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapZone {
    LeftHalf,
    RightHalf,
    Center75,
    Maximize,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Computes the target pixel rectangle inside `work` for `zone`.
pub fn zone_rect(work: RECT, zone: SnapZone) -> RECT {
    let w = (work.right - work.left).max(1);
    let h = (work.bottom - work.top).max(1);
    let hw = w / 2;
    let hh = h / 2;
    match zone {
        SnapZone::LeftHalf => RECT { left: work.left, top: work.top, right: work.left + hw, bottom: work.bottom },
        SnapZone::RightHalf => RECT { left: work.left + hw, top: work.top, right: work.right, bottom: work.bottom },
        SnapZone::Center75 => {
            let cw = ((w as f32) * 0.75).round() as i32;
            let ch = ((h as f32) * 0.80).round() as i32;
            let left = work.left + (w - cw) / 2;
            let top = work.top + (h - ch) / 2;
            RECT { left, top, right: left + cw, bottom: top + ch }
        }
        SnapZone::Maximize => work,
        SnapZone::TopLeft => RECT { left: work.left, top: work.top, right: work.left + hw, bottom: work.top + hh },
        SnapZone::TopRight => RECT { left: work.left + hw, top: work.top, right: work.right, bottom: work.top + hh },
        SnapZone::BottomLeft => RECT { left: work.left, top: work.top + hh, right: work.left + hw, bottom: work.bottom },
        SnapZone::BottomRight => RECT { left: work.left + hw, top: work.top + hh, right: work.right, bottom: work.bottom },
    }
}

/// True when `hwnd` is a visible, non-minimized user window outside this process.
pub fn is_snappable(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == GetCurrentProcessId() {
            return false;
        }
        let mut buf = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut buf) as usize;
        if n == 0 {
            return false;
        }
        let cls = String::from_utf16_lossy(&buf[..n]);
        !matches!(
            cls.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow"
        )
    }
}

/// Moves/resizes `hwnd` into `zone` on its current monitor, compensating DWM shadow borders.
pub fn snap_window(hwnd: HWND, zone: SnapZone) -> bool {
    if !is_snappable(hwnd) {
        return false;
    }
    unsafe {
        if zone == SnapZone::Maximize {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            let _ = SetForegroundWindow(hwnd);
            return true;
        }
        if IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        let target = zone_rect(mi.rcWork, zone);

        // Compensate Windows 11 invisible DWM resize borders so visual edges sit flush.
        let mut wr = RECT::default();
        let mut fr = RECT::default();
        let (dl, dt, dr, db) = if GetWindowRect(hwnd, &mut wr).is_ok()
            && DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut fr as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            )
            .is_ok()
        {
            (fr.left - wr.left, fr.top - wr.top, wr.right - fr.right, wr.bottom - fr.bottom)
        } else {
            (0, 0, 0, 0)
        };

        let x = target.left - dl;
        let y = target.top - dt;
        let w = (target.right - target.left + dl + dr).max(120);
        let h = (target.bottom - target.top + dt + db).max(80);
        let ok = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE).is_ok();
        let _ = SetForegroundWindow(hwnd);
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_rect_partitions_work_area_cleanly() {
        let work = RECT { left: 100, top: 40, right: 1100, bottom: 840 };
        let l = zone_rect(work, SnapZone::LeftHalf);
        let r = zone_rect(work, SnapZone::RightHalf);
        assert_eq!((l.left, l.top, l.right, l.bottom), (100, 40, 600, 840));
        assert_eq!((r.left, r.top, r.right, r.bottom), (600, 40, 1100, 840));

        let c = zone_rect(work, SnapZone::Center75);
        assert_eq!(c.right - c.left, 750);
        assert_eq!(c.bottom - c.top, 640);
        assert_eq!(c.left, 225);
        assert_eq!(c.top, 120);

        assert_eq!(zone_rect(work, SnapZone::Maximize), work);

        let tl = zone_rect(work, SnapZone::TopLeft);
        let tr = zone_rect(work, SnapZone::TopRight);
        let bl = zone_rect(work, SnapZone::BottomLeft);
        let br = zone_rect(work, SnapZone::BottomRight);
        assert_eq!((tl.left, tl.top, tl.right, tl.bottom), (100, 40, 600, 440));
        assert_eq!((tr.left, tr.top, tr.right, tr.bottom), (600, 40, 1100, 440));
        assert_eq!((bl.left, bl.top, bl.right, bl.bottom), (100, 440, 600, 840));
        assert_eq!((br.left, br.top, br.right, br.bottom), (600, 440, 1100, 840));
    }
}
