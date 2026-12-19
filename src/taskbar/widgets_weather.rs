//! All 6 Open-Meteo Weather Smart Dock widgets sharing one cached `Report`:
//! Weather, Weather Details, Today & Forecast, Weather Status, Hourly,
//! and Sunrise & Sunset.

use super::slots::{WidgetData, WidgetId, paint_pill_glow};
use crate::config::{Rgba, Theme};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::widgets::{sky::{self, Sky}, weather};

fn sky_tint(s: Sky, is_day: bool) -> Rgba {
    match s {
        Sky::Clear if is_day => Rgba(0xFF, 0xC8, 0x4A, 0xFF),
        Sky::Clear => Rgba(0x8C, 0x9E, 0xFF, 0xFF),
        Sky::Partly if is_day => Rgba(0xFF, 0xB8, 0x5C, 0xFF),
        Sky::Partly | Sky::Cloudy | Sky::Fog => Rgba(0x9A, 0xB8, 0xD9, 0xFF),
        Sky::Rain => Rgba(0x4C, 0xA8, 0xFF, 0xFF),
        Sky::Snow => Rgba(0xB8, 0xEC, 0xFF, 0xFF),
        Sky::Storm => Rgba(0xC0, 0x84, 0xFC, 0xFF),
    }
}

/// Paints any of the 6 Weather widgets inside `pill`.
pub fn paint_weather(p: &mut Painter, pill: RectF, id: WidgetId, data: &WidgetData, theme: &Theme, accent: Rgba, compact: bool) {
    let Some(rep) = &data.weather else {
        draw_unconfigured(p, pill, theme, compact);
        return;
    };
    let tint = sky_tint(rep.sky, rep.is_day);
    paint_pill_glow(p, pill, tint, 0x2E);
    let f = weather::fahrenheit(data.temp_unit, &rep.country);
    if compact {
        let icon_r = RectF { x: pill.x + (pill.w - 18.0) / 2.0, y: pill.y + (pill.h - 18.0) / 2.0, w: 18.0, h: 18.0 };
        sky::draw(p, icon_r, rep.sky, rep.is_day);
        return;
    }

    match id {
        WidgetId::Weather => {
            let icon_r = RectF { x: pill.x + 6.0, y: pill.y + (pill.h - 17.0) / 2.0, w: 17.0, h: 17.0 };
            sky::draw(p, icon_r, rep.sky, rep.is_day);
            let st = TextStyle { size: 12.0, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
            p.text(&weather::degrees(rep.now, f), RectF { x: pill.x + 24.0, y: pill.y, w: (pill.w - 28.0).max(16.0), h: pill.h }, &st);
        }
        WidgetId::WeatherDetails => {
            let icon_r = RectF { x: pill.x + 6.0, y: pill.y + (pill.h - 16.0) / 2.0, w: 16.0, h: 16.0 };
            sky::draw(p, icon_r, rep.sky, rep.is_day);
            let st_t = TextStyle { size: 12.0, weight: 700, color: theme.text, align: Align::Left, mono: true, ..TextStyle::default() };
            p.text(&weather::degrees(rep.now, f), RectF { x: pill.x + 25.0, y: pill.y, w: 30.0, h: pill.h }, &st_t);
            let hum = rep.humidity.map_or_else(|| "--%".into(), |h| format!("{h}%"));
            let wind = rep.wind_kmh.map_or_else(|| "--".into(), |w| format!("{} km/h", w.round() as u32));
            let st_s = TextStyle { size: 9.0, weight: 500, color: theme.subtext, align: Align::Right, mono: true, ..TextStyle::default() };
            let rx = pill.x + 54.0;
            let rw = (pill.x + pill.w - rx - 6.0).max(20.0);
            // Crisp vector droplet icon (avoids monochrome emoji fallback).
            let dx = rx + (rw - 24.0).max(0.0);
            let dy = pill.y + pill.h * 0.24;
            let drop_col = Rgba(0x5E, 0xB8, 0xFF, 0xFF);
            p.circle(dx, dy + 1.6, 2.1, drop_col);
            p.fill_polygon(
                &[
                    windows::Foundation::Numerics::Vector2 { x: dx, y: dy - 3.0 },
                    windows::Foundation::Numerics::Vector2 { x: dx - 2.0, y: dy + 0.8 },
                    windows::Foundation::Numerics::Vector2 { x: dx + 2.0, y: dy + 0.8 },
                ],
                drop_col,
            );
            p.text(&hum, RectF { x: rx, y: pill.y + 2.0, w: rw, h: pill.h * 0.45 }, &st_s);
            p.text(&wind, RectF { x: rx, y: pill.y + pill.h * 0.48, w: rw, h: pill.h * 0.45 }, &st_s);
        }
        WidgetId::TodayForecast => {
            let icon_r = RectF { x: pill.x + 6.0, y: pill.y + (pill.h - 16.0) / 2.0, w: 16.0, h: 16.0 };
            sky::draw(p, icon_r, rep.sky, rep.is_day);
            let hi_lo = match rep.days.first() {
                Some(d) => format!("↑{} ↓{}", weather::degrees(d.high, f), weather::degrees(d.low, f)),
                None => weather::degrees(rep.now, f),
            };
            let st = TextStyle { size: 10.5, weight: 600, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
            p.text(&hi_lo, RectF { x: pill.x + 24.0, y: pill.y, w: (pill.w - 28.0).max(20.0), h: pill.h }, &st);
        }
        WidgetId::WeatherStatus => {
            let icon_r = RectF { x: pill.x + 6.0, y: pill.y + (pill.h - 16.0) / 2.0, w: 16.0, h: 16.0 };
            sky::draw(p, icon_r, rep.sky, rep.is_day);
            let tx = pill.x + 25.0;
            let tw = (pill.x + pill.w - tx - 6.0).max(20.0);
            let st_top = TextStyle { size: 10.5, weight: 600, color: theme.text, align: Align::Left, mono: true, ..TextStyle::default() };
            let st_sub = TextStyle { size: 9.0, weight: 500, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
            p.text(&weather::degrees(rep.now, f), RectF { x: tx, y: pill.y + 2.0, w: tw, h: pill.h * 0.45 }, &st_top);
            p.text(tr(rep.words), RectF { x: tx, y: pill.y + pill.h * 0.47, w: tw, h: pill.h * 0.45 }, &st_sub);
        }
        WidgetId::Hourly => {
            if rep.hourly.is_empty() {
                let st = TextStyle { size: 11.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
                p.text(&weather::degrees(rep.now, f), pill, &st);
                return;
            }
            let pad = 4.0;
            let count = rep.hourly.len().min(3);
            let col_w = (pill.w - 2.0 * pad) / count as f32;
            let st_h = TextStyle { size: 8.5, weight: 600, color: theme.subtext, align: Align::Center, mono: true, ..TextStyle::default() };
            let st_t = TextStyle { size: 10.5, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
            let sep = Rgba(theme.text.0, theme.text.1, theme.text.2, 0x1A);
            for (idx, hr) in rep.hourly.iter().take(count).enumerate() {
                let x = pill.x + pad + idx as f32 * col_w;
                if idx == 0 {
                    let hi = RectF { x: x + 1.0, y: pill.y + 3.0, w: col_w - 2.0, h: pill.h - 6.0 };
                    p.round_rect(hi, 5.5, Rgba(tint.0, tint.1, tint.2, 0x20));
                } else {
                    p.round_rect(RectF { x: x - 0.5, y: pill.y + 6.0, w: 1.0, h: pill.h - 12.0 }, 0.5, sep);
                }
                let hr_col = sky_tint(hr.sky, rep.is_day);
                p.text(&format!("{:02}h", hr.hour), RectF { x, y: pill.y + 2.0, w: col_w, h: pill.h * 0.38 }, &st_h);
                p.text(&weather::degrees(hr.temp, f), RectF { x, y: pill.y + pill.h * 0.36, w: col_w, h: pill.h * 0.44 }, &st_t);
                let dot_w = (col_w * 0.42).clamp(8.0, 14.0);
                p.round_rect(RectF { x: x + (col_w - dot_w) / 2.0, y: pill.y + pill.h - 5.0, w: dot_w, h: 2.2 }, 1.1, hr_col);
            }
        }
        WidgetId::SunriseSunset => {
            let sun = rep.sunrise.as_deref().unwrap_or("--:--");
            let set = rep.sunset.as_deref().unwrap_or("--:--");
            let shown = if rep.is_day { set } else { sun };
            let col = if rep.is_day { Rgba(0xFF, 0x9F, 0x43, 0xFF) } else { Rgba(0xFF, 0xCF, 0x5C, 0xFF) };
            let icon_r = RectF { x: pill.x + 6.0, y: pill.y, w: 16.0, h: pill.h };
            p.icon(if rep.is_day { '\u{E708}' } else { '\u{E706}' }, icon_r, 12.5, col);
            let st = TextStyle { size: 11.0, weight: 600, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
            p.text(shown, RectF { x: pill.x + 22.0, y: pill.y, w: (pill.w - 26.0).max(20.0), h: pill.h }, &st);
            let _ = accent;
        }
        _ => {}
    }
}

fn draw_unconfigured(p: &mut Painter, pill: RectF, theme: &Theme, compact: bool) {
    if compact {
        p.icon('\u{E753}', pill, 13.0, theme.subtext);
        return;
    }
    let st = TextStyle { size: 10.5, weight: 500, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
    p.text("--°", pill, &st);
}
