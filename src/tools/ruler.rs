//! Native fullscreen Pixel Ruler / Screen Measure overlay.
//!
//! Captures a frozen snapshot of all monitors, shows live crosshair guides,
//! lets the user drag to measure `W × H px`, diagonal distance, and angle
//! (`Shift` snaps to horizontal/vertical axis), copies result on release.
//! Zero CPU when closed.

use std::cell::Cell;
use std::sync::Once;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_ESCAPE, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetCursorPos, GetWindowLongPtrW, HWND_TOPMOST,
    IDC_CROSS, IsWindow, LoadCursorW, PostMessageW, RegisterClassExW, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, WA_INACTIVE, WM_ACTIVATE, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCDESTROY, WM_RBUTTONUP, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use crate::clipboard::watch::{self, Payload};
use crate::config::{Backdrop, Rgba, Theme};
use crate::i18n::tr;
use crate::layout::{RectF, RectI};
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::image::upload_pbgra;
use crate::render::island::IslandVisual;
use crate::tools::capture::{Shot, grab, whole};
use crate::ui::painter::{Align, TextCache, TextStyle, draw_on};

const CLASS: PCWSTR = w!("AurariDockPixelRuler");

thread_local! {
    static OPEN: Cell<isize> = const { Cell::new(0) };
}

struct RulerWin {
    hwnd: HWND,
    dev: RenderDevice,
    visual: IslandVisual,
    text: TextCache,
    shot: Shot,
    picture: ID2D1Bitmap1,
    cursor: (f32, f32),
    start: Option<(f32, f32)>,
    accent: Rgba,
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

/// Opens the fullscreen Pixel Ruler overlay (single-instance).
pub fn open(dev: &RenderDevice) {
    if OPEN.with(Cell::get) != 0 {
        return;
    }
    if let Err(e) = create(dev) {
        log::debug(&format!("pixel ruler failed: {e}"));
    }
}

fn snap_end(start: (f32, f32), end: (f32, f32), snap: bool) -> (f32, f32) {
    if !snap {
        return end;
    }
    if (end.0 - start.0).abs() >= (end.1 - start.1).abs() {
        (end.0, start.1)
    } else {
        (start.0, end.1)
    }
}

fn create(dev: &RenderDevice) -> Result<()> {
    register_class();
    let all = whole();
    let shot = grab(all)?;
    let picture = upload_pbgra(dev, all.width() as u32, all.height() as u32, &shot.px)?;
    let accent = crate::app::load_startup_config().0.active_theme().accent;
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
        let instance = GetModuleHandleW(None)?.into();
        let hwnd = CreateWindowExW(
            ex,
            CLASS,
            w!("Aurari Dock Pixel Ruler"),
            WS_POPUP,
            all.left,
            all.top,
            all.width(),
            all.height(),
            None,
            None,
            Some(instance),
            None,
        )?;
        let built = (|| {
            let mut visual = IslandVisual::new(dev, hwnd)?;
            let solid = Theme { backdrop: Backdrop::Solid, tint: Rgba(0, 0, 0, 0xFF), accent, ..Theme::default() };
            visual.set_theme(&solid)?;
            visual.resize_content(dev, all.width() as f32, all.height() as f32)?;
            visual.set_shape(
                Vector2 { x: all.width() as f32, y: all.height() as f32 },
                Vector2 { x: 0.0, y: 0.0 },
                0.0,
                None,
                0.0,
                false,
            )?;
            Ok(visual)
        })();
        let visual = match built {
            Ok(v) => v,
            Err(e) => {
                let _ = DestroyWindow(hwnd);
                return Err(e);
            }
        };
        let win = RulerWin {
            hwnd,
            dev: dev.clone(),
            visual,
            text: TextCache::default(),
            shot,
            picture,
            cursor: ((pt.x - all.left) as f32, (pt.y - all.top) as f32),
            start: None,
            accent,
        };
        let ptr = Box::into_raw(Box::new(win));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        OPEN.with(|o| o.set(hwnd.0 as isize));
        if let Some(w) = ptr.as_mut() {
            w.redraw();
        }
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), all.left, all.top, all.width(), all.height(), SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}

fn state(hwnd: HWND) -> Option<&'static mut RulerWin> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut RulerWin;
    unsafe { p.as_mut() }
}

/// Closes the pixel ruler overlay if it is currently open.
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

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_CLOSE {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return LRESULT(0);
    }
    if msg == WM_NCDESTROY {
        let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut RulerWin;
        if !p.is_null() {
            let win = unsafe { Box::from_raw(p) };
            drop(win);
        }
        OPEN.with(|o| o.set(0));
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    if let Some(w) = state(hwnd) {
        match msg {
            WM_MOUSEMOVE => {
                let lx = (lp.0 & 0xFFFF) as i16 as f32;
                let ly = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
                w.cursor = (lx, ly);
                w.redraw();
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let lx = (lp.0 & 0xFFFF) as i16 as f32;
                let ly = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
                w.start = Some((lx, ly));
                w.cursor = (lx, ly);
                w.redraw();
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                if let Some(start) = w.start.take() {
                    let shift = unsafe { GetKeyState(VK_SHIFT.0.into()) < 0 };
                    let end = snap_end(start, w.cursor, shift);
                    let dx = (end.0 - start.0).abs().round() as i32;
                    let dy = (end.1 - start.1).abs().round() as i32;
                    if dx >= 2 || dy >= 2 {
                        let txt = if dy == 0 {
                            format!("{dx}px")
                        } else if dx == 0 {
                            format!("{dy}px")
                        } else {
                            format!("{dx}×{dy}px")
                        };
                        let _ = watch::write(hwnd, Payload::Text(&txt));
                    }
                    unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => {
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            WM_ACTIVATE if wp.0 as u32 & 0xFFFF == WA_INACTIVE => {
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

impl RulerWin {
    fn redraw(&mut self) {
        let all: RectI = self.shot.at;
        let full = RectF { x: 0.0, y: 0.0, w: all.width() as f32, h: all.height() as f32 };
        let pic = self.picture.clone();
        let accent = self.accent;
        let shift = unsafe { GetKeyState(VK_SHIFT.0.into()) < 0 };
        let cur = self.cursor;
        let start = self.start;
        let theme = Theme {
            text: Rgba(0xFF, 0xFF, 0xFF, 0xFF),
            subtext: Rgba(0xC8, 0xCE, 0xDC, 0xFF),
            accent,
            ..Theme::default()
        };

        let res = draw_on(self.visual.content_surface(), &self.dev.dwrite, &self.text, &theme, 1.0, |p| {
            p.crisp_image(&pic, full);
            p.round_rect(full, 0.0, Rgba(0, 0, 0, 0x24));

            let guide = Rgba(accent.0, accent.1, accent.2, 0x70);
            p.round_rect(RectF { x: 0.0, y: cur.1, w: full.w, h: 1.0 }, 0.0, guide);
            p.round_rect(RectF { x: cur.0, y: 0.0, w: 1.0, h: full.h }, 0.0, guide);

            if let Some(s) = start {
                let e = snap_end(s, cur, shift);
                let rx = s.0.min(e.0);
                let ry = s.1.min(e.1);
                let rw = (e.0 - s.0).abs();
                let rh = (e.1 - s.1).abs();
                if rw >= 1.0 && rh >= 1.0 {
                    let r = RectF { x: rx, y: ry, w: rw, h: rh };
                    p.round_rect(r, 0.0, Rgba(accent.0, accent.1, accent.2, 0x22));
                    p.round_rect_stroke(r, 0.0, 1.4, accent);
                }
                p.stroke(&[Vector2 { x: s.0, y: s.1 }, Vector2 { x: e.0, y: e.1 }], 2.0, accent);
                p.circle(s.0, s.1, 3.5, accent);
                p.circle(e.0, e.1, 3.5, theme.text);

                let diag = (rw * rw + rh * rh).sqrt();
                let deg = (e.1 - s.1).atan2(e.0 - s.0).to_degrees().abs();
                let lbl = format!("{} × {} px  ·  {:.0} px  ·  {:.0}°", rw.round() as i32, rh.round() as i32, diag, deg);
                let st = TextStyle { size: 12.0, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
                let pw = p.text_width(&lbl, &st).ceil() + 24.0;
                let px = (e.0 + 18.0).clamp(12.0, (full.w - pw - 12.0).max(12.0));
                let py = (e.1 + 18.0).clamp(12.0, (full.h - 42.0).max(12.0));
                let pill = RectF { x: px, y: py, w: pw, h: 28.0 };
                p.round_rect(pill, 14.0, Rgba(0x14, 0x16, 0x1E, 0xEC));
                p.round_rect_stroke(pill, 14.0, 1.0, accent);
                p.text(&lbl, pill, &st);
            } else {
                let lbl = tr("Drag to measure pixels · Shift snaps axis · Esc");
                let st = TextStyle { size: 12.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
                let pw = p.text_width(lbl, &st).ceil() + 28.0;
                let pill = RectF { x: (full.w - pw) / 2.0, y: 24.0, w: pw, h: 32.0 };
                p.round_rect(pill, 16.0, Rgba(0x14, 0x16, 0x1E, 0xEC));
                p.round_rect_stroke(pill, 16.0, 1.0, Rgba(0xFF, 0xFF, 0xFF, 0x2E));
                p.text(lbl, pill, &st);
            }
        });
        if let Err(e) = res {
            log::debug(&format!("pixel ruler draw failed: {e}"));
        }
    }
}
