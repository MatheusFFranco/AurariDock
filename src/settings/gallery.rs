//! Visual LumaBar-style Smart Dock widget gallery 2.0 for Settings -> Dock widgets.
//!
//! Renders real Direct2D miniature previews of all 67 catalog widgets grouped into
//! clean base cards with inline style pickers, instant search, Active filter tab,
//! Profile switcher, ready-made Dock Presets, and setup-needed badges.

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

const TOP_Y: f32 = 56.0;
const SEARCH_H: f32 = 30.0;
const PROFILE_SEG_W: f32 = 216.0;
const ROW_GAP: f32 = 8.0;
const CHIP_H: f32 = 26.0;
const CHIP_GAP_X: f32 = 6.0;
const CHIP_GAP_Y: f32 = 6.0;
const CARD_MIN_W: f32 = 200.0;
const CARD_H: f32 = 148.0;
const CARD_GAP: f32 = 12.0;
const STAGE_H: f32 = 52.0;
const GRID_TOP_GAP: f32 = 14.0;
const VARIANT_H: f32 = 20.0;
const VARIANT_GAP: f32 = 4.0;

const AMBER: Rgba = Rgba(0xFF, 0xC4, 0x4D, 0xFF);

/// Filter pill selector inside the Gallery.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GalleryFilter {
    #[default]
    All,
    Active,
    Category(SlotCategory),
}

const FILTERS: [(GalleryFilter, &str); 9] = [
    (GalleryFilter::All, k!("All")),
    (GalleryFilter::Active, k!("Active")),
    (GalleryFilter::Category(SlotCategory::System), k!("System")),
    (GalleryFilter::Category(SlotCategory::MediaAudio), k!("Media & audio")),
    (GalleryFilter::Category(SlotCategory::AppsFiles), k!("Apps & files")),
    (GalleryFilter::Category(SlotCategory::Clocks), k!("Clocks")),
    (GalleryFilter::Category(SlotCategory::Weather), k!("Weather")),
    (GalleryFilter::Category(SlotCategory::Productivity), k!("Productivity")),
    (GalleryFilter::Category(SlotCategory::Mail), k!("Mail")),
];

/// Ready-made Dock presets applied in one click to the active profile.
pub struct DockPreset {
    pub label: &'static str,
    pub slots: &'static [&'static str],
}

pub const PRESETS: &[DockPreset] = &[
    DockPreset { label: k!("Minimalist"), slots: &["media_mini", "audio", "weather", "clock"] },
    DockPreset { label: k!("Work"), slots: &["pomodoro", "calendar", "todos", "clipboard", "studio", "gmail", "audio", "clock"] },
    DockPreset { label: k!("Designer"), slots: &["color_picker", "pixel_ruler", "screenshot", "studio", "clipboard", "awake", "media_compact", "clock"] },
    DockPreset { label: k!("Gamer"), slots: &["gpu_temp", "cpu", "ram", "ping", "power_plan", "mic", "audio", "clock"] },
];

/// One style variant inside a grouped Gallery card.
pub struct GroupVariant {
    pub key: &'static str,
    pub label: &'static str,
}

/// One card shown in the Gallery (groups multi-style families into a single card).
pub struct WidgetGroup {
    pub id: &'static str,
    pub category: SlotCategory,
    pub title: &'static str,
    pub desc: &'static str,
    pub variants: &'static [GroupVariant],
}

/// Setup requirement hint shown as an amber pill linking to its Settings page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupBadge {
    Page(&'static str),
}

const BATTERY_VARS: &[GroupVariant] = &[
    GroupVariant { key: "battery", label: k!("Pill") },
    GroupVariant { key: "battery_ring", label: k!("Ring") },
    GroupVariant { key: "battery_core", label: k!("Core") },
    GroupVariant { key: "battery_dots", label: k!("Dots") },
    GroupVariant { key: "battery_gauge", label: k!("Gauge") },
];

const MEDIA_VARS: &[GroupVariant] = &[
    GroupVariant { key: "media", label: k!("Full") },
    GroupVariant { key: "media_compact", label: k!("Compact") },
    GroupVariant { key: "media_mini", label: k!("Mini") },
    GroupVariant { key: "media_bar", label: k!("Bar") },
];

const CLOCK_VARS: &[GroupVariant] = &[
    GroupVariant { key: "clock", label: k!("Digital") },
    GroupVariant { key: "flip_clock", label: k!("Flip") },
    GroupVariant { key: "analog_clock", label: k!("Analog") },
    GroupVariant { key: "segment_clock", label: k!("Segment") },
    GroupVariant { key: "clock_weather", label: k!("+Weather") },
];

const DATE_VARS: &[GroupVariant] = &[
    GroupVariant { key: "date", label: k!("Date") },
    GroupVariant { key: "day_number", label: k!("Day") },
    GroupVariant { key: "today", label: k!("Today") },
    GroupVariant { key: "week_strip", label: k!("7 days") },
];

const WORLD_VARS: &[GroupVariant] = &[
    GroupVariant { key: "world_clocks", label: k!("Dials") },
    GroupVariant { key: "world_time", label: k!("UTC") },
];

const WEATHER_VARS: &[GroupVariant] = &[
    GroupVariant { key: "weather", label: k!("Now") },
    GroupVariant { key: "weather_details", label: k!("Details") },
    GroupVariant { key: "today_forecast", label: k!("Forecast") },
    GroupVariant { key: "weather_status", label: k!("Status") },
    GroupVariant { key: "hourly", label: k!("Hourly") },
    GroupVariant { key: "sunrise_sunset", label: k!("Sun") },
];

const PROGRESS_VARS: &[GroupVariant] = &[
    GroupVariant { key: "day_progress", label: k!("Day") },
    GroupVariant { key: "month_progress", label: k!("Month") },
    GroupVariant { key: "year_progress", label: k!("Year") },
];

macro_rules! single {
    ($key:expr, $cat:expr, $title:expr, $desc:expr) => {
        WidgetGroup {
            id: $key,
            category: $cat,
            title: $title,
            desc: $desc,
            variants: &[GroupVariant { key: $key, label: "" }],
        }
    };
}

/// All 45 Gallery cards covering 100% of the 67 catalog widgets.
pub const GROUPS: &[WidgetGroup] = &[
    // --- System ---
    single!("gpu_temp", SlotCategory::System, k!("GPU temperature"), k!("NVIDIA GPU temperature monitor")),
    single!("cpu", SlotCategory::System, k!("CPU usage"), k!("Live processor load ring with Task Manager panel")),
    single!("ram", SlotCategory::System, k!("Memory usage"), k!("Live RAM ring and gigabytes used")),
    single!("top_cpu", SlotCategory::System, k!("Top CPU"), k!("Hottest running app by CPU with quick End task panel")),
    single!("top_ram", SlotCategory::System, k!("Top RAM"), k!("Largest app in memory with quick End task panel")),
    single!("network", SlotCategory::System, k!("Network speed"), k!("Live download and upload throughput with sparkline")),
    WidgetGroup {
        id: "battery_group",
        category: SlotCategory::System,
        title: k!("Battery"),
        desc: k!("Battery percentage and charging status in 5 styles"),
        variants: BATTERY_VARS,
    },
    single!("quick_toggles", SlotCategory::System, k!("Quick toggles"), k!("One-click panel for Wi-Fi, Bluetooth, Hotspot and Airplane")),
    single!("brightness", SlotCategory::System, k!("Brightness"), k!("Display brightness level with interactive slider panel")),
    single!("dnd", SlotCategory::System, k!("Do Not Disturb"), k!("Silence Windows notification toasts in one click")),
    single!("notifications", SlotCategory::System, k!("Notifications pill"), k!("Unread notification count; click opens Notifications")),
    single!("theme_toggle", SlotCategory::System, k!("Theme toggle"), k!("Switch Windows between Dark and Light mode in one click")),
    single!("keyboard", SlotCategory::System, k!("Touch keyboard"), k!("Open Windows on-screen touch keyboard in one click")),
    WidgetGroup {
        id: "progress_group",
        category: SlotCategory::System,
        title: k!("Time progress"),
        desc: k!("Visual dot progress for the day, month or year"),
        variants: PROGRESS_VARS,
    },
    single!("awake", SlotCategory::System, k!("Keep awake"), k!("Prevent sleep and display dimming in one click")),
    single!("power_plan", SlotCategory::System, k!("Power plan"), k!("Switch between Power saver, Balanced and High performance")),
    single!("bt_battery", SlotCategory::System, k!("Bluetooth battery"), k!("Battery level of connected headphones, mice or controllers")),
    single!("ping", SlotCategory::System, k!("Ping latency"), k!("Live network latency pill with history graph")),
    // --- Media & Audio ---
    WidgetGroup {
        id: "media_group",
        category: SlotCategory::MediaAudio,
        title: k!("Now playing"),
        desc: k!("Playback status and controls in 4 compact styles"),
        variants: MEDIA_VARS,
    },
    single!("audio", SlotCategory::MediaAudio, k!("Audio switcher"), k!("Volume bar and one-click audio output switcher")),
    single!("mic", SlotCategory::MediaAudio, k!("Microphone toggle"), k!("Quick microphone mute button with live in-use indicator")),
    // --- Apps & Files ---
    single!("storage", SlotCategory::AppsFiles, k!("Storage"), k!("Local drive usage pill with drive list panel")),
    single!("recycle_bin", SlotCategory::AppsFiles, k!("Recycle Bin"), k!("Shows item count with quick open and empty actions")),
    single!("recent", SlotCategory::AppsFiles, k!("Recently opened"), k!("Quick panel listing recently opened files")),
    single!("search", SlotCategory::AppsFiles, k!("Quick search"), k!("Open Aurari Dock Search directly from the dock")),
    single!("commands", SlotCategory::AppsFiles, k!("Commands"), k!("Quick system actions launcher (Lock, Sleep, Settings…)")),
    single!("screenshot", SlotCategory::AppsFiles, k!("Screenshot capture"), k!("Capture a region or full screen from the dock")),
    single!("color_picker", SlotCategory::AppsFiles, k!("Color picker"), k!("Pick any screen pixel as HEX/RGB with magnifier loupe")),
    single!("pixel_ruler", SlotCategory::AppsFiles, k!("Pixel ruler"), k!("Measure distances and boxes in pixels across the screen")),
    single!("studio", SlotCategory::AppsFiles, k!("Aurari Studio"), k!("Quick launcher for notes, Canvas boards and Graph view")),
    single!("window_snap", SlotCategory::AppsFiles, k!("Window snap"), k!("Snap active window to halves, quarters or center")),
    single!("divider", SlotCategory::AppsFiles, k!("Divider"), k!("Thin visual separator line between dock widgets")),
    // --- Clocks ---
    WidgetGroup {
        id: "clock_group",
        category: SlotCategory::Clocks,
        title: k!("Clock"),
        desc: k!("Time display in Digital, Flip, Analog, Segment or +Weather"),
        variants: CLOCK_VARS,
    },
    WidgetGroup {
        id: "date_group",
        category: SlotCategory::Clocks,
        title: k!("Date"),
        desc: k!("Calendar date pill, tear-off day, today or 7-day strip"),
        variants: DATE_VARS,
    },
    WidgetGroup {
        id: "world_group",
        category: SlotCategory::Clocks,
        title: k!("World time"),
        desc: k!("Global time zones as mini dials or digital UTC clock"),
        variants: WORLD_VARS,
    },
    // --- Weather ---
    WidgetGroup {
        id: "weather_group",
        category: SlotCategory::Weather,
        title: k!("Weather"),
        desc: k!("Live temperature, details, forecast, hourly or sun times"),
        variants: WEATHER_VARS,
    },
    // --- Productivity ---
    single!("pomodoro", SlotCategory::Productivity, k!("Pomodoro"), k!("Focus timer with panel controls and island alerts")),
    single!("timer", SlotCategory::Productivity, k!("Timer"), k!("Quick countdown presets (5, 15, 25, 60 min) in one click")),
    single!("stopwatch", SlotCategory::Productivity, k!("Stopwatch"), k!("Precision stopwatch with lap history panel")),
    single!("todos", SlotCategory::Productivity, k!("To-dos"), k!("Open task badge shared live with the Island Todo tab")),
    single!("notes", SlotCategory::Productivity, k!("Notes"), k!("Quick notes preview shared with the Island Notes tab")),
    single!("whatsapp", SlotCategory::Productivity, k!("WhatsApp"), k!("Unread WhatsApp badge and message preview from Windows notifications")),
    single!("currency", SlotCategory::Productivity, k!("Currency"), k!("Live USD/EUR/GBP to BRL exchange rates")),
    single!("calendar", SlotCategory::Productivity, k!("Calendar"), k!("Next Google Calendar or iCal event with live countdown")),
    single!("clipboard", SlotCategory::Productivity, k!("Clipboard & snippets"), k!("Recent copies and reusable text snippets on the dock")),
    // --- Mail ---
    single!("gmail", SlotCategory::Mail, k!("Gmail"), k!("Unread count and inbox preview from notifications or Gmail")),
];

/// Interactive hits inside the Visual Widget Gallery 2.0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GalleryHit {
    FocusSearch,
    ClearSearch,
    SetProfile(ProfileMode),
    ApplyPreset(&'static [&'static str]),
    Filter(GalleryFilter),
    Toggle(&'static str, bool),
    SelectVariant(&'static str, &'static str),
    JumpPage(&'static str),
}

fn catalog_meta(key: &str) -> Option<&'static SlotMeta> {
    CATALOG.iter().find(|m| m.key == key)
}

/// Returns which variant key of `group` is currently active in `active_slots`, if any.
pub fn active_variant_of<'a>(active_slots: &[String], group: &'a WidgetGroup) -> Option<&'a str> {
    group.variants.iter().find(|v| slots::has_slot(active_slots, v.key)).map(|v| v.key)
}

/// Swaps any active variant of `group_id` to `target_key` in place, or appends `target_key`.
pub fn swap_group_variant(active_slots: &[String], group_id: &str, target_key: &str) -> Vec<String> {
    let Some(group) = GROUPS.iter().find(|g| g.id == group_id) else {
        return slots::toggle_slot(active_slots, target_key, true);
    };
    let member_ids: Vec<_> = group.variants.iter().filter_map(|v| slots::WidgetId::from_key(v.key)).collect();
    let mut out = Vec::with_capacity(active_slots.len() + 1);
    let mut replaced = false;
    for raw in active_slots {
        if let Some(spec) = slots::parse_slot(raw) {
            if member_ids.contains(&spec.id) {
                if !replaced {
                    out.push(target_key.to_string());
                    replaced = true;
                }
                continue;
            }
        }
        out.push(raw.clone());
    }
    if !replaced {
        out.push(target_key.to_string());
    }
    out
}

/// Removes all variants of `group` from `active_slots`, or adds `key` if `on`.
pub fn toggle_group(active_slots: &[String], group_id: &str, key: &str, on: bool) -> Vec<String> {
    if on {
        return swap_group_variant(active_slots, group_id, key);
    }
    let Some(group) = GROUPS.iter().find(|g| g.id == group_id) else {
        return slots::toggle_slot(active_slots, key, false);
    };
    let member_ids: Vec<_> = group.variants.iter().filter_map(|v| slots::WidgetId::from_key(v.key)).collect();
    active_slots
        .iter()
        .filter(|raw| slots::parse_slot(raw).is_none_or(|p| !member_ids.contains(&p.id)))
        .cloned()
        .collect()
}

/// Returns groups matching `filter`, `query`, and `active_slots`.
pub fn filtered_groups(filter: GalleryFilter, query: &str, active_slots: &[String]) -> Vec<&'static WidgetGroup> {
    let q = query.trim().to_lowercase();
    GROUPS
        .iter()
        .filter(|g| match filter {
            GalleryFilter::All => true,
            GalleryFilter::Active => active_variant_of(active_slots, g).is_some(),
            GalleryFilter::Category(cat) => g.category == cat,
        })
        .filter(|g| {
            if q.is_empty() {
                return true;
            }
            if tr(g.title).to_lowercase().contains(&q)
                || tr(g.desc).to_lowercase().contains(&q)
                || g.title.to_lowercase().contains(&q)
                || g.id.to_lowercase().contains(&q)
            {
                return true;
            }
            g.variants.iter().any(|v| {
                v.key.to_lowercase().contains(&q)
                    || (!v.label.is_empty() && (tr(v.label).to_lowercase().contains(&q) || v.label.to_lowercase().contains(&q)))
                    || catalog_meta(v.key).is_some_and(|m| tr(m.title).to_lowercase().contains(&q) || tr(m.desc).to_lowercase().contains(&q))
            })
        })
        .collect()
}

/// Setup hint for widgets that benefit from user configuration before showing live data.
fn setup_badge(group: &WidgetGroup, cfg: &Config) -> Option<SetupBadge> {
    match group.id {
        "calendar" if !crate::services::google_calendar::is_connected() && crate::calendar::feeds::feeds().is_empty() => {
            Some(SetupBadge::Page("Calendar"))
        }
        "gmail" if !crate::services::gmail::is_imap_configured() => Some(SetupBadge::Page("Notifications")),
        "weather_group" if cfg.widgets.place.trim().is_empty() => Some(SetupBadge::Page("Tabs")),
        _ => None,
    }
}

fn columns(inner_w: f32) -> usize {
    (((inner_w + CARD_GAP) / (CARD_MIN_W + CARD_GAP)).floor() as usize).clamp(2, 4)
}

fn search_row_stacked(inner_w: f32) -> bool {
    inner_w < 460.0
}

fn presets_rows(inner_w: f32) -> usize {
    if inner_w >= 460.0 { 1 } else { 2 }
}

fn filter_block_height(inner_w: f32) -> f32 {
    let rows: usize = if inner_w >= 960.0 {
        1
    } else if inner_w >= 540.0 {
        2
    } else if inner_w >= 340.0 {
        3
    } else {
        4
    };
    rows as f32 * CHIP_H + (rows.saturating_sub(1) as f32) * CHIP_GAP_Y
}

fn header_height(inner_w: f32) -> f32 {
    let search_h = if search_row_stacked(inner_w) { SEARCH_H * 2.0 + 6.0 } else { SEARCH_H };
    let pr = presets_rows(inner_w);
    let preset_h = pr as f32 * CHIP_H + (pr.saturating_sub(1) as f32) * CHIP_GAP_Y;
    let filter_h = filter_block_height(inner_w);
    TOP_Y + search_h + ROW_GAP + preset_h + ROW_GAP + filter_h + GRID_TOP_GAP
}

/// Total height (DIP) of the Visual Widget Gallery 2.0 card.
pub fn height(w: f32, filter: GalleryFilter, query: &str, cfg: &Config) -> f32 {
    let inner_w = (w - 2.0 * INSET).max(240.0);
    let active_slots = cfg.slots_for_profile(cfg.profiles.active);
    let count = filtered_groups(filter, query, active_slots).len();
    let cols = columns(inner_w);
    let rows = if count == 0 { 1 } else { count.div_ceil(cols) };
    let grid_h = if count == 0 { 72.0 } else { rows as f32 * CARD_H + (rows.saturating_sub(1) as f32) * CARD_GAP };
    header_height(inner_w) + grid_h + 20.0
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
            power_plan: crate::taskbar::metrics::PowerPlanKind::Balanced,
            bt_devices: vec![crate::taskbar::metrics::BtBatteryStat {
                name: "Headset".into(),
                address: "aa:bb:cc:dd:ee:ff".into(),
                connected: true,
                battery: Some(82),
            }],
            ping_ms: Some(18),
            ping_history: vec![0.14, 0.12, 0.18, 0.11, 0.15, 0.22, 0.13, 0.12],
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
            Event { title: "Daily".into(), start: now + 20, end: now + 50, all_day: false, meeting_url: None },
        )],
        awake: true,
        recent_colors: vec![crate::tools::color_picker::PickedColor::from_rgb(0xE8, 0xB8, 0x7A)],
        recent_clips: vec!["https://github.com/MatheusFFranco/AurariDock".into()],
        snippets: vec![crate::clipboard::snippets::Snippet {
            id: 1,
            title: "Email".into(),
            keyword: "mail".into(),
            body: "hello@example.com".into(),
        }],
    }
}

/// Draws the Visual Widget Gallery 2.0.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter,
    ptr: &Pointer,
    r: RectF,
    cfg: &Config,
    filter: GalleryFilter,
    query: &str,
    search_focused: bool,
    hits: &mut Vec<(RectF, GalleryHit)>,
) {
    let x0 = r.x + INSET;
    let inner_w = (r.w - 2.0 * INSET).max(240.0);
    let active_slots = cfg.slots_for_profile(cfg.profiles.active);
    let accent = p.theme.accent;

    // Top-right active widget count badge
    let active_count = GROUPS.iter().filter(|g| active_variant_of(active_slots, g).is_some()).count();
    let badge_text = trf("{} active", &[&active_count]);
    let st_badge = TextStyle { size: 12.0, weight: 600, color: accent, align: Align::Right, ..TextStyle::default() };
    p.text(&badge_text, RectF { x: x0 + inner_w * 0.55, y: r.y + 14.0, w: inner_w * 0.45, h: 20.0 }, &st_badge);

    // Row 1: Instant Search Box + 3-segment Profile Selector
    let spec = p.style();
    let ctrl_r = spec.control_radius.min(R_CONTROL);
    let card_r = spec.card_radius.clamp(4.0, R_CARD + 3.0);
    let stacked = search_row_stacked(inner_w);
    let search_w = if stacked { inner_w } else { (inner_w - PROFILE_SEG_W - 10.0).max(120.0) };
    let search_rect = RectF { x: x0, y: r.y + TOP_Y, w: search_w, h: SEARCH_H };
    let search_bg = if search_focused { p.theme.text.with_alpha(0x18) } else { p.well_bg() };
    p.round_rect(search_rect, ctrl_r, search_bg);
    p.round_rect_stroke(search_rect, ctrl_r, if search_focused { 1.3 } else { 1.0 }, if search_focused { accent } else { p.inner_border() });
    p.icon('\u{E721}', RectF { x: search_rect.x + 8.0, y: search_rect.y, w: 18.0, h: search_rect.h }, 12.5, faint(0xAA));
    let query_text = if query.is_empty() { tr("Search widgets…") } else { query };
    let query_st = TextStyle { size: 12.0, color: if query.is_empty() { faint(0x7A) } else { WHITE }, ellipsis: true, ..TextStyle::default() };
    let clear_room = if query.is_empty() { 8.0 } else { 26.0 };
    p.text(query_text, RectF { x: search_rect.x + 30.0, y: search_rect.y, w: (search_rect.w - 30.0 - clear_room).max(20.0), h: search_rect.h }, &query_st);
    hits.push((search_rect, GalleryHit::FocusSearch));
    if !query.is_empty() {
        let cb = RectF { x: search_rect.x + search_rect.w - 24.0, y: search_rect.y + 3.0, w: 22.0, h: 24.0 };
        p.icon('\u{E711}', cb, 9.5, faint(0xB8));
        hits.push((cb, GalleryHit::ClearSearch));
    }

    let prof_x = if stacked { x0 } else { x0 + inner_w - PROFILE_SEG_W };
    let prof_y = if stacked { search_rect.y + SEARCH_H + 6.0 } else { r.y + TOP_Y };
    let prof_w = if stacked { inner_w } else { PROFILE_SEG_W };
    let prof_bar = RectF { x: prof_x, y: prof_y, w: prof_w, h: SEARCH_H };
    p.round_rect(prof_bar, ctrl_r, p.well_bg());
    p.round_rect_stroke(prof_bar, ctrl_r, 1.0, p.inner_border());
    let profiles = [
        (ProfileMode::Normal, k!("Normal")),
        (ProfileMode::Work, k!("Work")),
        (ProfileMode::Gamer, k!("Gamer")),
    ];
    let pw = (prof_w - 4.0) / 3.0;
    let pst = TextStyle { size: 11.5, weight: 600, color: WHITE, align: Align::Center, ellipsis: true, ..TextStyle::default() };
    let inner_r = (ctrl_r - 1.5).max(2.0);
    for (idx, (mode, label_key)) in profiles.into_iter().enumerate() {
        let seg = RectF { x: prof_bar.x + 2.0 + idx as f32 * pw, y: prof_bar.y + 2.0, w: pw, h: prof_bar.h - 4.0 };
        let on = cfg.profiles.active == mode;
        if on {
            p.round_rect(seg, inner_r, p.active_fill());
            if !spec.solid_active {
                p.round_rect_stroke(seg, inner_r, 1.0, accent);
            }
        } else if ptr.look(seg) == Look::Hover {
            p.round_rect(seg, inner_r, faint(0x14));
        }
        let fg = if on { p.active_ink() } else { faint(0xB8) };
        p.text(tr(label_key), seg, &TextStyle { color: fg, ..pst.clone() });
        hits.push((seg, GalleryHit::SetProfile(mode)));
    }

    // Row 2: Dock Presets strip
    let mut px = x0;
    let mut py = prof_y + SEARCH_H + ROW_GAP;
    let lbl_st = TextStyle { size: 11.5, weight: 600, color: faint(0x98), align: Align::Left, ..TextStyle::default() };
    let presets_lbl = tr("Presets:");
    let plw = p.text_width(presets_lbl, &lbl_st).ceil() + 8.0;
    p.text(presets_lbl, RectF { x: px, y: py, w: plw, h: CHIP_H }, &lbl_st);
    px += plw;
    let pr_st = TextStyle { size: 11.5, weight: 600, color: WHITE, align: Align::Center, ..TextStyle::default() };
    for preset in PRESETS {
        let label = tr(preset.label);
        let bw = (p.text_width(label, &pr_st).ceil() + 20.0).min(inner_w);
        if px > x0 && px + bw > x0 + inner_w {
            px = x0;
            py += CHIP_H + CHIP_GAP_Y;
        }
        let btn = RectF { x: px, y: py, w: bw, h: CHIP_H };
        let look = ptr.look(btn);
        let alpha = match look {
            Look::Idle => 0x10,
            Look::Hover => 0x1E,
            Look::Pressed => 0x0A,
        };
        p.round_rect(btn, ctrl_r, if look == Look::Idle { p.well_bg() } else { faint(alpha) });
        p.round_rect_stroke(btn, ctrl_r, 1.0, if look != Look::Idle { accent } else { p.inner_border() });
        p.text(label, btn, &TextStyle { color: if look != Look::Idle { WHITE } else { faint(0xD8) }, ..pr_st.clone() });
        hits.push((btn, GalleryHit::ApplyPreset(preset.slots)));
        px += bw + CHIP_GAP_X;
    }

    // Row 3: Category Filter Pills (including Active tab)
    let mut cx = x0;
    let mut cy = py + CHIP_H + ROW_GAP;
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
            p.round_rect(chip, ctrl_r, p.active_fill());
            if !spec.solid_active {
                p.round_rect_stroke(chip, ctrl_r, 1.25, accent);
            }
        } else {
            let alpha = match look {
                Look::Idle => 0x0E,
                Look::Hover => 0x18,
                Look::Pressed => 0x0A,
            };
            p.round_rect(chip, ctrl_r, if look == Look::Idle { p.well_bg() } else { faint(alpha) });
            p.round_rect_stroke(chip, ctrl_r, 1.0, p.inner_border());
        }
        let fg = if on { p.active_ink() } else { faint(0xCC) };
        let st = TextStyle { color: fg, ..chip_st.clone() };
        p.text(label, chip, &st);
        hits.push((chip, GalleryHit::Filter(f_kind)));
        cx += cw + CHIP_GAP_X;
    }

    // Grid of grouped widget cards
    let list = filtered_groups(filter, query, active_slots);
    let actual_grid_y = cy + CHIP_H + GRID_TOP_GAP;
    let est_grid_y = r.y + header_height(inner_w);
    let grid_y = actual_grid_y.max(est_grid_y);

    if list.is_empty() {
        let empty = RectF { x: x0, y: grid_y, w: inner_w, h: 64.0 };
        p.round_rect(empty, card_r, p.well_bg());
        let st = TextStyle { size: 12.5, color: faint(0x9A), align: Align::Center, ..TextStyle::default() };
        p.text(tr("No matching widgets"), empty, &st);
        return;
    }

    let cols = columns(inner_w);
    let card_w = (inner_w - (cols - 1) as f32 * CARD_GAP) / cols as f32;
    let sample = sample_data(cfg);
    let active_t = cfg.active_theme();
    let preview_theme = Theme { accent, ..active_t.clone() };

    for (idx, group) in list.iter().enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let card = RectF {
            x: x0 + col as f32 * (card_w + CARD_GAP),
            y: grid_y + row as f32 * (CARD_H + CARD_GAP),
            w: card_w,
            h: CARD_H,
        };
        let active_key = active_variant_of(active_slots, group);
        let enabled = active_key.is_some();
        let shown_key = active_key.unwrap_or(group.variants[0].key);
        let shown_meta = catalog_meta(shown_key);
        let look = ptr.look(card);

        let fill = if enabled {
            Rgba(accent.0, accent.1, accent.2, if look == Look::Hover { 0x22 } else { 0x18 })
        } else {
            match look {
                Look::Idle => p.well_bg(),
                Look::Hover => faint(0x12),
                Look::Pressed => faint(0x08),
            }
        };
        p.round_rect(card, card_r, fill);
        let border = if enabled {
            accent
        } else if look != Look::Idle {
            faint(0x34)
        } else {
            p.inner_border()
        };
        p.round_rect_stroke(card, card_r, if enabled { 1.6 } else { 1.0 }, border);

        // Live Direct2D widget preview stage
        let stage = RectF { x: card.x + 9.0, y: card.y + 9.0, w: card.w - 18.0, h: STAGE_H };
        let stage_r = spec.card_radius.clamp(4.0, 9.0);
        let stage_bg = if active_t.tint.is_light() {
            Rgba(active_t.tint.0, active_t.tint.1, active_t.tint.2, 0xEC)
        } else {
            Rgba(0x0E, 0x11, 0x1A, 0xDC)
        };
        p.round_rect(stage, stage_r, stage_bg);
        if spec.sheen_alpha > 0 {
            p.sheen(RectF { h: 22.0, ..stage }, stage_r, WHITE, 0x0C);
        }
        p.round_rect_stroke(stage, stage_r, 0.75, p.inner_border());

        if let Some(meta) = shown_meta {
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
        }

        // Active checkmark badge at top-right corner
        if enabled {
            let bx = card.x + card.w - 17.0;
            let by = card.y + 17.0;
            p.circle(bx, by, 8.5, accent);
            p.icon('\u{E73E}', RectF { x: bx - 8.5, y: by - 8.5, w: 17.0, h: 17.0 }, 9.5, p.ink_on(accent));
        }

        // Title + optional amber setup badge on same row
        let tx = card.x + 11.0;
        let tw = card.w - 22.0;
        let badge = setup_badge(group, cfg);
        let title_y = stage.y + stage.h + 8.0;
        let badge_room = if badge.is_some() { 64.0 } else { 0.0 };
        let st_title = TextStyle { size: 12.5, weight: 600, color: WHITE, align: Align::Left, ellipsis: true, ..TextStyle::default() };
        p.text(tr(group.title), RectF { x: tx, y: title_y, w: (tw - badge_room).max(40.0), h: 17.0 }, &st_title);

        let st_desc = TextStyle { size: 10.5, color: faint(0x98), align: Align::Left, ellipsis: true, ..TextStyle::default() };
        p.text(tr(group.desc), RectF { x: tx, y: title_y + 18.0, w: tw, h: 16.0 }, &st_desc);

        // Card base hit toggles the currently shown variant on/off
        hits.push((card, GalleryHit::Toggle(shown_key, !enabled)));

        // Optional clickable Setup badge (pushed after card so it takes priority)
        if let Some(SetupBadge::Page(page_title)) = badge {
            let lbl = tr("Setup");
            let bst = TextStyle { size: 10.0, weight: 600, color: AMBER, align: Align::Center, ..TextStyle::default() };
            let bw = (p.text_width(lbl, &bst).ceil() + 14.0).min(60.0);
            let br = RectF { x: tx + tw - bw, y: title_y, w: bw, h: 17.0 };
            p.round_rect(br, 8.5, Rgba(AMBER.0, AMBER.1, AMBER.2, 0x26));
            p.round_rect_stroke(br, 8.5, 0.8, AMBER);
            p.text(lbl, br, &bst);
            hits.push((br, GalleryHit::JumpPage(page_title)));
        }

        // Inline variant selector pills at the bottom of grouped cards
        if group.variants.len() > 1 {
            let vy = card.y + card.h - VARIANT_H - 9.0;
            let count = group.variants.len();
            let vw = ((tw - (count.saturating_sub(1) as f32) * VARIANT_GAP) / count as f32).max(20.0);
            let vst = TextStyle { size: 9.5, weight: 600, color: WHITE, align: Align::Center, ellipsis: true, ..TextStyle::default() };
            for (vi, v) in group.variants.iter().enumerate() {
                let vr = RectF { x: tx + vi as f32 * (vw + VARIANT_GAP), y: vy, w: vw, h: VARIANT_H };
                let is_sel = active_key == Some(v.key);
                let vlook = ptr.look(vr);
                let bg = if is_sel {
                    p.active_fill()
                } else if vlook != Look::Idle {
                    faint(0x1E)
                } else {
                    p.well_bg()
                };
                let vr_rad = spec.control_radius.min(6.0);
                p.round_rect(vr, vr_rad, bg);
                p.round_rect_stroke(vr, vr_rad, if is_sel { 1.0 } else { 0.7 }, if is_sel { accent } else { p.inner_border() });
                let vfg = if is_sel { p.active_ink() } else { faint(0xC2) };
                p.text(tr(v.label), vr, &TextStyle { color: vfg, ..vst.clone() });
                hits.push((vr, GalleryHit::SelectVariant(group.id, v.key)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn groups_cover_every_catalog_widget_exactly_once() {
        let mut seen = HashSet::new();
        for g in GROUPS {
            assert!(!g.variants.is_empty(), "empty group {}", g.id);
            for v in g.variants {
                assert!(catalog_meta(v.key).is_some(), "unknown variant key {}", v.key);
                assert!(seen.insert(v.key), "duplicate variant key {}", v.key);
            }
        }
        for m in CATALOG {
            assert!(seen.contains(m.key), "catalog widget {} missing from GROUPS", m.key);
        }
        assert_eq!(seen.len(), CATALOG.len());
    }

    #[test]
    fn gallery_filters_and_search_work() {
        let active = vec!["battery_ring".to_string(), "clock".to_string()];
        let all = filtered_groups(GalleryFilter::All, "", &active);
        assert_eq!(all.len(), GROUPS.len());
        let act = filtered_groups(GalleryFilter::Active, "", &active);
        assert_eq!(act.len(), 2);
        let q = filtered_groups(GalleryFilter::All, "flip", &active);
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].id, "clock_group");
    }

    #[test]
    fn swapping_variant_replaces_in_place() {
        let slots = vec!["audio".to_string(), "battery_ring".to_string(), "clock".to_string()];
        let next = swap_group_variant(&slots, "battery_group", "battery_dots");
        assert_eq!(next, vec!["audio", "battery_dots", "clock"]);
    }
}
