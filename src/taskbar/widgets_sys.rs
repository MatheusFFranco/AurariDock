//! Inline Direct2D painters for System (23), Media & Audio (6), and Apps & Files (7)
//! Smart Dock widget slots.

use std::f32::consts::TAU;

use chrono::{Datelike, Local, Timelike};
use windows::Foundation::Numerics::Vector2;

use super::net::short_rate;
use super::slots::{SlotSpec, SlotVariant, WidgetData, WidgetId, load_color, paint_pill_glow, temp_color};
use crate::config::{Rgba, Theme};
use crate::controls::panel::{battery_color, battery_glyph};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::ui::painter::{Align, Painter, TextStyle};

/// Paints any System, Media & Audio, or Apps & Files widget pill.
pub fn paint_system(p: &mut Painter, pill: RectF, slot: &SlotSpec, data: &WidgetData, theme: &Theme, accent: Rgba, compact: bool) {
    match slot.id {
        WidgetId::GpuTemp => {
            let col = temp_color(data.telemetry.gpu_temp_c, theme);
            let label = data.telemetry.gpu_temp_c.map_or_else(|| "--°".into(), |t| format!("{t}°"));
            draw_metric_pill(p, pill, '\u{E9CA}', col, &label, None, theme, compact);
        }
        WidgetId::Cpu => {
            let pct = data.telemetry.cpu_pct;
            let col = load_color(pct, accent);
            draw_ring_pill(p, pill, pct as f32 / 100.0, col, &format!("{pct}%"), '\u{E950}', theme, compact);
        }
        WidgetId::Ram => {
            let pct = data.telemetry.ram_pct;
            let col = load_color(pct, accent);
            draw_ring_pill(p, pill, pct as f32 / 100.0, col, &format!("{pct}%"), '\u{E964}', theme, compact);
        }
        WidgetId::TopCpu => {
            let top = data.telemetry.top_cpu.first();
            let text = match top {
                Some(pr) => format!("{} {:.0}%", short_name(&pr.name, 7), pr.cpu_pct),
                None => tr("CPU").into(),
            };
            draw_metric_pill(p, pill, '\u{E9D9}', accent, &text, None, theme, compact);
        }
        WidgetId::TopRam => {
            let top = data.telemetry.top_ram.first();
            let text = match top {
                Some(pr) => format!("{} {}", short_name(&pr.name, 6), short_mb(pr.mem_bytes)),
                None => tr("RAM").into(),
            };
            draw_metric_pill(p, pill, '\u{E964}', accent, &text, None, theme, compact);
        }
        WidgetId::Network => draw_network_pill(p, pill, data, theme, accent, compact),
        WidgetId::Battery => draw_battery_default(p, pill, data.battery, theme, compact),
        WidgetId::BatteryRing => draw_battery_ring(p, pill, data.battery, theme),
        WidgetId::BatteryCore => draw_battery_core(p, pill, data.battery, theme),
        WidgetId::BatteryDots => draw_battery_dots(p, pill, data.battery, theme, compact),
        WidgetId::BatteryGauge => draw_battery_gauge(p, pill, data.battery, theme),
        WidgetId::QuickToggles => draw_quick_toggles(p, pill, theme, accent, compact),
        WidgetId::Brightness => {
            let pct = data.telemetry.brightness_pct;
            let label = pct.map_or_else(|| "--".into(), |v| format!("{v}%"));
            let bar = pct.map(|v| (v as f32 / 100.0, Rgba(0xFF, 0xCF, 0x5C, 0xFF)));
            draw_metric_pill(p, pill, '\u{E706}', Rgba(0xFF, 0xCF, 0x5C, 0xFF), &label, bar, theme, compact);
        }
        WidgetId::Dnd => {
            let on = data.telemetry.dnd;
            let col = if on { Rgba(0xA7, 0x8B, 0xFA, 0xFF) } else { theme.subtext };
            if on {
                paint_pill_glow(p, pill, col, 0x36);
                let r = 9.0_f32.min(pill.h / 2.0);
                p.round_rect_stroke(pill, r, 0.9, Rgba(col.0, col.1, col.2, 0x88));
            }
            p.icon(if on { '\u{E708}' } else { '\u{EA8F}' }, pill, 13.5, col);
        }
        WidgetId::Notifications => {
            let n = data.unread_notifs;
            let col = if n > 0 { accent } else { theme.subtext };
            if compact || n == 0 {
                p.icon('\u{EA8F}', pill, 13.5, col);
            } else {
                paint_pill_glow(p, pill, accent, 0x2E);
                p.icon('\u{EA8F}', RectF { x: pill.x + 5.0, w: 15.0, ..pill }, 12.5, accent);
                let txt = if n > 99 { "99+".into() } else { n.to_string() };
                super::slots::paint_fitted_badge(p, pill.x + pill.w - 4.5, pill.y + pill.h / 2.0, 15.0, (pill.w - 25.0).max(18.0), accent, &txt);
            }
        }
        WidgetId::ThemeToggle => {
            let dark = data.telemetry.dark_mode;
            let (g, col) = if dark {
                ('\u{E708}', Rgba(0xA7, 0xC7, 0xFF, 0xFF))
            } else {
                ('\u{E706}', Rgba(0xFF, 0xCF, 0x5C, 0xFF))
            };
            paint_pill_glow(p, pill, col, 0x26);
            p.icon(g, pill, 13.5, col);
        }
        WidgetId::Keyboard => p.icon('\u{E765}', pill, 13.5, theme.text),
        WidgetId::DayProgress => {
            let (frac, label) = day_progress();
            draw_progress_dots(p, pill, frac, &label, accent, theme, compact);
        }
        WidgetId::MonthProgress => {
            let (frac, label) = month_progress();
            draw_progress_dots(p, pill, frac, &label, accent, theme, compact);
        }
        WidgetId::YearProgress => {
            let (frac, label) = year_progress();
            draw_progress_dots(p, pill, frac, &label, accent, theme, compact);
        }
        WidgetId::Awake => {
            let on = data.awake;
            let amber = Rgba(0xFF, 0xC4, 0x4D, 0xFF);
            let col = if on { amber } else { theme.subtext };
            if on {
                paint_pill_glow(p, pill, amber, 0x3A);
                let r = 9.0_f32.min(pill.h / 2.0);
                p.round_rect_stroke(pill, r, 0.9, Rgba(amber.0, amber.1, amber.2, 0x99));
            }
            if compact || !on {
                p.icon('\u{EC32}', pill, 13.5, col);
            } else {
                p.icon('\u{EC32}', RectF { x: pill.x + 6.0, w: 15.0, ..pill }, 12.5, amber);
                let st = TextStyle { size: 9.5, weight: 700, color: amber, align: Align::Center, ..TextStyle::default() };
                p.text(tr("ON"), RectF { x: pill.x + 21.0, w: (pill.w - 26.0).max(14.0), ..pill }, &st);
            }
        }
        WidgetId::PowerPlan => {
            use super::metrics::PowerPlanKind;
            let (glyph, col, label) = match data.telemetry.power_plan {
                PowerPlanKind::PowerSaver => ('\u{EC0A}', Rgba(0x52, 0xD1, 0x7A, 0xFF), "Eco"),
                PowerPlanKind::Balanced => ('\u{E945}', accent, "Bal"),
                PowerPlanKind::HighPerformance => ('\u{E945}', Rgba(0xFF, 0x8A, 0x4C, 0xFF), "Max"),
                PowerPlanKind::Custom => ('\u{E945}', accent, "Usr"),
            };
            draw_metric_pill(p, pill, glyph, col, label, None, theme, compact);
        }
        WidgetId::BluetoothBattery => {
            let bat = data.telemetry.bt_devices.iter().find_map(|d| d.battery);
            let col = match bat {
                Some(b) if b <= 20 => Rgba(0xFF, 0x5C, 0x5C, 0xFF),
                Some(b) if b <= 40 => Rgba(0xFF, 0xB8, 0x4D, 0xFF),
                Some(_) => Rgba(0x52, 0xD1, 0x7A, 0xFF),
                None => theme.subtext,
            };
            let label = bat.map_or_else(|| "--".into(), |b| format!("{b}%"));
            draw_metric_pill(p, pill, '\u{E702}', col, &label, None, theme, compact);
        }
        WidgetId::Ping => {
            let ms = data.telemetry.ping_ms;
            let col = match ms {
                Some(v) if v < 45 => Rgba(0x52, 0xD1, 0x7A, 0xFF),
                Some(v) if v < 110 => Rgba(0xFF, 0xB8, 0x4D, 0xFF),
                Some(_) => Rgba(0xFF, 0x5C, 0x5C, 0xFF),
                None => theme.subtext,
            };
            paint_pill_glow(p, pill, col, 0x22);
            if compact {
                p.circle(pill.x + pill.w / 2.0, pill.y + pill.h / 2.0, 4.5, col);
            } else {
                p.circle(pill.x + 10.5, pill.y + pill.h / 2.0, 3.6, col);
                let label = ms.map_or_else(|| "--".into(), |v| format!("{v}ms"));
                let st = TextStyle { size: 10.8, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
                p.text(&label, RectF { x: pill.x + 16.0, w: (pill.w - 20.0).max(16.0), ..pill }, &st);
            }
        }
        WidgetId::Media | WidgetId::MediaCompact | WidgetId::MediaMini | WidgetId::MediaBar => {
            draw_media_pill(p, pill, slot.id, data.media.as_ref(), theme, accent, compact);
        }
        WidgetId::Audio => {
            let (vol, muted) = data.volume.unwrap_or((0.0, false));
            let pct = (vol * 100.0).round().clamp(0.0, 100.0) as u8;
            let (glyph, col) = if muted || pct == 0 {
                ('\u{E74F}', Rgba(0xFF, 0x6B, 0x6B, 0xFF))
            } else if pct < 34 {
                ('\u{E993}', theme.text)
            } else if pct < 67 {
                ('\u{E994}', theme.text)
            } else {
                ('\u{E995}', accent)
            };
            let label = if muted { "0%".into() } else { format!("{pct}%") };
            draw_metric_pill(p, pill, glyph, col, &label, None, theme, compact);
        }
        WidgetId::Mic => {
            let muted = data.mic_muted.unwrap_or(false);
            let (g, col) = if muted {
                ('\u{EC54}', Rgba(0xFF, 0x6B, 0x6B, 0xFF))
            } else if data.mic_in_use {
                ('\u{E720}', accent)
            } else {
                ('\u{E720}', theme.text)
            };
            if muted || data.mic_in_use {
                paint_pill_glow(p, pill, col, 0x36);
                let r = 9.0_f32.min(pill.h / 2.0);
                p.round_rect_stroke(pill, r, 0.9, Rgba(col.0, col.1, col.2, 0x88));
            }
            p.icon(g, pill, 13.5, col);
        }
        WidgetId::Storage => {
            let disk = data.telemetry.disks.first();
            let pct = disk.map_or(0, |d| d.pct);
            let col = load_color(pct, accent);
            let label = match disk {
                Some(d) if slot.variant == SlotVariant::Default => format!("{} {}%", d.letter, d.pct),
                Some(d) => format!("{}%", d.pct),
                None => "--".into(),
            };
            draw_metric_pill(p, pill, '\u{EDA2}', col, &label, Some((pct as f32 / 100.0, col)), theme, compact);
        }
        WidgetId::RecycleBin => {
            let count = data.telemetry.recycle_items;
            let col = if count > 0 { accent } else { theme.subtext };
            if compact || count == 0 {
                p.icon('\u{E74D}', pill, 13.5, col);
            } else {
                paint_pill_glow(p, pill, accent, 0x26);
                p.icon('\u{E74D}', RectF { x: pill.x + 5.0, w: 15.0, ..pill }, 12.5, accent);
                let text = if count > 99 { "99+".into() } else { count.to_string() };
                super::slots::paint_fitted_badge(p, pill.x + pill.w - 4.5, pill.y + pill.h / 2.0, 15.0, (pill.w - 25.0).max(18.0), accent, &text);
            }
        }
        WidgetId::Recent => p.icon('\u{E81C}', pill, 13.5, theme.text),
        WidgetId::Search => p.icon('\u{E721}', pill, 13.5, accent),
        WidgetId::Commands => p.icon('\u{E756}', pill, 13.5, accent),
        WidgetId::Screenshot => p.icon('\u{E722}', pill, 13.5, theme.text),
        WidgetId::ColorPicker => {
            let sw = data.recent_colors.first().map_or(accent, |c| c.rgba());
            if compact {
                p.icon('\u{EF3C}', pill, 13.5, sw);
            } else {
                p.icon('\u{EF3C}', RectF { x: pill.x + 6.0, w: 16.0, ..pill }, 12.5, theme.text);
                let cx = pill.x + pill.w - 13.0;
                let cy = pill.y + pill.h / 2.0;
                p.circle(cx, cy, 6.0, sw);
                p.round_rect_stroke(RectF { x: cx - 6.0, y: cy - 6.0, w: 12.0, h: 12.0 }, 6.0, 1.0, Rgba(0xFF, 0xFF, 0xFF, 0x44));
            }
        }
        WidgetId::PixelRuler => p.icon('\u{ECC6}', pill, 13.5, accent),
        WidgetId::Studio => {
            paint_pill_glow(p, pill, accent, 0x22);
            if compact {
                crate::ui::brand::draw_aurari_mark(p, RectF { x: pill.x + (pill.w - 16.0) / 2.0, y: pill.y + (pill.h - 16.0) / 2.0, w: 16.0, h: 16.0 });
            } else {
                crate::ui::brand::draw_aurari_mark(p, RectF { x: pill.x + 6.0, y: pill.y + (pill.h - 15.0) / 2.0, w: 15.0, h: 15.0 });
                let st = TextStyle { size: 10.8, weight: 700, color: theme.text, align: Align::Left, ellipsis: true, ..TextStyle::default() };
                p.text("Studio", RectF { x: pill.x + 24.0, w: (pill.w - 29.0).max(16.0), ..pill }, &st);
            }
        }
        WidgetId::WindowSnap => p.icon('\u{E737}', pill, 13.5, accent),
        _ => {}
    }
}

/// Points along a circular arc from `start_deg` (0 = 12 o'clock) clockwise by `sweep_deg`.
pub fn arc_points(cx: f32, cy: f32, r: f32, start_deg: f32, sweep_deg: f32, steps: usize) -> Vec<Vector2> {
    let n = steps.max(2);
    (0..=n)
        .map(|i| {
            let rad = (start_deg + sweep_deg * i as f32 / n as f32).to_radians();
            let (sin, cos) = rad.sin_cos();
            Vector2 { x: cx + r * sin, y: cy - r * cos }
        })
        .collect()
}

fn draw_ring_pill(p: &mut Painter, pill: RectF, frac: f32, col: Rgba, label: &str, glyph: char, theme: &Theme, compact: bool) {
    paint_pill_glow(p, pill, col, 0x26);
    if compact {
        let r = (pill.w.min(pill.h) * 0.34).max(5.0);
        let (cx, cy) = (pill.x + pill.w / 2.0, pill.y + pill.h / 2.0);
        p.arc(cx, cy, r, 0.0, 360.0, 2.3, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x28));
        if frac > 0.01 {
            p.arc(cx, cy, r, 0.0, 360.0 * frac.clamp(0.0, 1.0), 2.4, col);
        }
        p.icon(glyph, pill, 9.5, theme.text);
        return;
    }
    let r = ((pill.h - 10.0) / 2.0).clamp(6.0, 10.0);
    let (cx, cy) = (pill.x + 6.5 + r, pill.y + pill.h / 2.0);
    p.arc(cx, cy, r, 0.0, 360.0, 2.3, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x26));
    if frac > 0.01 {
        let sweep = 360.0 * frac.clamp(0.0, 1.0);
        p.arc(cx, cy, r, 0.0, sweep, 2.5, col);
    }
    let text_x = cx + r + 5.0;
    let st = TextStyle { size: 11.0, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
    p.text(label, RectF { x: text_x, y: pill.y, w: (pill.x + pill.w - text_x - 4.0).max(8.0), h: pill.h }, &st);
}

fn draw_network_pill(p: &mut Painter, pill: RectF, data: &WidgetData, theme: &Theme, accent: Rgba, compact: bool) {
    if compact {
        p.icon('\u{E839}', pill, 13.5, accent);
        return;
    }
    let spark_w = 24.0;
    let spark_r = RectF { x: pill.x + 5.0, y: pill.y + 6.0, w: spark_w, h: (pill.h - 12.0).max(8.0) };
    if data.telemetry.net_history.len() >= 2 {
        p.compact_sparkline(&data.telemetry.net_history, super::metrics::NET_SPARK_CAP, spark_r, accent);
    } else {
        p.icon('\u{E839}', RectF { x: pill.x + 4.0, y: pill.y, w: 18.0, h: pill.h }, 12.0, accent);
    }
    let tx = spark_r.x + spark_r.w + 4.0;
    let tw = (pill.x + pill.w - tx - 4.0).max(16.0);
    let half = pill.h / 2.0;
    let st_dn = TextStyle { size: 9.5, weight: 600, color: theme.text, align: Align::Right, mono: true, ..TextStyle::default() };
    let st_up = TextStyle { size: 9.5, weight: 500, color: theme.subtext, align: Align::Right, mono: true, ..TextStyle::default() };
    p.text(&format!("↓{}", short_rate(data.telemetry.net_down_bps)), RectF { x: tx, y: pill.y + 1.0, w: tw, h: half }, &st_dn);
    p.text(&format!("↑{}", short_rate(data.telemetry.net_up_bps)), RectF { x: tx, y: pill.y + half - 1.0, w: tw, h: half }, &st_up);
}

fn draw_battery_default(p: &mut Painter, pill: RectF, bat: Option<(u8, bool)>, theme: &Theme, compact: bool) {
    let (pct, charging) = bat.unwrap_or((100, true));
    let col = battery_color(charging, theme);
    let g = battery_glyph(pct, charging);
    draw_metric_pill(p, pill, g, col, &format!("{pct}%"), None, theme, compact);
}

fn draw_battery_ring(p: &mut Painter, pill: RectF, bat: Option<(u8, bool)>, theme: &Theme) {
    let (pct, charging) = bat.unwrap_or((100, true));
    let col = battery_color(charging, theme);
    let r = (pill.w.min(pill.h) * 0.36).max(6.0);
    let (cx, cy) = (pill.x + pill.w / 2.0, pill.y + pill.h / 2.0);
    p.arc(cx, cy, r, 0.0, 360.0, 2.3, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x24));
    p.arc(cx, cy, r, 0.0, 360.0 * (pct as f32 / 100.0), 2.4, col);
    let st = TextStyle { size: 9.0, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
    p.text(&pct.to_string(), pill, &st);
}

fn draw_battery_core(p: &mut Painter, pill: RectF, bat: Option<(u8, bool)>, theme: &Theme) {
    let (pct, charging) = bat.unwrap_or((100, true));
    let col = battery_color(charging, theme);
    let core = RectF { x: pill.x + 5.0, y: pill.y + 5.0, w: (pill.w - 10.0).max(8.0), h: (pill.h - 10.0).max(8.0) };
    p.round_rect(core, 5.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x1A));
    let fill_h = core.h * (pct as f32 / 100.0);
    if fill_h > 1.0 {
        p.round_rect(RectF { y: core.y + core.h - fill_h, h: fill_h, ..core }, 5.0, Rgba(col.0, col.1, col.2, 0xA8));
    }
    let st = TextStyle { size: 10.0, weight: 700, color: theme.text, align: Align::Center, ..TextStyle::default() };
    p.text(&format!("{pct}%"), pill, &st);
}

fn draw_battery_dots(p: &mut Painter, pill: RectF, bat: Option<(u8, bool)>, theme: &Theme, compact: bool) {
    let (pct, charging) = bat.unwrap_or((100, true));
    let col = battery_color(charging, theme);
    if compact {
        p.icon(battery_glyph(pct, charging), pill, 13.5, col);
        return;
    }
    let lit = ((pct as f32 / 20.0).ceil() as usize).clamp(0, 5);
    let cy = pill.y + pill.h / 2.0;
    let gap = 8.0;
    let start_x = pill.x + (pill.w - 4.0 * gap) / 2.0;
    for i in 0..5 {
        let c = if i < lit { col } else { Rgba(theme.text.0, theme.text.1, theme.text.2, 0x26) };
        p.circle(start_x + i as f32 * gap, cy, 2.7, c);
    }
}

fn draw_battery_gauge(p: &mut Painter, pill: RectF, bat: Option<(u8, bool)>, theme: &Theme) {
    let (pct, charging) = bat.unwrap_or((100, true));
    let col = battery_color(charging, theme);
    let r = (pill.w.min(pill.h) * 0.42).max(6.0);
    let (cx, cy) = (pill.x + pill.w / 2.0, pill.y + pill.h * 0.66);
    p.arc(cx, cy, r, 250.0, 220.0, 2.4, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x24));
    let sweep = 220.0 * (pct as f32 / 100.0);
    if sweep > 1.0 {
        p.arc(cx, cy, r, 250.0, sweep, 2.5, col);
    }
    let st = TextStyle { size: 9.0, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
    p.text(&pct.to_string(), RectF { y: pill.y + pill.h * 0.28, h: pill.h * 0.65, ..pill }, &st);
}

fn draw_quick_toggles(p: &mut Painter, pill: RectF, theme: &Theme, accent: Rgba, compact: bool) {
    if compact {
        p.icon('\u{E9E9}', pill, 13.5, accent);
        return;
    }
    let left = RectF { x: pill.x + 5.0, y: pill.y, w: pill.w / 2.0 - 5.0, h: pill.h };
    let right = RectF { x: pill.x + pill.w / 2.0, y: pill.y, w: pill.w / 2.0 - 5.0, h: pill.h };
    p.icon('\u{E701}', left, 12.0, accent);
    p.icon('\u{E702}', right, 12.0, theme.text);
}

fn draw_progress_dots(p: &mut Painter, pill: RectF, frac: f32, label: &str, accent: Rgba, theme: &Theme, compact: bool) {
    if compact {
        let st = TextStyle { size: 10.0, weight: 700, color: accent, align: Align::Center, ..TextStyle::default() };
        p.text(&format!("{}%", (frac * 100.0).round() as u8), pill, &st);
        return;
    }
    let top_r = RectF { x: pill.x + 5.0, y: pill.y + 3.0, w: pill.w - 10.0, h: pill.h * 0.48 };
    let st = TextStyle { size: 9.5, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
    p.text(label, top_r, &st);
    // 8 crisp progress dots along bottom row
    const DOTS: usize = 8;
    let lit = ((frac * DOTS as f32).round() as usize).clamp(0, DOTS);
    let cy = pill.y + pill.h - 7.0;
    let span = (pill.w - 16.0).max(16.0);
    let step = span / (DOTS - 1) as f32;
    let x0 = pill.x + (pill.w - span) / 2.0;
    for i in 0..DOTS {
        let c = if i < lit { accent } else { Rgba(theme.text.0, theme.text.1, theme.text.2, 0x26) };
        p.circle(x0 + i as f32 * step, cy, 1.9, c);
    }
}

fn draw_media_pill(p: &mut Painter, pill: RectF, id: WidgetId, media: Option<&super::metrics::MediaBrief>, theme: &Theme, accent: Rgba, compact: bool) {
    let Some(m) = media else {
        p.icon('\u{E8D6}', pill, 13.5, theme.subtext);
        return;
    };
    let glyph = if m.playing { '\u{E768}' } else { '\u{E769}' };
    let col = if m.playing { accent } else { theme.subtext };
    if m.playing {
        paint_pill_glow(p, pill, accent, 0x36);
    }
    if compact || id == WidgetId::MediaMini || pill.w < 54.0 {
        if m.playing {
            // Sculpted 3-bar active equalizer emblem inside the mini pill.
            let cx = pill.x + pill.w / 2.0;
            let base = pill.y + pill.h / 2.0 + 5.5;
            for (dx, h) in [(-4.8_f32, 7.0_f32), (0.0, 11.5), (4.8, 8.5)] {
                p.round_rect(RectF { x: cx + dx - 1.3, y: base - h, w: 2.6, h }, 1.3, accent);
            }
        } else {
            p.icon(glyph, pill, 13.0, col);
        }
        return;
    }
    let has_bar = id == WidgetId::MediaBar && pill.h >= 24.0;
    let content_h = if has_bar { pill.h - 5.5 } else { pill.h };
    let icon_r = RectF { x: pill.x + 5.5, y: pill.y, w: 15.0, h: content_h };
    p.icon(glyph, icon_r, 11.5, col);
    let title = if m.title.is_empty() { tr("Media") } else { m.title.as_str() };
    let text_r = RectF { x: icon_r.x + icon_r.w + 4.0, y: pill.y, w: (pill.w - 29.0).max(12.0), h: content_h };
    let st = TextStyle { size: 11.0, weight: 600, color: theme.text, align: Align::Left, ..TextStyle::default() };
    p.text(title, text_r, &st);
    if has_bar {
        let frac = if m.duration_ms > 0 { (m.position_ms as f32 / m.duration_ms as f32).clamp(0.0, 1.0) } else { 0.35 };
        let track = RectF { x: pill.x + 6.0, y: pill.y + pill.h - 4.5, w: (pill.w - 12.0).max(8.0), h: 2.5 };
        p.round_rect(track, 1.25, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x24));
        let fill_w = (track.w * frac).max(3.0);
        p.round_rect(RectF { w: fill_w, ..track }, 1.25, col);
        p.circle(track.x + fill_w, track.y + track.h / 2.0, 2.0, theme.text);
    }
}

pub fn draw_metric_pill(
    p: &mut Painter,
    pill: RectF,
    glyph: char,
    icon_color: Rgba,
    label: &str,
    bar: Option<(f32, Rgba)>,
    theme: &Theme,
    icon_only: bool,
) {
    paint_pill_glow(p, pill, icon_color, 0x22);
    if icon_only {
        p.icon(glyph, pill, 13.5, icon_color);
        return;
    }
    let has_bar = bar.is_some() && pill.h >= 24.0;
    let content_h = if has_bar { pill.h - 4.5 } else { pill.h };
    let icon_r = RectF { x: pill.x + 5.0, y: pill.y, w: 16.0, h: content_h };
    p.icon(glyph, icon_r, 12.0, icon_color);
    let text_r = RectF {
        x: icon_r.x + icon_r.w + 2.5,
        y: pill.y,
        w: (pill.w - 27.5).max(8.0),
        h: content_h,
    };
    let st = TextStyle { size: 11.0, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
    p.text(label, text_r, &st);
    if let Some((frac, col)) = bar
        && has_bar
    {
        let track = RectF { x: pill.x + 6.0, y: pill.y + pill.h - 4.5, w: (pill.w - 12.0).max(4.0), h: 2.5 };
        p.round_rect(track, 1.25, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x24));
        let fill_w = (track.w * frac.clamp(0.0, 1.0)).max(if frac > 0.0 { 3.0 } else { 0.0 });
        if fill_w > 0.0 {
            p.round_rect(RectF { w: fill_w, ..track }, 1.25, col);
        }
    }
}

fn short_name(name: &str, max_chars: usize) -> String {
    let mut s: String = name.chars().take(max_chars).collect();
    if name.chars().count() > max_chars {
        s.push('…');
    }
    s
}

fn short_mb(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        format!("{:.1}G", mb / 1024.0)
    } else {
        format!("{mb:.0}M")
    }
}

/// Fraction `0..=1` and display label for Day progress.
pub fn day_progress() -> (f32, String) {
    let now = Local::now();
    let secs = now.num_seconds_from_midnight() as f32;
    let frac = (secs / 86_400.0).clamp(0.0, 1.0);
    (frac, format!("{} {}%", tr("Day"), (frac * 100.0).round() as u8))
}

/// Fraction `0..=1` and display label for Month progress.
pub fn month_progress() -> (f32, String) {
    let now = Local::now();
    let days = days_in_month(now.year(), now.month()) as f32;
    let frac = (now.day() as f32 / days).clamp(0.0, 1.0);
    (frac, format!("{} {}/{}", tr("Month"), now.day(), days as u32))
}

/// Fraction `0..=1` and display label for Year progress.
pub fn year_progress() -> (f32, String) {
    let now = Local::now();
    let days = if is_leap(now.year()) { 366.0 } else { 365.0 };
    let frac = (now.ordinal() as f32 / days).clamp(0.0, 1.0);
    (frac, format!("{} {}%", now.year(), (frac * 100.0).round() as u8))
}

pub fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

pub fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap(y) { 29 } else { 28 },
        _ => 30,
    }
}

/// Unused constant guard for TAU if needed externally.
pub const _FULL_TURN: f32 = TAU;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leap_year_and_month_lengths_are_exact() {
        assert!(is_leap(2024) && !is_leap(2026) && is_leap(2000) && !is_leap(1900));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2026, 12), 31);
    }

    #[test]
    fn progress_fractions_stay_within_unit_interval() {
        let (d, _) = day_progress();
        let (m, _) = month_progress();
        let (y, _) = year_progress();
        assert!((0.0..=1.0).contains(&d));
        assert!((0.0..=1.0).contains(&m));
        assert!((0.0..=1.0).contains(&y));
    }
}
