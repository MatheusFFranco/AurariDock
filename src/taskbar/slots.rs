//! Modular Smart Dock widget slots: registry of all 58 modular widgets
//! (+ 4 built-in dock modules = 62 v1 widgets), config parsing, telemetry mask
//! calculation, sizing, and Direct2D rendering dispatch.

use super::metrics::{DockTelemetry, MediaBrief, ServiceMask};
use super::{widgets_clocks, widgets_prod, widgets_sys, widgets_weather};
use crate::calendar::ics::Event;
use crate::config::{Rgba, TempUnit, Theme};
use crate::layout::RectF;
use crate::notes::Note;
use crate::services::currency::Rates;
use crate::services::gmail::GmailState;
use crate::todo::Todo;
use crate::ui::painter::Painter;
use crate::widgets::weather::Report as WeatherReport;

/// Category used to group Smart Dock widgets into neat cards in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SlotCategory {
    System,
    MediaAudio,
    AppsFiles,
    Clocks,
    Weather,
    Productivity,
    Mail,
}

/// All Smart Dock widgets (58 catalog items across System, Media & Audio,
/// Apps & Files, Clocks, Weather, Productivity, and Mail, plus Divider).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WidgetId {
    // System
    GpuTemp,
    Cpu,
    Ram,
    TopCpu,
    TopRam,
    Network,
    Battery,
    BatteryRing,
    BatteryCore,
    BatteryDots,
    BatteryGauge,
    QuickToggles,
    Brightness,
    Dnd,
    Notifications,
    ThemeToggle,
    Keyboard,
    DayProgress,
    MonthProgress,
    YearProgress,
    Awake,
    PowerPlan,
    BluetoothBattery,
    Ping,
    // Media & Audio
    Media,
    MediaCompact,
    MediaMini,
    MediaBar,
    Audio,
    Mic,
    // Apps & Files
    Storage,
    RecycleBin,
    Recent,
    Search,
    Commands,
    Screenshot,
    ColorPicker,
    PixelRuler,
    Studio,
    WindowSnap,
    // Clocks (11)
    Clock,
    FlipClock,
    AnalogClock,
    SegmentClock,
    Date,
    DayNumber,
    Today,
    WeekStrip,
    ClockWeather,
    WorldClocks,
    WorldTime,
    // Weather (6)
    Weather,
    WeatherDetails,
    TodayForecast,
    WeatherStatus,
    Hourly,
    SunriseSunset,
    // Productivity (8 — no Screen Time / no Day Timeline)
    Pomodoro,
    Timer,
    Stopwatch,
    Todos,
    Notes,
    WhatsApp,
    Currency,
    Calendar,
    Clipboard,
    // Mail (1)
    Gmail,
    // Layout
    Divider,
}

/// Visual density variant selected via `"id:variant"` in `taskbar.slots`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SlotVariant {
    #[default]
    Default,
    Compact,
    IconOnly,
}

/// One parsed slot entry from `taskbar.slots`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotSpec {
    /// Original config token (preserved on drag-reorder).
    pub raw: String,
    pub id: WidgetId,
    pub variant: SlotVariant,
}

/// Metadata for Settings UI and telemetry scheduling.
pub struct SlotMeta {
    pub key: &'static str,
    pub id: WidgetId,
    pub category: SlotCategory,
    pub title: &'static str,
    pub desc: &'static str,
}

/// All toggleable Smart Dock widgets shown in Settings -> Dock widgets.
pub const CATALOG: &[SlotMeta] = &[
    // --- System ---
    SlotMeta { key: "gpu_temp", id: WidgetId::GpuTemp, category: SlotCategory::System, title: k!("GPU temperature"), desc: k!("NVIDIA GPU temperature monitor") },
    SlotMeta { key: "cpu", id: WidgetId::Cpu, category: SlotCategory::System, title: k!("CPU usage"), desc: k!("Live processor load ring with Task Manager panel") },
    SlotMeta { key: "ram", id: WidgetId::Ram, category: SlotCategory::System, title: k!("Memory usage"), desc: k!("Live RAM ring and gigabytes used") },
    SlotMeta { key: "top_cpu", id: WidgetId::TopCpu, category: SlotCategory::System, title: k!("Top CPU"), desc: k!("Hottest running app by CPU with quick End task panel") },
    SlotMeta { key: "top_ram", id: WidgetId::TopRam, category: SlotCategory::System, title: k!("Top RAM"), desc: k!("Largest app in memory with quick End task panel") },
    SlotMeta { key: "network", id: WidgetId::Network, category: SlotCategory::System, title: k!("Network speed"), desc: k!("Live download and upload throughput with sparkline") },
    SlotMeta { key: "battery", id: WidgetId::Battery, category: SlotCategory::System, title: k!("Battery"), desc: k!("Battery percentage and charging status pill") },
    SlotMeta { key: "battery_ring", id: WidgetId::BatteryRing, category: SlotCategory::System, title: k!("Battery ring"), desc: k!("Circular battery ring indicator") },
    SlotMeta { key: "battery_core", id: WidgetId::BatteryCore, category: SlotCategory::System, title: k!("Battery core"), desc: k!("Filled vertical power core meter") },
    SlotMeta { key: "battery_dots", id: WidgetId::BatteryDots, category: SlotCategory::System, title: k!("Battery dots"), desc: k!("Five-dot segmented battery level") },
    SlotMeta { key: "battery_gauge", id: WidgetId::BatteryGauge, category: SlotCategory::System, title: k!("Battery gauge"), desc: k!("Semicircular arc battery gauge") },
    SlotMeta { key: "quick_toggles", id: WidgetId::QuickToggles, category: SlotCategory::System, title: k!("Quick toggles"), desc: k!("One-click panel for Wi-Fi, Bluetooth, Hotspot and Airplane") },
    SlotMeta { key: "brightness", id: WidgetId::Brightness, category: SlotCategory::System, title: k!("Brightness"), desc: k!("Display brightness level with interactive slider panel") },
    SlotMeta { key: "dnd", id: WidgetId::Dnd, category: SlotCategory::System, title: k!("Do Not Disturb"), desc: k!("Silence Windows notification toasts in one click") },
    SlotMeta { key: "notifications", id: WidgetId::Notifications, category: SlotCategory::System, title: k!("Notifications pill"), desc: k!("Unread notification count; click opens Notifications") },
    SlotMeta { key: "theme_toggle", id: WidgetId::ThemeToggle, category: SlotCategory::System, title: k!("Theme toggle"), desc: k!("Switch Windows between Dark and Light mode in one click") },
    SlotMeta { key: "keyboard", id: WidgetId::Keyboard, category: SlotCategory::System, title: k!("Touch keyboard"), desc: k!("Open Windows on-screen touch keyboard in one click") },
    SlotMeta { key: "day_progress", id: WidgetId::DayProgress, category: SlotCategory::System, title: k!("Day progress"), desc: k!("Visual dot progress of the current day") },
    SlotMeta { key: "month_progress", id: WidgetId::MonthProgress, category: SlotCategory::System, title: k!("Month progress"), desc: k!("Visual dot progress of the current month") },
    SlotMeta { key: "year_progress", id: WidgetId::YearProgress, category: SlotCategory::System, title: k!("Year progress"), desc: k!("Visual dot progress of the current year") },
    SlotMeta { key: "awake", id: WidgetId::Awake, category: SlotCategory::System, title: k!("Keep awake"), desc: k!("Prevent sleep and display dimming in one click") },
    SlotMeta { key: "power_plan", id: WidgetId::PowerPlan, category: SlotCategory::System, title: k!("Power plan"), desc: k!("Switch between Power saver, Balanced and High performance") },
    SlotMeta { key: "bt_battery", id: WidgetId::BluetoothBattery, category: SlotCategory::System, title: k!("Bluetooth battery"), desc: k!("Battery level of connected headphones, mice or controllers") },
    SlotMeta { key: "ping", id: WidgetId::Ping, category: SlotCategory::System, title: k!("Ping latency"), desc: k!("Live network latency pill with history graph") },
    // --- Media & Audio ---
    SlotMeta { key: "media", id: WidgetId::Media, category: SlotCategory::MediaAudio, title: k!("Now playing"), desc: k!("Full now playing pill with playback controls panel") },
    SlotMeta { key: "media_compact", id: WidgetId::MediaCompact, category: SlotCategory::MediaAudio, title: k!("Now playing compact"), desc: k!("Shorter track pill for tighter docks") },
    SlotMeta { key: "media_mini", id: WidgetId::MediaMini, category: SlotCategory::MediaAudio, title: k!("Now playing mini"), desc: k!("Play/pause icon pill with full media panel") },
    SlotMeta { key: "media_bar", id: WidgetId::MediaBar, category: SlotCategory::MediaAudio, title: k!("Now playing bar"), desc: k!("Track title paired with live playback progress bar") },
    SlotMeta { key: "audio", id: WidgetId::Audio, category: SlotCategory::MediaAudio, title: k!("Audio switcher"), desc: k!("Volume bar and one-click audio output switcher") },
    SlotMeta { key: "mic", id: WidgetId::Mic, category: SlotCategory::MediaAudio, title: k!("Microphone toggle"), desc: k!("Quick microphone mute button with live in-use indicator") },
    // --- Apps & Files ---
    SlotMeta { key: "storage", id: WidgetId::Storage, category: SlotCategory::AppsFiles, title: k!("Storage"), desc: k!("Local drive usage pill with drive list panel") },
    SlotMeta { key: "recycle_bin", id: WidgetId::RecycleBin, category: SlotCategory::AppsFiles, title: k!("Recycle Bin"), desc: k!("Shows item count with quick open and empty actions") },
    SlotMeta { key: "recent", id: WidgetId::Recent, category: SlotCategory::AppsFiles, title: k!("Recently opened"), desc: k!("Quick panel listing recently opened files") },
    SlotMeta { key: "search", id: WidgetId::Search, category: SlotCategory::AppsFiles, title: k!("Quick search"), desc: k!("Open Aurari Dock Search directly from the dock") },
    SlotMeta { key: "commands", id: WidgetId::Commands, category: SlotCategory::AppsFiles, title: k!("Commands"), desc: k!("Quick system actions launcher (Lock, Sleep, Settings…)") },
    SlotMeta { key: "screenshot", id: WidgetId::Screenshot, category: SlotCategory::AppsFiles, title: k!("Screenshot capture"), desc: k!("Capture a region or full screen from the dock") },
    SlotMeta { key: "color_picker", id: WidgetId::ColorPicker, category: SlotCategory::AppsFiles, title: k!("Color picker"), desc: k!("Pick any screen pixel as HEX/RGB with magnifier loupe") },
    SlotMeta { key: "pixel_ruler", id: WidgetId::PixelRuler, category: SlotCategory::AppsFiles, title: k!("Pixel ruler"), desc: k!("Measure distances and boxes in pixels across the screen") },
    SlotMeta { key: "studio", id: WidgetId::Studio, category: SlotCategory::AppsFiles, title: k!("Aurari Studio"), desc: k!("Quick launcher for notes, Canvas boards and Graph view") },
    SlotMeta { key: "window_snap", id: WidgetId::WindowSnap, category: SlotCategory::AppsFiles, title: k!("Window snap"), desc: k!("Snap active window to halves, quarters or center") },
    SlotMeta { key: "divider", id: WidgetId::Divider, category: SlotCategory::AppsFiles, title: k!("Divider"), desc: k!("Thin visual separator line between dock widgets") },
    // --- Clocks ---
    SlotMeta { key: "clock", id: WidgetId::Clock, category: SlotCategory::Clocks, title: k!("Digital clock"), desc: k!("Crisp digital time and short date pill") },
    SlotMeta { key: "flip_clock", id: WidgetId::FlipClock, category: SlotCategory::Clocks, title: k!("Flip clock"), desc: k!("Retro split-flap dark tiles for hours and minutes") },
    SlotMeta { key: "analog_clock", id: WidgetId::AnalogClock, category: SlotCategory::Clocks, title: k!("Analog minimal"), desc: k!("Minimal vector watch face with live hands") },
    SlotMeta { key: "segment_clock", id: WidgetId::SegmentClock, category: SlotCategory::Clocks, title: k!("Segment clock"), desc: k!("Seven-segment digital clock display") },
    SlotMeta { key: "date", id: WidgetId::Date, category: SlotCategory::Clocks, title: k!("Date"), desc: k!("Compact weekday and calendar date pill") },
    SlotMeta { key: "day_number", id: WidgetId::DayNumber, category: SlotCategory::Clocks, title: k!("Day number"), desc: k!("Calendar tear-off badge showing today's day number") },
    SlotMeta { key: "today", id: WidgetId::Today, category: SlotCategory::Clocks, title: k!("Today"), desc: k!("Current day name and month summary") },
    SlotMeta { key: "week_strip", id: WidgetId::WeekStrip, category: SlotCategory::Clocks, title: k!("7 days"), desc: k!("Seven-day week strip highlighting today") },
    SlotMeta { key: "clock_weather", id: WidgetId::ClockWeather, category: SlotCategory::Clocks, title: k!("Clock & weather"), desc: k!("Current time paired with live temperature") },
    SlotMeta { key: "world_clocks", id: WidgetId::WorldClocks, category: SlotCategory::Clocks, title: k!("World clocks"), desc: k!("Three mini analog dials for global time zones") },
    SlotMeta { key: "world_time", id: WidgetId::WorldTime, category: SlotCategory::Clocks, title: k!("World time"), desc: k!("Digital UTC clock with world time zones panel") },
    // --- Weather ---
    SlotMeta { key: "weather", id: WidgetId::Weather, category: SlotCategory::Weather, title: k!("Weather"), desc: k!("Current sky icon and live temperature") },
    SlotMeta { key: "weather_details", id: WidgetId::WeatherDetails, category: SlotCategory::Weather, title: k!("Weather details"), desc: k!("Temperature alongside humidity and wind speed") },
    SlotMeta { key: "today_forecast", id: WidgetId::TodayForecast, category: SlotCategory::Weather, title: k!("Today & forecast"), desc: k!("Today's high and low temperatures with 3-day outlook") },
    SlotMeta { key: "weather_status", id: WidgetId::WeatherStatus, category: SlotCategory::Weather, title: k!("Weather status"), desc: k!("Sky icon paired with current weather condition") },
    SlotMeta { key: "hourly", id: WidgetId::Hourly, category: SlotCategory::Weather, title: k!("Hourly weather"), desc: k!("Upcoming hours temperature strip") },
    SlotMeta { key: "sunrise_sunset", id: WidgetId::SunriseSunset, category: SlotCategory::Weather, title: k!("Sunrise & sunset"), desc: k!("Today's sunrise and sunset times") },
    // --- Productivity ---
    SlotMeta { key: "pomodoro", id: WidgetId::Pomodoro, category: SlotCategory::Productivity, title: k!("Pomodoro"), desc: k!("Focus timer with panel controls and island alerts") },
    SlotMeta { key: "timer", id: WidgetId::Timer, category: SlotCategory::Productivity, title: k!("Timer"), desc: k!("Quick countdown presets (5, 15, 25, 60 min) in one click") },
    SlotMeta { key: "stopwatch", id: WidgetId::Stopwatch, category: SlotCategory::Productivity, title: k!("Stopwatch"), desc: k!("Precision stopwatch with lap history panel") },
    SlotMeta { key: "todos", id: WidgetId::Todos, category: SlotCategory::Productivity, title: k!("To-dos"), desc: k!("Open task badge shared live with the Island Todo tab") },
    SlotMeta { key: "notes", id: WidgetId::Notes, category: SlotCategory::Productivity, title: k!("Notes"), desc: k!("Quick notes preview shared with the Island Notes tab") },
    SlotMeta { key: "whatsapp", id: WidgetId::WhatsApp, category: SlotCategory::Productivity, title: k!("WhatsApp"), desc: k!("Unread WhatsApp badge and message preview from Windows notifications") },
    SlotMeta { key: "currency", id: WidgetId::Currency, category: SlotCategory::Productivity, title: k!("Currency"), desc: k!("Live USD/EUR/GBP to BRL exchange rates") },
    SlotMeta { key: "calendar", id: WidgetId::Calendar, category: SlotCategory::Productivity, title: k!("Calendar"), desc: k!("Next Google Calendar or iCal event with live countdown") },
    SlotMeta { key: "clipboard", id: WidgetId::Clipboard, category: SlotCategory::Productivity, title: k!("Clipboard & snippets"), desc: k!("Recent copies and reusable text snippets on the dock") },
    // --- Mail ---
    SlotMeta { key: "gmail", id: WidgetId::Gmail, category: SlotCategory::Mail, title: k!("Gmail"), desc: k!("Unread count and inbox preview from notifications or Gmail") },
];

impl WidgetId {
    pub fn from_key(key: &str) -> Option<WidgetId> {
        match key.trim().to_ascii_lowercase().as_str() {
            "gpu_temp" | "gpu" | "temperature" => Some(WidgetId::GpuTemp),
            "cpu" => Some(WidgetId::Cpu),
            "ram" | "memory" => Some(WidgetId::Ram),
            "top_cpu" => Some(WidgetId::TopCpu),
            "top_ram" => Some(WidgetId::TopRam),
            "network" | "net" => Some(WidgetId::Network),
            "battery" => Some(WidgetId::Battery),
            "battery_ring" => Some(WidgetId::BatteryRing),
            "battery_core" => Some(WidgetId::BatteryCore),
            "battery_dots" => Some(WidgetId::BatteryDots),
            "battery_gauge" => Some(WidgetId::BatteryGauge),
            "quick_toggles" => Some(WidgetId::QuickToggles),
            "brightness" => Some(WidgetId::Brightness),
            "dnd" | "do_not_disturb" => Some(WidgetId::Dnd),
            "notifications" | "notifs" => Some(WidgetId::Notifications),
            "theme_toggle" => Some(WidgetId::ThemeToggle),
            "keyboard" => Some(WidgetId::Keyboard),
            "day_progress" => Some(WidgetId::DayProgress),
            "month_progress" => Some(WidgetId::MonthProgress),
            "year_progress" => Some(WidgetId::YearProgress),
            "media" | "music" | "now_playing" => Some(WidgetId::Media),
            "media_compact" => Some(WidgetId::MediaCompact),
            "media_mini" => Some(WidgetId::MediaMini),
            "media_bar" => Some(WidgetId::MediaBar),
            "audio" | "sound" | "volume" => Some(WidgetId::Audio),
            "mic" | "microphone" => Some(WidgetId::Mic),
            "storage" | "disk" => Some(WidgetId::Storage),
            "recycle_bin" | "trash" => Some(WidgetId::RecycleBin),
            "recent" | "recently_opened" => Some(WidgetId::Recent),
            "search" => Some(WidgetId::Search),
            "commands" => Some(WidgetId::Commands),
            "screenshot" | "capture" => Some(WidgetId::Screenshot),
            "clock" => Some(WidgetId::Clock),
            "flip_clock" => Some(WidgetId::FlipClock),
            "analog_clock" => Some(WidgetId::AnalogClock),
            "segment_clock" => Some(WidgetId::SegmentClock),
            "date" => Some(WidgetId::Date),
            "day_number" => Some(WidgetId::DayNumber),
            "today" => Some(WidgetId::Today),
            "week_strip" | "7_days" => Some(WidgetId::WeekStrip),
            "clock_weather" => Some(WidgetId::ClockWeather),
            "world_clocks" => Some(WidgetId::WorldClocks),
            "world_time" => Some(WidgetId::WorldTime),
            "weather" => Some(WidgetId::Weather),
            "weather_details" => Some(WidgetId::WeatherDetails),
            "today_forecast" => Some(WidgetId::TodayForecast),
            "weather_status" => Some(WidgetId::WeatherStatus),
            "hourly" => Some(WidgetId::Hourly),
            "sunrise_sunset" => Some(WidgetId::SunriseSunset),
            "pomodoro" | "pomo" => Some(WidgetId::Pomodoro),
            "timer" | "countdown" => Some(WidgetId::Timer),
            "stopwatch" => Some(WidgetId::Stopwatch),
            "todos" | "todo" | "tasks" => Some(WidgetId::Todos),
            "notes" | "note" => Some(WidgetId::Notes),
            "whatsapp" | "wa" => Some(WidgetId::WhatsApp),
            "currency" | "fx" | "brl" => Some(WidgetId::Currency),
            "calendar" | "cal" | "events" => Some(WidgetId::Calendar),
            "gmail" | "mail" => Some(WidgetId::Gmail),
            "awake" | "caffeine" | "keep_awake" => Some(WidgetId::Awake),
            "power_plan" | "power" => Some(WidgetId::PowerPlan),
            "bt_battery" | "bluetooth_battery" | "bt" => Some(WidgetId::BluetoothBattery),
            "ping" | "latency" => Some(WidgetId::Ping),
            "color_picker" | "eyedropper" | "color" => Some(WidgetId::ColorPicker),
            "pixel_ruler" | "ruler" | "measure" => Some(WidgetId::PixelRuler),
            "studio" | "aurari_studio" => Some(WidgetId::Studio),
            "window_snap" | "snap" => Some(WidgetId::WindowSnap),
            "clipboard" | "snippets" | "clip" => Some(WidgetId::Clipboard),
            "divider" | "sep" | "|" => Some(WidgetId::Divider),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        if self == WidgetId::Divider {
            return k!("Divider");
        }
        CATALOG.iter().find(|m| m.id == self).map_or(k!("Widget"), |m| m.title)
    }

    pub fn needs_weather(self) -> bool {
        matches!(
            self,
            WidgetId::ClockWeather
                | WidgetId::Weather
                | WidgetId::WeatherDetails
                | WidgetId::TodayForecast
                | WidgetId::WeatherStatus
                | WidgetId::Hourly
                | WidgetId::SunriseSunset
        )
    }

    pub fn mask(self) -> ServiceMask {
        match self {
            WidgetId::GpuTemp => ServiceMask::GPU_TEMP,
            WidgetId::Cpu => ServiceMask::CPU,
            WidgetId::Ram => ServiceMask::RAM,
            WidgetId::TopCpu | WidgetId::TopRam => ServiceMask::TOP_PROCS,
            WidgetId::Network => ServiceMask::NETWORK,
            WidgetId::Brightness => ServiceMask::BRIGHTNESS,
            WidgetId::Dnd | WidgetId::ThemeToggle => ServiceMask::SYSTEM_FLAGS,
            WidgetId::Storage => ServiceMask::STORAGE,
            WidgetId::RecycleBin => ServiceMask::RECYCLE,
            WidgetId::Recent => ServiceMask::RECENT,
            WidgetId::PowerPlan => ServiceMask::POWER_PLAN,
            WidgetId::BluetoothBattery => ServiceMask::BT_BATTERY,
            WidgetId::Ping => ServiceMask::PING,
            _ => ServiceMask::NONE,
        }
    }

    pub fn interactive(self) -> bool {
        self != WidgetId::Divider
    }
}

/// Parses one config string (e.g. `"media:compact"` or `"gpu_temp"`).
pub fn parse_slot(raw: &str) -> Option<SlotSpec> {
    let mut parts = raw.splitn(2, ':');
    let mut id = WidgetId::from_key(parts.next()?)?;
    let variant = match parts.next().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("compact") | Some("small") => {
            if id == WidgetId::Media {
                id = WidgetId::MediaCompact;
            }
            SlotVariant::Compact
        }
        Some("mini") => {
            if id == WidgetId::Media {
                id = WidgetId::MediaMini;
            }
            SlotVariant::IconOnly
        }
        Some("bar") => {
            if id == WidgetId::Media {
                id = WidgetId::MediaBar;
            }
            SlotVariant::Default
        }
        Some("icon") | Some("minimal") => SlotVariant::IconOnly,
        _ => SlotVariant::Default,
    };
    Some(SlotSpec { raw: raw.to_string(), id, variant })
}

/// Parses `taskbar.slots` into active specs, ignoring unknown future tokens softly.
pub fn parse_slots(raw: &[String]) -> Vec<SlotSpec> {
    raw.iter().filter_map(|s| parse_slot(s)).collect()
}

/// Computes the union of telemetry probes required by `slots` (plus any open popover).
pub fn required_mask(slots: &[SlotSpec], open_popover: Option<WidgetId>) -> ServiceMask {
    let mut mask = ServiceMask::NONE;
    for s in slots {
        mask = mask.or(s.id.mask());
    }
    if let Some(w) = open_popover {
        mask = mask.or(match w {
            WidgetId::GpuTemp | WidgetId::Cpu | WidgetId::Ram => {
                ServiceMask::GPU_TEMP.or(ServiceMask::CPU).or(ServiceMask::RAM)
            }
            WidgetId::TopCpu | WidgetId::TopRam => ServiceMask::TOP_PROCS.or(ServiceMask::CPU).or(ServiceMask::RAM),
            other => other.mask(),
        });
    }
    mask
}

/// Whether any active slot uses live Open-Meteo weather data.
pub fn any_weather_slot(slots: &[SlotSpec]) -> bool {
    slots.iter().any(|s| s.id.needs_weather())
}

/// Whether any active slot uses live currency exchange rates.
pub fn any_currency_slot(slots: &[SlotSpec]) -> bool {
    slots.iter().any(|s| s.id == WidgetId::Currency)
}

/// Returns whether a slot token `key` is currently present in `slots`.
pub fn has_slot(slots: &[String], key: &str) -> bool {
    let Some(target) = WidgetId::from_key(key) else { return false };
    slots.iter().filter_map(|s| parse_slot(s)).any(|s| s.id == target)
}

/// Toggles `key` on or off in a `taskbar.slots` list while preserving existing order.
pub fn toggle_slot(slots: &[String], key: &str, on: bool) -> Vec<String> {
    let Some(target) = WidgetId::from_key(key) else { return slots.to_vec() };
    let mut out: Vec<String> = slots
        .iter()
        .filter(|s| parse_slot(s).is_none_or(|p| p.id != target))
        .cloned()
        .collect();
    if on {
        out.push(key.to_string());
    }
    out
}

/// Shared snapshot passed from `Host` to `Bar` for rendering Smart Dock widget slots.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WidgetData {
    pub telemetry: DockTelemetry,
    pub media: Option<MediaBrief>,
    /// Master speaker volume (0..=1) and mute flag.
    pub volume: Option<(f32, bool)>,
    /// Battery `(percent, charging)`, if present.
    pub battery: Option<(u8, bool)>,
    /// Microphone muted flag (`None` without a mic) + whether an app is listening.
    pub mic_muted: Option<bool>,
    pub mic_in_use: bool,
    /// Total unread notifications tracked by Aurari Dock.
    pub unread_notifs: usize,
    /// Cached Open-Meteo weather report shared with the Dynamic Island.
    pub weather: Option<WeatherReport>,
    pub temp_unit: TempUnit,
    pub weather_city: String,
    /// Live Pomodoro, Timer, and Stopwatch state.
    pub prod: widgets_prod::ProdSnapshot,
    /// Cached BRL exchange rates (`open.er-api.com`).
    pub currency: Option<Rates>,
    /// Live Gmail state (Windows notifications or read-only IMAP).
    pub gmail: GmailState,
    /// Unread WhatsApp count and latest previews from Windows notifications.
    pub whatsapp_unread: usize,
    pub whatsapp_msgs: Vec<(String, String)>,
    /// Shared Todo list (`data\todos.json`).
    pub todos: Vec<Todo>,
    /// Shared Notes list (`data\notes.json`).
    pub notes: Vec<Note>,
    /// Upcoming iCal + Google Calendar OAuth events.
    pub upcoming_events: Vec<(Rgba, Event)>,
    /// Whether Keep Awake (`SetThreadExecutionState`) is currently active.
    pub awake: bool,
    /// Recently picked screen colors (`data\colors.json`).
    pub recent_colors: Vec<crate::tools::color_picker::PickedColor>,
    /// Latest non-private text copies from clipboard history.
    pub recent_clips: Vec<String>,
    /// Saved reusable text snippets (`data\snippets.json`).
    pub snippets: Vec<crate::clipboard::snippets::Snippet>,
}

/// Measures the length (DIP along the dock) of one widget slot.
pub fn measure_slot(slot: &SlotSpec, data: &WidgetData, vertical: bool) -> f32 {
    if slot.id == WidgetId::Divider {
        return 10.0;
    }
    if vertical {
        return match slot.id {
            WidgetId::Media | WidgetId::MediaBar | WidgetId::WorldClocks => 40.0,
            _ => 36.0,
        };
    }
    if slot.variant == SlotVariant::IconOnly {
        return 34.0;
    }
    match slot.id {
        WidgetId::GpuTemp => if slot.variant == SlotVariant::Compact { 54.0 } else { 62.0 },
        WidgetId::Cpu | WidgetId::Ram => if slot.variant == SlotVariant::Compact { 54.0 } else { 64.0 },
        WidgetId::TopCpu | WidgetId::TopRam => 96.0,
        WidgetId::Network => 92.0,
        WidgetId::Battery => 62.0,
        WidgetId::BatteryRing => 42.0,
        WidgetId::BatteryCore => 46.0,
        WidgetId::BatteryDots => 56.0,
        WidgetId::BatteryGauge => 48.0,
        WidgetId::QuickToggles => 46.0,
        WidgetId::Brightness => 58.0,
        WidgetId::Dnd | WidgetId::ThemeToggle | WidgetId::Keyboard | WidgetId::Search | WidgetId::Commands | WidgetId::Screenshot => 36.0,
        WidgetId::Notifications => if data.unread_notifs > 0 { 48.0 } else { 36.0 },
        WidgetId::DayProgress | WidgetId::MonthProgress | WidgetId::YearProgress => 68.0,
        WidgetId::Awake => if data.awake { 54.0 } else { 36.0 },
        WidgetId::PowerPlan => 62.0,
        WidgetId::BluetoothBattery => 62.0,
        WidgetId::Ping => 64.0,
        WidgetId::ColorPicker => 48.0,
        WidgetId::PixelRuler => 36.0,
        WidgetId::Studio => 68.0,
        WidgetId::WindowSnap => 36.0,
        WidgetId::Clipboard => 48.0,
        WidgetId::Media => if data.media.is_some() { 134.0 } else { 38.0 },
        WidgetId::MediaCompact => if data.media.is_some() { 92.0 } else { 36.0 },
        WidgetId::MediaMini => 36.0,
        WidgetId::MediaBar => if data.media.is_some() { 136.0 } else { 38.0 },
        WidgetId::Audio => 58.0,
        WidgetId::Mic => 38.0,
        WidgetId::Storage => if slot.variant == SlotVariant::Compact { 54.0 } else { 68.0 },
        WidgetId::RecycleBin => if data.telemetry.recycle_items > 0 { 48.0 } else { 36.0 },
        WidgetId::Recent => 38.0,
        WidgetId::Clock => 64.0,
        WidgetId::FlipClock => 62.0,
        WidgetId::AnalogClock => 38.0,
        WidgetId::SegmentClock => 66.0,
        WidgetId::Date => 66.0,
        WidgetId::DayNumber => 38.0,
        WidgetId::Today => 78.0,
        WidgetId::WeekStrip => 112.0,
        WidgetId::ClockWeather => 104.0,
        WidgetId::WorldClocks => 104.0,
        WidgetId::WorldTime => 76.0,
        WidgetId::Weather => 60.0,
        WidgetId::WeatherDetails => 108.0,
        WidgetId::TodayForecast => 86.0,
        WidgetId::WeatherStatus => 106.0,
        WidgetId::Hourly => 124.0,
        WidgetId::SunriseSunset => 76.0,
        WidgetId::Pomodoro => 72.0,
        WidgetId::Timer => 72.0,
        WidgetId::Stopwatch => 72.0,
        WidgetId::Todos => 48.0,
        WidgetId::Notes => 46.0,
        WidgetId::WhatsApp => if data.whatsapp_unread > 0 { 48.0 } else { 36.0 },
        WidgetId::Currency => 68.0,
        WidgetId::Calendar => if data.upcoming_events.is_empty() { 64.0 } else { 124.0 },
        WidgetId::Gmail => if data.gmail.unread > 0 { 48.0 } else { 36.0 },
        WidgetId::Divider => 10.0,
    }
}

/// Colour temperature curve for GPU degrees Celsius.
pub fn temp_color(temp_c: Option<u32>, theme: &Theme) -> Rgba {
    match temp_c {
        Some(t) if t >= 82 => Rgba(0xFF, 0x5C, 0x5C, 0xFF),
        Some(t) if t >= 68 => Rgba(0xFF, 0xB8, 0x4D, 0xFF),
        Some(_) => Rgba(0x52, 0xD1, 0x7A, 0xFF),
        None => theme.subtext,
    }
}

/// Colour curve for usage percentages (CPU, RAM, Storage).
pub fn load_color(pct: u8, accent: Rgba) -> Rgba {
    if pct >= 90 {
        Rgba(0xFF, 0x5C, 0x5C, 0xFF)
    } else if pct >= 75 {
        Rgba(0xFF, 0xB8, 0x4D, 0xFF)
    } else {
        accent
    }
}

/// Frosted LumaBar-style micro-pill geometry inside a dock `cell`.
pub fn pill_rect(cell: RectF, vertical: bool) -> RectF {
    if vertical {
        let w = (cell.w - 7.2).max(4.0);
        RectF {
            x: cell.x + (cell.w - w) / 2.0,
            y: cell.y + 2.5,
            w,
            h: (cell.h - 5.0).max(4.0),
        }
    } else {
        let h = (cell.h - 12.0).clamp(26.0, 32.0).min((cell.h - 4.0).max(4.0));
        RectF {
            x: cell.x + 2.5,
            y: cell.y + (cell.h - h) / 2.0,
            w: (cell.w - 5.0).max(4.0),
            h,
        }
    }
}

/// Paints the layered frosted glass pill container common to every interactive widget slot.
pub fn paint_pill_frame(p: &mut Painter, pill: RectF, theme: &Theme) {
    paint_pill_frame_active(p, pill, theme, false, theme.accent);
}

/// Paints the pill container with an optional accented active rim/tint when its popover is open.
pub fn paint_pill_frame_active(p: &mut Painter, pill: RectF, theme: &Theme, active: bool, accent: Rgba) {
    let dark = u16::from(theme.text.0) + u16::from(theme.text.1) + u16::from(theme.text.2) > 380;
    let spec = p.style();
    let r = spec.pill_radius.min(pill.h / 2.0);
    let fill = if active {
        if spec.solid_active {
            accent
        } else {
            Rgba(accent.0, accent.1, accent.2, 0x22)
        }
    } else if spec.style == crate::config::VisualStyle::Hardware || spec.style == crate::config::VisualStyle::Zen {
        p.well_bg()
    } else if spec.style == crate::config::VisualStyle::Spatial {
        if dark { Rgba(0xFF, 0xFF, 0xFF, 0x10) } else { Rgba(0x00, 0x00, 0x00, 0x0A) }
    } else if dark {
        Rgba(0x00, 0x00, 0x00, 0x36)
    } else {
        Rgba(0xFF, 0xFF, 0xFF, 0x56)
    };
    if spec.style == crate::config::VisualStyle::Obsidian {
        let outer = RectF { x: pill.x - 0.5, y: pill.y - 0.5, w: pill.w + 1.0, h: pill.h + 1.0 };
        p.round_rect_stroke(outer, (r + 0.5).min(outer.h / 2.0), 0.75, Rgba(0, 0, 0, if dark { 0x36 } else { 0x16 }));
    }
    p.round_rect(pill, r, fill);
    if spec.sheen_alpha > 0 && !active {
        p.sheen(RectF { h: (pill.h * 0.45).max(4.0), ..pill }, r, theme.text, if dark { 0x18 } else { 0x2C });
    }
    let rim = if active {
        if spec.solid_active { accent } else { Rgba(accent.0, accent.1, accent.2, 0xAA) }
    } else {
        p.inner_border()
    };
    p.round_rect_stroke(pill, r, if active { 1.1 } else { 0.85 }, rim);
}

/// Soft radial accent aura strictly bounded to the pill's rounded corners (zero bleed).
pub fn paint_pill_glow(p: &mut Painter, pill: RectF, color: Rgba, alpha: u8) {
    let spec = p.style();
    if alpha == 0 || !spec.corner_halos {
        return;
    }
    let r = spec.pill_radius.min(pill.h / 2.0);
    p.pill_glow(pill, r, Rgba(color.0, color.1, color.2, alpha));
}

/// Crisp capsule badge sized tightly to its text width (`max_w` prevents pill overflow).
pub fn paint_fitted_badge(p: &mut Painter, pill_right: f32, cy: f32, h: f32, max_w: f32, bg: Rgba, text: &str) {
    let st = crate::ui::painter::TextStyle {
        size: 9.5,
        weight: 700,
        align: crate::ui::painter::Align::Center,
        mono: true,
        ..crate::ui::painter::TextStyle::default()
    };
    let bw = (p.text_width(text, &st).ceil() + 10.0).clamp(18.0, max_w.max(18.0));
    let r = RectF { x: pill_right - bw, y: cy - h / 2.0, w: bw, h };
    paint_badge_capsule(p, r, bg, text);
}

/// Crisp high-contrast rounded capsule badge (for unread counters, status tags, etc.).
pub fn paint_badge_capsule(p: &mut Painter, r: RectF, bg: Rgba, text: &str) {
    let rad = p.style().pill_radius.min(r.h / 2.0).min(7.5);
    p.round_rect(r, rad, bg);
    let ink = p.ink_on(bg);
    let st = crate::ui::painter::TextStyle {
        size: 9.5,
        weight: 700,
        color: ink,
        align: crate::ui::painter::Align::Center,
        mono: true,
        ..crate::ui::painter::TextStyle::default()
    };
    p.text(text, r, &st);
}

/// Paints one Smart Dock widget slot inside `cell`.
pub fn paint_slot(p: &mut Painter, cell: RectF, slot: &SlotSpec, data: &WidgetData, theme: &Theme, accent: Rgba, vertical: bool) {
    paint_slot_active(p, cell, slot, data, theme, accent, vertical, false);
}

/// Paints one Smart Dock widget slot inside `cell`, optionally highlighted as active (popover open).
#[allow(clippy::too_many_arguments)]
pub fn paint_slot_active(p: &mut Painter, cell: RectF, slot: &SlotSpec, data: &WidgetData, theme: &Theme, accent: Rgba, vertical: bool, active: bool) {
    if slot.id == WidgetId::Divider {
        let faint = Rgba(theme.subtext.0, theme.subtext.1, theme.subtext.2, 0x48);
        let line = if vertical {
            RectF { x: cell.x + cell.w * 0.28, y: cell.y + cell.h / 2.0, w: cell.w * 0.44, h: 1.0 }
        } else {
            RectF { x: cell.x + cell.w / 2.0, y: cell.y + cell.h * 0.30, w: 1.0, h: cell.h * 0.40 }
        };
        p.round_rect(line, 0.5, faint);
        return;
    }

    let pill = pill_rect(cell, vertical);
    paint_pill_frame_active(p, pill, theme, active, accent);
    let compact = vertical || slot.variant == SlotVariant::IconOnly;

    // Invert inner text/icon ink when Hardware renders a solid accent active pill.
    let inv_theme = (active && p.style().solid_active).then(|| {
        let ink = p.ink_on(accent);
        Theme { text: ink, subtext: ink.with_alpha(0xB8), accent: ink, ..theme.clone() }
    });
    let (inner_theme, inner_accent) = match &inv_theme {
        Some(t) => (t, t.accent),
        None => (theme, accent),
    };

    match slot.id {
        WidgetId::Clock
        | WidgetId::FlipClock
        | WidgetId::AnalogClock
        | WidgetId::SegmentClock
        | WidgetId::Date
        | WidgetId::DayNumber
        | WidgetId::Today
        | WidgetId::WeekStrip
        | WidgetId::ClockWeather
        | WidgetId::WorldClocks
        | WidgetId::WorldTime => widgets_clocks::paint_clock(p, pill, slot.id, data, inner_theme, inner_accent, compact),

        WidgetId::Weather
        | WidgetId::WeatherDetails
        | WidgetId::TodayForecast
        | WidgetId::WeatherStatus
        | WidgetId::Hourly
        | WidgetId::SunriseSunset => widgets_weather::paint_weather(p, pill, slot.id, data, inner_theme, inner_accent, compact),

        WidgetId::Pomodoro
        | WidgetId::Timer
        | WidgetId::Stopwatch
        | WidgetId::Todos
        | WidgetId::Notes
        | WidgetId::WhatsApp
        | WidgetId::Currency
        | WidgetId::Calendar
        | WidgetId::Clipboard
        | WidgetId::Gmail => widgets_prod::paint_prod(p, pill, slot.id, data, inner_theme, inner_accent, compact),

        _ => widgets_sys::paint_system(p, pill, slot, data, inner_theme, inner_accent, compact),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_slot_ids_and_variants() {
        let s = parse_slot("media:compact").unwrap();
        assert_eq!(s.id, WidgetId::MediaCompact);
        assert_eq!(s.variant, SlotVariant::Compact);

        let g = parse_slot("gpu_temp").unwrap();
        assert_eq!(g.id, WidgetId::GpuTemp);
        assert_eq!(g.variant, SlotVariant::Default);

        assert_eq!(parse_slot("flip_clock").unwrap().id, WidgetId::FlipClock);
        assert_eq!(parse_slot("sunrise_sunset").unwrap().id, WidgetId::SunriseSunset);
        assert!(parse_slot("unknown_future_widget").is_none());
    }

    #[test]
    fn catalog_keys_all_roundtrip() {
        for meta in CATALOG {
            assert_eq!(WidgetId::from_key(meta.key), Some(meta.id), "key {}", meta.key);
        }
        assert_eq!(CATALOG.len(), 68);
    }

    #[test]
    fn required_mask_is_zero_for_clocks_and_expands_for_system_popover() {
        let slots = parse_slots(&["flip_clock".into(), "analog_clock".into(), "media".into()]);
        assert!(required_mask(&slots, None).is_empty());
        let pop = required_mask(&slots, Some(WidgetId::GpuTemp));
        assert!(pop.has(ServiceMask::GPU_TEMP));
        assert!(pop.has(ServiceMask::CPU));
        assert!(pop.has(ServiceMask::RAM));
    }

    #[test]
    fn toggle_slot_adds_and_removes_cleanly() {
        let base = vec!["gpu_temp".into(), "media".into()];
        let added = toggle_slot(&base, "cpu", true);
        assert_eq!(added, vec!["gpu_temp", "media", "cpu"]);
        let removed = toggle_slot(&added, "media", false);
        assert_eq!(removed, vec!["gpu_temp", "cpu"]);
        assert!(has_slot(&added, "media"));
        assert!(!has_slot(&removed, "media"));
    }

    #[test]
    fn media_slot_expands_when_track_is_active() {
        let spec = parse_slot("media").unwrap();
        let idle = WidgetData::default();
        let mut live = WidgetData::default();
        live.media = Some(MediaBrief { title: "Song".into(), artist: "Artist".into(), playing: true, position_ms: 0, duration_ms: 0 });
        assert!(measure_slot(&spec, &live, false) > measure_slot(&spec, &idle, false));
    }
}
