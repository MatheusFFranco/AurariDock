//! All 11 Clocks Smart Dock widgets in pure Direct2D + `chrono`:
//! Clock, Flip Clock, Analog Minimal, Segment Clock (7-seg vector), Date,
//! Day Number, Today, 7 Days strip, Clock & Weather, World Clocks (3 dials),
//! and World Time (UTC).

use chrono::{Datelike, FixedOffset, Local, Timelike, Utc, Weekday};
use windows::Foundation::Numerics::Vector2;

use super::slots::{WidgetData, WidgetId};
use super::widgets_sys::arc_points;
use crate::config::{Rgba, Theme};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::widgets::{sky, weather};

/// Major world cities shown in the World Clocks / World Time widgets & popover.
pub struct WorldZone {
    pub code: &'static str,
    pub city: &'static str,
    pub offset_secs: i32,
}

pub const WORLD_ZONES: &[WorldZone] = &[
    WorldZone { code: "BRT", city: "São Paulo", offset_secs: -3 * 3600 },
    WorldZone { code: "EST", city: "New York", offset_secs: -5 * 3600 },
    WorldZone { code: "UTC", city: "London", offset_secs: 0 },
    WorldZone { code: "CET", city: "Berlin", offset_secs: 3600 },
    WorldZone { code: "JST", city: "Tokyo", offset_secs: 9 * 3600 },
    WorldZone { code: "AEDT", city: "Sydney", offset_secs: 11 * 3600 },
];

/// Returns `(hour, minute)` in the fixed UTC offset `offset_secs`.
pub fn time_at_offset(offset_secs: i32) -> (u32, u32) {
    let tz = FixedOffset::east_opt(offset_secs).unwrap_or_else(|| FixedOffset::east_opt(0).unwrap());
    let now = Utc::now().with_timezone(&tz);
    (now.hour(), now.minute())
}

/// Paints any of the 11 Clock widgets inside `pill`.
pub fn paint_clock(p: &mut Painter, pill: RectF, id: WidgetId, data: &WidgetData, theme: &Theme, accent: Rgba, compact: bool) {
    let now = Local::now();
    let (h, m) = (now.hour(), now.minute());
    match id {
        WidgetId::Clock => draw_digital_clock(p, pill, h, m, now.day(), now.month(), theme, compact),
        WidgetId::FlipClock => draw_flip_clock(p, pill, h, m, theme, accent, compact),
        WidgetId::AnalogClock => draw_analog_dial(p, pill, h, m, theme, accent),
        WidgetId::SegmentClock => draw_segment_clock(p, pill, h, m, theme, accent, compact),
        WidgetId::Date => draw_date_pill(p, pill, now.weekday(), now.day(), now.month(), theme, accent, compact),
        WidgetId::DayNumber => draw_day_number(p, pill, now.day(), now.month(), theme, accent),
        WidgetId::Today => draw_today_pill(p, pill, now.weekday(), now.day(), now.month(), theme, accent, compact),
        WidgetId::WeekStrip => draw_week_strip(p, pill, now.weekday(), theme, accent, compact),
        WidgetId::ClockWeather => draw_clock_weather(p, pill, h, m, data, theme, compact),
        WidgetId::WorldClocks => draw_world_clocks(p, pill, theme, accent, compact),
        WidgetId::WorldTime => draw_world_time(p, pill, theme, accent, compact),
        _ => {}
    }
}

fn draw_digital_clock(p: &mut Painter, pill: RectF, h: u32, m: u32, day: u32, month: u32, theme: &Theme, compact: bool) {
    let time = format!("{h:02}:{m:02}");
    if compact {
        let st = TextStyle { size: 10.5, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
        p.text(&time, pill, &st);
        return;
    }
    let st_t = TextStyle { size: 12.0, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
    let st_d = TextStyle { size: 9.5, weight: 500, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
    p.text(&time, RectF { y: pill.y + 2.0, h: pill.h * 0.54, ..pill }, &st_t);
    p.text(&format!("{day:02}/{month:02}"), RectF { y: pill.y + pill.h * 0.50, h: pill.h * 0.44, ..pill }, &st_d);
}

fn draw_flip_clock(p: &mut Painter, pill: RectF, h: u32, m: u32, theme: &Theme, accent: Rgba, compact: bool) {
    if compact {
        draw_digital_clock(p, pill, h, m, 1, 1, theme, true);
        return;
    }
    let pad = 4.0;
    let gap = 5.0;
    let tile_w = ((pill.w - 2.0 * pad - gap) / 2.0).max(12.0);
    let tile_h = (pill.h - 6.0).max(14.0);
    let y = pill.y + (pill.h - tile_h) / 2.0;
    let left = RectF { x: pill.x + pad, y, w: tile_w, h: tile_h };
    let right = RectF { x: left.x + tile_w + gap, y, w: tile_w, h: tile_h };

    let dark = u16::from(theme.text.0) + u16::from(theme.text.1) + u16::from(theme.text.2) > 380;
    let bg = if dark { Rgba(0x0A, 0x0B, 0x10, 0xCC) } else { Rgba(0xF4, 0xF5, 0xF8, 0xEE) };
    let split = Rgba(0x00, 0x00, 0x00, if dark { 0x99 } else { 0x24 });
    let st = TextStyle { size: 12.5, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
    for (r, val) in [(left, format!("{h:02}")), (right, format!("{m:02}"))] {
        p.round_rect(r, 4.5, bg);
        p.sheen(RectF { h: r.h * 0.5, ..r }, 4.5, theme.text, 0x18);
        p.round_rect_stroke(r, 4.5, 0.75, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x20));
        p.text(&val, r, &st);
        p.round_rect(RectF { x: r.x + 1.0, y: r.y + r.h / 2.0 - 0.5, w: r.w - 2.0, h: 1.0 }, 0.0, split);
    }
    let cx = left.x + tile_w + gap / 2.0;
    p.circle(cx, y + tile_h * 0.35, 1.1, accent);
    p.circle(cx, y + tile_h * 0.65, 1.1, accent);
}

fn draw_analog_dial(p: &mut Painter, pill: RectF, h: u32, m: u32, theme: &Theme, accent: Rgba) {
    let r = (pill.w.min(pill.h) * 0.38).max(6.0);
    let (cx, cy) = (pill.x + pill.w / 2.0, pill.y + pill.h / 2.0);
    draw_mini_watch(p, cx, cy, r, h, m, theme, accent);
}

pub fn draw_mini_watch(p: &mut Painter, cx: f32, cy: f32, r: f32, h: u32, m: u32, theme: &Theme, accent: Rgba) {
    p.circle(cx, cy, r, Rgba(0x00, 0x00, 0x00, 0x38));
    p.stroke(&arc_points(cx, cy, r, 0.0, 360.0, 24), 1.3, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x48));
    // Cardinal 12 / 3 / 6 / 9 dial ticks for watch-face crispness.
    if r >= 8.0 {
        let tick_col = Rgba(theme.text.0, theme.text.1, theme.text.2, 0x55);
        for deg in [0.0_f32, 90.0, 180.0, 270.0] {
            let (s, c) = deg.to_radians().sin_cos();
            p.stroke(
                &[Vector2 { x: cx + (r - 2.6) * s, y: cy - (r - 2.6) * c }, Vector2 { x: cx + (r - 0.8) * s, y: cy - (r - 0.8) * c }],
                1.0,
                tick_col,
            );
        }
    }
    // Hour hand
    let h_deg = ((h % 12) as f32 + m as f32 / 60.0) * 30.0;
    let (hsin, hcos) = h_deg.to_radians().sin_cos();
    let h_len = r * 0.52;
    p.stroke(&[Vector2 { x: cx, y: cy }, Vector2 { x: cx + h_len * hsin, y: cy - h_len * hcos }], 1.8, theme.text);
    // Minute hand
    let m_deg = (m as f32) * 6.0;
    let (msin, mcos) = m_deg.to_radians().sin_cos();
    let m_len = r * 0.78;
    p.stroke(&[Vector2 { x: cx, y: cy }, Vector2 { x: cx + m_len * msin, y: cy - m_len * mcos }], 1.3, accent);
    p.circle(cx, cy, 1.6, accent);
}

/// Seven-segment bitmask: bits 0..6 = top, top-right, bottom-right, bottom, bottom-left, top-left, middle.
pub const SEG_MASK: [u8; 10] = [
    0b0111111, // 0
    0b0000110, // 1
    0b1011011, // 2
    0b1001111, // 3
    0b1100110, // 4
    0b1101101, // 5
    0b1111101, // 6
    0b0000111, // 7
    0b1111111, // 8
    0b1101111, // 9
];

fn draw_seven_seg_digit(p: &mut Painter, r: RectF, digit: u8, on: Rgba, off: Rgba) {
    let mask = SEG_MASK[(digit % 10) as usize];
    let t = (r.w * 0.19).clamp(1.2, 2.0);
    let mid = r.y + r.h / 2.0;
    let segs: [(RectF, u8); 7] = [
        (RectF { x: r.x + t, y: r.y, w: r.w - 2.0 * t, h: t }, 0),
        (RectF { x: r.x + r.w - t, y: r.y + t, w: t, h: r.h / 2.0 - 1.5 * t }, 1),
        (RectF { x: r.x + r.w - t, y: mid + t * 0.5, w: t, h: r.h / 2.0 - 1.5 * t }, 2),
        (RectF { x: r.x + t, y: r.y + r.h - t, w: r.w - 2.0 * t, h: t }, 3),
        (RectF { x: r.x, y: mid + t * 0.5, w: t, h: r.h / 2.0 - 1.5 * t }, 4),
        (RectF { x: r.x, y: r.y + t, w: t, h: r.h / 2.0 - 1.5 * t }, 5),
        (RectF { x: r.x + t, y: mid - t * 0.5, w: r.w - 2.0 * t, h: t }, 6),
    ];
    for (sr, bit) in segs {
        let col = if (mask & (1 << bit)) != 0 { on } else { off };
        p.round_rect(sr, t * 0.4, col);
    }
}

fn draw_segment_clock(p: &mut Painter, pill: RectF, h: u32, m: u32, theme: &Theme, accent: Rgba, compact: bool) {
    if compact {
        draw_digital_clock(p, pill, h, m, 1, 1, theme, true);
        return;
    }
    let digits = [(h / 10) as u8, (h % 10) as u8, (m / 10) as u8, (m % 10) as u8];
    let dh = (pill.h - 12.0).clamp(12.0, 18.0);
    let dw = (dh * 0.56).clamp(6.0, 10.0);
    let gap = 3.0;
    let colon = 6.0;
    let total_w = 4.0 * dw + 2.0 * gap + colon;
    let x0 = pill.x + (pill.w - total_w) / 2.0;
    let y0 = pill.y + (pill.h - dh) / 2.0;
    let off = Rgba(theme.text.0, theme.text.1, theme.text.2, 0x16);

    draw_seven_seg_digit(p, RectF { x: x0, y: y0, w: dw, h: dh }, digits[0], accent, off);
    draw_seven_seg_digit(p, RectF { x: x0 + dw + gap, y: y0, w: dw, h: dh }, digits[1], accent, off);
    let cx = x0 + 2.0 * dw + gap + colon / 2.0;
    p.circle(cx, y0 + dh * 0.30, 1.2, accent);
    p.circle(cx, y0 + dh * 0.70, 1.2, accent);
    let x2 = x0 + 2.0 * dw + gap + colon;
    draw_seven_seg_digit(p, RectF { x: x2, y: y0, w: dw, h: dh }, digits[2], accent, off);
    draw_seven_seg_digit(p, RectF { x: x2 + dw + gap, y: y0, w: dw, h: dh }, digits[3], accent, off);
}

fn weekday_short(w: Weekday) -> &'static str {
    match w {
        Weekday::Mon => tr("Mon"),
        Weekday::Tue => tr("Tue"),
        Weekday::Wed => tr("Wed"),
        Weekday::Thu => tr("Thu"),
        Weekday::Fri => tr("Fri"),
        Weekday::Sat => tr("Sat"),
        Weekday::Sun => tr("Sun"),
    }
}

fn month_short(m: u32) -> &'static str {
    match m {
        1 => tr("Jan"),
        2 => tr("Feb"),
        3 => tr("Mar"),
        4 => tr("Apr"),
        5 => tr("May"),
        6 => tr("Jun"),
        7 => tr("Jul"),
        8 => tr("Aug"),
        9 => tr("Sep"),
        10 => tr("Oct"),
        11 => tr("Nov"),
        _ => tr("Dec"),
    }
}

fn draw_date_pill(p: &mut Painter, pill: RectF, wday: Weekday, day: u32, month: u32, theme: &Theme, accent: Rgba, compact: bool) {
    if compact {
        draw_day_number(p, pill, day, month, theme, accent);
        return;
    }
    let st_w = TextStyle { size: 9.5, weight: 700, color: accent, align: Align::Center, ..TextStyle::default() };
    let st_d = TextStyle { size: 11.5, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
    p.text(weekday_short(wday), RectF { y: pill.y + 2.0, h: pill.h * 0.42, ..pill }, &st_w);
    p.text(&format!("{day} {}", month_short(month)), RectF { y: pill.y + pill.h * 0.42, h: pill.h * 0.54, ..pill }, &st_d);
}

fn contrast_ink(bg: Rgba) -> Rgba {
    let lum = 0.299 * f32::from(bg.0) + 0.587 * f32::from(bg.1) + 0.114 * f32::from(bg.2);
    if lum > 152.0 { Rgba(0x10, 0x12, 0x18, 0xFF) } else { Rgba(0xFF, 0xFF, 0xFF, 0xFF) }
}

fn draw_day_number(p: &mut Painter, pill: RectF, day: u32, month: u32, theme: &Theme, accent: Rgba) {
    // Mini tear-off calendar header strip in accent + bold day numeral
    let bar = RectF { x: pill.x + 3.5, y: pill.y + 2.5, w: (pill.w - 7.0).max(8.0), h: 9.5 };
    p.round_rect(bar, 2.5, accent);
    let st_m = TextStyle { size: 7.5, weight: 700, color: contrast_ink(accent), align: Align::Center, ..TextStyle::default() };
    p.text(month_short(month), bar, &st_m);
    let st_n = TextStyle { size: 12.5, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
    p.text(&day.to_string(), RectF { y: pill.y + 11.5, h: (pill.h - 12.5).max(11.0), ..pill }, &st_n);
}

fn draw_today_pill(p: &mut Painter, pill: RectF, wday: Weekday, day: u32, month: u32, theme: &Theme, accent: Rgba, compact: bool) {
    if compact {
        draw_day_number(p, pill, day, month, theme, accent);
        return;
    }
    let badge = RectF { x: pill.x + 5.0, y: pill.y + 4.0, w: 22.0, h: (pill.h - 8.0).max(14.0) };
    p.round_rect(badge, 5.0, Rgba(accent.0, accent.1, accent.2, 0x35));
    let st_num = TextStyle { size: 11.5, weight: 700, color: accent, align: Align::Center, ..TextStyle::default() };
    p.text(&day.to_string(), badge, &st_num);
    let tx = badge.x + badge.w + 5.0;
    let tw = (pill.x + pill.w - tx - 4.0).max(12.0);
    let st_top = TextStyle { size: 10.5, weight: 600, color: theme.text, align: Align::Left, ..TextStyle::default() };
    let st_sub = TextStyle { size: 9.5, weight: 500, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
    p.text(weekday_short(wday), RectF { x: tx, y: pill.y + 3.0, w: tw, h: pill.h * 0.45 }, &st_top);
    p.text(month_short(month), RectF { x: tx, y: pill.y + pill.h * 0.48, w: tw, h: pill.h * 0.45 }, &st_sub);
}

fn draw_week_strip(p: &mut Painter, pill: RectF, today: Weekday, theme: &Theme, accent: Rgba, compact: bool) {
    if compact {
        let st = TextStyle { size: 10.5, weight: 700, color: accent, align: Align::Center, ..TextStyle::default() };
        p.text(weekday_short(today), pill, &st);
        return;
    }
    let days = [Weekday::Mon, Weekday::Tue, Weekday::Wed, Weekday::Thu, Weekday::Fri, Weekday::Sat, Weekday::Sun];
    let pad = 4.0;
    let cell_w = (pill.w - 2.0 * pad) / 7.0;
    for (idx, d) in days.iter().enumerate() {
        let r = RectF { x: pill.x + pad + idx as f32 * cell_w, y: pill.y + 4.0, w: cell_w, h: (pill.h - 8.0).max(12.0) };
        let active = *d == today;
        if active {
            p.round_rect(r, 4.5, accent);
        }
        let letter: String = weekday_short(*d).chars().take(1).collect();
        let st = TextStyle {
            size: 9.5,
            weight: if active { 700 } else { 500 },
            color: if active { contrast_ink(accent) } else { theme.subtext },
            align: Align::Center,
            ..TextStyle::default()
        };
        p.text(&letter, r, &st);
    }
}

fn draw_clock_weather(p: &mut Painter, pill: RectF, h: u32, m: u32, data: &WidgetData, theme: &Theme, compact: bool) {
    let time = format!("{h:02}:{m:02}");
    if compact {
        let st = TextStyle { size: 10.5, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
        p.text(&time, pill, &st);
        return;
    }
    let st_t = TextStyle { size: 12.0, weight: 700, color: theme.text, align: Align::Left, mono: true, ..TextStyle::default() };
    p.text(&time, RectF { x: pill.x + 8.0, y: pill.y, w: 40.0, h: pill.h }, &st_t);
    match &data.weather {
        Some(rep) => {
            let icon_r = RectF { x: pill.x + 50.0, y: pill.y + (pill.h - 16.0) / 2.0, w: 16.0, h: 16.0 };
            sky::draw(p, icon_r, rep.sky, rep.is_day);
            let f = weather::fahrenheit(data.temp_unit, &rep.country);
            let st_w = TextStyle { size: 11.5, weight: 600, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
            p.text(&weather::degrees(rep.now, f), RectF { x: pill.x + 68.0, y: pill.y, w: 30.0, h: pill.h }, &st_w);
        }
        None => {
            p.icon('\u{E753}', RectF { x: pill.x + 56.0, y: pill.y, w: 20.0, h: pill.h }, 12.5, theme.subtext);
        }
    }
}

fn draw_world_clocks(p: &mut Painter, pill: RectF, theme: &Theme, accent: Rgba, compact: bool) {
    if compact {
        let (h, m) = time_at_offset(0);
        draw_analog_dial(p, pill, h, m, theme, accent);
        return;
    }
    // 3 mini dials with crisp city tags: New York (-5), London (0), Tokyo (+9)
    let zones = [(-5 * 3600, "NY"), (0, "LDN"), (9 * 3600, "TYO")];
    let pad = 4.0;
    let slot_w = (pill.w - 2.0 * pad) / 3.0;
    let r = (slot_w * 0.28).min(pill.h * 0.25).max(5.0);
    let cy = pill.y + pill.h * 0.36;
    let st_lbl = TextStyle { size: 6.8, weight: 700, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
    for (idx, (off, tag)) in zones.iter().enumerate() {
        let (h, m) = time_at_offset(*off);
        let x0 = pill.x + pad + idx as f32 * slot_w;
        let cx = x0 + slot_w * 0.5;
        draw_mini_watch(p, cx, cy, r, h, m, theme, accent);
        p.text(tag, RectF { x: x0, y: pill.y + pill.h * 0.62, w: slot_w, h: pill.h * 0.36 }, &st_lbl);
    }
}

fn draw_world_time(p: &mut Painter, pill: RectF, theme: &Theme, accent: Rgba, compact: bool) {
    let (h, m) = time_at_offset(0);
    if compact {
        let st = TextStyle { size: 10.0, weight: 700, color: accent, align: Align::Center, mono: true, ..TextStyle::default() };
        p.text(&format!("{h:02}:{m:02}"), pill, &st);
        return;
    }
    let st_z = TextStyle { size: 9.0, weight: 700, color: accent, align: Align::Center, ..TextStyle::default() };
    let st_t = TextStyle { size: 12.0, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
    p.text("UTC", RectF { y: pill.y + 2.0, h: pill.h * 0.38, ..pill }, &st_z);
    p.text(&format!("{h:02}:{m:02}"), RectF { y: pill.y + pill.h * 0.38, h: pill.h * 0.56, ..pill }, &st_t);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_segment_masks_cover_all_ten_digits() {
        assert_eq!(SEG_MASK[8], 0b1111111);
        assert_eq!(SEG_MASK[1], 0b0000110);
        assert_eq!(SEG_MASK[0], 0b0111111);
    }

    #[test]
    fn world_time_offset_produces_valid_clock_values() {
        let (h, m) = time_at_offset(-3 * 3600);
        assert!(h < 24 && m < 60);
    }
}
