//! Productivity (8) & Mail (1) Smart Dock widgets — completing the 62-widget v1 catalog:
//! Pomodoro, Timer, Stopwatch, Todos, Notes, WhatsApp, Currency, Calendar, and Gmail.

use serde::{Deserialize, Serialize};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::MB_OK;

use super::slots::{WidgetData, WidgetId};
use crate::calendar::feeds;
use crate::calendar::ics::Event;
use crate::calendar::remind;
use crate::calendar::words::DAY_MIN;
use crate::config::{Rgba, Theme, data_dir};
use crate::i18n::tr;
use crate::kept;
use crate::layout::RectF;
use crate::notes::{self, Note};
use crate::notifications::store::NotifItem;
use crate::todo::{self, Todo};
use crate::ui::painter::{Align, Painter, TextStyle};

const DEFAULT_FOCUS_MIN: u32 = 25;
const DEFAULT_SHORT_BREAK_MIN: u32 = 5;
const DEFAULT_LONG_BREAK_MIN: u32 = 15;

/// User-customizable Pomodoro durations & automatic phase switching (persisted in `data/pomodoro.json`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PomodoroConfig {
    pub focus_min: u32,
    pub short_break_min: u32,
    pub long_break_min: u32,
    /// When true, finishing Focus automatically starts Break and finishing Break automatically starts Focus.
    pub auto_switch: bool,
    /// When true, running a Focus phase enables Keep Awake + Do Not Disturb and restores them afterward.
    pub focus_shield: bool,
}

impl Default for PomodoroConfig {
    fn default() -> Self {
        Self {
            focus_min: DEFAULT_FOCUS_MIN,
            short_break_min: DEFAULT_SHORT_BREAK_MIN,
            long_break_min: DEFAULT_LONG_BREAK_MIN,
            auto_switch: true,
            focus_shield: false,
        }
    }
}

impl PomodoroConfig {
    pub fn normalized(self) -> Self {
        Self {
            focus_min: self.focus_min.clamp(1, 180),
            short_break_min: self.short_break_min.clamp(1, 60),
            long_break_min: self.long_break_min.clamp(1, 90),
            auto_switch: self.auto_switch,
            focus_shield: self.focus_shield,
        }
    }

    pub fn minutes(self, phase: PomodoroPhase) -> u32 {
        match phase {
            PomodoroPhase::Focus => self.focus_min.clamp(1, 180),
            PomodoroPhase::ShortBreak => self.short_break_min.clamp(1, 60),
            PomodoroPhase::LongBreak => self.long_break_min.clamp(1, 90),
        }
    }

    pub fn duration_ms(self, phase: PomodoroPhase) -> u64 {
        u64::from(self.minutes(phase)) * 60 * 1000
    }
}

/// Current Pomodoro phase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PomodoroPhase {
    #[default]
    Focus,
    ShortBreak,
    LongBreak,
}

impl PomodoroPhase {
    pub fn label(self) -> &'static str {
        match self {
            PomodoroPhase::Focus => k!("Focus"),
            PomodoroPhase::ShortBreak => k!("Short break"),
            PomodoroPhase::LongBreak => k!("Long break"),
        }
    }

    pub fn color(self) -> Rgba {
        match self {
            PomodoroPhase::Focus => Rgba(0xFF, 0x6B, 0x6B, 0xFF),
            PomodoroPhase::ShortBreak | PomodoroPhase::LongBreak => Rgba(0x52, 0xD1, 0x7A, 0xFF),
        }
    }
}

/// Immutable snapshot copied into `WidgetData` for painting dock pills & popovers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProdSnapshot {
    pub pomo_phase: PomodoroPhase,
    pub pomo_running: bool,
    pub pomo_remaining_ms: u64,
    pub pomo_completed: u32,
    pub pomo_cfg: PomodoroConfig,
    pub timer_running: bool,
    pub timer_remaining_ms: u64,
    pub timer_total_ms: u64,
    pub sw_running: bool,
    pub sw_elapsed_ms: u64,
    pub sw_laps: Vec<u64>,
}

impl ProdSnapshot {
    pub fn pomo_phase_duration_ms(&self) -> u64 {
        self.pomo_cfg.duration_ms(self.pomo_phase)
    }
}

impl Default for ProdSnapshot {
    fn default() -> Self {
        let pomo_cfg = PomodoroConfig::default();
        Self {
            pomo_phase: PomodoroPhase::Focus,
            pomo_running: false,
            pomo_remaining_ms: pomo_cfg.duration_ms(PomodoroPhase::Focus),
            pomo_completed: 0,
            pomo_cfg,
            timer_running: false,
            timer_remaining_ms: 0,
            timer_total_ms: 0,
            sw_running: false,
            sw_elapsed_ms: 0,
            sw_laps: Vec::new(),
        }
    }
}

/// Live state for Pomodoro, Timer, and Stopwatch owned by the dock `Host`.
#[derive(Clone, Debug)]
pub struct ProdClocks {
    snap: ProdSnapshot,
    persist: bool,
}

impl Default for ProdClocks {
    fn default() -> Self {
        Self { snap: ProdSnapshot::default(), persist: false }
    }
}

/// Completion notifications returned by `ProdClocks::tick`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProdEvents {
    pub pomodoro_finished: Option<PomodoroPhase>,
    pub timer_finished: bool,
}

impl ProdClocks {
    /// Loads saved custom Pomodoro durations & auto-switch from `data/pomodoro.json`.
    pub fn load() -> Self {
        let cfg: PomodoroConfig = kept::load::<PomodoroConfig>(&data_dir().join("pomodoro.json")).normalized();
        let mut snap = ProdSnapshot::default();
        snap.pomo_cfg = cfg;
        snap.pomo_remaining_ms = cfg.duration_ms(PomodoroPhase::Focus);
        Self { snap, persist: true }
    }

    fn save_pomo_cfg(&self) {
        if self.persist {
            let _ = kept::save(&data_dir().join("pomodoro.json"), &self.snap.pomo_cfg);
        }
    }

    pub fn snapshot(&self) -> ProdSnapshot {
        self.snap.clone()
    }

    pub fn any_running(&self) -> bool {
        self.snap.pomo_running || self.snap.timer_running || self.snap.sw_running
    }

    pub fn pomo_toggle(&mut self) {
        if self.snap.pomo_remaining_ms == 0 {
            self.snap.pomo_remaining_ms = self.snap.pomo_phase_duration_ms();
        }
        self.snap.pomo_running = !self.snap.pomo_running;
    }

    pub fn pomo_reset(&mut self) {
        self.snap.pomo_running = false;
        self.snap.pomo_remaining_ms = self.snap.pomo_phase_duration_ms();
    }

    pub fn pomo_skip(&mut self) {
        let was_running = self.snap.pomo_running;
        self.advance_pomo_phase(false);
        self.snap.pomo_running = was_running;
    }

    /// Applies a quick Focus / Short break / Long break preset (in minutes) and persists it.
    pub fn pomo_set_preset(&mut self, focus_min: u32, short_break_min: u32, long_break_min: u32) {
        self.snap.pomo_cfg = PomodoroConfig {
            focus_min,
            short_break_min,
            long_break_min,
            auto_switch: self.snap.pomo_cfg.auto_switch,
            focus_shield: self.snap.pomo_cfg.focus_shield,
        }
        .normalized();
        self.snap.pomo_remaining_ms = self.snap.pomo_phase_duration_ms();
        self.save_pomo_cfg();
    }

    /// Adjusts one Pomodoro phase duration by `delta_min` minutes (e.g. -5, -1, +1, +5) and persists it.
    pub fn pomo_adjust_phase(&mut self, phase: PomodoroPhase, delta_min: i32) {
        let shift = |cur: u32, min_v: u32, max_v: u32| -> u32 {
            (i64::from(cur) + i64::from(delta_min)).clamp(i64::from(min_v), i64::from(max_v)) as u32
        };
        let old_min = self.snap.pomo_cfg.minutes(phase);
        match phase {
            PomodoroPhase::Focus => self.snap.pomo_cfg.focus_min = shift(self.snap.pomo_cfg.focus_min, 1, 180),
            PomodoroPhase::ShortBreak => self.snap.pomo_cfg.short_break_min = shift(self.snap.pomo_cfg.short_break_min, 1, 60),
            PomodoroPhase::LongBreak => self.snap.pomo_cfg.long_break_min = shift(self.snap.pomo_cfg.long_break_min, 1, 90),
        }
        let new_min = self.snap.pomo_cfg.minutes(phase);
        if phase == self.snap.pomo_phase {
            let new_dur = self.snap.pomo_phase_duration_ms();
            if !self.snap.pomo_running {
                self.snap.pomo_remaining_ms = new_dur;
            } else {
                let diff_ms = (i64::from(new_min) - i64::from(old_min)) * 60_000;
                let adjusted = (self.snap.pomo_remaining_ms as i64 + diff_ms).clamp(1_000, new_dur as i64) as u64;
                self.snap.pomo_remaining_ms = adjusted;
            }
        }
        self.save_pomo_cfg();
    }

    /// Toggles automatic Focus <-> Break transition and persists it.
    pub fn pomo_toggle_auto(&mut self) {
        self.snap.pomo_cfg.auto_switch = !self.snap.pomo_cfg.auto_switch;
        self.save_pomo_cfg();
    }

    /// Toggles Focus Shield (auto Keep Awake + DND during Focus sessions) and persists it.
    pub fn pomo_toggle_focus_shield(&mut self) {
        self.snap.pomo_cfg.focus_shield = !self.snap.pomo_cfg.focus_shield;
        self.save_pomo_cfg();
    }

    fn advance_pomo_phase(&mut self, count_focus: bool) {
        self.snap.pomo_phase = match self.snap.pomo_phase {
            PomodoroPhase::Focus => {
                if count_focus {
                    self.snap.pomo_completed = self.snap.pomo_completed.saturating_add(1);
                }
                if self.snap.pomo_completed > 0 && self.snap.pomo_completed.is_multiple_of(4) {
                    PomodoroPhase::LongBreak
                } else {
                    PomodoroPhase::ShortBreak
                }
            }
            PomodoroPhase::ShortBreak | PomodoroPhase::LongBreak => PomodoroPhase::Focus,
        };
        self.snap.pomo_remaining_ms = self.snap.pomo_phase_duration_ms();
    }

    pub fn timer_start_mins(&mut self, mins: u32) {
        let ms = u64::from(mins.max(1)) * 60 * 1000;
        self.snap.timer_total_ms = ms;
        self.snap.timer_remaining_ms = ms;
        self.snap.timer_running = true;
    }

    pub fn timer_toggle(&mut self) {
        if self.snap.timer_remaining_ms == 0 {
            if self.snap.timer_total_ms > 0 {
                self.snap.timer_remaining_ms = self.snap.timer_total_ms;
            } else {
                self.timer_start_mins(5);
                return;
            }
        }
        self.snap.timer_running = !self.snap.timer_running;
    }

    pub fn timer_stop(&mut self) {
        self.snap.timer_running = false;
        self.snap.timer_remaining_ms = 0;
        self.snap.timer_total_ms = 0;
    }

    pub fn sw_toggle(&mut self) {
        self.snap.sw_running = !self.snap.sw_running;
    }

    pub fn sw_lap(&mut self) {
        if self.snap.sw_elapsed_ms > 0 {
            self.snap.sw_laps.insert(0, self.snap.sw_elapsed_ms);
            self.snap.sw_laps.truncate(6);
        }
    }

    pub fn sw_reset(&mut self) {
        self.snap.sw_running = false;
        self.snap.sw_elapsed_ms = 0;
        self.snap.sw_laps.clear();
    }

    /// Advances all running clocks by `elapsed_ms`.
    pub fn tick(&mut self, elapsed_ms: u64) -> ProdEvents {
        let mut ev = ProdEvents::default();
        if self.snap.pomo_running {
            if elapsed_ms >= self.snap.pomo_remaining_ms {
                let done = self.snap.pomo_phase;
                self.advance_pomo_phase(done == PomodoroPhase::Focus);
                self.snap.pomo_running = self.snap.pomo_cfg.auto_switch;
                ev.pomodoro_finished = Some(done);
            } else {
                self.snap.pomo_remaining_ms -= elapsed_ms;
            }
        }
        if self.snap.timer_running {
            if elapsed_ms >= self.snap.timer_remaining_ms {
                self.snap.timer_running = false;
                self.snap.timer_remaining_ms = 0;
                ev.timer_finished = true;
            } else {
                self.snap.timer_remaining_ms -= elapsed_ms;
            }
        }
        if self.snap.sw_running {
            self.snap.sw_elapsed_ms = self.snap.sw_elapsed_ms.saturating_add(elapsed_ms);
        }
        ev
    }
}

/// Plays a gentle native Windows chime when Pomodoro or Timer finishes.
pub fn beep_done() {
    unsafe {
        let _ = MessageBeep(MB_OK);
    }
}

/// Formats remaining milliseconds as `MM:SS` (or `H:MM:SS` when >= 1 hour).
pub fn fmt_mmss(ms: u64) -> String {
    let total_secs = ms.div_ceil(1000);
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

/// Formats elapsed stopwatch milliseconds as `MM:SS` (or `H:MM:SS`).
pub fn fmt_stopwatch(ms: u64) -> String {
    let total_secs = ms / 1000;
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

/// Extracts unread WhatsApp notifications from Windows' live notification center.
pub fn whatsapp_from_notifications(items: &[NotifItem]) -> (usize, Vec<(String, String)>) {
    let mut msgs = Vec::new();
    for it in items {
        let app = it.app.to_ascii_lowercase();
        let aumid = it.aumid.to_ascii_lowercase();
        if app.contains("whatsapp") || aumid.contains("whatsapp") {
            let sender = if it.title.is_empty() { it.app.clone() } else { it.title.clone() };
            msgs.push((sender, it.body.clone()));
        }
    }
    let count = msgs.len();
    msgs.truncate(5);
    (count, msgs)
}

/// Loads ordered Todo items from `data\todos.json` (shared with the Island Todo tab).
pub fn load_todos() -> Vec<Todo> {
    let path = data_dir().join("todos.json");
    todo::ordered(&kept::load::<Vec<Todo>>(&path))
}

/// Toggles Todo at `idx` in `data\todos.json`, persists it, and returns the updated ordered list.
pub fn toggle_todo(idx: usize) -> Vec<Todo> {
    let path = data_dir().join("todos.json");
    let mut list = todo::ordered(&kept::load::<Vec<Todo>>(&path));
    if let Some(item) = list.get_mut(idx) {
        item.done = !item.done;
        list = todo::ordered(&list);
        let _ = kept::save(&path, &list);
    }
    list
}

/// Loads recent Markdown notes from the active Vault (falling back to legacy `data\notes.json`).
pub fn load_notes() -> Vec<Note> {
    let cfg = crate::vault::VaultConfig::load();
    let root = cfg.active_root();
    if root.is_dir() {
        let index = crate::vault::VaultIndex::scan(&root);
        let vault_notes: Vec<Note> = index
            .entries
            .into_iter()
            .filter(|e| e.kind == crate::vault::FileKind::Markdown)
            .take(20)
            .map(|e| {
                let text = if e.excerpt.is_empty() {
                    e.title
                } else {
                    format!("{}\n{}", e.title, e.excerpt)
                };
                Note { text, at_ms: e.modified_ms }
            })
            .collect();
        if !vault_notes.is_empty() {
            return vault_notes;
        }
    }
    let path = data_dir().join("notes.json");
    notes::tidied(&kept::load::<Vec<Note>>(&path))
}

/// Loads up to 6 upcoming events from iCal + Google Calendar OAuth.
pub fn load_upcoming_events() -> Vec<(Rgba, Event)> {
    feeds::upcoming(remind::now(), 6)
}

/// Short relative label for the next calendar event (`"Now"`, `"18m"`, `"2h"`, or `"14:30"`).
pub fn event_countdown_short(ev: &Event, now_min: i64) -> String {
    if ev.all_day {
        return tr("All day").to_string();
    }
    let diff = ev.start - now_min;
    if diff <= 0 {
        tr("Now").to_string()
    } else if diff < 60 {
        format!("{diff}m")
    } else if diff < 8 * 60 {
        format!("{}h", diff / 60)
    } else {
        let mins = ev.start.rem_euclid(DAY_MIN);
        format!("{:02}:{:02}", mins / 60, mins % 60)
    }
}

/// Formats an event start time as `"HH:MM"` or `"All day"`.
pub fn event_time_label(ev: &Event) -> String {
    if ev.all_day {
        return tr("All day").to_string();
    }
    let mins = ev.start.rem_euclid(DAY_MIN);
    format!("{:02}:{:02}", mins / 60, mins % 60)
}

/// Paints any of the 8 Productivity + 1 Gmail Smart Dock widgets inside `pill`.
pub fn paint_prod(p: &mut Painter, pill: RectF, id: WidgetId, data: &WidgetData, theme: &Theme, accent: Rgba, compact: bool) {
    match id {
        WidgetId::Pomodoro => paint_pomodoro(p, pill, data, theme, compact),
        WidgetId::Timer => paint_timer(p, pill, data, theme, accent, compact),
        WidgetId::Stopwatch => paint_stopwatch(p, pill, data, theme, accent, compact),
        WidgetId::Todos => paint_todos(p, pill, data, theme, accent, compact),
        WidgetId::Notes => paint_notes(p, pill, data, theme, accent, compact),
        WidgetId::WhatsApp => paint_whatsapp(p, pill, data, theme, compact),
        WidgetId::Currency => paint_currency(p, pill, data, theme, compact),
        WidgetId::Calendar => paint_calendar(p, pill, data, theme, accent, compact),
        WidgetId::Clipboard => paint_clipboard(p, pill, data, theme, accent, compact),
        WidgetId::Gmail => paint_gmail(p, pill, data, theme, compact),
        _ => {}
    }
}

fn paint_pomodoro(p: &mut Painter, pill: RectF, data: &WidgetData, theme: &Theme, compact: bool) {
    let phase_col = data.prod.pomo_phase.color();
    let col = if data.prod.pomo_running { phase_col } else { Rgba(phase_col.0, phase_col.1, phase_col.2, 0xAA) };
    let total = data.prod.pomo_phase_duration_ms().max(1) as f32;
    let frac = (1.0 - (data.prod.pomo_remaining_ms as f32 / total)).clamp(0.0, 1.0);
    if data.prod.pomo_running {
        super::slots::paint_pill_glow(p, pill, phase_col, 0x36);
    }
    if compact {
        p.icon('\u{E916}', pill, 13.0, col);
        return;
    }
    // Single crisp circular progress dial (no competing bottom sliver).
    let r = ((pill.h - 10.0) / 2.0).clamp(6.0, 9.0);
    let (cx, cy) = (pill.x + 6.5 + r, pill.y + pill.h / 2.0);
    p.arc(cx, cy, r, 0.0, 360.0, 2.2, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x24));
    if frac > 0.01 {
        p.arc(cx, cy, r, 0.0, 360.0 * frac, 2.4, col);
    }
    p.circle(cx, cy, if data.prod.pomo_running { 2.2 } else { 1.6 }, col);

    let label = fmt_mmss(data.prod.pomo_remaining_ms);
    let st = TextStyle {
        size: 11.5,
        weight: 700,
        color: if data.prod.pomo_running { theme.text } else { theme.subtext },
        align: Align::Center,
        mono: true,
        ..TextStyle::default()
    };
    let tx = cx + r + 4.0;
    p.text(&label, RectF { x: tx, w: (pill.x + pill.w - tx - 4.0).max(20.0), ..pill }, &st);
}

fn paint_timer(p: &mut Painter, pill: RectF, data: &WidgetData, theme: &Theme, accent: Rgba, compact: bool) {
    let active = data.prod.timer_remaining_ms > 0;
    let col = if data.prod.timer_running { accent } else { theme.subtext };
    if data.prod.timer_running {
        super::slots::paint_pill_glow(p, pill, accent, 0x34);
    }
    if compact {
        p.icon('\u{E917}', pill, 13.0, col);
        return;
    }
    let frac = if active && data.prod.timer_total_ms > 0 {
        (1.0 - (data.prod.timer_remaining_ms as f32 / data.prod.timer_total_ms as f32)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let r = ((pill.h - 10.0) / 2.0).clamp(6.0, 9.0);
    let (cx, cy) = (pill.x + 6.5 + r, pill.y + pill.h / 2.0);
    p.arc(cx, cy, r, 0.0, 360.0, 2.2, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x24));
    if frac > 0.01 {
        p.arc(cx, cy, r, 0.0, 360.0 * frac, 2.4, accent);
    }
    p.circle(cx, cy, 1.8, col);
    let label = if active { fmt_mmss(data.prod.timer_remaining_ms) } else { "00:00".to_string() };
    let st = TextStyle {
        size: 11.5,
        weight: if active { 700 } else { 500 },
        color: if data.prod.timer_running { theme.text } else { theme.subtext },
        align: Align::Center,
        mono: true,
        ..TextStyle::default()
    };
    let tx = cx + r + 4.0;
    p.text(&label, RectF { x: tx, w: (pill.x + pill.w - tx - 4.0).max(20.0), ..pill }, &st);
}

fn paint_stopwatch(p: &mut Painter, pill: RectF, data: &WidgetData, theme: &Theme, accent: Rgba, compact: bool) {
    let col = if data.prod.sw_running { accent } else { theme.subtext };
    if data.prod.sw_running {
        super::slots::paint_pill_glow(p, pill, accent, 0x34);
    }
    if compact {
        p.icon('\u{E823}', pill, 13.0, col);
        return;
    }
    let icon_r = RectF { x: pill.x + 5.5, w: 16.0, ..pill };
    p.circle(icon_r.x + 8.0, pill.y + pill.h / 2.0, 7.5, Rgba(col.0, col.1, col.2, if data.prod.sw_running { 0x26 } else { 0x14 }));
    p.icon('\u{E823}', icon_r, 11.5, col);
    let label = fmt_stopwatch(data.prod.sw_elapsed_ms);
    let st = TextStyle {
        size: 11.5,
        weight: if data.prod.sw_elapsed_ms > 0 { 700 } else { 500 },
        color: if data.prod.sw_running { theme.text } else { theme.subtext },
        align: Align::Center,
        mono: true,
        ..TextStyle::default()
    };
    p.text(&label, RectF { x: pill.x + 23.0, w: (pill.w - 27.0).max(20.0), ..pill }, &st);
}

fn paint_todos(p: &mut Painter, pill: RectF, data: &WidgetData, _theme: &Theme, accent: Rgba, compact: bool) {
    let open = data.todos.iter().filter(|t| !t.done).count();
    let col = if open > 0 { accent } else { Rgba(0x52, 0xD1, 0x7A, 0xFF) };
    super::slots::paint_pill_glow(p, pill, col, 0x24);
    if compact {
        p.icon('\u{E73A}', pill, 13.0, col);
        return;
    }
    p.icon('\u{E73A}', RectF { x: pill.x + 5.5, w: 15.0, ..pill }, 12.0, col);
    let label = if open > 0 { format!("{open}") } else { "✓".into() };
    super::slots::paint_fitted_badge(p, pill.x + pill.w - 4.5, pill.y + pill.h / 2.0, 15.0, (pill.w - 25.0).max(18.0), col, &label);
}

fn paint_notes(p: &mut Painter, pill: RectF, data: &WidgetData, theme: &Theme, accent: Rgba, compact: bool) {
    let n = data.notes.len();
    let col = if n > 0 { accent } else { theme.subtext };
    if n > 0 {
        super::slots::paint_pill_glow(p, pill, accent, 0x22);
    }
    if compact {
        p.icon('\u{E70B}', pill, 13.0, col);
        return;
    }
    p.icon('\u{E70B}', RectF { x: pill.x + 6.0, w: 15.0, ..pill }, 12.0, col);
    let label = format!("{n}");
    let st = TextStyle { size: 11.5, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
    p.text(&label, RectF { x: pill.x + 22.0, w: (pill.w - 26.0).max(14.0), ..pill }, &st);
}

fn paint_whatsapp(p: &mut Painter, pill: RectF, data: &WidgetData, theme: &Theme, compact: bool) {
    let green = Rgba(0x25, 0xD3, 0x66, 0xFF);
    let col = if data.whatsapp_unread > 0 { green } else { theme.subtext };
    if data.whatsapp_unread > 0 {
        super::slots::paint_pill_glow(p, pill, green, 0x38);
    }
    if compact || data.whatsapp_unread == 0 {
        p.icon('\u{E8BD}', pill, 13.0, col);
        return;
    }
    p.icon('\u{E8BD}', RectF { x: pill.x + 5.0, w: 15.0, ..pill }, 12.5, green);
    let badge = if data.whatsapp_unread > 99 { "99+".into() } else { data.whatsapp_unread.to_string() };
    super::slots::paint_fitted_badge(p, pill.x + pill.w - 4.5, pill.y + pill.h / 2.0, 15.0, (pill.w - 25.0).max(18.0), green, &badge);
}

fn paint_currency(p: &mut Painter, pill: RectF, data: &WidgetData, theme: &Theme, compact: bool) {
    let green = Rgba(0x52, 0xD1, 0x7A, 0xFF);
    super::slots::paint_pill_glow(p, pill, green, 0x24);
    if compact {
        let st = TextStyle { size: 12.0, weight: 700, color: green, align: Align::Center, ..TextStyle::default() };
        p.text("$", pill, &st);
        return;
    }
    let tag = RectF { x: pill.x + 5.0, y: pill.y + (pill.h - 14.0) / 2.0, w: 23.0, h: 14.0 };
    p.round_rect(tag, 4.0, Rgba(green.0, green.1, green.2, 0x26));
    let st_tag = TextStyle { size: 7.8, weight: 700, color: green, align: Align::Center, mono: true, ..TextStyle::default() };
    p.text("USD", tag, &st_tag);
    let val = match &data.currency {
        Some(r) => format!("{:.2}", r.usd_brl),
        None => "--".into(),
    };
    let st_v = TextStyle { size: 11.2, weight: 700, color: theme.text, align: Align::Right, mono: true, ..TextStyle::default() };
    p.text(&val, RectF { x: pill.x + 29.0, w: (pill.w - 34.0).max(20.0), ..pill }, &st_v);
}

fn paint_calendar(p: &mut Painter, pill: RectF, data: &WidgetData, theme: &Theme, accent: Rgba, compact: bool) {
    if compact {
        p.icon('\u{E787}', pill, 13.0, accent);
        return;
    }
    let now = remind::now();
    match data.upcoming_events.first() {
        Some((col, ev)) => {
            super::slots::paint_pill_glow(p, pill, *col, 0x2E);
            let dot = RectF { x: pill.x + 6.5, y: pill.y + (pill.h - 16.0) / 2.0, w: 3.2, h: 16.0 };
            p.round_rect(dot, 1.6, *col);
            let when = event_countdown_short(ev, now);
            let st_w = TextStyle { size: 10.0, weight: 700, color: *col, align: Align::Left, mono: true, ..TextStyle::default() };
            let st_t = TextStyle { size: 10.5, weight: 600, color: theme.text, align: Align::Left, ellipsis: true, ..TextStyle::default() };
            p.text(&when, RectF { x: pill.x + 13.5, y: pill.y + 2.0, w: (pill.w - 19.0).max(20.0), h: pill.h * 0.44 }, &st_w);
            p.text(&ev.title, RectF { x: pill.x + 13.5, y: pill.y + pill.h * 0.44, w: (pill.w - 19.0).max(20.0), h: pill.h * 0.50 }, &st_t);
        }
        None => {
            p.icon('\u{E787}', RectF { x: pill.x + 6.0, w: 15.0, ..pill }, 12.0, theme.subtext);
            let st = TextStyle { size: 10.5, weight: 500, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
            p.text(tr("Free"), RectF { x: pill.x + 22.0, w: (pill.w - 26.0).max(20.0), ..pill }, &st);
        }
    }
}

fn paint_clipboard(p: &mut Painter, pill: RectF, data: &WidgetData, theme: &Theme, accent: Rgba, compact: bool) {
    let total = data.recent_clips.len() + data.snippets.len();
    let col = if total > 0 { accent } else { theme.subtext };
    if total > 0 {
        super::slots::paint_pill_glow(p, pill, accent, 0x22);
    }
    if compact {
        p.icon('\u{F0E3}', pill, 13.0, col);
        return;
    }
    p.icon('\u{F0E3}', RectF { x: pill.x + 5.5, w: 15.0, ..pill }, 12.0, col);
    let badge = if total > 99 { "99+".into() } else { total.to_string() };
    super::slots::paint_fitted_badge(p, pill.x + pill.w - 4.5, pill.y + pill.h / 2.0, 15.0, (pill.w - 25.0).max(18.0), col, &badge);
}

fn paint_gmail(p: &mut Painter, pill: RectF, data: &WidgetData, theme: &Theme, compact: bool) {
    let red = Rgba(0xEA, 0x43, 0x35, 0xFF);
    let col = if data.gmail.unread > 0 { red } else { theme.subtext };
    if data.gmail.unread > 0 {
        super::slots::paint_pill_glow(p, pill, red, 0x36);
    }
    if compact || data.gmail.unread == 0 {
        p.icon('\u{E715}', pill, 13.0, col);
        return;
    }
    p.icon('\u{E715}', RectF { x: pill.x + 5.0, w: 15.0, ..pill }, 12.5, red);
    let badge = if data.gmail.unread > 99 { "99+".into() } else { data.gmail.unread.to_string() };
    super::slots::paint_fitted_badge(p, pill.x + pill.w - 4.5, pill.y + pill.h / 2.0, 15.0, (pill.w - 25.0).max(18.0), red, &badge);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pomodoro_auto_switches_and_supports_custom_durations() {
        let mut c = ProdClocks::default();
        assert!(!c.any_running());
        assert!(c.snapshot().pomo_cfg.auto_switch);

        // Apply custom 30/10/20 preset and fine-tune focus to 35m.
        c.pomo_set_preset(30, 10, 20);
        assert_eq!(c.snapshot().pomo_remaining_ms, 30 * 60 * 1000);
        c.pomo_adjust_phase(PomodoroPhase::Focus, 5);
        assert_eq!(c.snapshot().pomo_cfg.focus_min, 35);
        assert_eq!(c.snapshot().pomo_remaining_ms, 35 * 60 * 1000);

        c.pomo_toggle();
        assert!(c.any_running());
        let focus_ms = 35 * 60 * 1000;
        let short_ms = 10 * 60 * 1000;

        // Finish 3 focus sessions: each automatically transitions into ShortBreak AND keeps running!
        for expected_completed in 1..=3 {
            let ev = c.tick(focus_ms);
            assert_eq!(ev.pomodoro_finished, Some(PomodoroPhase::Focus));
            assert_eq!(c.snapshot().pomo_completed, expected_completed);
            assert_eq!(c.snapshot().pomo_phase, PomodoroPhase::ShortBreak);
            assert!(c.snapshot().pomo_running, "auto_switch should keep running into ShortBreak");
            assert_eq!(c.snapshot().pomo_remaining_ms, short_ms);

            // Finishing ShortBreak automatically transitions back into Focus AND keeps running!
            let ev_b = c.tick(short_ms);
            assert_eq!(ev_b.pomodoro_finished, Some(PomodoroPhase::ShortBreak));
            assert_eq!(c.snapshot().pomo_phase, PomodoroPhase::Focus);
            assert!(c.snapshot().pomo_running, "auto_switch should keep running back into Focus");
        }
        // 4th focus session -> LongBreak (20m) and keeps running.
        let ev = c.tick(focus_ms);
        assert_eq!(ev.pomodoro_finished, Some(PomodoroPhase::Focus));
        assert_eq!(c.snapshot().pomo_completed, 4);
        assert_eq!(c.snapshot().pomo_phase, PomodoroPhase::LongBreak);
        assert_eq!(c.snapshot().pomo_remaining_ms, 20 * 60 * 1000);
        assert!(c.snapshot().pomo_running);

        // Turning auto_switch OFF pauses at phase boundary.
        c.pomo_toggle_auto();
        assert!(!c.snapshot().pomo_cfg.auto_switch);
        let ev_l = c.tick(20 * 60 * 1000);
        assert_eq!(ev_l.pomodoro_finished, Some(PomodoroPhase::LongBreak));
        assert_eq!(c.snapshot().pomo_phase, PomodoroPhase::Focus);
        assert!(!c.snapshot().pomo_running);
    }

    #[test]
    fn timer_and_stopwatch_tick_and_lap_cleanly() {
        let mut c = ProdClocks::default();
        c.timer_start_mins(1);
        c.sw_toggle();
        let ev = c.tick(30_000);
        assert!(!ev.timer_finished);
        assert_eq!(fmt_mmss(c.snapshot().timer_remaining_ms), "00:30");
        c.sw_lap();
        assert_eq!(c.snapshot().sw_laps, vec![30_000]);
        let ev2 = c.tick(30_000);
        assert!(ev2.timer_finished);
        assert!(!c.snapshot().timer_running);
        assert_eq!(fmt_stopwatch(c.snapshot().sw_elapsed_ms), "01:00");
    }

    #[test]
    fn whatsapp_filters_only_whatsapp_notifications() {
        let items = vec![
            NotifItem { id: 1, aumid: "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".into(), app: "WhatsApp".into(), title: "Ana".into(), body: "Oi!".into(), at_ms: 1 },
            NotifItem { id: 2, aumid: "Discord".into(), app: "Discord".into(), title: "Bob".into(), body: "Hi".into(), at_ms: 2 },
        ];
        let (count, msgs) = whatsapp_from_notifications(&items);
        assert_eq!(count, 1);
        assert_eq!(msgs[0], ("Ana".into(), "Oi!".into()));
    }
}
