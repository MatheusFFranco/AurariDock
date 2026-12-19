//! Pure geometry for the taskbar: where bars and flyouts go.

use crate::config::{BarEdge, BarMonitors};
use crate::layout::RectI;
use crate::monitors::MonitorInfo;

/// The screen edge a bar is on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Bottom,
    Top,
    Left,
    Right,
}

impl Side {
    /// A left or right bar runs top to bottom.
    pub fn is_vertical(self) -> bool {
        matches!(self, Side::Left | Side::Right)
    }
}

/// Windows' `ABE_*` edge numbers.
pub fn side_from_abe(edge: u32) -> Option<Side> {
    match edge {
        0 => Some(Side::Left),
        1 => Some(Side::Top),
        2 => Some(Side::Right),
        3 => Some(Side::Bottom),
        _ => None,
    }
}

/// The side to use: `Auto` follows Windows' own taskbar, else the bottom.
pub fn resolve_side(edge: BarEdge, windows: Option<Side>) -> Side {
    match edge {
        BarEdge::Auto => windows.unwrap_or(Side::Bottom),
        BarEdge::Bottom => Side::Bottom,
        BarEdge::Top => Side::Top,
        BarEdge::Left => Side::Left,
        BarEdge::Right => Side::Right,
    }
}

/// The bar's rectangle: a strip `thickness_dip` thick along one edge.
pub fn bar_rect(monitor: RectI, scale: f32, thickness_dip: f32, side: Side) -> RectI {
    let t = (thickness_dip * scale).round() as i32;
    match side {
        Side::Bottom => RectI { top: monitor.bottom - t, ..monitor },
        Side::Top => RectI { bottom: monitor.top + t, ..monitor },
        Side::Left => RectI { right: monitor.left + t, ..monitor },
        Side::Right => RectI { left: monitor.right - t, ..monitor },
    }
}

/// The strip a dock reserves along its edge: its thickness plus its gap on
/// both sides, so maximized windows stop beside the dock.
pub fn reserve_rect(monitor: RectI, scale: f32, thick_dip: f32, gap_dip: f32, side: Side) -> RectI {
    bar_rect(monitor, scale, thick_dip + 2.0 * gap_dip, side)
}

/// The dock window: `gap_dip` in from the screen-edge side of `area`,
/// centred along it, and never longer than it.
pub fn dock_rect(area: RectI, scale: f32, thick_dip: f32, gap_dip: f32, len_dip: f32, side: Side) -> RectI {
    let px = |d: f32| (d * scale).round() as i32;
    let (t, g) = (px(thick_dip), px(gap_dip));
    let span = if side.is_vertical() { area.bottom - area.top } else { area.right - area.left };
    let len = px(len_dip).min(span);
    let a = if side.is_vertical() { area.top } else { area.left } + (span - len) / 2;
    match side {
        Side::Bottom => RectI { left: a, top: area.bottom - g - t, right: a + len, bottom: area.bottom - g },
        Side::Top => RectI { left: a, top: area.top + g, right: a + len, bottom: area.top + g + t },
        Side::Left => RectI { left: area.left + g, top: a, right: area.left + g + t, bottom: a + len },
        Side::Right => RectI { left: area.right - g - t, top: a, right: area.right - g, bottom: a + len },
    }
}

/// Where a menu opened by a click on the dock itself hangs from: the
/// pointer (screen px), stretched across the dock's thickness so the menu
/// opens beside the dock rather than over it.
pub fn pointer_anchor(dock: RectI, x: i32, y: i32, vertical: bool) -> RectI {
    if vertical {
        RectI { top: y, bottom: y + 1, ..dock }
    } else {
        RectI { left: x, right: x + 1, ..dock }
    }
}

/// The monitors that should have a bar. `Focused` keeps only the focused
/// monitor (falling back to primary), `Primary` keeps only the primary monitor.
pub fn wanted_monitors(all: &[MonitorInfo], mode: BarMonitors, focused: Option<&str>) -> Vec<MonitorInfo> {
    match mode {
        BarMonitors::All => all.to_vec(),
        BarMonitors::Primary => all.iter().find(|m| m.primary).or(all.first()).cloned().into_iter().collect(),
        BarMonitors::Focused => focused
            .and_then(|id| all.iter().find(|m| m.id == id))
            .or_else(|| all.iter().find(|m| m.primary))
            .or(all.first())
            .cloned()
            .into_iter()
            .collect(),
    }
}

/// Bars to create (monitors without one) and bars to remove (by monitor
/// id, for monitors no longer wanted or unplugged).
pub fn reconcile(existing: &[String], wanted: &[MonitorInfo]) -> (Vec<MonitorInfo>, Vec<String>) {
    let create = wanted.iter().filter(|m| !existing.contains(&m.id)).cloned().collect();
    let remove = existing.iter().filter(|id| !wanted.iter().any(|m| &m.id == *id)).cloned().collect();
    (create, remove)
}

/// A `w`×`h` popup next to `anchor` on a bar at `side`, towards the middle
/// of the screen: above it (right edges aligned) on a bottom bar, below it
/// on a top bar, beside it (bottom edges aligned) on a left or right bar.
/// Kept inside the monitor.
pub fn flyout_rect(anchor: RectI, w: i32, h: i32, monitor: RectI, gap: i32, side: Side) -> RectI {
    let fit_x = |x: i32| x.min(monitor.right - w).max(monitor.left);
    let fit_y = |y: i32| y.min(monitor.bottom - h).max(monitor.top);
    let (left, top) = match side {
        Side::Bottom => (fit_x(anchor.right - w), (anchor.top - gap - h).max(monitor.top)),
        Side::Top => (fit_x(anchor.right - w), fit_y(anchor.bottom + gap)),
        Side::Left => (fit_x(anchor.right + gap), fit_y(anchor.bottom - h)),
        Side::Right => (fit_x(anchor.left - gap - w), fit_y(anchor.bottom - h)),
    };
    RectI { left, top, right: left + w, bottom: top + h }
}

/// A popup that belongs to one button (its label, its previews): next to it
/// as `flyout_rect`, but centred on it along the dock, `gap` from the screen's
/// ends.
pub fn beside(anchor: RectI, w: i32, h: i32, screen: RectI, gap: i32, side: Side) -> RectI {
    let mid = if side.is_vertical() {
        let y = (anchor.top + anchor.bottom + h) / 2;
        RectI { top: y, bottom: y, ..anchor }
    } else {
        let x = (anchor.left + anchor.right + w) / 2;
        RectI { left: x, right: x, ..anchor }
    };
    let inner = RectI { left: screen.left + gap, top: screen.top + gap, right: screen.right - gap, bottom: screen.bottom - gap };
    flyout_rect(mid, w, h, inner, gap, side)
}

/// Where a panel (Windows' Search) goes to stay `gap` px clear of a dock
/// along `side` in `area` and inside `screen`: its new top-left, or None when it is clear.
pub fn clear_of(panel: RectI, area: RectI, screen: RectI, side: Side, gap: i32) -> Option<(i32, i32)> {
    let across = |a0: i32, a1: i32, b0: i32, b1: i32| a0 < b1 && b0 < a1;
    let (w, h) = (panel.right - panel.left, panel.bottom - panel.top);
    let (x, y) = (panel.left, panel.top);
    let spot = match side {
        Side::Bottom if across(panel.left, panel.right, area.left, area.right) => {
            (x, y.min(area.top - gap - h).max(screen.top))
        }
        Side::Top if across(panel.left, panel.right, area.left, area.right) => {
            (x, y.max(area.bottom + gap).min((screen.bottom - h).max(screen.top)))
        }
        Side::Left if across(panel.top, panel.bottom, area.top, area.bottom) => {
            (x.max(area.right + gap).min((screen.right - w).max(screen.left)), y)
        }
        Side::Right if across(panel.top, panel.bottom, area.top, area.bottom) => {
            (x.min(area.left - gap - w).max(screen.left), y)
        }
        _ => (x, y),
    };
    (spot != (x, y)).then_some(spot)
}

/// Where Windows' Start menu goes so it stays clear of `dock` along `side`
/// and aligns its visual bottom-left corner with `dock`'s left edge inside
/// `screen`, using pure translation (`SWP_NOSIZE`) so Windows 11's UWP XAML
/// viewport is never clipped or distorted across monitors of different sizes/DPIs.
///
/// When `measured_card` is provided (exact live pixel rect of the visible Start
/// card inside `panel` from UI Automation), it aligns to the single pixel on
/// any Windows 11 layout (6-col, 8-col, Phone Link, any DPI/resolution).
/// Otherwise it falls back to responsive DPI-aware geometry (`panel_scale` and
/// `card_w_dip`).
#[allow(clippy::too_many_arguments)]
pub fn place_start_menu(
    panel: RectI,
    start_btn: RectI,
    dock: RectI,
    screen: RectI,
    side: Side,
    gap: i32,
    panel_scale: f32,
    centered: bool,
    card_w_dip: f32,
    measured_card: Option<RectI>,
) -> Option<(i32, i32)> {
    let scale = panel_scale.max(0.5);
    let px = |dip: f32| (dip * scale).round() as i32;
    let (pw, ph) = (panel.width(), panel.height());
    if pw <= 0 || ph <= 0 {
        return None;
    }

    let valid_measured = measured_card.filter(|c| {
        c.width() >= px(320.0)
            && c.height() >= px(280.0)
            && c.left >= panel.left
            && c.right <= panel.right
            && c.top >= panel.top
            && c.bottom <= panel.bottom
    });

    let full_canvas = pw >= (screen.width() - px(48.0)).max(px(900.0));
    let (card_w, card_offset_x, card_top_off, card_bottom_off) = if let Some(c) = valid_measured {
        (c.width(), c.left - panel.left, c.top - panel.top, c.bottom - panel.top)
    } else if full_canvas {
        let cw = px(card_w_dip).min(pw);
        let ox = if centered { (pw - cw) / 2 } else { px(12.0) };
        // Full-canvas Start already has ~12 DIP internal bottom padding.
        (cw, ox, 0, ph - px(12.0))
    } else {
        (pw, 0, 0, ph)
    };

    let clamp_card_x = |wanted: i32| {
        let min_x = screen.left + gap;
        let max_x = (screen.right - gap - card_w).max(min_x);
        wanted.clamp(min_x, max_x)
    };

    let (raw_x, y) = match side {
        Side::Bottom => {
            // Align the Start card's left edge directly with our dock's left edge.
            let card_x = clamp_card_x(dock.left);
            let target_card_bottom = dock.top - gap;
            let mut target_y = target_card_bottom - card_bottom_off;
            // Keep the Start card's top (search bar) on-screen on very short displays.
            // Full-canvas Windows 11 CoreWindows carry transparent empty padding above the card.
            let min_y = if valid_measured.is_some() {
                screen.top - card_top_off
            } else if full_canvas {
                screen.top - ph / 3
            } else {
                screen.top + gap
            };
            target_y = target_y.max(min_y);
            (card_x - card_offset_x, target_y)
        }
        Side::Top => {
            let card_x = clamp_card_x(dock.left);
            let target_y = if valid_measured.is_some() {
                let target_card_top = dock.bottom + gap;
                let max_y = screen.bottom - gap - card_bottom_off;
                (target_card_top - card_top_off).min(max_y)
            } else if full_canvas {
                panel.top
            } else {
                panel.top.max(dock.bottom + gap).min((screen.bottom - gap - ph).max(screen.top + gap))
            };
            (card_x - card_offset_x, target_y)
        }
        Side::Left => {
            let card_x = clamp_card_x(dock.right + gap);
            let target_y = if valid_measured.is_some() {
                let min_y = screen.top - card_top_off;
                let max_y = (screen.bottom - gap - card_bottom_off).max(min_y);
                (start_btn.top - card_top_off).clamp(min_y, max_y)
            } else if full_canvas {
                panel.top
            } else {
                let min_y = screen.top + gap;
                let max_y = (screen.bottom - gap - ph).max(min_y);
                start_btn.top.clamp(min_y, max_y)
            };
            (card_x - card_offset_x, target_y)
        }
        Side::Right => {
            let card_x = clamp_card_x(dock.left - gap - card_w);
            let target_y = if valid_measured.is_some() {
                let min_y = screen.top - card_top_off;
                let max_y = (screen.bottom - gap - card_bottom_off).max(min_y);
                (start_btn.top - card_top_off).clamp(min_y, max_y)
            } else if full_canvas {
                panel.top
            } else {
                let min_y = screen.top + gap;
                let max_y = (screen.bottom - gap - ph).max(min_y);
                start_btn.top.clamp(min_y, max_y)
            };
            (card_x - card_offset_x, target_y)
        }
    };

    // Keep CoreWindow's horizontal center strictly inside `screen` so Windows
    // never fires WM_DPICHANGED from an adjacent monitor with different scaling,
    // and cap extreme transparent overhang on ultrawide full-width docks.
    let min_panel_x = if full_canvas && pw >= screen.width() - px(48.0) && dock.left <= screen.left + px(4.0) {
        screen.left - pw / 4
    } else {
        screen.left + 1 - pw / 2
    };
    let max_panel_x = screen.right - 1 - pw / 2;
    let x = raw_x.clamp(min_panel_x.min(max_panel_x), min_panel_x.max(max_panel_x));

    ((x - panel.left).abs() > 1 || (y - panel.top).abs() > 1).then_some((x, y))
}

#[cfg(test)]
mod tests {
    #[test]
    fn start_menu_aligns_with_dock_left_across_screen_sizes_and_dpi() {
        use super::{Side, place_start_menu};
        use crate::layout::RectI;
        let screen = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        let dock = RectI { left: 400, top: 1020, right: 1520, bottom: 1072 };
        let start_btn = RectI { left: 410, top: 1024, right: 454, bottom: 1068 };

        // Full-width Windows 11 25H2 CoreWindow (1920x1048, 836 DIP card), centered alignment.
        let canvas = RectI { left: 0, top: 0, right: 1920, bottom: 1048 };
        let (x, y) = place_start_menu(canvas, start_btn, dock, screen, Side::Bottom, 8, 1.0, true, 836.0, None).unwrap();
        // Visual card bottom (y + ph - 12) clears dock.top (1020) by gap (8) -> 1012.
        assert_eq!(y + canvas.height() - 12, dock.top - 8);
        // Card left (x + (1920-836)/2 = x + 542) aligns cleanly with dock.left (400).
        assert_eq!(x + 542, dock.left);
        // Already positioned -> returns None (no jitter).
        let moved = RectI { left: x, top: y, right: x + canvas.width(), bottom: y + canvas.height() };
        assert_eq!(place_start_menu(moved, start_btn, dock, screen, Side::Bottom, 8, 1.0, true, 836.0, None), None);

        // Live UIA measured card on a 2560x1440 monitor at 1.25x DPI: exact pixel match.
        let big_screen = RectI { left: 0, top: 0, right: 2560, bottom: 1440 };
        let big_dock = RectI { left: 520, top: 1365, right: 2040, bottom: 1430 };
        let big_canvas = RectI { left: 0, top: 0, right: 2560, bottom: 1380 };
        let measured = RectI { left: 758, top: 480, right: 1802, bottom: 1364 };
        let (bx, by) = place_start_menu(big_canvas, start_btn, big_dock, big_screen, Side::Bottom, 10, 1.25, true, 836.0, Some(measured)).unwrap();
        assert_eq!(bx + (measured.left - big_canvas.left), big_dock.left);
        assert_eq!(by + (measured.bottom - big_canvas.top), big_dock.top - 10);

        // Secondary monitor on the left with negative coordinates (-1920..0, -150..930).
        let neg_screen = RectI { left: -1920, top: -150, right: 0, bottom: 930 };
        let neg_dock = RectI { left: -1520, top: 870, right: -400, bottom: 922 };
        let neg_canvas = RectI { left: -1920, top: -150, right: 0, bottom: 898 };
        let (nx, ny) = place_start_menu(neg_canvas, start_btn, neg_dock, neg_screen, Side::Bottom, 8, 1.0, true, 836.0, None).unwrap();
        assert_eq!(nx + 542, neg_dock.left);
        assert_eq!(ny + neg_canvas.height() - 12, neg_dock.top - 8);
        assert!(nx + neg_canvas.width() / 2 > neg_screen.left && nx + neg_canvas.width() / 2 < neg_screen.right);

        // Left-aligned Windows taskbar (TaskbarAl = 0): card sits 12px from canvas left.
        let (lx, ly) = place_start_menu(canvas, start_btn, dock, screen, Side::Bottom, 8, 1.0, false, 836.0, None).unwrap();
        assert_eq!(lx + 12, dock.left);
        assert_eq!(ly + canvas.height() - 12, dock.top - 8);

        // Compact popup Start window (non-full-width): sits directly over dock.left with `gap` above dock.
        let popup = RectI { left: 600, top: 300, right: 1240, bottom: 1050 };
        let (px, py) = place_start_menu(popup, start_btn, dock, screen, Side::Bottom, 8, 1.0, true, 836.0, None).unwrap();
        assert_eq!(px, dock.left);
        assert_eq!(py + popup.height(), dock.top - 8);

        // Left dock pushes Start to the right of the dock.
        let left_dock = RectI { left: 8, top: 200, right: 64, bottom: 880 };
        let left_btn = RectI { left: 12, top: 212, right: 60, bottom: 256 };
        let (rx, _) = place_start_menu(popup, left_btn, left_dock, screen, Side::Left, 8, 1.0, true, 836.0, None).unwrap();
        assert_eq!(rx, left_dock.right + 8);
    }
    #[test]
    fn search_is_lifted_just_clear_of_the_dock_and_left_alone_when_clear() {
        use super::{Side, clear_of};
        use crate::layout::RectI;
        let r = |left, top, right, bottom| RectI { left, top, right, bottom };
        let screen = r(0, 0, 1920, 1080);
        let search = r(0, 142, 1000, 1080);
        // A dock along the bottom, 70 px of room.
        assert_eq!(clear_of(search, r(0, 1010, 1920, 1080), screen, Side::Bottom, 10), Some((0, 62)));
        // Already above it, or beside it: stays.
        assert_eq!(clear_of(r(0, 62, 1000, 1000), r(0, 1010, 1920, 1080), screen, Side::Bottom, 10), None);
        assert_eq!(clear_of(search, r(1200, 1010, 1900, 1080), screen, Side::Bottom, 10), None);
        // Docks on the other edges push it the other ways.
        assert_eq!(clear_of(search, r(0, 0, 1920, 60), screen, Side::Top, 10), None, "below a top dock already");
        assert_eq!(clear_of(r(0, 0, 1000, 938), r(0, 0, 1920, 60), screen, Side::Top, 10), Some((0, 70)));
        assert_eq!(clear_of(search, r(0, 0, 60, 1080), screen, Side::Left, 10), Some((70, 142)));
        assert_eq!(clear_of(r(1000, 142, 1920, 1080), r(1860, 0, 1920, 1080), screen, Side::Right, 10), Some((930, 142)));
        // Short laptop screen clamps search top to screen.top instead of negative y.
        assert_eq!(clear_of(r(0, 50, 800, 768), r(0, 710, 1366, 768), r(0, 0, 1366, 768), Side::Bottom, 10), Some((0, 0)));
    }

    use super::*;
    use crate::config::{BarEdge, BarMonitors};
    use crate::layout::RectI;
    use crate::monitors::MonitorInfo;

    #[test]
    fn a_dock_menu_anchors_at_the_pointer_across_the_whole_dock() {
        let dock = RectI { left: 0, top: 300, right: 60, bottom: 800 };
        // Left dock: the full width, one pixel at the pointer's height.
        assert_eq!(pointer_anchor(dock, 1830, 412, true), RectI { left: 0, top: 412, right: 60, bottom: 413 });
        let bottom = RectI { left: 500, top: 1020, right: 1400, bottom: 1080 };
        assert_eq!(pointer_anchor(bottom, 700, 1050, false), RectI { left: 700, top: 1020, right: 701, bottom: 1080 });
    }

    fn mon(id: &str, left: i32, primary: bool) -> MonitorInfo {
        MonitorInfo { id: id.into(), rect: RectI { left, top: 0, right: left + 1920, bottom: 1080 }, scale: 1.0, primary }
    }

    #[test]
    fn bar_rect_is_a_bottom_strip_scaled_by_dpi() {
        let m = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert_eq!(bar_rect(m, 1.25, 48.0, Side::Bottom), RectI { left: 0, top: 1020, right: 1920, bottom: 1080 });
    }

    #[test]
    fn bar_rect_hugs_the_chosen_side() {
        let m = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert_eq!(bar_rect(m, 1.25, 48.0, Side::Left), RectI { left: 0, top: 0, right: 60, bottom: 1080 });
        assert_eq!(bar_rect(m, 1.25, 48.0, Side::Right), RectI { left: 1860, top: 0, right: 1920, bottom: 1080 });
        assert_eq!(bar_rect(m, 1.25, 48.0, Side::Top), RectI { left: 0, top: 0, right: 1920, bottom: 60 });
    }

    #[test]
    fn auto_edge_follows_windows_and_falls_back_to_the_bottom() {
        assert_eq!(resolve_side(BarEdge::Auto, side_from_abe(0)), Side::Left);
        assert_eq!(resolve_side(BarEdge::Auto, None), Side::Bottom);
        assert_eq!(resolve_side(BarEdge::Right, Some(Side::Left)), Side::Right);
    }

    #[test]
    fn dock_floats_in_the_middle_of_its_side() {
        let m = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert_eq!(dock_rect(m, 1.25, 48.0, 8.0, 400.0, Side::Bottom), RectI { left: 710, top: 1010, right: 1210, bottom: 1070 });
        assert_eq!(dock_rect(m, 1.25, 48.0, 8.0, 400.0, Side::Left), RectI { left: 10, top: 290, right: 70, bottom: 790 });
    }

    #[test]
    fn reserved_strip_is_the_dock_plus_both_gaps() {
        let m = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert_eq!(reserve_rect(m, 1.25, 48.0, 8.0, Side::Left), RectI { left: 0, top: 0, right: 80, bottom: 1080 });
    }

    #[test]
    fn flyout_opens_beside_a_left_bar() {
        let mon = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        let anchor = RectI { left: 0, top: 900, right: 60, bottom: 1000 };
        assert_eq!(flyout_rect(anchor, 400, 300, mon, 12, Side::Left), RectI { left: 72, top: 700, right: 472, bottom: 1000 });
    }

    #[test]
    fn a_buttons_popup_is_centred_on_it_and_stays_on_screen() {
        const SCREEN: RectI = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        let button = RectI { left: 0, top: 500, right: 45, bottom: 545 };
        let r = beside(button, 280, 200, SCREEN, 10, Side::Left);
        assert_eq!((r.left, (r.top + r.bottom) / 2), (55, 522));
        let low = RectI { top: 1030, bottom: 1075, ..button };
        assert_eq!(beside(low, 280, 200, SCREEN, 10, Side::Left).bottom, 1070);
        let below = RectI { left: 900, top: 1035, right: 945, bottom: 1080 };
        let r = beside(below, 280, 200, SCREEN, 10, Side::Bottom);
        assert_eq!((r.bottom, (r.left + r.right) / 2), (1025, 922));
    }

    #[test]
    fn primary_and_focused_modes_select_expected_monitors() {
        let all = vec![mon("A", 0, false), mon("B", 1920, true)];
        assert_eq!(wanted_monitors(&all, BarMonitors::Primary, None), vec![mon("B", 1920, true)]);
        assert_eq!(wanted_monitors(&all, BarMonitors::All, None), all);
        assert_eq!(wanted_monitors(&all, BarMonitors::Focused, Some("A")), vec![mon("A", 0, false)]);
        assert_eq!(wanted_monitors(&all, BarMonitors::Focused, None), vec![mon("B", 1920, true)]);
        let none_primary = vec![mon("A", 0, false)];
        assert_eq!(wanted_monitors(&none_primary, BarMonitors::Primary, None), none_primary);
    }

    #[test]
    fn reconcile_creates_new_and_removes_unplugged_monitors() {
        let (create, remove) = reconcile(&["A".to_string(), "B".to_string()], &[mon("B", 0, true), mon("C", 1920, false)]);
        assert_eq!(create, vec![mon("C", 1920, false)]);
        assert_eq!(remove, vec!["A".to_string()]);
    }

    #[test]
    fn flyout_sits_above_its_anchor_and_stays_on_screen() {
        let m = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        let anchor = RectI { left: 1800, top: 1032, right: 1900, bottom: 1080 };
        assert_eq!(flyout_rect(anchor, 400, 300, m, 12, Side::Bottom), RectI { left: 1500, top: 720, right: 1900, bottom: 1020 });
        let left = RectI { left: 10, top: 1032, right: 50, bottom: 1080 };
        assert_eq!(flyout_rect(left, 400, 300, m, 12, Side::Bottom).left, 0);
        let tall = flyout_rect(anchor, 400, 2000, m, 12, Side::Bottom);
        assert_eq!(tall.top, 0);
    }
}
