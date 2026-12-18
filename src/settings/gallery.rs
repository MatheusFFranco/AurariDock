//! Visual LumaBar-style Smart Dock widget gallery for Settings -> Dock widgets.
//!
//! Renders real Direct2D miniature previews of all 58 modular Smart Dock widgets
//! arranged in a responsive grid with category filter pills and 1-click toggling.

use super::widgets::{INSET, Look, Pointer, R_CARD, R_CONTROL, WHITE, faint};
use crate::calendar::ics::Event;
use crate::calendar::remind;
use crate::config::{Config, ProfileMode, Rgba, TempUnit, Theme};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::notes::Note;
use crate::services::currency::Rates;
use crate::services::gmail::{GmailState, MailSummary};
use crate::taskbar::metrics::{DiskStat, DockTelemetry, MediaBrief, ProcBrief, RecentFile};
use crate::taskbar::slots::{self, CATALOG, SlotCategory, SlotMeta, SlotSpec, SlotVariant, WidgetData};
use crate::taskbar::widgets_prod::{PomodoroPhase, ProdSnapshot};
use crate::todo::Todo;
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::widgets::sky::Sky;
use crate::widgets::weather::{DayAhead, HourAhead, Report as WeatherReport};

const FILTER_TOP: f32 = 56.0;
const CHIP_H: f32 = 26.0;
const CHIP_GAP_X: f32 = 6.0;
const CHIP_GAP_Y: f32 = 6.0;
const CARD_MIN_W: f32 = 186.0;
const CARD_H: f32 = 122.0;
const CARD_GAP: f32 = 12.0;
const STAGE_H: f32 = 54.0;
const GRID_TOP_GAP: f32 = 14.0;

/// Filter pill index (`None` = All widgets, `Some(cat)` = single category).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GalleryFilter {
    #[default]
    All,
    Category(SlotCategory),
}

const FILTERS: [(GalleryFilter, &str); 8] = [
    (GalleryFilter::All, k!("All")),
    (GalleryFilter::Category(SlotCategory::System), k!("System")),
    (GalleryFilter::Category(SlotCategory::MediaAudio), k!("Media & audio")),
    (GalleryFilter::Category(SlotCategory::AppsFiles), k!("Apps & files")),
    (GalleryFilter::Category(SlotCategory::Clocks), k!("Clocks")),
    (GalleryFilter::Category(SlotCategory::Weather), k!("Weather")),
    (GalleryFilter::Category(SlotCategory::Productivity), k!("Productivity")),
    (GalleryFilter::Category(SlotCategory::Mail), k!("Mail")),
];

/// Interactive hits inside the Visual Widget Gallery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GalleryHit {
    Filter(GalleryFilter),
    Toggle(&'static str, bool),
}

/// Returns the catalog entries matching `filter`.
pub fn filtered(filter: GalleryFilter) -> Vec<&'static SlotMeta> {
    match filter {
        GalleryFilter::All => CATALOG.iter().collect(),
        GalleryFilter::Category(cat) => CATALOG.iter().filter(|m| m.category == cat).collect(),
    }
}

fn columns(inner_w: f32) -> usize {
    (((inner_w + CARD_GAP) / (CARD_MIN_W + CARD_GAP)).floor() as usize).clamp(2, 4)
}

/// Computes wrapped filter-chip heights cleanly without needing a `Painter`.
fn filter_block_height(inner_w: f32) -> f32 {
    // Generous estimate for 8 category pills: 2 rows on standard width, 3 on narrow.
    let rows: usize = if inner_w >= 860.0 {
        1
    } else if inner_w >= 420.0 {
        2
    } else {
        3
    };
    rows as f32 * CHIP_H + (rows.saturating_sub(1) as f32) * CHIP_GAP_Y
}

/// Total height (DIP) of the Visual Widget Gallery card for width `w` and `filter`.
pub fn height(w: f32, filter: GalleryFilter) -> f32 {
    let inner_w = (w - 2.0 * INSET).max(240.0);
    let count = filtered(filter).len();
    let cols = columns(inner_w);
    let rows = count.div_ceil(cols).max(1);
    let filter_h = filter_block_height(inner_w);
    FILTER_TOP + filter_h + GRID_TOP_GAP + rows as f32 * CARD_H + (rows.saturating_sub(1) as f32) * CARD_GAP + 20.0
}

/// Realistic preview data so every Direct2D widget tile shows rich live graphics.
pub fn sample_data(cfg: &Config) -> WidgetData {
    let now = remind::now();
    let today = crate::calendar::dates::Day::today();
    let sample_weather = WeatherReport {
        place: if cfg.widgets.place.is_empty() { "São Paulo".into() } else { cfg.widgets.place.clone() },
        country: "BR".into(),
        now: 24.0,
        feels: 25.0,
        sky: Sky::Partly,
        is_day: true,
        words: k!("Partly cloudy"),
        humidity: Some(58),
        wind_kmh: Some(14.0),
        sunrise: Some("06:12".into()),
        sunset: Some("18:48".into()),
        hourly: vec![
            HourAhead { hour: 12, temp: 25.0, sky: Sky::Clear, rain_pct: 5 },
            HourAhead { hour: 15, temp: 27.0, sky: Sky::Partly, rain_pct: 15 },
            HourAhead { hour: 18, temp: 22.0, sky: Sky::Partly, rain_pct: 20 },
        ],
        days: vec![DayAhead { day: today, sky: Sky::Partly, high: 27.0, low: 18.0 }],
    };

    WidgetData {
        telemetry: DockTelemetry {
            gpu_temp_c: Some(62),
            cpu_pct: 28,
            ram_pct: 54,
            ram_used_bytes: 13 * 1024 * 1024 * 1024,
            ram_total_bytes: 24 * 1024 * 1024 * 1024,
            top_cpu: vec![ProcBrief { pid: 100, name: "chrome.exe".into(), cpu_pct: 18.4, mem_bytes: 1_200_000_000, protected: false }],
            top_ram: vec![ProcBrief { pid: 200, name: "Code.exe".into(), cpu_pct: 4.2, mem_bytes: 1_900_000_000, protected: false }],
            net_down_bps: 4_800_000.0,
            net_up_bps: 920_000.0,
            net_history: vec![0.2, 0.35, 0.55, 0.42, 0.78, 0.65, 0.48, 0.85, 0.72, 0.60],
            brightness_pct: Some(75),
            brightness_screens: 1,
            dark_mode: true,
            dnd: false,
            disks: vec![DiskStat {
                letter: "C:".into(),
                label: "Windows".into(),
                used_bytes: 310 * 1024 * 1024 * 1024,
                total_bytes: 476 * 1024 * 1024 * 1024,
                pct: 65,
            }],
            recycle_items: 4,
            recycle_bytes: 18_400_000,
            recent_files: vec![RecentFile { name: "Projeto.pdf".into(), path: String::new() }],
        },
        media: Some(MediaBrief {
            title: "Midnight City".into(),
            artist: "M83".into(),
            playing: true,
            position_ms: 112_000,
            duration_ms: 243_000,
        }),
        volume: Some((0.72, false)),
        battery: Some((86, false)),
        mic_muted: Some(false),
        mic_in_use: false,
        unread_notifs: 3,
        weather: Some(sample_weather),
        temp_unit: if cfg.widgets.units == TempUnit::Auto { TempUnit::Celsius } else { cfg.widgets.units },
        weather_city: cfg.widgets.place.clone(),
        prod: ProdSnapshot {
            pomo_phase: PomodoroPhase::Focus,
            pomo_running: true,
            pomo_remaining_ms: 21 * 60 * 1000 + 40 * 1000,
            pomo_completed: 2,
            timer_running: true,
            timer_remaining_ms: 14 * 60 * 1000 + 30 * 1000,
            timer_total_ms: 25 * 60 * 1000,
            sw_running: true,
            sw_elapsed_ms: 4 * 60 * 1000 + 18 * 1000,
            sw_laps: vec![95_000],
            ..ProdSnapshot::default()
        },
        currency: Some(Rates {
            usd_brl: 5.80,
            eur_brl: 6.28,
            gbp_brl: 7.42,
            usd_eur: 0.923,
            updated: "10:45".into(),
        }),
        gmail: GmailState {
            configured_imap: true,
            unread: 4,
            messages: vec![MailSummary { from: "GitHub".into(), subject: "Release ready".into() }],
            last_error: None,
        },
        whatsapp_unread: 2,
        whatsapp_msgs: vec![("Ana".into(), "Tudo certo!".into())],
        todos: vec![
            Todo { text: "Finish UI".into(), due: None, done: false, added_ms: 2 },
            Todo { text: "Review PR".into(), due: None, done: false, added_ms: 1 },
        ],
        notes: vec![Note { text: "Ideias Aurari Dock".into(), at_ms: 1 }],
        upcoming_events: vec![(
            Rgba(0x42, 0x85, 0xF4, 0xFF),
            Event { title: "Daily".into(), start: now + 20, end: now + 50, all_day: false },
        )],
    }
}

/// Draws the Visual Widget Gallery (filter bar + live Direct2D preview cards).
pub fn draw(
    p: &mut Painter,
    ptr: &Pointer,
    r: RectF,
    cfg: &Config,
    filter: GalleryFilter,
    hits: &mut Vec<(RectF, GalleryHit)>,
) {
    let x0 = r.x + INSET;
    let inner_w = (r.w - 2.0 * INSET).max(240.0);
    let active_slots = cfg.slots_for_profile(cfg.profiles.active);
    let accent = p.theme.accent;

    // Top-right profile & active count badge
    let profile_label = match cfg.profiles.active {
        ProfileMode::Normal => tr("Normal"),
        ProfileMode::Work => tr("Work"),
        ProfileMode::Gamer => tr("Gamer"),
    };
    let active_count = CATALOG.iter().filter(|m| slots::has_slot(active_slots, m.key)).count();
    let badge_text = trf("{} · {} active", &[&profile_label, &active_count]);
    let st_badge = TextStyle { size: 12.0, weight: 600, color: accent, align: Align::Right, ..TextStyle::default() };
    p.text(&badge_text, RectF { x: x0 + inner_w * 0.5, y: r.y + 14.0, w: inner_w * 0.5, h: 20.0 }, &st_badge);

    // Category filter pills (auto-wrapping cleanly inside inner_w)
    let mut cx = x0;
    let mut cy = r.y + FILTER_TOP;
    let chip_st = TextStyle { size: 11.5, weight: 600, color: WHITE, align: Align::Center, ..TextStyle::default() };
    for (f_kind, label_key) in FILTERS {
        let label = tr(label_key);
        let cw = (p.text_width(label, &chip_st).ceil() + 20.0).min(inner_w);
        if cx > x0 && cx + cw > x0 + inner_w {
            cx = x0;
            cy += CHIP_H + CHIP_GAP_Y;
        }
        let chip = RectF { x: cx, y: cy, w: cw, h: CHIP_H };
        let on = filter == f_kind;
        let look = ptr.look(chip);
        if on {
            p.round_rect(chip, R_CONTROL, Rgba(accent.0, accent.1, accent.2, 0x34));
            p.round_rect_stroke(chip, R_CONTROL, 1.25, accent);
        } else {
            let alpha = match look {
                Look::Idle => 0x0E,
                Look::Hover => 0x18,
                Look::Pressed => 0x0A,
            };
            p.round_rect(chip, R_CONTROL, faint(alpha));
            p.round_rect_stroke(chip, R_CONTROL, 1.0, faint(0x14));
        }
        let st = TextStyle { color: if on { WHITE } else { faint(0xCC) }, ..chip_st.clone() };
        p.text(label, chip, &st);
        hits.push((chip, GalleryHit::Filter(f_kind)));
        cx += cw + CHIP_GAP_X;
    }

    // Visual widget card grid
    let list = filtered(filter);
    let cols = columns(inner_w);
    let card_w = (inner_w - (cols - 1) as f32 * CARD_GAP) / cols as f32;
    let grid_y = r.y + FILTER_TOP + filter_block_height(inner_w) + GRID_TOP_GAP;
    let sample = sample_data(cfg);
    let preview_theme = Theme {
        text: WHITE,
        subtext: Rgba(0xFF, 0xFF, 0xFF, 0xA6),
        accent,
        ..Theme::default()
    };

    for (idx, meta) in list.iter().enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let card = RectF {
            x: x0 + col as f32 * (card_w + CARD_GAP),
            y: grid_y + row as f32 * (CARD_H + CARD_GAP),
            w: card_w,
            h: CARD_H,
        };
        let enabled = slots::has_slot(active_slots, meta.key);
        let look = ptr.look(card);

        // Card container
        let fill = if enabled {
            Rgba(accent.0, accent.1, accent.2, if look == Look::Hover { 0x22 } else { 0x18 })
        } else {
            match look {
                Look::Idle => faint(0x0A),
                Look::Hover => faint(0x12),
                Look::Pressed => faint(0x08),
            }
        };
        p.round_rect(card, R_CARD + 3.0, fill);
        let border = if enabled {
            accent
        } else if look != Look::Idle {
            faint(0x34)
        } else {
            faint(0x16)
        };
        p.round_rect_stroke(card, R_CARD + 3.0, if enabled { 1.6 } else { 1.0 }, border);

        // Miniature dark-glass dock preview stage
        let stage = RectF { x: card.x + 9.0, y: card.y + 9.0, w: card.w - 18.0, h: STAGE_H };
        p.round_rect(stage, 9.0, Rgba(0x0E, 0x11, 0x1A, 0xDC));
        p.sheen(RectF { h: 22.0, ..stage }, 9.0, WHITE, 0x0C);
        p.round_rect_stroke(stage, 9.0, 0.75, faint(0x18));

        // Render the ACTUAL live Direct2D Smart Dock widget centered inside the stage!
        let spec = SlotSpec { raw: meta.key.to_string(), id: meta.id, variant: SlotVariant::Default };
        let natural_w = slots::measure_slot(&spec, &sample, false);
        let cell_w = natural_w.min(stage.w - 10.0).max(34.0);
        let cell_h = 46.0;
        let cell = RectF {
            x: stage.x + (stage.w - cell_w) / 2.0,
            y: stage.y + (stage.h - cell_h) / 2.0,
            w: cell_w,
            h: cell_h,
        };
        p.push_clip(stage);
        slots::paint_slot(p, cell, &spec, &sample, &preview_theme, accent, false);
        p.pop_clip();

        // Active checkmark badge at top-right corner of the card
        if enabled {
            let bx = card.x + card.w - 17.0;
            let by = card.y + 17.0;
            p.circle(bx, by, 8.5, accent);
            p.icon('\u{E73E}', RectF { x: bx - 8.5, y: by - 8.5, w: 17.0, h: 17.0 }, 9.5, Rgba(0x10, 0x10, 0x12, 0xFF));
        }

        // Widget title & short description
        let tx = card.x + 11.0;
        let tw = card.w - 22.0;
        let st_title = TextStyle { size: 12.5, weight: 600, color: WHITE, align: Align::Left, ellipsis: true, ..TextStyle::default() };
        p.text(tr(meta.title), RectF { x: tx, y: stage.y + stage.h + 8.0, w: tw, h: 17.0 }, &st_title);
        let st_desc = TextStyle { size: 10.5, color: faint(0x98), align: Align::Left, ellipsis: true, ..TextStyle::default() };
        p.text(tr(meta.desc), RectF { x: tx, y: stage.y + stage.h + 27.0, w: tw, h: 16.0 }, &st_desc);

        hits.push((card, GalleryHit::Toggle(meta.key, !enabled)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gallery_filters_cover_every_catalog_widget() {
        let all = filtered(GalleryFilter::All);
        assert_eq!(all.len(), CATALOG.len());
        let sum: usize = FILTERS
            .iter()
            .filter_map(|(f, _)| match f {
                GalleryFilter::Category(_) => Some(filtered(*f).len()),
                GalleryFilter::All => None,
            })
            .sum();
        assert_eq!(sum, CATALOG.len());
        assert!(height(640.0, GalleryFilter::All) > height(640.0, GalleryFilter::Category(SlotCategory::Weather)));
    }
}
