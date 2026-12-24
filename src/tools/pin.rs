//! Floating `HWND_TOPMOST` Pin-to-Screen window rendered via Direct2D + Windows.UI.Composition.
//! Supports multiple simultaneous pinned captures with zero background threads and 0% idle CPU.

use std::sync::Once;

use windows::Foundation::Numerics::Vector2;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionDrawingSurface, CompositionStretch, ContainerVisual, SpriteVisual};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, GWLP_USERDATA, GetCursorPos, GetWindowLongPtrW, GetWindowRect, HWND_TOPMOST, IDC_SIZEALL,
    LoadCursorW, MF_SEPARATOR, MF_STRING, PostMessageW, RegisterClassExW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCDESTROY, WM_RBUTTONUP, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{Interface, PCWSTR, Result, w};

use super::capture::Shot;
use super::ocr;
use crate::clipboard::watch::{Payload, dib_from_bgra, write as clip_write};
use crate::config::{Rgba, Theme};
use crate::events::{AppEvent, EventSender};
use crate::layout::RectF;
use crate::render::device::RenderDevice;
use crate::render::image::upload_pbgra;
use crate::render::picture::{self, Format};
use crate::ui::painter::{Align, TextCache, TextStyle, draw_on};

const CLASS: PCWSTR = w!("AurariDockPin");
const WM_MOUSELEAVE: u32 = 0x02A3;
const MIN_DIM: f32 = 48.0;
const MAX_DIM: f32 = 3840.0;
const MIN_SCALE: f32 = 0.25;
const MAX_SCALE: f32 = 4.0;
const MIN_OPACITY: f32 = 0.20;
const OPACITY_STEP: f32 = 0.08;

const CMD_COPY_IMG: usize = 1;
const CMD_OCR: usize = 2;
const CMD_RESET_SIZE: usize = 3;
const CMD_OP_100: usize = 10;
const CMD_OP_85: usize = 11;
const CMD_OP_70: usize = 12;
const CMD_OP_50: usize = 13;
const CMD_CLOSE: usize = 99;

/// Clamps the scaled pinned window dimensions within safe interactive bounds.
pub fn clamp_pin_size(orig_w: u32, orig_h: u32, factor: f32) -> (i32, i32) {
    let f = factor.clamp(MIN_SCALE, MAX_SCALE);
    let w = (orig_w.max(1) as f32 * f).clamp(MIN_DIM, MAX_DIM).round() as i32;
    let h = (orig_h.max(1) as f32 * f).clamp(MIN_DIM, MAX_DIM).round() as i32;
    (w, h)
}

/// Adjusts pin opacity from a mouse wheel delta (`Ctrl`+scroll), clamped to `[0.20, 1.0]`.
pub fn next_opacity(cur: f32, wheel_delta: i32) -> f32 {
    let dir = if wheel_delta > 0 { 1.0 } else if wheel_delta < 0 { -1.0 } else { 0.0 };
    (cur + dir * OPACITY_STEP).clamp(MIN_OPACITY, 1.0)
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_SIZEALL).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

struct PinWin {
    hwnd: HWND,
    dev: RenderDevice,
    tx: EventSender,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    content: SpriteVisual,
    surface: CompositionDrawingSurface,
    text: TextCache,
    theme: Theme,
    shot: Shot,
    orig_size: (u32, u32),
    bmp: ID2D1Bitmap1,
    size: (i32, i32),
    zoom: f32,
    opacity: f32,
    hovered: bool,
    tracking: bool,
    dragging: bool,
    drag_cursor: (i32, i32),
    drag_win: (i32, i32),
    close_rect: RectF,
}

/// Opens a new floating always-on-top Pin-to-Screen window for `shot`.
pub fn open(shot: Shot, dev: &RenderDevice, tx: EventSender, theme: &Theme) -> Result<()> {
    let orig_w = shot.at.width().max(1) as u32;
    let orig_h = shot.at.height().max(1) as u32;
    let (win_w, win_h) = clamp_pin_size(orig_w, orig_h, 1.0);
    let bmp = upload_pbgra(dev, orig_w, orig_h, &shot.px)?;

    register_class();
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            w!("Aurari Pin"),
            WS_POPUP,
            shot.at.left,
            shot.at.top,
            win_w,
            win_h,
            None,
            None,
            Some(instance.into()),
            None,
        )?;

        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const std::ffi::c_void,
            size_of_val(&corner) as u32,
        );

        let c = &dev.compositor;
        let interop: ICompositorDesktopInterop = c.cast()?;
        let target = interop.CreateDesktopWindowTarget(hwnd, false)?;
        let root = c.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        root.SetOpacity(1.0)?;
        target.SetRoot(&root)?;
        let content = c.CreateSpriteVisual()?;
        root.Children()?.InsertAtTop(&content)?;

        let surface = dev.create_surface(win_w as f32, win_h as f32)?;
        let brush = c.CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        content.SetBrush(&brush)?;
        content.SetSize(Vector2 { x: win_w as f32, y: win_h as f32 })?;

        let mut win = Box::new(PinWin {
            hwnd,
            dev: dev.clone(),
            tx,
            _target: target,
            root,
            content,
            surface,
            text: TextCache::default(),
            theme: theme.clone(),
            shot,
            orig_size: (orig_w, orig_h),
            bmp,
            size: (win_w, win_h),
            zoom: 1.0,
            opacity: 1.0,
            hovered: false,
            tracking: false,
            dragging: false,
            drag_cursor: (0, 0),
            drag_win: (0, 0),
            close_rect: RectF::default(),
        });
        win.redraw();
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(std::cell::RefCell::new(*win))) as isize);
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    Ok(())
}

fn state(hwnd: HWND) -> Option<&'static std::cell::RefCell<PinWin>> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const std::cell::RefCell<PinWin>;
    unsafe { p.as_ref() }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCDESTROY {
        let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut std::cell::RefCell<PinWin>;
        if !p.is_null() {
            let win = unsafe { Box::from_raw(p).into_inner() };
            let dev = win.dev.clone();
            drop(win);
            dev.trim_memory(true);
        }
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

impl PinWin {
    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => self.close_now(),
            WM_LBUTTONDBLCLK | WM_MBUTTONUP => self.close_now(),
            WM_LBUTTONDOWN => {
                let (x, y) = ((lparam.0 & 0xFFFF) as i16 as f32, ((lparam.0 >> 16) & 0xFFFF) as i16 as f32);
                if self.hovered && self.close_rect.contains(x, y) {
                    self.close_now();
                    return Some(LRESULT(0));
                }
                let mut pt = POINT::default();
                let mut rc = RECT::default();
                unsafe {
                    if GetCursorPos(&mut pt).is_ok() && GetWindowRect(self.hwnd, &mut rc).is_ok() {
                        self.dragging = true;
                        self.drag_cursor = (pt.x, pt.y);
                        self.drag_win = (rc.left, rc.top);
                        SetCapture(self.hwnd);
                    }
                }
            }
            WM_MOUSEMOVE => {
                if !self.tracking {
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    self.tracking = unsafe { TrackMouseEvent(&mut t).is_ok() };
                }
                if !self.hovered {
                    self.hovered = true;
                    self.redraw();
                }
                if self.dragging {
                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                        let nx = self.drag_win.0 + (pt.x - self.drag_cursor.0);
                        let ny = self.drag_win.1 + (pt.y - self.drag_cursor.1);
                        unsafe {
                            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), nx, ny, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                        }
                    }
                }
            }
            WM_LBUTTONUP => {
                if self.dragging {
                    self.dragging = false;
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                if self.hovered && !self.dragging {
                    self.hovered = false;
                    self.redraw();
                }
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                if ctrl {
                    self.set_opacity(next_opacity(self.opacity, delta));
                } else {
                    let factor = if delta > 0 { 1.1 } else { 1.0 / 1.1 };
                    self.set_zoom((self.zoom * factor).clamp(MIN_SCALE, MAX_SCALE));
                }
            }
            WM_RBUTTONUP => self.show_context_menu(),
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn close_now(&self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    fn set_opacity(&mut self, op: f32) {
        self.opacity = op.clamp(MIN_OPACITY, 1.0);
        let _ = self.root.SetOpacity(self.opacity);
        self.redraw();
    }

    fn set_zoom(&mut self, zoom: f32) {
        let clamped = zoom.clamp(MIN_SCALE, MAX_SCALE);
        let (nw, nh) = clamp_pin_size(self.orig_size.0, self.orig_size.1, clamped);
        self.zoom = clamped;
        if (nw, nh) == self.size {
            self.redraw();
            return;
        }
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(self.hwnd, &mut rc) }.is_ok() {
            let cx = (rc.left + rc.right) / 2;
            let cy = (rc.top + rc.bottom) / 2;
            let nx = cx - nw / 2;
            let ny = cy - nh / 2;
            unsafe {
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), nx, ny, nw, nh, SWP_NOACTIVATE);
            }
        }
        if let Ok(surf) = self.dev.create_surface(nw as f32, nh as f32)
            && let Ok(brush) = self.dev.compositor.CreateSurfaceBrushWithSurface(&surf)
        {
            let _ = brush.SetStretch(CompositionStretch::None);
            let _ = brush.SetHorizontalAlignmentRatio(0.0);
            let _ = brush.SetVerticalAlignmentRatio(0.0);
            let _ = self.content.SetBrush(&brush);
            let _ = self.content.SetSize(Vector2 { x: nw as f32, y: nh as f32 });
            self.surface = surf;
        }
        self.size = (nw, nh);
        self.redraw();
    }

    fn copy_image(&self) {
        let (w, h) = self.orig_size;
        let ok = picture::factory()
            .and_then(|wic| picture::encode(&wic, w, h, &self.shot.px, Format::Png))
            .is_ok_and(|png| {
                let dib = dib_from_bgra(w, h, &self.shot.px);
                clip_write(self.hwnd, Payload::Image { png: &png, dib: &dib }).is_ok()
            });
        if ok {
            self.tx.send(AppEvent::Note {
                glyph: '\u{E8C8}',
                title: "Imagem copiada".into(),
                detail: "Captura fixada copiada para a área de transferência".into(),
            });
        }
    }

    fn show_context_menu(&mut self) {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }
        let cmd = unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            let _ = AppendMenuW(menu, MF_STRING, CMD_COPY_IMG, w!("Copiar imagem"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_OCR, w!("Ler texto (OCR)"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_RESET_SIZE, w!("Tamanho original (100%)"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_OP_100, w!("Opacidade 100%"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_OP_85, w!("Opacidade 85%"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_OP_70, w!("Opacidade 70%"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_OP_50, w!("Opacidade 50%"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_CLOSE, w!("Fechar (Esc)"));
            let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, None, self.hwnd, None).0 as usize;
            let _ = DestroyMenu(menu);
            picked
        };
        match cmd {
            CMD_COPY_IMG => self.copy_image(),
            CMD_OCR => ocr::run_async(Shot { at: self.shot.at, px: self.shot.px.clone() }, self.tx.clone()),
            CMD_RESET_SIZE => self.set_zoom(1.0),
            CMD_OP_100 => self.set_opacity(1.0),
            CMD_OP_85 => self.set_opacity(0.85),
            CMD_OP_70 => self.set_opacity(0.70),
            CMD_OP_50 => self.set_opacity(0.50),
            CMD_CLOSE => self.close_now(),
            _ => {}
        }
    }

    fn redraw(&mut self) {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let full = RectF { x: 0.0, y: 0.0, w, h };
        let bmp = &self.bmp;
        let theme = &self.theme;
        let hovered = self.hovered;
        let zoom_pct = (self.zoom * 100.0).round() as i32;
        let op_pct = (self.opacity * 100.0).round() as i32;
        let close_r = RectF { x: (w - 26.0).max(4.0), y: 6.0, w: 20.0, h: 20.0 };
        self.close_rect = close_r;

        let _ = draw_on(&self.surface, &self.dev.dwrite, &self.text, theme, 1.0, |p| {
            p.scaled_image(bmp, full);
            if hovered {
                p.round_rect_stroke(RectF { x: 0.75, y: 0.75, w: (w - 1.5).max(1.0), h: (h - 1.5).max(1.0) }, 8.0, 1.5, theme.accent);
                p.round_rect(close_r, 10.0, Rgba(0x14, 0x16, 0x1E, 0xD8));
                p.icon('\u{E711}', close_r, 9.5, Rgba(0xFF, 0xFF, 0xFF, 0xF0));

                let badge = format!("{zoom_pct}% · {op_pct}%");
                let st = TextStyle { size: 10.5, weight: 600, color: Rgba(0xFF, 0xFF, 0xFF, 0xF0), align: Align::Center, ..TextStyle::default() };
                let bw = (p.text_width(&badge, &st).ceil() + 14.0).min((w - 12.0).max(24.0));
                let br = RectF { x: (w - bw - 6.0).max(4.0), y: (h - 24.0).max(4.0), w: bw, h: 18.0 };
                p.round_rect(br, 9.0, Rgba(0x14, 0x16, 0x1E, 0xDC));
                p.text(&badge, br, &st);
            } else {
                p.round_rect_stroke(RectF { x: 0.5, y: 0.5, w: (w - 1.0).max(1.0), h: (h - 1.0).max(1.0) }, 8.0, 1.0, Rgba(0xFF, 0xFF, 0xFF, 0x26));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_pin_size_respects_bounds() {
        assert_eq!(clamp_pin_size(400, 300, 1.0), (400, 300));
        assert_eq!(clamp_pin_size(400, 300, 0.01), (100, 75)); // factor clamped to 0.25
        assert_eq!(clamp_pin_size(40, 20, 0.5), (48, 48)); // min dim enforced
        assert_eq!(clamp_pin_size(2000, 1000, 10.0), (3840, 3840)); // max dim + factor clamp
    }

    #[test]
    fn next_opacity_steps_and_clamps() {
        let down = next_opacity(1.0, -120);
        assert!((down - 0.92).abs() < 0.001);
        let up = next_opacity(down, 120);
        assert!((up - 1.0).abs() < 0.001);
        assert_eq!(next_opacity(0.20, -120), 0.20);
        assert_eq!(next_opacity(1.0, 120), 1.0);
    }
}
