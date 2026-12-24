//! Interactive floating glass popovers for all Smart Dock widget categories.
//!
//! Rendered inside a native `Flyout` (`Windows.UI.Composition` Acrylic/Mica
//! host backdrop + spring pop animation + click-outside / Esc dismissal).

use super::metrics::format_bytes;
use super::net::rate;
use super::slots::{WidgetData, WidgetId, load_color, temp_color};
use super::widgets_clocks::{WORLD_ZONES, time_at_offset};
use super::widgets_prod::{PomodoroPhase, event_time_label, fmt_mmss, fmt_stopwatch};
use super::widgets_sys::{day_progress, month_progress, year_progress};
use crate::config::{Rgba, Theme, VisualStyle};
use crate::controls::audio::Output;
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::panels::PanelId;
use crate::services::google_calendar::{self, OAuthStatus};
use crate::ui::dotmatrix;
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::widgets::{sky, weather};

const PAD: f32 = 14.0;
const BTN_R: f32 = 8.0;

/// Interactive action triggered by clicking inside a widget popover.
#[derive(Clone, Debug, PartialEq)]
pub enum PopoverAction {
    OpenTab(PanelId),
    OpenClipsPopup,
    OpenStudio,
    OpenSettings,
    OpenTarget(String),
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    ToggleMute,
    VolumeTrack(RectF),
    SelectOutput(String),
    ToggleAppMute(String),
    AppVolumeTrack(String, RectF),
    BrightnessTrack(RectF),
    SwitchBrightnessScreen,
    ToggleDarkTheme,
    ToggleDnd,
    SendProjectKeys,
    LockPc,
    SleepPc,
    TakeScreenshot { whole: bool },
    CaptureOcr,
    CapturePin,
    EndProcess(u32),
    OpenDrive(String),
    OpenRecycleBin,
    EmptyRecycleBin,
    RefreshWeather,
    PomodoroToggle,
    PomodoroSkip,
    PomodoroReset,
    PomodoroPreset { focus: u32, short_break: u32, long_break: u32 },
    PomodoroAdjust { phase: PomodoroPhase, delta_min: i32 },
    PomodoroToggleAuto,
    PomodoroToggleFocusShield,
    SnapWindow(crate::tools::snap::SnapZone),
    TimerStart(u32),
    TimerToggle,
    TimerStop,
    StopwatchToggle,
    StopwatchLap,
    StopwatchReset,
    TodoToggle(usize),
    RefreshCurrency,
    SyncCalendar,
    NewCalendarEvent,
    RefreshGmail,
    SetPowerPlan(super::metrics::PowerPlanKind),
    RefreshPing,
    LaunchColorPicker,
    CopyText(String),
    SaveClipboardSnippet,
}

/// Dynamic state held while a widget popover is open.
#[derive(Clone, Debug)]
pub struct PopoverState {
    pub widget: WidgetId,
    pub outputs: Vec<Output>,
    pub apps: Vec<crate::controls::audio::AppVolume>,
    pub hits: Vec<(RectF, PopoverAction)>,
}

impl PopoverState {
    pub fn new(widget: WidgetId, outputs: Vec<Output>, apps: Vec<crate::controls::audio::AppVolume>) -> Self {
        Self { widget, outputs, apps, hits: Vec::new() }
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<(RectF, PopoverAction)> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .map(|(r, a)| (*r, a.clone()))
    }
}

/// Computes popover `(width, height)` in DIP for `widget`.
pub fn popover_size(widget: WidgetId, data: &WidgetData, outputs: &[Output], apps: &[crate::controls::audio::AppVolume]) -> (f32, f32) {
    match widget {
        WidgetId::GpuTemp | WidgetId::Cpu | WidgetId::Ram => (276.0, 212.0),
        WidgetId::TopCpu => {
            let rows = data.telemetry.top_cpu.len().clamp(1, 5) as f32;
            (288.0, 96.0 + rows * 32.0)
        }
        WidgetId::TopRam => {
            let rows = data.telemetry.top_ram.len().clamp(1, 5) as f32;
            (288.0, 96.0 + rows * 32.0)
        }
        WidgetId::Network => (284.0, 174.0),
        WidgetId::Battery | WidgetId::BatteryRing | WidgetId::BatteryCore | WidgetId::BatteryDots | WidgetId::BatteryGauge => (264.0, 146.0),
        WidgetId::QuickToggles => (276.0, 180.0),
        WidgetId::Brightness => {
            let extra = if data.telemetry.brightness_screens > 1 { 38.0 } else { 0.0 };
            (276.0, 114.0 + extra)
        }
        WidgetId::DayProgress | WidgetId::MonthProgress | WidgetId::YearProgress => (276.0, 174.0),
        WidgetId::Media | WidgetId::MediaCompact | WidgetId::MediaMini | WidgetId::MediaBar => (284.0, 146.0),
        WidgetId::Audio => {
            let rows = outputs.len().clamp(1, 5) as f32;
            let app_rows = apps.len().min(4);
            let app_h = if app_rows > 0 { 32.0 + app_rows as f32 * 36.0 } else { 0.0 };
            (296.0, 114.0 + rows * 34.0 + app_h)
        }
        WidgetId::PowerPlan => (272.0, 174.0),
        WidgetId::BluetoothBattery => {
            let rows = data.telemetry.bt_devices.len().clamp(1, 5) as f32;
            (284.0, 96.0 + rows * 36.0)
        }
        WidgetId::Ping => (278.0, 186.0),
        WidgetId::ColorPicker => {
            let rows = if data.recent_colors.is_empty() { 0.0 } else { data.recent_colors.len().div_ceil(4) as f32 * 40.0 + 26.0 };
            (276.0, 108.0 + rows)
        }
        WidgetId::Clipboard => {
            let clips = data.recent_clips.len().min(4) as f32;
            let snips = data.snippets.len().min(4) as f32;
            let rows = (clips + snips).max(1.0);
            (300.0, 152.0 + rows * 28.0)
        }
        WidgetId::Storage => {
            let rows = data.telemetry.disks.len().clamp(1, 6) as f32;
            (284.0, 56.0 + rows * 48.0)
        }
        WidgetId::RecycleBin => (264.0, 134.0),
        WidgetId::Recent => {
            let rows = data.telemetry.recent_files.len().clamp(1, 6) as f32;
            (292.0, 56.0 + rows * 34.0)
        }
        WidgetId::Commands => (276.0, 194.0),
        WidgetId::Screenshot => (264.0, 164.0),
        WidgetId::Clock
        | WidgetId::FlipClock
        | WidgetId::AnalogClock
        | WidgetId::SegmentClock
        | WidgetId::Date
        | WidgetId::DayNumber
        | WidgetId::Today
        | WidgetId::WeekStrip
        | WidgetId::WorldClocks
        | WidgetId::WorldTime => (284.0, 266.0),
        WidgetId::Weather
        | WidgetId::WeatherDetails
        | WidgetId::TodayForecast
        | WidgetId::WeatherStatus
        | WidgetId::Hourly
        | WidgetId::SunriseSunset
        | WidgetId::ClockWeather => {
            if data.weather.is_some() { (304.0, 278.0) } else { (276.0, 132.0) }
        }
        WidgetId::Pomodoro => (324.0, 352.0),
        WidgetId::WindowSnap => (276.0, 214.0),
        WidgetId::Timer => (284.0, 184.0),
        WidgetId::Stopwatch => {
            let laps = data.prod.sw_laps.len().min(4) as f32;
            (276.0, 152.0 + if laps > 0.0 { 10.0 + laps * 22.0 } else { 0.0 })
        }
        WidgetId::Todos => {
            let rows = data.todos.len().clamp(1, 6) as f32;
            (292.0, 96.0 + rows * 30.0)
        }
        WidgetId::Notes => {
            let rows = data.notes.len().clamp(1, 5) as f32;
            (292.0, 96.0 + rows * 32.0)
        }
        WidgetId::WhatsApp => {
            let rows = data.whatsapp_msgs.len().clamp(1, 4) as f32;
            (292.0, 96.0 + rows * 36.0)
        }
        WidgetId::Currency => (276.0, 204.0),
        WidgetId::Calendar => {
            let rows = data.upcoming_events.len().clamp(1, 5) as f32;
            (300.0, 110.0 + rows * 30.0)
        }
        WidgetId::Gmail => {
            let rows = data.gmail.messages.len().clamp(1, 5) as f32;
            (304.0, 114.0 + rows * 36.0)
        }
        _ => (240.0, 100.0),
    }
}

/// Paints the popover contents and populates `hits` with interactive regions.
pub fn paint_popover(
    p: &mut Painter,
    size: (f32, f32),
    widget: WidgetId,
    data: &WidgetData,
    outputs: &[Output],
    apps: &[crate::controls::audio::AppVolume],
    theme: &Theme,
    hits: &mut Vec<(RectF, PopoverAction)>,
) {
    hits.clear();
    let full = RectF { x: 0.0, y: 0.0, w: size.0, h: size.1 };
    p.draw_surface_chrome(full, super::flyout::radius_dip(), theme.accent);

    match widget {
        WidgetId::GpuTemp | WidgetId::Cpu | WidgetId::Ram => paint_system(p, full, data, theme, hits),
        WidgetId::TopCpu => paint_top_procs(p, full, true, data, theme, hits),
        WidgetId::TopRam => paint_top_procs(p, full, false, data, theme, hits),
        WidgetId::Network => paint_network(p, full, data, theme),
        WidgetId::Battery | WidgetId::BatteryRing | WidgetId::BatteryCore | WidgetId::BatteryDots | WidgetId::BatteryGauge => {
            paint_battery(p, full, data, theme, hits)
        }
        WidgetId::QuickToggles => paint_quick_toggles(p, full, data, theme, hits),
        WidgetId::Brightness => paint_brightness(p, full, data, theme, hits),
        WidgetId::DayProgress | WidgetId::MonthProgress | WidgetId::YearProgress => paint_progress(p, full, theme),
        WidgetId::Media | WidgetId::MediaCompact | WidgetId::MediaMini | WidgetId::MediaBar => paint_media(p, full, data, theme, hits),
        WidgetId::Audio => paint_audio(p, full, data, outputs, apps, theme, hits),
        WidgetId::PowerPlan => paint_power_plan(p, full, data, theme, hits),
        WidgetId::BluetoothBattery => paint_bt_battery(p, full, data, theme, hits),
        WidgetId::Ping => paint_ping(p, full, data, theme, hits),
        WidgetId::ColorPicker => paint_color_picker(p, full, data, theme, hits),
        WidgetId::Clipboard => paint_clipboard_pop(p, full, data, theme, hits),
        WidgetId::Storage => paint_storage(p, full, data, theme, hits),
        WidgetId::RecycleBin => paint_recycle(p, full, data, theme, hits),
        WidgetId::Recent => paint_recent(p, full, data, theme, hits),
        WidgetId::Commands => paint_commands(p, full, theme, hits),
        WidgetId::Screenshot => paint_screenshot(p, full, theme, hits),
        WidgetId::Clock
        | WidgetId::FlipClock
        | WidgetId::AnalogClock
        | WidgetId::SegmentClock
        | WidgetId::Date
        | WidgetId::DayNumber
        | WidgetId::Today
        | WidgetId::WeekStrip
        | WidgetId::WorldClocks
        | WidgetId::WorldTime => paint_world_clocks(p, full, theme, hits),
        WidgetId::Weather
        | WidgetId::WeatherDetails
        | WidgetId::TodayForecast
        | WidgetId::WeatherStatus
        | WidgetId::Hourly
        | WidgetId::SunriseSunset
        | WidgetId::ClockWeather => paint_weather(p, full, data, theme, hits),
        WidgetId::Pomodoro => paint_pomodoro_pop(p, full, data, theme, hits),
        WidgetId::Timer => paint_timer_pop(p, full, data, theme, hits),
        WidgetId::Stopwatch => paint_stopwatch_pop(p, full, data, theme, hits),
        WidgetId::Todos => paint_todos_pop(p, full, data, theme, hits),
        WidgetId::Notes => paint_notes_pop(p, full, data, theme, hits),
        WidgetId::WhatsApp => paint_whatsapp_pop(p, full, data, theme, hits),
        WidgetId::Currency => paint_currency_pop(p, full, data, theme, hits),
        WidgetId::Calendar => paint_calendar_pop(p, full, data, theme, hits),
        WidgetId::Gmail => paint_gmail_pop(p, full, data, theme, hits),
        WidgetId::WindowSnap => paint_window_snap(p, full, theme, hits),
        _ => {}
    }
}

fn draw_header(p: &mut Painter, full: RectF, glyph: char, title: &str, right: Option<&str>, theme: &Theme) -> f32 {
    let y = PAD;
    let h = 22.0;
    let spec = p.style();
    p.icon(glyph, RectF { x: PAD, y, w: 18.0, h }, 14.0, theme.accent);
    let display_title;
    let shown = if spec.uppercase_labels {
        display_title = title.to_uppercase();
        display_title.as_str()
    } else {
        title
    };
    let title_st = TextStyle { size: 13.5, weight: 600, color: theme.text, align: Align::Left, ellipsis: true, ..TextStyle::default() };
    let right_w = if right.is_some() { 82.0 } else { 0.0 };
    p.text(shown, RectF { x: PAD + 24.0, y, w: full.w - 2.0 * PAD - 24.0 - right_w, h }, &title_st);
    if let Some(rtxt) = right {
        let r_st = TextStyle { size: 12.0, weight: 600, color: theme.subtext, align: Align::Right, mono: true, ..TextStyle::default() };
        p.text(rtxt, RectF { x: full.w - PAD - right_w, y, w: right_w, h }, &r_st);
    }
    y + h + 10.0
}

fn draw_button(p: &mut Painter, r: RectF, glyph: Option<char>, label: &str, accent_fill: bool, theme: &Theme) {
    let spec = p.style();
    p.panel_button(r, accent_fill);
    let ink = p.panel_button_ink(accent_fill);
    let icon_col = if accent_fill && !spec.solid_active {
        if spec.style == VisualStyle::Zen { ink } else { theme.accent }
    } else {
        ink
    };
    let st = TextStyle { size: 12.0, weight: 600, color: ink, align: Align::Center, ellipsis: true, ..TextStyle::default() };
    match glyph {
        Some(g) if !label.is_empty() => {
            let icon_w = 16.0;
            let text_w = p.text_width(label, &st).min((r.w - icon_w - 14.0).max(0.0));
            let total = icon_w + 5.0 + text_w;
            let x0 = r.x + (r.w - total) / 2.0;
            p.icon(g, RectF { x: x0, y: r.y, w: icon_w, h: r.h }, 12.5, icon_col);
            p.text(label, RectF { x: x0 + icon_w + 5.0, y: r.y, w: text_w + 2.0, h: r.h }, &st);
        }
        Some(g) => p.icon(g, r, 14.0, icon_col),
        None => p.text(label, r, &st),
    }
}

fn draw_hero_digits(p: &mut Painter, card: RectF, rect: RectF, text: &str, size: f32, dm_h: f32, color: Rgba) {
    if p.style().style == VisualStyle::Hardware && dotmatrix::measure(text, dm_h) <= card.w - 16.0 {
        dotmatrix::draw(p, text, rect, dm_h, color, Align::Center);
    } else {
        let st_t = TextStyle { size, weight: 700, color, align: Align::Center, mono: true, ..TextStyle::default() };
        p.text(text, rect, &st_t);
    }
}

fn draw_bar_row(p: &mut Painter, x: f32, y: f32, w: f32, title: &str, value: &str, frac: f32, color: Rgba, theme: &Theme) {
    let label_st = TextStyle { size: 12.0, weight: 500, color: theme.subtext, align: Align::Left, ellipsis: true, ..TextStyle::default() };
    let val_st = TextStyle { size: 12.0, weight: 600, color: theme.text, align: Align::Right, mono: true, ellipsis: true, ..TextStyle::default() };
    let val_w = (p.text_width(value, &val_st).ceil() + 8.0).min(w * 0.65);
    let title_w = (w - val_w - 6.0).max(0.0);
    p.text(title, RectF { x, y, w: title_w, h: 16.0 }, &label_st);
    p.text(value, RectF { x: x + w - val_w, y, w: val_w, h: 16.0 }, &val_st);
    let track = RectF { x, y: y + 20.0, w, h: 6.0 };
    p.progress(track, frac, color);
}

fn paint_system(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let gpu_badge = data.telemetry.gpu_temp_c.map(|t| format!("{t}°C"));
    let mut y = draw_header(p, full, '\u{E9D9}', tr("System monitor"), gpu_badge.as_deref(), theme);
    let w = full.w - 2.0 * PAD;

    let gpu_col = temp_color(data.telemetry.gpu_temp_c, theme);
    let gpu_frac = data.telemetry.gpu_temp_c.map_or(0.0, |t| (t as f32 / 100.0).clamp(0.0, 1.0));
    let gpu_val = data.telemetry.gpu_temp_c.map_or_else(|| tr("Unavailable").into(), |t| format!("{t} °C"));
    draw_bar_row(p, PAD, y, w, tr("GPU temperature"), &gpu_val, gpu_frac, gpu_col, theme);
    y += 38.0;

    let cpu = data.telemetry.cpu_pct;
    draw_bar_row(p, PAD, y, w, tr("CPU"), &format!("{cpu}%"), cpu as f32 / 100.0, load_color(cpu, theme.accent), theme);
    y += 38.0;

    let ram = data.telemetry.ram_pct;
    let ram_val = if data.telemetry.ram_total_bytes > 0 {
        format!("{} / {} ({ram}%)", format_bytes(data.telemetry.ram_used_bytes), format_bytes(data.telemetry.ram_total_bytes))
    } else {
        format!("{ram}%")
    };
    draw_bar_row(p, PAD, y, w, tr("Memory"), &ram_val, ram as f32 / 100.0, load_color(ram, theme.accent), theme);
    y += 42.0;

    let btn = RectF { x: PAD, y, w, h: 32.0 };
    draw_button(p, btn, Some('\u{E9D9}'), tr("Open Task Manager"), false, theme);
    hits.push((btn, PopoverAction::OpenTab(PanelId::TaskMgr)));
}

fn paint_top_procs(p: &mut Painter, full: RectF, by_cpu: bool, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let title = if by_cpu { tr("Top CPU") } else { tr("Top RAM") };
    let mut y = draw_header(p, full, '\u{E9D9}', title, None, theme);
    let w = full.w - 2.0 * PAD;
    let list = if by_cpu { &data.telemetry.top_cpu } else { &data.telemetry.top_ram };
    if list.is_empty() {
        let st = TextStyle { size: 12.0, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
        p.text(tr("Sampling processes…"), RectF { x: PAD, y, w, h: 24.0 }, &st);
        y += 32.0;
    } else {
        for pr in list.iter().take(5) {
            let row = RectF { x: PAD, y, w, h: 28.0 };
            let rr = p.style().control_radius.min(6.0);
            p.round_rect(row, rr, p.well_bg());
            p.round_rect_stroke(row, rr, 0.75, p.inner_border());
            let name_st = TextStyle { size: 12.0, weight: 500, color: theme.text, align: Align::Left, ..TextStyle::default() };
            let val_st = TextStyle { size: 11.5, weight: 600, color: theme.accent, align: Align::Right, mono: true, ..TextStyle::default() };
            let val = if by_cpu { format!("{:.1}%", pr.cpu_pct) } else { format_bytes(pr.mem_bytes) };
            let end_w = if !pr.protected && pr.pid > 4 { 26.0 } else { 0.0 };
            p.text(&pr.name, RectF { x: row.x + 8.0, y: row.y, w: row.w - 84.0 - end_w, h: row.h }, &name_st);
            p.text(&val, RectF { x: row.x + row.w - 76.0 - end_w, y: row.y, w: 68.0, h: row.h }, &val_st);
            if end_w > 0.0 {
                let end_r = RectF { x: row.x + row.w - end_w, y: row.y, w: end_w, h: row.h };
                p.icon('\u{E8BB}', end_r, 10.0, theme.subtext);
                hits.push((end_r, PopoverAction::EndProcess(pr.pid)));
            }
            y += 32.0;
        }
    }
    let btn = RectF { x: PAD, y: y + 4.0, w, h: 32.0 };
    draw_button(p, btn, Some('\u{E9D9}'), tr("Open Task Manager"), false, theme);
    hits.push((btn, PopoverAction::OpenTab(PanelId::TaskMgr)));
}

fn paint_network(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme) {
    let mut y = draw_header(p, full, '\u{E839}', tr("Network speed"), None, theme);
    let w = full.w - 2.0 * PAD;
    let st_k = TextStyle { size: 11.5, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
    let st_v = TextStyle { size: 12.5, weight: 700, color: theme.text, align: Align::Right, mono: true, ..TextStyle::default() };
    p.text(tr("Download"), RectF { x: PAD, y, w: w * 0.45, h: 18.0 }, &st_k);
    p.text(&rate(data.telemetry.net_down_bps), RectF { x: PAD + w * 0.45, y, w: w * 0.55, h: 18.0 }, &st_v);
    y += 22.0;
    p.text(tr("Upload"), RectF { x: PAD, y, w: w * 0.45, h: 18.0 }, &st_k);
    p.text(&rate(data.telemetry.net_up_bps), RectF { x: PAD + w * 0.45, y, w: w * 0.55, h: 18.0 }, &st_v);
    y += 28.0;
    let chart = RectF { x: PAD, y, w, h: 64.0 };
    p.panel_card(chart);
    if data.telemetry.net_history.len() >= 2 {
        p.area_chart(&data.telemetry.net_history, super::metrics::NET_SPARK_CAP, chart.inset(6.0), theme.accent);
    }
}

fn paint_battery(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let (pct, charging) = data.battery.unwrap_or((100, true));
    let mut y = draw_header(p, full, '\u{E83F}', tr("Battery"), Some(&format!("{pct}%")), theme);
    let w = full.w - 2.0 * PAD;
    let status = if data.battery.is_none() {
        tr("AC power")
    } else if charging {
        tr("Charging")
    } else {
        tr("On battery")
    };
    let col = crate::controls::panel::battery_color(charging, theme);
    draw_bar_row(p, PAD, y, w, status, &format!("{pct}%"), pct as f32 / 100.0, col, theme);
    y += 46.0;
    let btn = RectF { x: PAD, y, w, h: 32.0 };
    draw_button(p, btn, Some('\u{E9E9}'), tr("Quick controls"), false, theme);
    hits.push((btn, PopoverAction::OpenTab(PanelId::Controls)));
}

fn paint_quick_toggles(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let mut y = draw_header(p, full, '\u{E9E9}', tr("Quick toggles"), None, theme);
    let w = full.w - 2.0 * PAD;
    let gap = 8.0;
    let half = (w - gap) / 2.0;

    let r1 = RectF { x: PAD, y, w: half, h: 34.0 };
    let r2 = RectF { x: PAD + half + gap, y, w: half, h: 34.0 };
    draw_button(p, r1, Some('\u{E701}'), tr("Wi-Fi"), false, theme);
    draw_button(p, r2, Some('\u{E702}'), tr("Bluetooth"), false, theme);
    hits.push((r1, PopoverAction::OpenTarget("ms-settings:network-wifi".into())));
    hits.push((r2, PopoverAction::OpenTarget("ms-settings:bluetooth".into())));
    y += 42.0;

    let r3 = RectF { x: PAD, y, w: half, h: 34.0 };
    let r4 = RectF { x: PAD + half + gap, y, w: half, h: 34.0 };
    draw_button(p, r3, Some('\u{E708}'), tr("Do Not Disturb"), data.telemetry.dnd, theme);
    draw_button(p, r4, Some('\u{E706}'), tr("Theme toggle"), data.telemetry.dark_mode, theme);
    hits.push((r3, PopoverAction::ToggleDnd));
    hits.push((r4, PopoverAction::ToggleDarkTheme));
    y += 42.0;

    let r5 = RectF { x: PAD, y, w: half, h: 34.0 };
    let r6 = RectF { x: PAD + half + gap, y, w: half, h: 34.0 };
    draw_button(p, r5, Some('\u{E7F4}'), tr("Project"), false, theme);
    draw_button(p, r6, Some('\u{E9E9}'), tr("More"), false, theme);
    hits.push((r5, PopoverAction::SendProjectKeys));
    hits.push((r6, PopoverAction::OpenTab(PanelId::Controls)));
}

fn paint_brightness(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let pct = data.telemetry.brightness_pct;
    let badge = pct.map(|v| format!("{v}%"));
    let mut y = draw_header(p, full, '\u{E706}', tr("Brightness"), badge.as_deref(), theme);
    let w = full.w - 2.0 * PAD;

    let track_hit = RectF { x: PAD, y, w, h: 30.0 };
    let track = RectF { x: PAD, y: y + 12.0, w, h: 6.0 };
    let frac = pct.map_or(0.5, |v| v as f32 / 100.0).clamp(0.0, 1.0);
    p.progress(track, frac, Rgba(0xFF, 0xCF, 0x5C, 0xFF));
    let thumb_x = (track.x + track.w * frac).clamp(track.x + 5.0, track.x + track.w - 5.0);
    p.circle(thumb_x, track.y + 3.0, 6.0, theme.text);
    hits.push((track_hit, PopoverAction::BrightnessTrack(track)));

    if data.telemetry.brightness_screens > 1 {
        y += 42.0;
        let btn = RectF { x: PAD, y, w, h: 30.0 };
        draw_button(p, btn, Some('\u{E7F4}'), tr("Next display"), false, theme);
        hits.push((btn, PopoverAction::SwitchBrightnessScreen));
    }
}

fn paint_progress(p: &mut Painter, full: RectF, theme: &Theme) {
    let mut y = draw_header(p, full, '\u{E823}', tr("Time progress"), None, theme);
    let w = full.w - 2.0 * PAD;
    let (df, dl) = day_progress();
    let (mf, ml) = month_progress();
    let (yf, yl) = year_progress();
    draw_bar_row(p, PAD, y, w, tr("Day progress"), &dl, df, theme.accent, theme);
    y += 40.0;
    draw_bar_row(p, PAD, y, w, tr("Month progress"), &ml, mf, Rgba(0x52, 0xD1, 0x7A, 0xFF), theme);
    y += 40.0;
    draw_bar_row(p, PAD, y, w, tr("Year progress"), &yl, yf, Rgba(0xFF, 0xB8, 0x4D, 0xFF), theme);
}

fn paint_media(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let mut y = draw_header(p, full, '\u{E8D6}', tr("Now playing"), None, theme);
    let w = full.w - 2.0 * PAD;

    match &data.media {
        Some(m) => {
            let title = if m.title.is_empty() { tr("Media") } else { m.title.as_str() };
            let title_st = TextStyle { size: 13.5, weight: 600, color: theme.text, align: Align::Left, ..TextStyle::default() };
            p.text(title, RectF { x: PAD, y, w, h: 18.0 }, &title_st);
            let artist_st = TextStyle { size: 11.5, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
            let artist = if m.artist.is_empty() { tr("Active session") } else { m.artist.as_str() };
            p.text(artist, RectF { x: PAD, y: y + 18.0, w, h: 16.0 }, &artist_st);
        }
        None => {
            let empty_st = TextStyle { size: 12.5, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
            p.text(tr("Nothing playing"), RectF { x: PAD, y: y + 6.0, w, h: 20.0 }, &empty_st);
        }
    }
    y += 44.0;

    let playing = data.media.as_ref().is_some_and(|m| m.playing);
    let gap = 8.0;
    let btn_w = (w - 3.0 * gap) / 4.0;
    let prev = RectF { x: PAD, y, w: btn_w, h: 34.0 };
    let play = RectF { x: prev.x + btn_w + gap, y, w: btn_w, h: 34.0 };
    let next = RectF { x: play.x + btn_w + gap, y, w: btn_w, h: 34.0 };
    let open = RectF { x: next.x + btn_w + gap, y, w: btn_w, h: 34.0 };

    draw_button(p, prev, Some('\u{E892}'), "", false, theme);
    draw_button(p, play, Some(if playing { '\u{E769}' } else { '\u{E768}' }), "", true, theme);
    draw_button(p, next, Some('\u{E893}'), "", false, theme);
    draw_button(p, open, Some('\u{E8A7}'), "", false, theme);

    hits.push((prev, PopoverAction::MediaPrev));
    hits.push((play, PopoverAction::MediaPlayPause));
    hits.push((next, PopoverAction::MediaNext));
    hits.push((open, PopoverAction::OpenTab(PanelId::Music)));
}

fn paint_audio(
    p: &mut Painter,
    full: RectF,
    data: &WidgetData,
    outputs: &[Output],
    apps: &[crate::controls::audio::AppVolume],
    theme: &Theme,
    hits: &mut Vec<(RectF, PopoverAction)>,
) {
    let (vol, muted) = data.volume.unwrap_or((0.0, false));
    let pct = if muted { 0 } else { (vol * 100.0).round().clamp(0.0, 100.0) as u8 };
    let mut y = draw_header(p, full, '\u{E767}', tr("Audio output"), Some(&format!("{pct}%")), theme);
    let w = full.w - 2.0 * PAD;

    let mute_r = RectF { x: PAD, y, w: 30.0, h: 28.0 };
    let mute_glyph = if muted || pct == 0 { '\u{E74F}' } else { '\u{E995}' };
    draw_button(p, mute_r, Some(mute_glyph), "", muted, theme);
    hits.push((mute_r, PopoverAction::ToggleMute));

    let track_hit = RectF { x: mute_r.x + mute_r.w + 10.0, y, w: w - mute_r.w - 10.0, h: 28.0 };
    let track = RectF { x: track_hit.x, y: y + 11.0, w: track_hit.w, h: 6.0 };
    let shown_vol = if muted { 0.0 } else { vol.clamp(0.0, 1.0) };
    p.progress(track, shown_vol, theme.accent);
    let thumb_x = (track.x + track.w * shown_vol).clamp(track.x + 5.0, track.x + track.w - 5.0);
    p.circle(thumb_x, track.y + 3.0, 6.0, theme.text);
    hits.push((track_hit, PopoverAction::VolumeTrack(track)));

    y += 40.0;
    p.round_rect(RectF { x: PAD, y, w, h: 1.0 }, 0.0, p.inner_border());
    y += 10.0;

    if outputs.is_empty() {
        let st = TextStyle { size: 12.0, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
        p.text(tr("No audio devices"), RectF { x: PAD, y, w, h: 26.0 }, &st);
    } else {
        let spec = p.style();
        let row_r = spec.control_radius.min(BTN_R);
        for out in outputs.iter().take(5) {
            let row = RectF { x: PAD, y, w, h: 30.0 };
            let (check_col, text_col) = if out.default {
                p.round_rect(row, row_r, p.active_fill());
                if !spec.solid_active {
                    p.round_rect_stroke(row, row_r, 0.75, theme.accent.with_alpha(0x55));
                }
                let ink = p.active_ink();
                (if spec.solid_active { ink } else { theme.accent }, ink)
            } else {
                p.round_rect(row, row_r, p.well_bg());
                p.round_rect_stroke(row, row_r, 0.75, p.inner_border());
                (theme.subtext, theme.text)
            };
            let check_r = RectF { x: row.x + 8.0, y: row.y, w: 16.0, h: row.h };
            p.icon(if out.default { '\u{E73E}' } else { '\u{E7F5}' }, check_r, 12.0, check_col);
            let st = TextStyle { size: 12.0, weight: if out.default { 600 } else { 400 }, color: text_col, align: Align::Left, ellipsis: true, ..TextStyle::default() };
            p.text(&out.name, RectF { x: row.x + 30.0, y: row.y, w: row.w - 38.0, h: row.h }, &st);
            hits.push((row, PopoverAction::SelectOutput(out.id.clone())));
            y += 34.0;
        }
    }

    if !apps.is_empty() {
        y += 4.0;
        p.round_rect(RectF { x: PAD, y, w, h: 1.0 }, 0.0, p.inner_border());
        y += 8.0;
        let hdr_st = TextStyle { size: 10.5, weight: 700, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
        p.text(tr("App volume mixer"), RectF { x: PAD, y, w, h: 16.0 }, &hdr_st);
        y += 20.0;
        for app in apps.iter().take(4) {
            let ap_pct = if app.muted { 0 } else { (app.level * 100.0).round().clamp(0.0, 100.0) as u8 };
            let m_btn = RectF { x: PAD, y: y + 4.0, w: 24.0, h: 24.0 };
            draw_button(p, m_btn, Some(if app.muted || ap_pct == 0 { '\u{E74F}' } else { '\u{E994}' }), "", app.muted, theme);
            hits.push((m_btn, PopoverAction::ToggleAppMute(app.key.clone())));

            let sx = m_btn.x + m_btn.w + 8.0;
            let sw = (w - m_btn.w - 8.0).max(40.0);
            let name_st = TextStyle { size: 11.0, weight: 500, color: theme.text, align: Align::Left, ellipsis: true, ..TextStyle::default() };
            let pct_st = TextStyle { size: 10.5, weight: 600, color: theme.subtext, align: Align::Right, mono: true, ..TextStyle::default() };
            p.text(&app.name, RectF { x: sx, y, w: (sw - 38.0).max(20.0), h: 14.0 }, &name_st);
            p.text(&format!("{ap_pct}%"), RectF { x: sx + sw - 36.0, y, w: 36.0, h: 14.0 }, &pct_st);

            let th = RectF { x: sx, y: y + 14.0, w: sw, h: 16.0 };
            let trk = RectF { x: sx, y: y + 20.0, w: sw, h: 4.5 };
            let level = if app.muted { 0.0 } else { app.level.clamp(0.0, 1.0) };
            p.progress(trk, level, theme.accent);
            p.circle((trk.x + trk.w * level).clamp(trk.x + 4.0, trk.x + trk.w - 4.0), trk.y + 2.25, 4.5, theme.text);
            hits.push((th, PopoverAction::AppVolumeTrack(app.key.clone(), trk)));
            y += 36.0;
        }
    }
}

fn paint_power_plan(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    use super::metrics::PowerPlanKind;
    let mut y = draw_header(p, full, '\u{E945}', tr("Power plan"), None, theme);
    let w = full.w - 2.0 * PAD;
    let plans = [
        (PowerPlanKind::PowerSaver, '\u{EC0A}', tr("Power saver"), Rgba(0x52, 0xD1, 0x7A, 0xFF)),
        (PowerPlanKind::Balanced, '\u{E945}', tr("Balanced"), theme.accent),
        (PowerPlanKind::HighPerformance, '\u{E945}', tr("High performance"), Rgba(0xFF, 0x8A, 0x4C, 0xFF)),
    ];
    let row_r = p.style().control_radius.min(BTN_R);
    for (kind, glyph, label, col) in plans {
        let on = data.telemetry.power_plan == kind;
        let row = RectF { x: PAD, y, w, h: 36.0 };
        p.round_rect(row, row_r, if on { col.with_alpha(0x26) } else { p.well_bg() });
        p.round_rect_stroke(row, row_r, if on { 1.1 } else { 0.75 }, if on { col } else { p.inner_border() });
        p.icon(glyph, RectF { x: row.x + 10.0, y: row.y, w: 18.0, h: row.h }, 14.0, if on { col } else { theme.subtext });
        let st = TextStyle { size: 12.5, weight: if on { 700 } else { 500 }, color: theme.text, align: Align::Left, ellipsis: true, ..TextStyle::default() };
        p.text(label, RectF { x: row.x + 34.0, y: row.y, w: row.w - 64.0, h: row.h }, &st);
        if on {
            p.icon('\u{E73E}', RectF { x: row.x + row.w - 26.0, y: row.y, w: 18.0, h: row.h }, 12.0, col);
        }
        hits.push((row, PopoverAction::SetPowerPlan(kind)));
        y += 42.0;
    }
}

fn paint_bt_battery(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let mut y = draw_header(p, full, '\u{E702}', tr("Bluetooth battery"), None, theme);
    let w = full.w - 2.0 * PAD;
    if data.telemetry.bt_devices.is_empty() {
        let st = TextStyle { size: 12.0, color: theme.subtext, align: Align::Left, ellipsis: true, ..TextStyle::default() };
        p.text(tr("No connected Bluetooth devices"), RectF { x: PAD, y, w, h: 28.0 }, &st);
        y += 38.0;
    } else {
        for dev in data.telemetry.bt_devices.iter().take(5) {
            let val = dev.battery.map_or_else(|| "--".into(), |b| format!("{b}%"));
            let frac = dev.battery.map_or(0.0, |b| b as f32 / 100.0);
            let col = match dev.battery {
                Some(b) if b <= 20 => Rgba(0xFF, 0x5C, 0x5C, 0xFF),
                Some(b) if b <= 40 => Rgba(0xFF, 0xB8, 0x4D, 0xFF),
                Some(_) => Rgba(0x52, 0xD1, 0x7A, 0xFF),
                None => theme.subtext,
            };
            draw_bar_row(p, PAD, y, w, &dev.name, &val, frac, col, theme);
            y += 36.0;
        }
    }
    let btn = RectF { x: PAD, y, w, h: 30.0 };
    draw_button(p, btn, Some('\u{E702}'), tr("Bluetooth settings"), false, theme);
    hits.push((btn, PopoverAction::OpenTarget("ms-settings:bluetooth".into())));
}

fn paint_ping(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let badge = data.telemetry.ping_ms.map(|m| format!("{m} ms"));
    let mut y = draw_header(p, full, '\u{E839}', tr("Ping latency"), badge.as_deref(), theme);
    let w = full.w - 2.0 * PAD;
    let ms = data.telemetry.ping_ms;
    let col = match ms {
        Some(v) if v < 45 => Rgba(0x52, 0xD1, 0x7A, 0xFF),
        Some(v) if v < 110 => Rgba(0xFF, 0xB8, 0x4D, 0xFF),
        Some(_) => Rgba(0xFF, 0x5C, 0x5C, 0xFF),
        None => theme.subtext,
    };
    let chart = RectF { x: PAD, y, w, h: 68.0 };
    p.panel_card(chart);
    if data.telemetry.ping_history.len() >= 2 {
        p.area_chart(&data.telemetry.ping_history, super::metrics::NET_SPARK_CAP, chart.inset(8.0), col);
    } else {
        let st = TextStyle { size: 12.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
        p.text(tr("Measuring…"), chart, &st);
    }
    y += 78.0;
    let status = match ms {
        Some(v) if v < 45 => tr("Excellent connection"),
        Some(v) if v < 110 => tr("Moderate latency"),
        Some(_) => tr("High latency"),
        None => tr("Offline or unreachable"),
    };
    let st_s = TextStyle { size: 11.5, weight: 600, color: col, align: Align::Center, ..TextStyle::default() };
    p.text(status, RectF { x: PAD, y, w, h: 18.0 }, &st_s);
    y += 24.0;
    let btn = RectF { x: PAD, y, w, h: 30.0 };
    draw_button(p, btn, Some('\u{E72C}'), tr("Test now"), true, theme);
    hits.push((btn, PopoverAction::RefreshPing));
}

fn paint_color_picker(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let mut y = draw_header(p, full, '\u{EF3C}', tr("Color picker"), None, theme);
    let w = full.w - 2.0 * PAD;
    let pick_btn = RectF { x: PAD, y, w, h: 36.0 };
    draw_button(p, pick_btn, Some('\u{EF3C}'), tr("Pick color from screen"), true, theme);
    hits.push((pick_btn, PopoverAction::LaunchColorPicker));
    y += 48.0;

    if !data.recent_colors.is_empty() {
        let hdr_st = TextStyle { size: 10.5, weight: 700, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
        p.text(tr("Recent colors (click to copy)"), RectF { x: PAD, y, w, h: 16.0 }, &hdr_st);
        y += 22.0;
        let cols = 4;
        let gap = 8.0;
        let sw_w = (w - (cols - 1) as f32 * gap) / cols as f32;
        let sw_r = p.style().control_radius.min(7.0);
        for (i, c) in data.recent_colors.iter().take(8).enumerate() {
            let col = i % cols;
            let row = i / cols;
            let r = RectF { x: PAD + col as f32 * (sw_w + gap), y: y + row as f32 * 40.0, w: sw_w, h: 34.0 };
            p.round_rect(r, sw_r, p.well_bg());
            p.round_rect_stroke(r, sw_r, 0.75, p.inner_border());
            p.round_rect(RectF { x: r.x + 4.0, y: r.y + 4.0, w: r.w - 8.0, h: 14.0 }, (sw_r - 2.0).max(2.0), c.rgba());
            let st = TextStyle { size: 8.5, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
            p.text(&c.hex, RectF { x: r.x + 2.0, y: r.y + 19.0, w: r.w - 4.0, h: 14.0 }, &st);
            hits.push((r, PopoverAction::CopyText(c.hex.clone())));
        }
    }
}

fn paint_clipboard_pop(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let mut y = draw_header(p, full, '\u{F0E3}', tr("Clipboard & snippets"), None, theme);
    let w = full.w - 2.0 * PAD;

    let hdr_st = TextStyle { size: 10.5, weight: 700, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
    let rr = p.style().control_radius.min(6.0);
    if !data.snippets.is_empty() {
        p.text(tr("Quick snippets"), RectF { x: PAD, y, w, h: 16.0 }, &hdr_st);
        y += 20.0;
        for s in data.snippets.iter().take(4) {
            let row = RectF { x: PAD, y, w, h: 24.0 };
            p.round_rect(row, rr, theme.accent.with_alpha(0x1A));
            p.round_rect_stroke(row, rr, 0.75, theme.accent.with_alpha(0x44));
            let st = TextStyle { size: 11.2, weight: 600, color: theme.text, align: Align::Left, ellipsis: true, ..TextStyle::default() };
            p.text(&s.title, RectF { x: row.x + 8.0, w: row.w - 16.0, ..row }, &st);
            hits.push((row, PopoverAction::CopyText(s.body.clone())));
            y += 28.0;
        }
        y += 6.0;
    }

    p.text(tr("Recent clipboard"), RectF { x: PAD, y, w, h: 16.0 }, &hdr_st);
    y += 20.0;
    if data.recent_clips.is_empty() {
        let st = TextStyle { size: 11.5, color: theme.subtext, align: Align::Left, ellipsis: true, ..TextStyle::default() };
        p.text(tr("Nothing copied yet"), RectF { x: PAD, y, w, h: 24.0 }, &st);
        y += 28.0;
    } else {
        for clip in data.recent_clips.iter().take(4) {
            let one_line = clip.lines().next().unwrap_or(clip).trim();
            let row = RectF { x: PAD, y, w, h: 24.0 };
            p.round_rect(row, rr, p.well_bg());
            p.round_rect_stroke(row, rr, 0.75, p.inner_border());
            let st = TextStyle { size: 11.2, color: theme.text, align: Align::Left, ellipsis: true, ..TextStyle::default() };
            p.text(one_line, RectF { x: row.x + 8.0, w: row.w - 16.0, ..row }, &st);
            hits.push((row, PopoverAction::CopyText(clip.clone())));
            y += 28.0;
        }
    }

    let gap = 8.0;
    let half = (w - gap) / 2.0;
    let b1 = RectF { x: PAD, y: (full.h - 42.0).max(y + 6.0), w: half, h: 30.0 };
    let b2 = RectF { x: PAD + half + gap, y: b1.y, w: half, h: 30.0 };
    draw_button(p, b1, Some('\u{E710}'), tr("Save snippet"), true, theme);
    draw_button(p, b2, Some('\u{F0E3}'), tr("Open clipboard"), false, theme);
    hits.push((b1, PopoverAction::SaveClipboardSnippet));
    hits.push((b2, PopoverAction::OpenClipsPopup));
}

fn paint_storage(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let mut y = draw_header(p, full, '\u{EDA2}', tr("Storage"), None, theme);
    let w = full.w - 2.0 * PAD;

    if data.telemetry.disks.is_empty() {
        let st = TextStyle { size: 12.0, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
        p.text(tr("Reading drives…"), RectF { x: PAD, y, w, h: 24.0 }, &st);
        return;
    }

    for disk in data.telemetry.disks.iter().take(6) {
        let card = RectF { x: PAD, y, w, h: 42.0 };
        p.panel_card(card);
        let name = if disk.label.is_empty() { disk.letter.clone() } else { format!("{} ({})", disk.letter, disk.label) };
        let usage = format!("{} / {}", format_bytes(disk.used_bytes), format_bytes(disk.total_bytes));
        let col = load_color(disk.pct, theme.accent);
        draw_bar_row(p, card.x + 10.0, card.y + 7.0, card.w - 20.0, &name, &usage, disk.pct as f32 / 100.0, col, theme);
        hits.push((card, PopoverAction::OpenDrive(disk.letter.clone())));
        y += 48.0;
    }
}

fn paint_recycle(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let items = data.telemetry.recycle_items;
    let bytes = data.telemetry.recycle_bytes;
    let mut y = draw_header(p, full, '\u{E74D}', tr("Recycle Bin"), None, theme);
    let w = full.w - 2.0 * PAD;

    let summary = if items == 0 {
        tr("Recycle Bin is empty").to_string()
    } else {
        trf("{} items · {}", &[&items, &format_bytes(bytes)])
    };
    let st = TextStyle { size: 12.5, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
    p.text(&summary, RectF { x: PAD, y, w, h: 22.0 }, &st);
    y += 34.0;

    let gap = 8.0;
    let half = (w - gap) / 2.0;
    let open_r = RectF { x: PAD, y, w: half, h: 34.0 };
    let empty_r = RectF { x: open_r.x + half + gap, y, w: half, h: 34.0 };
    draw_button(p, open_r, Some('\u{E8A7}'), tr("Open"), false, theme);
    draw_button(p, empty_r, Some('\u{E74D}'), tr("Empty"), items > 0, theme);
    hits.push((open_r, PopoverAction::OpenRecycleBin));
    if items > 0 {
        hits.push((empty_r, PopoverAction::EmptyRecycleBin));
    }
}

fn paint_recent(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let mut y = draw_header(p, full, '\u{E81C}', tr("Recently opened"), None, theme);
    let w = full.w - 2.0 * PAD;
    if data.telemetry.recent_files.is_empty() {
        let st = TextStyle { size: 12.0, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
        p.text(tr("No recent files"), RectF { x: PAD, y, w, h: 24.0 }, &st);
        return;
    }
    let rr = p.style().control_radius.min(BTN_R);
    for f in data.telemetry.recent_files.iter().take(6) {
        let row = RectF { x: PAD, y, w, h: 30.0 };
        p.round_rect(row, rr, p.well_bg());
        p.round_rect_stroke(row, rr, 0.75, p.inner_border());
        p.icon('\u{E8A5}', RectF { x: row.x + 8.0, y: row.y, w: 16.0, h: row.h }, 12.0, theme.accent);
        let st = TextStyle { size: 12.0, color: theme.text, align: Align::Left, ..TextStyle::default() };
        p.text(&f.name, RectF { x: row.x + 28.0, y: row.y, w: row.w - 36.0, h: row.h }, &st);
        hits.push((row, PopoverAction::OpenTarget(f.path.clone())));
        y += 34.0;
    }
}

fn paint_commands(p: &mut Painter, full: RectF, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let mut y = draw_header(p, full, '\u{E756}', tr("Commands"), None, theme);
    let w = full.w - 2.0 * PAD;
    let gap = 8.0;
    let half = (w - gap) / 2.0;

    let cmds: [(char, &str, PopoverAction); 6] = [
        ('\u{E72E}', tr("Lock PC"), PopoverAction::LockPc),
        ('\u{E708}', tr("Sleep"), PopoverAction::SleepPc),
        ('\u{E9D9}', tr("Task Manager"), PopoverAction::OpenTarget("taskmgr.exe".into())),
        ('\u{E7F4}', tr("Display"), PopoverAction::OpenTarget("ms-settings:display".into())),
        ('\u{E767}', tr("Sound"), PopoverAction::OpenTarget("ms-settings:sound".into())),
        ('\u{E713}', tr("Settings"), PopoverAction::OpenSettings),
    ];
    for pair in cmds.chunks(2) {
        let left = RectF { x: PAD, y, w: half, h: 36.0 };
        let right = RectF { x: PAD + half + gap, y, w: half, h: 36.0 };
        draw_button(p, left, Some(pair[0].0), pair[0].1, false, theme);
        hits.push((left, pair[0].2.clone()));
        if let Some(second) = pair.get(1) {
            draw_button(p, right, Some(second.0), second.1, false, theme);
            hits.push((right, second.2.clone()));
        }
        y += 44.0;
    }
}

fn paint_screenshot(p: &mut Painter, full: RectF, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let y = draw_header(p, full, '\u{E722}', tr("Screenshot capture"), None, theme);
    let w = full.w - 2.0 * PAD;
    let gap = 8.0;
    let half = (w - gap) / 2.0;
    let r1 = RectF { x: PAD, y, w: half, h: 42.0 };
    let r2 = RectF { x: PAD + half + gap, y, w: half, h: 42.0 };
    draw_button(p, r1, Some('\u{E7A8}'), tr("Area"), true, theme);
    draw_button(p, r2, Some('\u{E7F4}'), tr("Full screen"), false, theme);
    hits.push((r1, PopoverAction::TakeScreenshot { whole: false }));
    hits.push((r2, PopoverAction::TakeScreenshot { whole: true }));
    let y2 = y + 42.0 + 8.0;
    let r3 = RectF { x: PAD, y: y2, w: half, h: 42.0 };
    let r4 = RectF { x: PAD + half + gap, y: y2, w: half, h: 42.0 };
    draw_button(p, r3, Some('\u{E8C1}'), "Ler texto", false, theme);
    draw_button(p, r4, Some('\u{E718}'), "Fixar na tela", false, theme);
    hits.push((r3, PopoverAction::CaptureOcr));
    hits.push((r4, PopoverAction::CapturePin));
}

fn paint_world_clocks(p: &mut Painter, full: RectF, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let mut y = draw_header(p, full, '\u{E909}', tr("World clocks"), None, theme);
    let w = full.w - 2.0 * PAD;
    let rr = p.style().control_radius.min(6.0);
    for z in WORLD_ZONES {
        let (h, m) = time_at_offset(z.offset_secs);
        let row = RectF { x: PAD, y, w, h: 26.0 };
        p.round_rect(row, rr, p.well_bg());
        p.round_rect_stroke(row, rr, 0.75, p.inner_border());
        let st_c = TextStyle { size: 12.0, weight: 500, color: theme.text, align: Align::Left, ..TextStyle::default() };
        let st_t = TextStyle { size: 12.5, weight: 700, color: theme.accent, align: Align::Right, mono: true, ..TextStyle::default() };
        p.text(&format!("{} ({})", z.city, z.code), RectF { x: row.x + 8.0, y: row.y, w: row.w - 72.0, h: row.h }, &st_c);
        p.text(&format!("{h:02}:{m:02}"), RectF { x: row.x + row.w - 64.0, y: row.y, w: 56.0, h: row.h }, &st_t);
        y += 30.0;
    }
    let btn = RectF { x: PAD, y: y + 4.0, w, h: 32.0 };
    draw_button(p, btn, Some('\u{E787}'), tr("Open Calendar"), false, theme);
    hits.push((btn, PopoverAction::OpenTab(PanelId::Calendar)));
}

fn paint_weather(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let Some(rep) = &data.weather else {
        let y = draw_header(p, full, '\u{E753}', tr("Weather"), None, theme);
        let w = full.w - 2.0 * PAD;
        let st = TextStyle { size: 12.0, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
        p.text(tr("Set a city in the Widgets tab"), RectF { x: PAD, y, w, h: 22.0 }, &st);
        let btn = RectF { x: PAD, y: y + 32.0, w, h: 32.0 };
        draw_button(p, btn, Some('\u{E753}'), tr("Open Widgets"), true, theme);
        hits.push((btn, PopoverAction::OpenTab(PanelId::Widgets)));
        return;
    };

    let f = weather::fahrenheit(data.temp_unit, &rep.country);
    let badge = weather::degrees_unit(rep.now, f);
    let mut y = draw_header(p, full, '\u{E753}', &rep.place, Some(&badge), theme);
    let w = full.w - 2.0 * PAD;

    // Top summary card: icon + condition + feels-like + humidity/wind/sun
    let top = RectF { x: PAD, y, w, h: 52.0 };
    p.panel_card(top);
    sky::draw(p, RectF { x: top.x + 10.0, y: top.y + 10.0, w: 32.0, h: 32.0 }, rep.sky, rep.is_day);
    let st_cond = TextStyle { size: 13.0, weight: 600, color: theme.text, align: Align::Left, ..TextStyle::default() };
    let st_sub = TextStyle { size: 11.0, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
    p.text(tr(rep.words), RectF { x: top.x + 50.0, y: top.y + 8.0, w: top.w - 58.0, h: 18.0 }, &st_cond);
    let mut meta = format!("{} {}", tr("Feels like"), weather::degrees(rep.feels, f));
    if let Some(h) = rep.humidity {
        meta.push_str(&format!(" · {h}%"));
    }
    if let Some(wk) = rep.wind_kmh {
        meta.push_str(&format!(" · {} km/h", wk.round() as u32));
    }
    p.text(&meta, RectF { x: top.x + 50.0, y: top.y + 28.0, w: top.w - 58.0, h: 16.0 }, &st_sub);
    y += 60.0;

    // Hourly strip (up to 5 upcoming hours)
    if !rep.hourly.is_empty() {
        let strip = RectF { x: PAD, y, w, h: 48.0 };
        p.panel_card(strip);
        let n = rep.hourly.len().min(5);
        let cw = strip.w / n as f32;
        let st_h = TextStyle { size: 10.0, color: theme.subtext, align: Align::Center, mono: true, ..TextStyle::default() };
        let st_t = TextStyle { size: 11.5, weight: 700, color: theme.text, align: Align::Center, ..TextStyle::default() };
        for (i, hr) in rep.hourly.iter().take(n).enumerate() {
            let x = strip.x + i as f32 * cw;
            p.text(&format!("{:02}h", hr.hour), RectF { x, y: strip.y + 4.0, w: cw, h: 14.0 }, &st_h);
            p.text(&weather::degrees(hr.temp, f), RectF { x, y: strip.y + 22.0, w: cw, h: 20.0 }, &st_t);
        }
        y += 56.0;
    }

    // Sunrise/Sunset + 3-day outlook
    let sun_line = format!(
        "☀ {}   ☾ {}",
        rep.sunrise.as_deref().unwrap_or("--:--"),
        rep.sunset.as_deref().unwrap_or("--:--")
    );
    let st_sun = TextStyle { size: 11.0, color: theme.subtext, align: Align::Center, mono: true, ..TextStyle::default() };
    p.text(&sun_line, RectF { x: PAD, y, w, h: 18.0 }, &st_sun);
    y += 24.0;

    for day in rep.days.iter().take(3) {
        let row = RectF { x: PAD, y, w, h: 20.0 };
        let d_st = TextStyle { size: 11.5, color: theme.text, align: Align::Left, ..TextStyle::default() };
        let r_st = TextStyle { size: 11.5, weight: 600, color: theme.subtext, align: Align::Right, mono: true, ..TextStyle::default() };
        p.text(&format!("{:02}/{:02}", day.day.day, day.day.month), RectF { x: row.x, y: row.y, w: 60.0, h: row.h }, &d_st);
        sky::draw(p, RectF { x: row.x + 68.0, y: row.y + 2.0, w: 16.0, h: 16.0 }, day.sky, true);
        let range = format!("↑{}  ↓{}", weather::degrees(day.high, f), weather::degrees(day.low, f));
        p.text(&range, RectF { x: row.x + 96.0, y: row.y, w: row.w - 96.0, h: row.h }, &r_st);
        y += 22.0;
    }

    let gap = 8.0;
    let half = (w - gap) / 2.0;
    let b1 = RectF { x: PAD, y: y + 6.0, w: half, h: 30.0 };
    let b2 = RectF { x: PAD + half + gap, y: y + 6.0, w: half, h: 30.0 };
    draw_button(p, b1, Some('\u{E72C}'), tr("Refresh"), false, theme);
    draw_button(p, b2, Some('\u{E753}'), tr("Open Widgets"), false, theme);
    hits.push((b1, PopoverAction::RefreshWeather));
    hits.push((b2, PopoverAction::OpenTab(PanelId::Widgets)));
}

fn paint_pomodoro_pop(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let phase = data.prod.pomo_phase;
    let cfg = data.prod.pomo_cfg;
    let mut y = draw_header(p, full, '\u{E916}', tr("Pomodoro"), None, theme);
    let w = full.w - 2.0 * PAD;

    // Header right: dynamic-width Auto-switch pill (fits localized labels like "Automático") + session counter.
    let auto_lbl = tr("Auto");
    let st_auto = TextStyle { size: 11.5, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
    let auto_w = (p.text_width(auto_lbl, &st_auto) + 18.0).clamp(56.0, 118.0);
    let auto_r = RectF { x: full.w - PAD - auto_w, y: PAD - 1.0, w: auto_w, h: 24.0 };
    draw_button(p, auto_r, None, auto_lbl, cfg.auto_switch, theme);
    hits.push((auto_r, PopoverAction::PomodoroToggleAuto));
    if data.prod.pomo_completed > 0 {
        let badge = format!("×{}", data.prod.pomo_completed);
        let st_b = TextStyle { size: 12.0, weight: 600, color: theme.subtext, align: Align::Right, mono: true, ..TextStyle::default() };
        p.text(&badge, RectF { x: auto_r.x - 42.0, y: PAD, w: 36.0, h: 22.0 }, &st_b);
    }

    // Countdown hero card with phase label and smooth bottom progress bar.
    let card = RectF { x: PAD, y, w, h: 68.0 };
    p.panel_card(card);
    let st_p = TextStyle { size: 11.0, weight: 600, color: phase.color(), align: Align::Center, ..TextStyle::default() };
    p.text(tr(phase.label()), RectF { x: card.x, y: card.y + 6.0, w: card.w, h: 16.0 }, &st_p);
    let digits = fmt_mmss(data.prod.pomo_remaining_ms);
    draw_hero_digits(p, card, RectF { x: card.x, y: card.y + 20.0, w: card.w, h: 36.0 }, &digits, 28.0, 24.0, theme.text);
    let total = data.prod.pomo_phase_duration_ms().max(1) as f32;
    let frac = (1.0 - (data.prod.pomo_remaining_ms as f32 / total)).clamp(0.0, 1.0);
    let track = RectF { x: card.x + 12.0, y: card.y + card.h - 7.0, w: card.w - 24.0, h: 3.0 };
    p.progress(track, frac, phase.color());
    y += 76.0;

    // Primary playback controls (Start/Pause, Skip phase, Reset).
    let gap = 8.0;
    let main_w = w * 0.48;
    let small_w = (w - main_w - 2.0 * gap) / 2.0;
    let b1 = RectF { x: PAD, y, w: main_w, h: 34.0 };
    let b2 = RectF { x: b1.x + main_w + gap, y, w: small_w, h: 34.0 };
    let b3 = RectF { x: b2.x + small_w + gap, y, w: small_w, h: 34.0 };
    draw_button(p, b1, Some(if data.prod.pomo_running { '\u{E769}' } else { '\u{E768}' }), if data.prod.pomo_running { tr("Pause") } else { tr("Start") }, true, theme);
    draw_button(p, b2, Some('\u{E893}'), "", false, theme);
    draw_button(p, b3, Some('\u{E72C}'), "", false, theme);
    hits.push((b1, PopoverAction::PomodoroToggle));
    hits.push((b2, PopoverAction::PomodoroSkip));
    hits.push((b3, PopoverAction::PomodoroReset));
    y += 44.0;

    // Quick presets row: 15/3, 25/5, 45/15, 50/10.
    const PRESETS: &[(u32, u32, u32)] = &[(15, 3, 10), (25, 5, 15), (45, 15, 25), (50, 10, 20)];
    let pgap = 6.0;
    let pw = (w - 3.0 * pgap) / 4.0;
    for (i, &(f, s, l)) in PRESETS.iter().enumerate() {
        let r = RectF { x: PAD + i as f32 * (pw + pgap), y, w: pw, h: 28.0 };
        let active = cfg.focus_min == f && cfg.short_break_min == s && cfg.long_break_min == l;
        draw_button(p, r, None, &format!("{f}/{s}"), active, theme);
        hits.push((r, PopoverAction::PomodoroPreset { focus: f, short_break: s, long_break: l }));
    }
    y += 38.0;

    // Fine-grained custom duration steppers (-5, -1, current, +1, +5) for all 3 phases.
    let rows = [
        (PomodoroPhase::Focus, cfg.focus_min),
        (PomodoroPhase::ShortBreak, cfg.short_break_min),
        (PomodoroPhase::LongBreak, cfg.long_break_min),
    ];
    let st_lbl = TextStyle { size: 11.5, weight: 600, color: theme.subtext, align: Align::Left, ellipsis: true, ..TextStyle::default() };
    let st_val = TextStyle { size: 12.0, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
    let st_step = TextStyle { size: 11.0, weight: 600, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };

    for (ph, mins) in rows {
        let is_cur = ph == phase;
        let dot_col = if is_cur { ph.color() } else { Rgba(ph.color().0, ph.color().1, ph.color().2, 0x66) };
        p.circle(PAD + 4.0, y + 14.0, 3.0, dot_col);
        let lbl_st = TextStyle { color: if is_cur { theme.text } else { theme.subtext }, ..st_lbl.clone() };
        p.text(tr(ph.label()), RectF { x: PAD + 12.0, y, w: (w - 196.0).max(80.0), h: 28.0 }, &lbl_st);

        let mut sx = PAD + w - 180.0;
        for (txt, delta, bw) in [("-5", -5, 32.0), ("-1", -1, 30.0)] {
            let r = RectF { x: sx, y: y + 2.0, w: bw, h: 24.0 };
            p.panel_button(r, false);
            p.text(txt, r, &st_step);
            hits.push((r, PopoverAction::PomodoroAdjust { phase: ph, delta_min: delta }));
            sx += bw + 4.0;
        }
        p.text(&format!("{mins}m"), RectF { x: sx, y, w: 40.0, h: 28.0 }, &st_val);
        sx += 44.0;
        for (txt, delta, bw) in [("+1", 1, 30.0), ("+5", 5, 32.0)] {
            let r = RectF { x: sx, y: y + 2.0, w: bw, h: 24.0 };
            p.panel_button(r, false);
            p.text(txt, r, &st_step);
            hits.push((r, PopoverAction::PomodoroAdjust { phase: ph, delta_min: delta }));
            sx += bw + 4.0;
        }
        y += 34.0;
    }

    let shield_r = RectF { x: PAD, y: y + 2.0, w, h: 28.0 };
    draw_button(p, shield_r, Some('\u{E708}'), tr("Focus shield"), cfg.focus_shield, theme);
    hits.push((shield_r, PopoverAction::PomodoroToggleFocusShield));
}

fn paint_window_snap(p: &mut Painter, full: RectF, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    use crate::tools::snap::SnapZone;
    let mut y = draw_header(p, full, '\u{E737}', tr("Window snap"), None, theme);
    let w = full.w - 2.0 * PAD;
    let gap = 8.0;
    let bw = (w - 3.0 * gap) / 4.0;

    let draw_zone_btn = |p: &mut Painter, r: RectF, label: &str, fill_frac: (f32, f32, f32, f32)| {
        p.panel_button(r, false);
        let box_w = (r.w - 18.0).clamp(24.0, 38.0);
        let box_h = 22.0;
        let bx = r.x + (r.w - box_w) * 0.5;
        let by = r.y + 8.0;
        let screen = RectF { x: bx, y: by, w: box_w, h: box_h };
        p.round_rect_stroke(screen, 3.0, 1.0, p.inner_border());
        let pad = 2.0;
        let inner = screen.inset(pad);
        let zone_r = RectF {
            x: inner.x + inner.w * fill_frac.0,
            y: inner.y + inner.h * fill_frac.1,
            w: inner.w * fill_frac.2,
            h: inner.h * fill_frac.3,
        };
        p.round_rect(zone_r, 1.5, theme.accent);
        let st = TextStyle { size: 10.5, weight: 600, color: theme.text, align: Align::Center, ellipsis: true, ..TextStyle::default() };
        p.text(label, RectF { x: r.x + 2.0, y: by + box_h + 6.0, w: r.w - 4.0, h: 16.0 }, &st);
    };

    let row1: [(SnapZone, &str, (f32, f32, f32, f32)); 4] = [
        (SnapZone::LeftHalf, tr("Left"), (0.0, 0.0, 0.5, 1.0)),
        (SnapZone::RightHalf, tr("Right"), (0.5, 0.0, 0.5, 1.0)),
        (SnapZone::Center75, tr("Center"), (0.125, 0.1, 0.75, 0.8)),
        (SnapZone::Maximize, tr("Maximize"), (0.0, 0.0, 1.0, 1.0)),
    ];
    let h1 = 62.0;
    for (i, (zone, label, frac)) in row1.into_iter().enumerate() {
        let r = RectF { x: PAD + i as f32 * (bw + gap), y, w: bw, h: h1 };
        draw_zone_btn(p, r, label, frac);
        hits.push((r, PopoverAction::SnapWindow(zone)));
    }
    y += h1 + 10.0;

    let row2: [(SnapZone, &str, (f32, f32, f32, f32)); 4] = [
        (SnapZone::TopLeft, "↖", (0.0, 0.0, 0.5, 0.5)),
        (SnapZone::TopRight, "↗", (0.5, 0.0, 0.5, 0.5)),
        (SnapZone::BottomLeft, "↙", (0.0, 0.5, 0.5, 0.5)),
        (SnapZone::BottomRight, "↘", (0.5, 0.5, 0.5, 0.5)),
    ];
    let h2 = 58.0;
    for (i, (zone, label, frac)) in row2.into_iter().enumerate() {
        let r = RectF { x: PAD + i as f32 * (bw + gap), y, w: bw, h: h2 };
        draw_zone_btn(p, r, label, frac);
        hits.push((r, PopoverAction::SnapWindow(zone)));
    }
}

fn paint_timer_pop(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let mut y = draw_header(p, full, '\u{E917}', tr("Timer"), None, theme);
    let w = full.w - 2.0 * PAD;

    let card = RectF { x: PAD, y, w, h: 46.0 };
    p.panel_card(card);
    let shown = if data.prod.timer_remaining_ms > 0 { fmt_mmss(data.prod.timer_remaining_ms) } else { "00:00".into() };
    draw_hero_digits(p, card, card, &shown, 24.0, 22.0, theme.text);
    y += 54.0;

    let gap = 6.0;
    let pw = (w - 3.0 * gap) / 4.0;
    for (i, mins) in [5u32, 15, 25, 60].into_iter().enumerate() {
        let r = RectF { x: PAD + i as f32 * (pw + gap), y, w: pw, h: 30.0 };
        draw_button(p, r, None, &format!("{mins}m"), false, theme);
        hits.push((r, PopoverAction::TimerStart(mins)));
    }
    y += 38.0;

    let half = (w - 8.0) / 2.0;
    let b1 = RectF { x: PAD, y, w: half, h: 32.0 };
    let b2 = RectF { x: PAD + half + 8.0, y, w: half, h: 32.0 };
    draw_button(p, b1, Some(if data.prod.timer_running { '\u{E769}' } else { '\u{E768}' }), if data.prod.timer_running { tr("Pause") } else { tr("Start") }, true, theme);
    draw_button(p, b2, Some('\u{E71A}'), tr("Reset"), false, theme);
    hits.push((b1, PopoverAction::TimerToggle));
    hits.push((b2, PopoverAction::TimerStop));
}

fn paint_stopwatch_pop(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let mut y = draw_header(p, full, '\u{E823}', tr("Stopwatch"), None, theme);
    let w = full.w - 2.0 * PAD;

    let card = RectF { x: PAD, y, w, h: 48.0 };
    p.panel_card(card);
    let shown = fmt_stopwatch(data.prod.sw_elapsed_ms);
    draw_hero_digits(p, card, card, &shown, 24.0, 21.0, theme.text);
    y += 56.0;

    let gap = 8.0;
    let bw = (w - 2.0 * gap) / 3.0;
    let b1 = RectF { x: PAD, y, w: bw, h: 32.0 };
    let b2 = RectF { x: b1.x + bw + gap, y, w: bw, h: 32.0 };
    let b3 = RectF { x: b2.x + bw + gap, y, w: bw, h: 32.0 };
    draw_button(p, b1, Some(if data.prod.sw_running { '\u{E769}' } else { '\u{E768}' }), if data.prod.sw_running { tr("Pause") } else { tr("Start") }, true, theme);
    draw_button(p, b2, None, tr("Lap"), false, theme);
    draw_button(p, b3, None, tr("Reset"), false, theme);
    hits.push((b1, PopoverAction::StopwatchToggle));
    hits.push((b2, PopoverAction::StopwatchLap));
    hits.push((b3, PopoverAction::StopwatchReset));
    y += 42.0;

    let total_laps = data.prod.sw_laps.len();
    for (idx, ms) in data.prod.sw_laps.iter().take(4).enumerate() {
        let row = RectF { x: PAD, y, w, h: 20.0 };
        let st_l = TextStyle { size: 11.0, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
        let st_v = TextStyle { size: 11.5, weight: 600, color: theme.text, align: Align::Right, mono: true, ..TextStyle::default() };
        p.text(&format!("#{}", total_laps - idx), row, &st_l);
        p.text(&fmt_stopwatch(*ms), row, &st_v);
        y += 22.0;
    }
}

fn paint_todos_pop(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let open = data.todos.iter().filter(|t| !t.done).count();
    let badge = format!("{open}/{}", data.todos.len());
    let mut y = draw_header(p, full, '\u{E73A}', tr("To-dos"), Some(&badge), theme);
    let w = full.w - 2.0 * PAD;

    if data.todos.is_empty() {
        let st = TextStyle { size: 12.0, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
        p.text(tr("Nothing to do"), RectF { x: PAD, y, w, h: 24.0 }, &st);
        y += 30.0;
    } else {
        let rr = p.style().control_radius.min(6.0);
        for (idx, item) in data.todos.iter().take(6).enumerate() {
            let row = RectF { x: PAD, y, w, h: 26.0 };
            p.round_rect(row, rr, p.well_bg());
            p.round_rect_stroke(row, rr, 0.75, p.inner_border());
            p.icon(if item.done { '\u{E73A}' } else { '\u{E739}' }, RectF { x: row.x + 6.0, w: 18.0, ..row }, 13.0, if item.done { theme.accent } else { theme.text });
            let st = TextStyle { size: 12.0, color: if item.done { theme.subtext } else { theme.text }, align: Align::Left, ellipsis: true, ..TextStyle::default() };
            p.text(&item.text, RectF { x: row.x + 28.0, w: row.w - 34.0, ..row }, &st);
            hits.push((row, PopoverAction::TodoToggle(idx)));
            y += 30.0;
        }
    }

    let btn = RectF { x: PAD, y: y + 4.0, w, h: 32.0 };
    draw_button(p, btn, Some('\u{E710}'), tr("Open Todo"), false, theme);
    hits.push((btn, PopoverAction::OpenTab(PanelId::Todo)));
}

fn paint_notes_pop(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let badge = data.notes.len().to_string();
    let mut y = draw_header(p, full, '\u{E70B}', tr("Notes"), Some(&badge), theme);
    let w = full.w - 2.0 * PAD;

    if data.notes.is_empty() {
        let st = TextStyle { size: 12.0, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
        p.text(tr("No notes yet"), RectF { x: PAD, y, w, h: 24.0 }, &st);
        y += 32.0;
    } else {
        let rr = p.style().control_radius.min(6.0);
        for note in data.notes.iter().take(5) {
            let row = RectF { x: PAD, y, w, h: 28.0 };
            p.round_rect(row, rr, p.well_bg());
            p.round_rect_stroke(row, rr, 0.75, p.inner_border());
            p.icon('\u{E70B}', RectF { x: row.x + 8.0, w: 16.0, ..row }, 11.5, theme.accent);
            let st = TextStyle { size: 12.0, color: theme.text, align: Align::Left, ellipsis: true, ..TextStyle::default() };
            p.text(note.title(), RectF { x: row.x + 28.0, w: row.w - 34.0, ..row }, &st);
            hits.push((row, PopoverAction::OpenTab(PanelId::Notes)));
            y += 32.0;
        }
    }

    let gap = 8.0;
    let half = (w - gap) / 2.0;
    let b1 = RectF { x: PAD, y: y + 4.0, w: half, h: 32.0 };
    let b2 = RectF { x: PAD + half + gap, y: y + 4.0, w: half, h: 32.0 };
    draw_button(p, b1, Some('\u{E8A9}'), tr("Open Studio"), true, theme);
    draw_button(p, b2, Some('\u{E70B}'), tr("Open in Island"), false, theme);
    hits.push((b1, PopoverAction::OpenStudio));
    hits.push((b2, PopoverAction::OpenTab(PanelId::Notes)));
}

fn paint_whatsapp_pop(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let badge = if data.whatsapp_unread > 0 { Some(data.whatsapp_unread.to_string()) } else { None };
    let mut y = draw_header(p, full, '\u{E8BD}', tr("WhatsApp"), badge.as_deref(), theme);
    let w = full.w - 2.0 * PAD;

    if data.whatsapp_msgs.is_empty() {
        let st = TextStyle { size: 12.0, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
        p.text(tr("No unread WhatsApp messages"), RectF { x: PAD, y, w, h: 26.0 }, &st);
        y += 36.0;
    } else {
        let rr = p.style().control_radius.min(6.0);
        for (sender, body) in data.whatsapp_msgs.iter().take(4) {
            let row = RectF { x: PAD, y, w, h: 32.0 };
            p.round_rect(row, rr, p.well_bg());
            p.round_rect_stroke(row, rr, 0.75, p.inner_border());
            let st_s = TextStyle { size: 11.5, weight: 600, color: theme.text, align: Align::Left, ellipsis: true, ..TextStyle::default() };
            let st_b = TextStyle { size: 10.5, color: theme.subtext, align: Align::Left, ellipsis: true, ..TextStyle::default() };
            p.text(sender, RectF { x: row.x + 8.0, y: row.y + 2.0, w: row.w - 16.0, h: 15.0 }, &st_s);
            p.text(body, RectF { x: row.x + 8.0, y: row.y + 16.0, w: row.w - 16.0, h: 14.0 }, &st_b);
            hits.push((row, PopoverAction::OpenTarget("whatsapp:".into())));
            y += 36.0;
        }
    }

    let gap = 8.0;
    let half = (w - gap) / 2.0;
    let b1 = RectF { x: PAD, y: y + 4.0, w: half, h: 32.0 };
    let b2 = RectF { x: PAD + half + gap, y: y + 4.0, w: half, h: 32.0 };
    draw_button(p, b1, Some('\u{E8BD}'), tr("Open"), true, theme);
    draw_button(p, b2, Some('\u{EA8F}'), tr("Notifications"), false, theme);
    hits.push((b1, PopoverAction::OpenTarget("whatsapp:".into())));
    hits.push((b2, PopoverAction::OpenTab(PanelId::Notifications)));
}

fn paint_currency_pop(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let badge = data.currency.as_ref().map(|r| r.updated.as_str());
    let mut y = draw_header(p, full, '\u{E8C7}', tr("Currency"), badge, theme);
    let w = full.w - 2.0 * PAD;

    let rows: [(&str, String); 4] = match &data.currency {
        Some(r) => [
            ("USD → BRL", format!("R$ {:.2}", r.usd_brl)),
            ("EUR → BRL", format!("R$ {:.2}", r.eur_brl)),
            ("GBP → BRL", format!("R$ {:.2}", r.gbp_brl)),
            ("USD → EUR", format!("€ {:.3}", r.usd_eur)),
        ],
        None => [
            ("USD → BRL", "--".into()),
            ("EUR → BRL", "--".into()),
            ("GBP → BRL", "--".into()),
            ("USD → EUR", "--".into()),
        ],
    };
    let st_k = TextStyle { size: 12.0, weight: 500, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
    let st_v = TextStyle { size: 12.5, weight: 700, color: theme.text, align: Align::Right, mono: true, ..TextStyle::default() };
    let rr = p.style().control_radius.min(6.0);
    for (pair, val) in rows {
        let row = RectF { x: PAD, y, w, h: 24.0 };
        p.round_rect(row, rr, p.well_bg());
        p.round_rect_stroke(row, rr, 0.75, p.inner_border());
        p.text(pair, RectF { x: row.x + 8.0, w: row.w * 0.5, ..row }, &st_k);
        p.text(&val, RectF { x: row.x + row.w * 0.45, w: row.w * 0.55 - 8.0, ..row }, &st_v);
        y += 28.0;
    }

    let btn = RectF { x: PAD, y: y + 4.0, w, h: 32.0 };
    draw_button(p, btn, Some('\u{E72C}'), tr("Refresh"), false, theme);
    hits.push((btn, PopoverAction::RefreshCurrency));
}

fn paint_calendar_pop(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let status = match google_calendar::status() {
        OAuthStatus::Connected { .. } => Some("Google"),
        _ => None,
    };
    let mut y = draw_header(p, full, '\u{E787}', tr("Calendar"), status, theme);
    let w = full.w - 2.0 * PAD;

    if data.upcoming_events.is_empty() {
        let st = TextStyle { size: 12.0, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
        p.text(tr("No upcoming events"), RectF { x: PAD, y, w, h: 24.0 }, &st);
        y += 30.0;
    } else {
        let rr = p.style().control_radius.min(6.0);
        for (col, ev) in data.upcoming_events.iter().take(5) {
            let row = RectF { x: PAD, y, w, h: 26.0 };
            p.round_rect(row, rr, p.well_bg());
            p.round_rect_stroke(row, rr, 0.75, p.inner_border());
            p.round_rect(RectF { x: row.x + 6.0, y: row.y + 5.0, w: 3.0, h: row.h - 10.0 }, 1.5, *col);
            let st_t = TextStyle { size: 12.0, color: theme.text, align: Align::Left, ellipsis: true, ..TextStyle::default() };
            let st_w = TextStyle { size: 11.0, weight: 600, color: theme.accent, align: Align::Right, mono: true, ..TextStyle::default() };
            p.text(&ev.title, RectF { x: row.x + 15.0, w: row.w - 76.0, ..row }, &st_t);
            p.text(&event_time_label(ev), RectF { x: row.x + row.w - 60.0, w: 54.0, ..row }, &st_w);
            y += 30.0;
        }
    }

    let gap = 6.0;
    let new_w = (w - 2.0 * gap) * 0.44;
    let open_w = (w - 2.0 * gap) * 0.34;
    let sync_w = w - 2.0 * gap - new_w - open_w;
    let b1 = RectF { x: PAD, y: y + 8.0, w: new_w, h: 32.0 };
    let b2 = RectF { x: b1.x + new_w + gap, y: y + 8.0, w: open_w, h: 32.0 };
    let b3 = RectF { x: b2.x + open_w + gap, y: y + 8.0, w: sync_w, h: 32.0 };
    draw_button(p, b1, Some('\u{E710}'), tr("New event"), true, theme);
    draw_button(p, b2, Some('\u{E787}'), tr("Open"), false, theme);
    draw_button(p, b3, Some('\u{E72C}'), "", false, theme);
    hits.push((b1, PopoverAction::NewCalendarEvent));
    hits.push((b2, PopoverAction::OpenTab(PanelId::Calendar)));
    hits.push((b3, PopoverAction::SyncCalendar));
}

fn paint_gmail_pop(p: &mut Painter, full: RectF, data: &WidgetData, theme: &Theme, hits: &mut Vec<(RectF, PopoverAction)>) {
    let badge = if data.gmail.configured_imap { "IMAP" } else { "Notif" };
    let mut y = draw_header(p, full, '\u{E715}', tr("Gmail"), Some(badge), theme);
    let w = full.w - 2.0 * PAD;

    let sub_line = if let Some(err) = &data.gmail.last_error {
        err.clone()
    } else if data.gmail.unread == 0 {
        tr("Inbox zero").to_string()
    } else {
        trf("{} unread", &[&data.gmail.unread])
    };
    let st_sub = TextStyle { size: 11.5, color: theme.subtext, align: Align::Left, ellipsis: true, ..TextStyle::default() };
    p.text(&sub_line, RectF { x: PAD, y, w, h: 18.0 }, &st_sub);
    y += 22.0;

    if data.gmail.messages.is_empty() {
        let hint = if data.gmail.configured_imap {
            tr("No unread messages")
        } else {
            tr("Set up IMAP App Password in Settings for live inbox sync")
        };
        let st = TextStyle { size: 11.5, color: theme.subtext, align: Align::Left, ellipsis: true, ..TextStyle::default() };
        p.text(hint, RectF { x: PAD, y, w, h: 28.0 }, &st);
        y += 36.0;
    } else {
        let rr = p.style().control_radius.min(6.0);
        for m in data.gmail.messages.iter().take(5) {
            let row = RectF { x: PAD, y, w, h: 32.0 };
            p.round_rect(row, rr, p.well_bg());
            p.round_rect_stroke(row, rr, 0.75, p.inner_border());
            let st_f = TextStyle { size: 11.5, weight: 600, color: theme.text, align: Align::Left, ellipsis: true, ..TextStyle::default() };
            let st_s = TextStyle { size: 10.5, color: theme.subtext, align: Align::Left, ellipsis: true, ..TextStyle::default() };
            p.text(&m.from, RectF { x: row.x + 8.0, y: row.y + 2.0, w: row.w - 16.0, h: 15.0 }, &st_f);
            p.text(&m.subject, RectF { x: row.x + 8.0, y: row.y + 16.0, w: row.w - 16.0, h: 14.0 }, &st_s);
            hits.push((row, PopoverAction::OpenTarget("https://mail.google.com".into())));
            y += 36.0;
        }
    }

    let gap = 8.0;
    let half = (w - gap) / 2.0;
    let b1 = RectF { x: PAD, y: y + 4.0, w: half, h: 32.0 };
    let b2 = RectF { x: PAD + half + gap, y: y + 4.0, w: half, h: 32.0 };
    draw_button(p, b1, Some('\u{E8A7}'), tr("Open Gmail"), true, theme);
    draw_button(p, b2, Some('\u{E72C}'), tr("Refresh"), false, theme);
    hits.push((b1, PopoverAction::OpenTarget("https://mail.google.com".into())));
    hits.push((b2, PopoverAction::RefreshGmail));
}

/// Computes slider fraction `0..=1` for a click at `x` along `track`.
pub fn volume_from_track(track: RectF, x: f32) -> f32 {
    if track.w <= 0.0 {
        return 0.0;
    }
    ((x - track.x) / track.w).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_from_track_clamps_to_unit_range() {
        let track = RectF { x: 50.0, y: 10.0, w: 200.0, h: 6.0 };
        assert_eq!(volume_from_track(track, 0.0), 0.0);
        assert_eq!(volume_from_track(track, 150.0), 0.5);
        assert_eq!(volume_from_track(track, 400.0), 1.0);
    }

    #[test]
    fn popover_size_grows_with_audio_outputs_and_disks() {
        let data = WidgetData::default();
        let one = popover_size(WidgetId::Audio, &data, &[Output { id: "1".into(), name: "A".into(), default: true }], &[]);
        let three = popover_size(
            WidgetId::Audio,
            &data,
            &[
                Output { id: "1".into(), name: "A".into(), default: true },
                Output { id: "2".into(), name: "B".into(), default: false },
                Output { id: "3".into(), name: "C".into(), default: false },
            ],
            &[],
        );
        assert!(three.1 > one.1);
    }
}
