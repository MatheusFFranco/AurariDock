//! Native fullscreen Color Picker (eyedropper) overlay with 9×9 pixel magnifier loupe.
//!
//! Captures a frozen snapshot of all monitors, lets the user pick any pixel with
//! `Left-Click` (`#RRGGBB`) or `Shift+Click` (`rgb(R, G, B)`), copies straight to
//! clipboard, and saves up to 8 recent swatches in `data\colors.json`.
//! Zero CPU when closed.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Once;

use serde::{Deserialize, Serialize};
use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_ESCAPE, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetCursorPos, GetWindowLongPtrW, HWND_TOPMOST,
    IDC_CROSS, IsWindow, LoadCursorW, PostMessageW, RegisterClassExW, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, WA_INACTIVE, WM_ACTIVATE, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_NCDESTROY,
    WM_RBUTTONUP, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use crate::clipboard::watch::{self, Payload};
use crate::config::{Backdrop, Rgba, Theme};
use crate::events::{AppEvent, EventSender};
use crate::i18n::tr;
use crate::kept;
use crate::layout::{RectF, RectI};
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::image::upload_pbgra;
use crate::render::island::IslandVisual;
use crate::tools::capture::{Shot, grab, whole};
use crate::ui::painter::{Align, TextCache, TextStyle, draw_on};

const CLASS: PCWSTR = w!("AurariDockColorPicker");
const MAX_HISTORY: usize = 8;
const GRID: i32 = 9;
const ZOOM_PX: f32 = 13.0;

thread_local! {
    static OPEN: Cell<isize> = const { Cell::new(0) };
}

/// One picked color stored in `data\colors.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickedColor {
    pub hex: String,
    pub rgb: String,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl PickedColor {
    pub fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self {
            hex: format!("#{r:02X}{g:02X}{b:02X}"),
            rgb: format!("rgb({r}, {g}, {b})"),
            r,
            g,
            b,
        }
    }

    pub fn rgba(&self) -> Rgba {
        Rgba(self.r, self.g, self.b, 0xFF)
    }
}

fn history_path() -> PathBuf {
    crate::config::data_dir().join("colors.json")
}

/// Loads up to 8 most recently picked colors.
pub fn load_history() -> Vec<PickedColor> {
    kept::read(&history_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Records a picked color at the front of history (deduplicated) and saves.
pub fn record_color(r: u8, g: u8, b: u8) -> PickedColor {
    let picked = PickedColor::from_rgb(r, g, b);
    let mut list = load_history();
    list.retain(|c| c.hex != picked.hex);
    list.insert(0, picked.clone());
    list.truncate(MAX_HISTORY);
    if let Ok(json) = serde_json::to_vec_pretty(&list) {
        let _ = kept::write(&history_path(), json);
    }
    picked
}

/// Samples `(r, g, b)` at virtual-screen coordinates `(sx, sy)` from a top-down BGRA `Shot`.
pub fn sample_bgra(shot: &Shot, sx: i32, sy: i32) -> (u8, u8, u8) {
    let w = shot.at.width();
    let h = shot.at.height();
    if w <= 0 || h <= 0 || shot.px.len() < 4 {
        return (0, 0, 0);
    }
    let x = (sx - shot.at.left).clamp(0, w - 1) as usize;
    let y = (sy - shot.at.top).clamp(0, h - 1) as usize;
    let i = (y * w as usize + x) * 4;
    if i + 3 >= shot.px.len() {
        return (0, 0, 0);
    }
    let b = shot.px[i];
    let g = shot.px[i + 1];
    let r = shot.px[i + 2];
    (r, g, b)
}

struct PickerWin {
    hwnd: HWND,
    dev: RenderDevice,
    tx: EventSender,
    visual: IslandVisual,
    text: TextCache,
    shot: Shot,
    picture: ID2D1Bitmap1,
    cursor: (i32, i32),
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

/// Opens the fullscreen eyedropper overlay (single-instance).
pub fn open(dev: &RenderDevice, tx: EventSender) {
    if OPEN.with(Cell::get) != 0 {
        return;
    }
    if let Err(e) = create(dev, tx) {
        log::debug(&format!("color picker failed: {e}"));
    }
}

fn create(dev: &RenderDevice, tx: EventSender) -> Result<()> {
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
            w!("Aurari Dock Color Picker"),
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
        let win = PickerWin {
            hwnd,
            dev: dev.clone(),
            tx,
            visual,
            text: TextCache::default(),
            shot,
            picture,
            cursor: (pt.x, pt.y),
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

fn state(hwnd: HWND) -> Option<&'static mut PickerWin> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PickerWin;
    unsafe { p.as_mut() }
}

/// Closes the color picker overlay if it is currently open.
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
        let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut PickerWin;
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
                let lx = (lp.0 & 0xFFFF) as i16 as i32;
                let ly = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
                w.cursor = (w.shot.at.left + lx, w.shot.at.top + ly);
                w.redraw();
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let (r, g, b) = sample_bgra(&w.shot, w.cursor.0, w.cursor.1);
                let picked = record_color(r, g, b);
                let shift = unsafe { GetKeyState(VK_SHIFT.0.into()) < 0 };
                let text = if shift { picked.rgb.clone() } else { picked.hex.clone() };
                let _ = watch::write(hwnd, Payload::Text(&text));
                w.tx.send(AppEvent::ColorsChanged);
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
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

impl PickerWin {
    fn redraw(&mut self) {
        let all: RectI = self.shot.at;
        let full = RectF { x: 0.0, y: 0.0, w: all.width() as f32, h: all.height() as f32 };
        let (sx, sy) = self.cursor;
        let lx = (sx - all.left) as f32;
        let ly = (sy - all.top) as f32;
        let (r, g, b) = sample_bgra(&self.shot, sx, sy);
        let picked = PickedColor::from_rgb(r, g, b);
        let theme = Theme {
            text: Rgba(0xFF, 0xFF, 0xFF, 0xFF),
            subtext: Rgba(0xC8, 0xCE, 0xDC, 0xFF),
            accent: self.accent,
            ..Theme::default()
        };
        let pic = self.picture.clone();
        let shot = &self.shot;
        let accent = self.accent;

        let res = draw_on(self.visual.content_surface(), &self.dev.dwrite, &self.text, &theme, 1.0, |p| {
            p.crisp_image(&pic, full);

            let loupe_side = GRID as f32 * ZOOM_PX;
            let card_w = loupe_side + 16.0;
            let card_h = loupe_side + 68.0;
            let mut cx = lx + 26.0;
            let mut cy = ly + 26.0;
            if cx + card_w > full.w - 12.0 {
                cx = lx - card_w - 26.0;
            }
            if cy + card_h > full.h - 12.0 {
                cy = ly - card_h - 26.0;
            }
            cx = cx.clamp(12.0, (full.w - card_w - 12.0).max(12.0));
            cy = cy.clamp(12.0, (full.h - card_h - 12.0).max(12.0));

            let card = RectF { x: cx, y: cy, w: card_w, h: card_h };
            p.round_rect(RectF { x: card.x + 2.0, y: card.y + 8.0, w: card.w, h: card.h }, 14.0, Rgba(0, 0, 0, 0x55));
            p.round_rect(card, 14.0, Rgba(0x14, 0x16, 0x1E, 0xF2));
            p.round_rect_stroke(card, 14.0, 1.2, Rgba(0xFF, 0xFF, 0xFF, 0x36));

            // 9×9 zoomed pixel magnifier grid
            let gx0 = card.x + 8.0;
            let gy0 = card.y + 8.0;
            let half = GRID / 2;
            for dy in -half..=half {
                for dx in -half..=half {
                    let (pr, pg, pb) = sample_bgra(shot, sx + dx, sy + dy);
                    let px_r = RectF {
                        x: gx0 + (dx + half) as f32 * ZOOM_PX,
                        y: gy0 + (dy + half) as f32 * ZOOM_PX,
                        w: ZOOM_PX,
                        h: ZOOM_PX,
                    };
                    p.round_rect(px_r, 0.0, Rgba(pr, pg, pb, 0xFF));
                    p.round_rect_stroke(px_r, 0.0, 0.5, Rgba(0xFF, 0xFF, 0xFF, 0x12));
                }
            }
            let grid_r = RectF { x: gx0, y: gy0, w: loupe_side, h: loupe_side };
            p.round_rect_stroke(grid_r, 4.0, 1.0, Rgba(0xFF, 0xFF, 0xFF, 0x32));
            let center_r = RectF {
                x: gx0 + half as f32 * ZOOM_PX,
                y: gy0 + half as f32 * ZOOM_PX,
                w: ZOOM_PX,
                h: ZOOM_PX,
            };
            p.round_rect_stroke(center_r, 1.0, 1.8, accent);

            // Live swatch + HEX + RGB readout
            let sw_r = RectF { x: card.x + 10.0, y: gy0 + loupe_side + 10.0, w: 28.0, h: 28.0 };
            p.round_rect(sw_r, 7.0, picked.rgba());
            p.round_rect_stroke(sw_r, 7.0, 1.0, Rgba(0xFF, 0xFF, 0xFF, 0x40));

            let hex_st = TextStyle { size: 13.0, weight: 700, color: theme.text, mono: true, ..TextStyle::default() };
            let rgb_st = TextStyle { size: 10.0, color: theme.subtext, mono: true, ..TextStyle::default() };
            p.text(&picked.hex, RectF { x: sw_r.x + 36.0, y: sw_r.y - 1.0, w: card.w - 54.0, h: 16.0 }, &hex_st);
            p.text(&picked.rgb, RectF { x: sw_r.x + 36.0, y: sw_r.y + 15.0, w: card.w - 54.0, h: 14.0 }, &rgb_st);

            let hint_st = TextStyle { size: 9.5, color: Rgba(0xA8, 0xB0, 0xC4, 0xFF), align: Align::Center, ellipsis: true, ..TextStyle::default() };
            p.text(
                tr("Click: HEX · Shift: RGB · Esc"),
                RectF { x: card.x + 4.0, y: card.y + card.h - 20.0, w: card.w - 8.0, h: 16.0 },
                &hint_st,
            );
        });
        if let Err(e) = res {
            log::debug(&format!("color picker draw failed: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_bgra_reads_rgb_and_clamps_edges() {
        let shot = Shot {
            at: RectI { left: 100, top: 50, right: 102, bottom: 52 },
            // 2×2 pixels in BGRA order
            px: vec![
                0x10, 0x20, 0x30, 0xFF, // (0,0) -> RGB(0x30, 0x20, 0x10)
                0x00, 0x80, 0xFF, 0xFF, // (1,0) -> RGB(0xFF, 0x80, 0x00)
                0xAA, 0xBB, 0xCC, 0xFF, // (0,1)
                0x01, 0x02, 0x03, 0xFF, // (1,1)
            ],
        };
        assert_eq!(sample_bgra(&shot, 100, 50), (0x30, 0x20, 0x10));
        assert_eq!(sample_bgra(&shot, 101, 50), (0xFF, 0x80, 0x00));
        assert_eq!(sample_bgra(&shot, 999, 999), (0x03, 0x02, 0x01));
        let p = PickedColor::from_rgb(0xFF, 0x80, 0x00);
        assert_eq!(p.hex, "#FF8000");
        assert_eq!(p.rgb, "rgb(255, 128, 0)");
    }
}
