//! The Widgets tab: three tiles side by side.

use std::f32::consts::TAU;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION;

use super::drives::{self, Drive, LINE_H};
use super::sky::{self, Sky};
use super::timer::{self, State, Timer, left_text, now_ms};
use super::weather::{self, DAYS, DayAhead, Report, Trouble, degrees, degrees_unit};
use crate::config::{Rgba, TempUnit, Theme};
use crate::events::AppEvent;
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::popups::PopupKind;
use crate::settings::edit::{save_key, toml_string};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

const GAP: f32 = 8.0;
/// The tab's width, as asked in #55: half for the weather, about a third for
/// the drives, and the rest for the timer's compact list.
const WEATHER_SHARE: f32 = 0.50;
const DRIVES_SHARE: f32 = 0.31;
/// Never narrower than this, so its list and ring still fit.
const TIMER_MIN_W: f32 = 96.0;
/// The timer's name above its list of minutes.
const TIMER_HEAD: f32 = 28.0;
/// A minute button is never shorter than this to click; a short island
/// gets them two by two instead of in a list.
const MINUTE_MIN_H: f32 = 22.0;
const MINUTE_GAP: f32 = 4.0;
/// The pause and stop buttons under the ring, and their distance from its middle.
const TIMER_BUTTON: f32 = 32.0;
const BUTTON_SPREAD: f32 = 19.0;
const PAD: f32 = 14.0;
const RADIUS: f32 = 16.0;
const TILE_ALPHA: u8 = 0x12;
const BUTTON_ALPHA: u8 = 0x1C;
/// A drive's card: its corners, and the room beside its words.
const CARD_RADIUS: f32 = 9.0;
const CARD_SIDE: f32 = 10.0;
const CARD_SIDE_NARROW: f32 = 4.0;
const DRIVES_HEAD: f32 = 22.0;
const TICK_MS: u32 = 1000;
const FRESH_MS: u64 = 30 * 60_000;
/// After a failure, opening the tab again tries once more.
const RETRY_MS: u64 = 20_000;
/// The countdown ring at most; a narrow tile gets a smaller one.
const RING: f32 = 104.0;
const RING_W: f32 = 6.0;
const MINUTES: [u32; 4] = [5, 15, 25, 60];

const GLYPH_EDIT: char = '\u{E70F}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_PLAY: char = '\u{E768}';
const GLYPH_STOP: char = '\u{E711}';
const GLYPH_DONE: char = '\u{E73E}';

#[derive(Clone, Debug, PartialEq)]
pub enum WidgetAction {
    /// Type (another) place for the weather.
    EditPlace,
    SwitchUnit,
    Start(u32),
    PauseOrGoOn,
    Stop,
    /// Show this drive in File Explorer.
    OpenDrive(char),
}

#[derive(Default)]
pub struct WidgetsPanel {
    /// The place from the settings, as typed.
    place: String,
    units: TempUnit,
    field: Field,
    editing: bool,
    report: Option<Report>,
    trouble: Option<Trouble>,
    /// When the weather was last asked for, and whether an answer is due.
    asked: Option<u64>,
    waiting: bool,
    drives: Vec<Drive>,
    timer: Timer,
    popups: Vec<PopupKind>,
}


fn style(size: f32, weight: u16, color: Rgba) -> TextStyle {
    TextStyle { size, weight, color, ..TextStyle::default() }
}

fn button(p: &mut Painter, r: RectF, a: WidgetAction, hits: &mut Vec<HitRegion>) {
    let c = p.theme.text.with_alpha(BUTTON_ALPHA);
    p.round_rect(r, r.h.min(r.w) / 2.0, c);
    hits.push(HitRegion { rect: r, action: Action::Widget(a), drag: false });
}

/// Points round a circle from the top, clockwise, for `part` (0..=1) of it.
fn arc(cx: f32, cy: f32, r: f32, part: f32) -> Vec<Vector2> {
    const STEPS: f32 = 96.0;
    let n = (STEPS * part.clamp(0.0, 1.0)).ceil().max(1.0) as usize;
    (0..=n)
        .map(|i| {
            let (sin, cos) = (TAU * part.clamp(0.0, 1.0) * i as f32 / n as f32).sin_cos();
            Vector2 { x: cx + r * sin, y: cy - r * cos }
        })
        .collect()
}

/// The weather, drives and timer side by side across `area` (#55).
fn columns(area: RectF) -> (RectF, RectF, RectF) {
    let room = area.w - 2.0 * GAP;
    let timer_w = (room * (1.0 - WEATHER_SHARE - DRIVES_SHARE)).max(TIMER_MIN_W);
    let drives_w = room * DRIVES_SHARE;
    let weather = RectF { w: room - drives_w - timer_w, ..area };
    let drives = RectF { x: weather.x + weather.w + GAP, w: drives_w, ..area };
    let timer = RectF { x: drives.x + drives_w + GAP, w: timer_w, ..area };
    (weather, drives, timer)
}

/// One column of minutes when each is tall enough to click, else two.
fn minute_columns(inner: RectF) -> usize {
    let n = MINUTES.len() as f32;
    let one = (inner.h - TIMER_HEAD - (n - 1.0) * MINUTE_GAP) / n;
    if one >= MINUTE_MIN_H { 1 } else { 2 }
}

/// The timer's minutes below its name: a list, or two by two on a short island.
fn minute_rows(inner: RectF) -> Vec<RectF> {
    let cols = minute_columns(inner);
    let rows = MINUTES.len().div_ceil(cols) as f32;
    let top = inner.y + TIMER_HEAD;
    let w = (inner.w - (cols - 1) as f32 * MINUTE_GAP) / cols as f32;
    let h = ((inner.h - TIMER_HEAD - (rows - 1.0) * MINUTE_GAP) / rows).max(0.0);
    (0..MINUTES.len())
        .map(|i| RectF { x: inner.x + (i % cols) as f32 * (w + MINUTE_GAP), y: top + (i / cols) as f32 * (h + MINUTE_GAP), w, h })
        .collect()
}

/// The countdown ring: as big as it may be, with room below for its buttons.
fn ring_size(inner: RectF) -> f32 {
    RING.min(inner.w).min(inner.h - TIMER_BUTTON - GAP).max(0.0)
}

/// Whether to ask for the weather again on opening the tab.
fn stale(asked: Option<u64>, failed: bool, now: u64) -> bool {
    let keep = if failed { RETRY_MS } else { FRESH_MS };
    asked.is_none_or(|t| now.saturating_sub(t) >= keep)
}

impl WidgetsPanel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Follows the settings; another place makes the old report worthless.
    fn follow(&mut self, ctx: &Ctx) {
        let w = &ctx.cfg.widgets;
        self.units = w.units;
        if self.place != w.place.trim() {
            self.place = w.place.trim().to_string();
            self.report = None;
            self.trouble = None;
            self.asked = None;
        }
    }

    fn ask(&mut self, ctx: &Ctx) {
        if self.place.is_empty() || !stale(self.asked, self.trouble.is_some(), now_ms()) {
            return;
        }
        self.asked = Some(now_ms());
        self.waiting = true;
        weather::fetch(self.place.clone(), ctx.tx.clone());
    }

    fn stop_editing(&mut self) {
        self.editing = false;
        self.field.release();
    }

    fn draw_weather(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.panel_card(r);
        let inner = r.inset(PAD);
        match &self.report {
            Some(w) if !self.editing => self.draw_report(p, inner, w, &theme, hits),
            _ => self.draw_ask(p, inner, &theme, hits),
        }
    }

    fn draw_report(&self, p: &mut Painter, r: RectF, w: &Report, theme: &Theme, hits: &mut Vec<HitRegion>) {
        let head = RectF { h: 18.0, w: r.w - 22.0, ..r };
        p.text(&w.place, head, &style(12.5, 600, theme.text));
        let edit = RectF { x: r.x + r.w - 20.0, y: r.y - 2.0, w: 22.0, h: 22.0 };
        p.icon(GLYPH_EDIT, edit, 11.0, theme.subtext);
        hits.push(HitRegion { rect: edit, action: Action::Widget(WidgetAction::EditPlace), drag: false });

        let f = weather::fahrenheit(self.units, &w.country);
        let temp = RectF { y: r.y + 19.0, w: r.w - 62.0, h: 50.0, ..r };
        let deg = degrees_unit(w.now, f);
        if p.style().style == crate::config::VisualStyle::Hardware {
            crate::ui::dotmatrix::draw(p, &deg, temp, 26.0, theme.text, Align::Left);
        } else {
            p.text(&deg, temp, &style(38.0, 600, theme.text));
        }
        hits.push(HitRegion { rect: temp, action: Action::Widget(WidgetAction::SwitchUnit), drag: false });
        sky::draw(p, RectF { x: r.x + r.w - 58.0, y: r.y + 18.0, w: 58.0, h: 58.0 }, w.sky, w.is_day);
        let words = trf("{}, feels like {}", &[&tr(w.words), &degrees(w.feels, f)]);
        p.text(&words, RectF { y: r.y + 70.0, h: 16.0, ..r }, &style(11.5, 400, theme.text));
        let span = |d: &DayAhead| format!("{} – {}", degrees(d.low, f), degrees(d.high, f));
        if let Some(today) = w.days.first() {
            p.text(&trf("Today {} to {}", &[&degrees(today.low, f), &degrees(today.high, f)]), RectF { y: r.y + 86.0, h: 16.0, ..r }, &style(11.5, 400, theme.subtext));
        }

        let cw = r.w / DAYS as f32;
        let small = TextStyle { align: Align::Center, ..style(11.0, 600, theme.subtext) };
        for (i, d) in w.days.iter().skip(1).take(DAYS).enumerate() {
            let c = RectF { x: r.x + i as f32 * cw, y: r.y + 109.0, w: cw, h: r.h - 109.0 };
            p.text(&d.day.text("ddd"), RectF { h: 16.0, ..c }, &small);
            sky::draw(p, RectF { y: c.y + 18.0, h: 26.0, ..c }, d.sky, true);
            p.text(&span(d), RectF { y: c.y + 47.0, h: 16.0, ..c }, &TextStyle { color: theme.text, ..small });
        }
    }

    /// No weather yet: ask for a place, or say what is going on.
    fn draw_ask(&self, p: &mut Painter, r: RectF, theme: &Theme, hits: &mut Vec<HitRegion>) {
        sky::draw(p, RectF { y: r.y + 4.0, h: 56.0, ..r }, Sky::Partly, true);
        let mid = |size, weight, color| TextStyle { align: Align::Center, ..style(size, weight, color) };
        p.text(tr("Weather"), RectF { y: r.y + 66.0, h: 20.0, ..r }, &mid(14.0, 600, theme.text));
        let loading = self.waiting && !self.editing;
        let note = match self.trouble {
            _ if loading => tr("Looking outside…"),
            _ if self.editing => tr("Press Enter to save"),
            Some(Trouble::NoSuchPlace) => tr("No place by that name"),
            Some(Trouble::Offline) => tr("The weather service didn't answer"),
            None => tr("Type your town to see it here"),
        };
        p.text(note, RectF { y: r.y + 86.0, h: 18.0, ..r }, &mid(11.5, 400, theme.subtext));
        if loading {
            return;
        }
        let f = RectF { y: r.y + 120.0, h: 30.0, ..r };
        let spec = p.style();
        let fr = spec.control_radius.min(f.h / 2.0);
        if spec.style == crate::config::VisualStyle::Hardware || spec.style == crate::config::VisualStyle::Zen || spec.style == crate::config::VisualStyle::Spatial {
            p.round_rect(f, fr, spec.well_bg);
            p.round_rect_stroke(f, fr, 1.0, if self.field.active() { theme.accent } else { spec.inner_border });
        } else {
            p.round_rect(f, fr, theme.text.with_alpha(if self.field.active() { 0x2C } else { BUTTON_ALPHA }));
        }
        let hint = if self.place.is_empty() { tr("Town or city") } else { self.place.as_str() };
        self.field.draw(p, RectF { x: f.x + 14.0, w: f.w - 28.0, ..f }, hint, 12.5);
        hits.push(HitRegion { rect: f, action: Action::Widget(WidgetAction::EditPlace), drag: false });
    }

    fn draw_drives(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let spec = p.style();
        p.panel_card(r);
        let inner = r.inset(PAD);
        let head = RectF { h: 18.0, ..inner };
        let right = TextStyle { align: Align::Right, ..style(11.0, 400, theme.subtext) };
        p.text(tr("Drives"), head, &style(12.5, 600, theme.text));
        let inner = RectF { y: inner.y + DRIVES_HEAD, h: inner.h - DRIVES_HEAD, ..inner };
        let cells = drives::cells(self.drives.len(), inner);
        let left_out = self.drives.len() - cells.len();
        if left_out > 0 {
            p.text(&trf("+{} more", &[&left_out]), head, &right);
        }
        for (d, cell) in self.drives.iter().zip(&cells) {
            let wide = cell.w == inner.w;
            let card = drives::card(*cell);
            let cr = spec.card_radius.min(CARD_RADIUS);
            if spec.style == crate::config::VisualStyle::Hardware || spec.style == crate::config::VisualStyle::Zen {
                p.round_rect(card, cr, spec.well_bg);
                p.round_rect_stroke(card, cr, 0.9, spec.inner_border);
            } else {
                p.round_rect(card, cr, theme.text.with_alpha(BUTTON_ALPHA));
            }
            hits.push(HitRegion { rect: card, action: Action::Widget(WidgetAction::OpenDrive(d.letter)), drag: false });
            let side = if wide { CARD_SIDE } else { CARD_SIDE_NARROW };
            let name = if wide { trf("Drive {}", &[&d.letter]) } else { d.letter.to_string() };
            let free = if wide { trf("{} free", &[&d.free]) } else { d.free.clone() };
            let name_st = style(11.5, 400, theme.text);
            let name_w = p.text_width(&name, &name_st);
            let free_w = p.text_width(&free, &right);
            match drive_card_layout(card, side, name_w, free_w) {
                DriveCardLayout::OneLine { name: nr, free: fr, bar } => {
                    p.text(&name, nr, &name_st);
                    p.text(&free, fr, &right);
                    p.progress(bar, d.value, theme.accent);
                }
                DriveCardLayout::TwoLines { name: nr, free: fr, bar, compact } => {
                    let top_st = style(if compact { 11.0 } else { 11.5 }, 600, theme.text);
                    let sub_st = style(if compact { 10.0 } else { 10.5 }, 400, theme.subtext);
                    p.text(&name, nr, &top_st);
                    p.text(&free, fr, &sub_st);
                    p.progress(bar, d.value, theme.accent);
                }
                DriveCardLayout::CompactSplit { name: nr, free: fr, bar } => {
                    let short_name = format!("{}:", d.letter);
                    p.text(&short_name, nr, &style(11.0, 600, theme.text));
                    p.text(&d.free, fr, &TextStyle { align: Align::Right, ..style(10.5, 400, theme.subtext) });
                    p.progress(bar, d.value, theme.accent);
                }
            }
        }
    }

    fn draw_timer(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        if self.timer.state == State::Idle {
            return self.draw_minutes(p, r, hits);
        }
        let theme = p.theme.clone();
        p.panel_card(r);
        let inner = r.inset(PAD);
        let mid = |size, weight, color| TextStyle { align: Align::Center, ..style(size, weight, color) };
        let now = now_ms();
        let done = self.timer.state == State::Done;
        let ring = ring_size(inner);
        let (cx, cy) = (inner.x + inner.w / 2.0, inner.y + ring / 2.0 + 2.0);
        let radius = (ring - RING_W) / 2.0;
        p.stroke(&arc(cx, cy, radius, 1.0), RING_W, theme.accent.with_alpha(if done { 0xFF } else { 0x30 }));
        if !done && self.timer.fraction(now) > 0.0 {
            p.stroke(&arc(cx, cy, radius, self.timer.fraction(now)), RING_W, theme.accent);
        }
        let face = RectF { x: cx - ring / 2.0, y: cy - 16.0, w: ring, h: 32.0 };
        // A smaller ring takes smaller numbers.
        let k = ring / RING;
        if done {
            p.text(tr("Time's up"), face, &mid(14.0 * k.max(0.85), 600, theme.text));
        } else {
            let left = self.timer.left(now).unwrap_or(0);
            let size = if left > 3_600_000 { 16.0 } else { 20.0 } * k.max(0.75);
            p.text(&left_text(left), face, &TextStyle { mono: true, ..mid(size, 600, theme.text) });
        }
        let y = inner.y + inner.h - TIMER_BUTTON;
        let b = |x: f32| RectF { x: x - TIMER_BUTTON / 2.0, y, w: TIMER_BUTTON, h: TIMER_BUTTON };
        if done {
            button(p, b(cx), WidgetAction::Stop, hits);
            p.icon(GLYPH_DONE, b(cx), 13.0, theme.text);
        } else {
            let running = matches!(self.timer.state, State::Running { .. });
            button(p, b(cx - BUTTON_SPREAD), WidgetAction::PauseOrGoOn, hits);
            p.icon(if running { GLYPH_PAUSE } else { GLYPH_PLAY }, b(cx - BUTTON_SPREAD), 13.0, theme.text);
            button(p, b(cx + BUTTON_SPREAD), WidgetAction::Stop, hits);
            p.icon(GLYPH_STOP, b(cx + BUTTON_SPREAD), 12.0, theme.text);
        }
    }

    /// No timer running: its name, and the minutes to start one, in a list.
    fn draw_minutes(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let upper = p.style().uppercase_labels;
        p.panel_card(r);
        let inner = r.inset(PAD);
        let mid = |size, weight, color| TextStyle { align: Align::Center, ..style(size, weight, color) };
        let title = if upper { tr("Timer").to_uppercase() } else { tr("Timer").to_string() };
        p.text(&title, RectF { h: 18.0, ..inner }, &mid(13.0, 600, theme.text));
        let list = minute_columns(inner) == 1;
        for (m, b) in MINUTES.into_iter().zip(minute_rows(inner)) {
            p.panel_button(b, false);
            let unit = if upper { tr("min").to_uppercase() } else { tr("min").to_string() };
            if list {
                p.text(&format!("{m} {unit}"), b, &mid(13.0, 600, theme.text));
            } else {
                // Too narrow for "5 min" on one line: the number over the word.
                p.text(&m.to_string(), RectF { y: b.y + b.h / 2.0 - 17.0, h: 20.0, ..b }, &mid(15.0, 600, theme.text));
                p.text(&unit, RectF { y: b.y + b.h / 2.0 + 2.0, h: 14.0, ..b }, &mid(10.0, 400, theme.subtext));
            }
            hits.push(HitRegion { rect: b, action: Action::Widget(WidgetAction::Start(m)), drag: false });
        }
    }

    /// Renders the real `WidgetsPanel` (Clima, Unidades C/D/G, Temporizador 5/15/25/60 min)
    /// for the Design Lab and offscreen WIC PNG exporter.
    #[cfg(feature = "design_lab")]
    pub fn paint_preview(p: &mut Painter, area: RectF, weather_loaded: bool) {
        use crate::calendar::dates::Day;
        let today = Day::today();
        let report = weather_loaded.then(|| Report {
            place: "São Paulo".into(),
            country: "BR".into(),
            now: 24.0,
            feels: 25.0,
            sky: Sky::Partly,
            words: "Partly cloudy",
            is_day: true,
            humidity: Some(62),
            wind_kmh: Some(12.0),
            sunrise: Some("05:24".into()),
            sunset: Some("18:52".into()),
            hourly: Vec::new(),
            days: vec![
                DayAhead { day: today, sky: Sky::Partly, high: 27.0, low: 18.0 },
                DayAhead { day: Day::from_number(today.number() + 1), sky: Sky::Clear, high: 28.0, low: 19.0 },
                DayAhead { day: Day::from_number(today.number() + 2), sky: Sky::Partly, high: 25.0, low: 17.0 },
                DayAhead { day: Day::from_number(today.number() + 3), sky: Sky::Rain, high: 22.0, low: 16.0 },
            ],
        });
        let mut panel = WidgetsPanel {
            place: String::new(),
            units: TempUnit::Celsius,
            field: Field::default(),
            editing: false,
            report,
            trouble: None,
            asked: None,
            waiting: false,
            drives: vec![
                Drive { letter: 'C', free: "267 GB".into(), value: 0.45 },
                Drive { letter: 'D', free: "251 GB".into(), value: 0.72 },
                Drive { letter: 'G', free: "601 GB".into(), value: 0.36 },
            ],
            timer: Timer::default(),
            popups: Vec::new(),
        };
        let mut hits = Vec::new();
        panel.draw(p, area, &mut hits);
    }

    fn save_place(&mut self, place: String, ctx: &Ctx) {
        match save_key("widgets", "place", &toml_string(&place)) {
            Ok(_) => {
                self.place = place;
                self.report = None;
                self.trouble = None;
                self.asked = None;
                self.ask(ctx);
            }
            Err(e) => log::debug(&e),
        }
    }
}

impl Panel for WidgetsPanel {
    fn id(&self) -> PanelId {
        PanelId::Widgets
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.follow(ctx);
        self.ask(ctx);
        self.drives = drives::read();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.stop_editing();
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let (weather, drives, timer) = columns(area);
        self.draw_weather(p, weather, hits);
        self.draw_drives(p, drives, hits);
        self.draw_timer(p, timer, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Widget(a) = a else { return false };
        match a {
            WidgetAction::EditPlace => {
                if !self.editing {
                    self.editing = true;
                    self.field.text.clear();
                }
                self.field.focus(ctx.hwnd);
            }
            WidgetAction::SwitchUnit => {
                let country = self.report.as_ref().map_or("", |r| r.country.as_str());
                let to = if weather::fahrenheit(self.units, country) { TempUnit::Celsius } else { TempUnit::Fahrenheit };
                match save_key("widgets", "units", &toml_string(to.name())) {
                    Ok(_) => self.units = to,
                    Err(e) => log::debug(&e),
                }
            }
            WidgetAction::Start(m) => {
                self.timer = self.timer.start(*m, now_ms());
                timer::wait(self.timer, ctx.tx.clone());
            }
            WidgetAction::PauseOrGoOn => {
                self.timer = self.timer.pause_or_go_on(now_ms());
                timer::wait(self.timer, ctx.tx.clone());
            }
            WidgetAction::Stop => self.timer = self.timer.stop(),
            WidgetAction::OpenDrive(letter) => {
                crate::controls::system::open(&drives::root(*letter));
                ctx.tx.send(AppEvent::CloseIsland);
            }
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, _ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::Weather { place, answer } if *place == self.place => {
                self.waiting = false;
                match answer {
                    Ok(r) => {
                        self.report = Some(r.clone());
                        self.trouble = None;
                    }
                    Err(t) => self.trouble = Some(*t),
                }
                true
            }
            AppEvent::TimerEnded(run) => {
                let Some(t) = self.timer.ended(*run) else { return false };
                self.timer = t;
                self.popups.push(PopupKind::Timer { minutes: t.minutes });
                unsafe {
                    let _ = MessageBeep(MB_ICONINFORMATION);
                }
                true
            }
            _ => false,
        }
    }

    fn tick_ms(&self) -> Option<u32> {
        Some(TICK_MS)
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if !self.field.active() {
            return false;
        }
        match c {
            '\r' => {
                let text = self.field.text.trim().to_string();
                self.stop_editing();
                if !text.is_empty() {
                    self.save_place(text, ctx);
                }
            }
            '\u{1b}' => self.stop_editing(),
            c => self.field.type_char(c),
        }
        true
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }

    fn countdown(&self) -> Option<String> {
        matches!(self.timer.state, State::Running { .. }).then(|| left_text(self.timer.left(now_ms()).unwrap_or(0)))
    }
}

/// How a drive's label, free space, and bar are arranged inside its card so
/// text never collides even with longer translations (e.g. "Unidade C" + "180 GB livres").
#[derive(Clone, Copy, Debug, PartialEq)]
enum DriveCardLayout {
    OneLine { name: RectF, free: RectF, bar: RectF },
    TwoLines { name: RectF, free: RectF, bar: RectF, compact: bool },
    CompactSplit { name: RectF, free: RectF, bar: RectF },
}

fn drive_card_layout(card: RectF, side: f32, name_w: f32, free_w: f32) -> DriveCardLayout {
    const GAP_X: f32 = 6.0;
    let x = card.x + side;
    let w = (card.w - 2.0 * side).max(0.0);
    if name_w + GAP_X + free_w <= w {
        let top = card.y + (card.h - LINE_H) / 2.0;
        let nw = (name_w.ceil() + 2.0).min(w);
        let fx = (x + nw + (GAP_X - 2.0)).min(x + w);
        return DriveCardLayout::OneLine {
            name: RectF { x, y: top, w: nw, h: 16.0 },
            free: RectF { x: fx, y: top, w: (x + w - fx).max(0.0), h: 16.0 },
            bar: RectF { x, y: top + LINE_H - 6.0, w, h: 4.0 },
        };
    }
    if card.h >= 32.0 {
        let compact = card.h < 40.0;
        let (total_h, h1, gap1, h2, bar_y_off, bar_h) = if compact {
            (29.5, 12.5, 11.5, 11.5, 25.5, 3.5)
        } else {
            (35.0, 14.0, 14.5, 13.0, 31.0, 4.0)
        };
        let top = card.y + (card.h - total_h) / 2.0;
        return DriveCardLayout::TwoLines {
            name: RectF { x, y: top, w, h: h1 },
            free: RectF { x, y: top + gap1, w, h: h2 },
            bar: RectF { x, y: top + bar_y_off, w, h: bar_h },
            compact,
        };
    }
    let top = card.y + (card.h - LINE_H) / 2.0;
    let nw = (w * 0.34).clamp(16.0, 26.0).min(w);
    let fx = (x + nw + 2.0).min(x + w);
    DriveCardLayout::CompactSplit {
        name: RectF { x, y: top, w: nw, h: 16.0 },
        free: RectF { x: fx, y: top, w: (x + w - fx).max(0.0), h: 16.0 },
        bar: RectF { x, y: top + LINE_H - 6.0, w, h: 4.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_drive_labels_stack_onto_two_lines_and_never_overlap() {
        // Typical 2-drive card in a 130 DIP wide tile (~45 DIP tall).
        let card = RectF { x: 10.0, y: 20.0, w: 130.0, h: 45.0 };
        match drive_card_layout(card, CARD_SIDE, 66.0, 82.0) {
            DriveCardLayout::TwoLines { name, free, bar, compact } => {
                assert!(!compact);
                assert!(free.y >= name.y + name.h - 0.5, "second line sits below first");
                assert!(bar.y >= free.y + free.h, "bar sits below second line");
                assert!(bar.y + bar.h <= card.y + card.h, "bar stays inside card");
            }
            other => panic!("expected two lines, got {other:?}"),
        }
        // Short 6-drive card stays on a single non-overlapping split line.
        let short = RectF { x: 10.0, y: 20.0, w: 60.0, h: 26.0 };
        match drive_card_layout(short, CARD_SIDE_NARROW, 40.0, 42.0) {
            DriveCardLayout::CompactSplit { name, free, .. } => {
                assert!(free.x >= name.x + name.w, "split columns never collide");
            }
            other => panic!("expected compact split, got {other:?}"),
        }
        // Plenty of room stays on one clean non-overlapping line.
        let wide = RectF { x: 10.0, y: 20.0, w: 220.0, h: 45.0 };
        match drive_card_layout(wide, CARD_SIDE, 60.0, 70.0) {
            DriveCardLayout::OneLine { name, free, .. } => {
                assert!(free.x >= name.x + name.w, "single-line rects never collide");
            }
            other => panic!("expected one line, got {other:?}"),
        }
    }

    #[test]
    fn every_drive_shown_has_a_card_that_opens_it() {
        for n in [1usize, 4, 8] {
            let mut w = WidgetsPanel::new();
            w.drives = (0..n).map(|i| Drive { letter: char::from(b'C' + i as u8), free: "812 GB".into(), value: 0.5 }).collect();
            let mut hits = Vec::new();
            crate::ui::painter::shot::take(&format!("drives-{n}"), 528, 202, |p| w.draw(p, RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 }, &mut hits));
            let opens: Vec<char> = hits.iter().filter_map(|h| if let Action::Widget(WidgetAction::OpenDrive(c)) = h.action { Some(c) } else { None }).collect();
            assert_eq!(opens, w.drives.iter().map(|d| d.letter).collect::<Vec<_>>());
        }
    }

    #[test]
    fn the_widgets_share_the_tab_half_weather_a_third_drives_and_the_timer_the_rest() {
        // #55: weather ~50%, drives 30-35%, timers 15-20%.
        let area = RectF { x: 10.0, y: 0.0, w: 528.0, h: 200.0 };
        let (w, d, t) = super::columns(area);
        let share = |r: RectF| r.w / (area.w - 2.0 * super::GAP);
        assert!((share(w) - 0.50).abs() < 0.01, "weather {}", share(w));
        assert!((0.30..=0.35).contains(&share(d)), "drives {}", share(d));
        assert!((0.15..=0.20 + 0.001).contains(&share(t)), "timer {}", share(t));
        assert!((w.x - area.x).abs() < 0.01 && (d.x - (w.x + w.w + super::GAP)).abs() < 0.01 && (t.x - (d.x + d.w + super::GAP)).abs() < 0.01);
        assert!((t.x + t.w - (area.x + area.w)).abs() < 0.01, "fills the tab");
    }

    #[test]
    fn the_timer_keeps_room_for_its_list_on_a_narrow_island() {
        let (_, _, t) = super::columns(RectF { x: 0.0, y: 0.0, w: 420.0, h: 200.0 });
        assert!(t.w >= super::TIMER_MIN_W);
    }

    #[test]
    fn the_timer_minutes_are_a_compact_list_under_its_name() {
        let inner = RectF { x: 0.0, y: 0.0, w: 80.0, h: 180.0 };
        assert_eq!(super::minute_columns(inner), 1);
        let rows = super::minute_rows(inner);
        assert_eq!(rows.len(), super::MINUTES.len());
        assert!(rows.iter().all(|r| r.w == inner.w && r.y >= inner.y + super::TIMER_HEAD));
        assert!(rows.windows(2).all(|p| p[1].y > p[0].y + p[0].h - 0.01), "one under another");
        assert!(rows.last().map(|r| r.y + r.h <= inner.y + inner.h + 0.01).unwrap());
    }

    #[test]
    fn a_short_island_gets_the_minutes_two_by_two_big_enough_to_click() {
        // The shortest open island (200 DIP) leaves the timer about 110 DIP.
        let inner = RectF { x: 0.0, y: 0.0, w: 70.0, h: 110.0 };
        assert_eq!(super::minute_columns(inner), 2);
        let rows = super::minute_rows(inner);
        assert_eq!(rows.len(), super::MINUTES.len());
        assert!(rows.iter().all(|r| r.h >= super::MINUTE_MIN_H && r.w > 0.0), "{rows:?}");
        assert!(rows.iter().all(|r| r.y + r.h <= inner.y + inner.h + 0.01 && r.x + r.w <= inner.x + inner.w + 0.01));
        // Nothing goes below zero however little room there is.
        let tiny = RectF { h: 20.0, ..inner };
        assert!(super::minute_rows(tiny).iter().all(|r| r.h >= 0.0));
        assert!(super::ring_size(tiny) >= 0.0);
    }

    #[test]
    fn the_running_timer_ring_fits_its_narrower_tile() {
        let inner = RectF { x: 0.0, y: 0.0, w: 80.0, h: 180.0 };
        let ring = super::ring_size(inner);
        assert!(ring <= inner.w && ring <= super::RING);
        assert!(ring + super::TIMER_BUTTON + super::GAP <= inner.h, "room for its buttons");
    }

    #[test]
    fn weather_is_asked_again_after_half_an_hour_or_sooner_after_a_failure() {
        assert!(stale(None, false, 0));
        assert!(!stale(Some(0), false, FRESH_MS - 1));
        assert!(stale(Some(0), false, FRESH_MS));
        assert!(!stale(Some(0), true, RETRY_MS - 1));
        assert!(stale(Some(0), true, RETRY_MS));
    }

    #[test]
    fn the_ring_starts_at_the_top_and_ends_where_its_part_ends() {
        let near = |p: Vector2, x: f32, y: f32| (p.x - x).abs() < 0.01 && (p.y - y).abs() < 0.01;
        let quarter = arc(0.0, 0.0, 10.0, 0.25);
        assert!(near(quarter[0], 0.0, -10.0) && near(*quarter.last().unwrap(), 10.0, 0.0));
        assert!(near(*arc(0.0, 0.0, 10.0, 1.0).last().unwrap(), 0.0, -10.0));
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_widgets() {
        use super::super::sky::Sky;
        use super::super::weather::DayAhead;
        let day = |n: u8, sky, high, low| DayAhead { day: crate::calendar::dates::Day { year: 2026, month: 12, day: n }, sky, high, low };
        let days = vec![day(7, Sky::Partly, 9.0, 3.0), day(8, Sky::Clear, 11.0, 2.0), day(9, Sky::Rain, 8.0, 5.0), day(10, Sky::Cloudy, 7.0, 4.0), day(11, Sky::Snow, 1.0, -3.0)];
        let report = Report {
            place: "Lisbon".into(),
            country: "PT".into(),
            now: 8.0,
            feels: 6.0,
            sky: Sky::Partly,
            words: "Partly cloudy",
            is_day: true,
            humidity: Some(64),
            wind_kmh: Some(14.0),
            sunrise: Some("07:42".into()),
            sunset: Some("17:16".into()),
            hourly: Vec::new(),
            days,
        };
        let drive = |letter, free: &str, value| Drive { letter, free: free.into(), value };
        let mut w = WidgetsPanel { report: Some(report), place: "Lisbon".into(), ..WidgetsPanel::new() };
        w.drives = vec![drive('C', "182 GB", 0.62), drive('D', "640 GB", 0.34)];
        crate::ui::painter::shot::tab(PanelId::Widgets, |p, area, hits| w.draw(p, area, hits));
    }
}
