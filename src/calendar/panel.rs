//! The Calendar tab: the picked day and its reminders at the left, its month
//! at the right.

use std::time::{Duration, Instant};

use crate::i18n::{tr, trf};
use windows::Win32::Graphics::DirectWrite::{DWRITE_TEXT_METRICS, IDWriteTextLayout};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION;

use super::dates::{Day, Month, distance, week_start};
use super::feeds;
use super::ics::Event;
use super::remind::{self, Reminder, Reminders, when_text};
use super::words::{self, DAY_MIN, Why};
use crate::config::{Rgba, data_dir};
use crate::events::{AppEvent, EventSender};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId, StripIndicator};
use crate::popups::PopupKind;
use crate::taskbar::clock::{clock_text, time_of};
use crate::ui::field::Field;
use crate::ui::glide::Request;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

/// The day's column, and the space between it and the month (DIP).
const DAY_W: f32 = 196.0;
const GAP: f32 = 18.0;
const HEAD_H: f32 = 26.0;
const NAMES_H: f32 = 18.0;
const BUTTON: f32 = 26.0;
/// The mark on the closed island for one that was missed.
const MISSED: Rgba = Rgba(0xFF, 0xC4, 0x4D, 0xFF);
/// The round mark on today and on the picked day.
const MARK: f32 = 24.0;
const WHEEL_NOTCH: i32 = 120;
/// The months the wheel glides through, counted from year 0.
const FIRST_MONTH: i32 = 1990 * 12;
const LAST_MONTH: i32 = 2060 * 12 + 11;

fn month_number(m: Month) -> i32 {
    m.year * 12 + i32::from(m.month) - 1
}

fn month_from(n: i32) -> Month {
    Month { year: n.div_euclid(12), month: n.rem_euclid(12) as u8 + 1 }
}
/// How often the time is looked at.
const TICK_MS: u32 = 1000;

/// The day itself, a reminder's row and the box to write one in.
const DAY_H: f32 = 64.0;
const ROW_H: f32 = 25.0;
const WRITE_H: f32 = 30.0;
/// Kept free at the end of a reminder for its remove button, and of an event.
const REMOVE_W: f32 = 24.0;
const EVENT_SPARE: f32 = 2.0;
/// Four lines of a long one, and the line saying there are more.
const WORDS_MOST: f32 = 64.0;
const MORE_H: f32 = 15.0;

const GLYPH_BELL: char = '\u{EA8F}';
const GLYPH_DONE: char = '\u{E73E}';
const GLYPH_REMOVE: char = '\u{E711}';
const GLYPH_ADD: char = '\u{E710}';
const GLYPH_BACK: char = '\u{E76B}';
const GLYPH_ON: char = '\u{E76C}';
const GLYPH_SYNC: char = '\u{E72C}';

#[derive(Clone, Debug, PartialEq)]
pub enum CalAction {
    /// Months forward (or back).
    Move(i32),
    Pick(Day),
    Today,
    /// Manually sync Google Calendar & iCal feeds right from the Island.
    Sync,
    /// Open or focus the quick visual event composer.
    Write,
    /// Close the visual event composer without saving.
    CancelCompose,
    /// Jump composer date to today or tomorrow.
    QuickDay(i64),
    /// Toggle all-day event in composer.
    ToggleAllDay,
    /// Step composer time by `delta` minutes (e.g. -15 or +15).
    StepTime(i32),
    /// Set composer time directly (minutes since midnight, e.g. 14 * 60).
    SetTime(u16),
    /// Cycle event duration (30m -> 1h -> 2h).
    CycleDuration,
    /// Save the composed event immediately.
    SaveCompose,
    /// Toggle between saving to Google Calendar vs local reminder.
    ToggleGoogle,
    /// The one at this time, with these words.
    Remove(i64, String),
    /// Delete a synced Google Calendar event.
    DeleteGoogle(i64, String),
}

pub struct CalendarPanel {
    month: Month,
    picked: Day,
    week_starts: u8,
    /// Wheel movement not yet worth a month.
    wheel: i32,
    /// Where the months are scrolled to while they glide (a month number with
    /// a fraction), the height of one month as drawn, and what a click asks
    /// of the glide.
    month_pos: Option<f32>,
    grid_h: f32,
    request: Option<Request>,
    reminders: Reminders,
    field: Field,
    /// True while the visual quick-add composer is open in the left column.
    composing: bool,
    /// Selected event start time in minutes since midnight (0..1440, 15-min steps).
    pick_time_min: u16,
    /// Selected event duration in minutes (30, 60, or 120).
    duration_min: u16,
    /// All-day event flag in composer.
    all_day: bool,
    /// When Google Calendar is connected, create new entries directly on Google Calendar.
    save_to_google: bool,
    /// Rows of the day's reminders scrolled past, and whether the wheel is
    /// over them.
    first: usize,
    over_day: bool,
    over_time: bool,
    /// The day's column and time pill as drawn last.
    day_area: RectF,
    time_area: RectF,
    /// Brief accent highlight on the manual Sync button right after a press.
    sync_flash_until: Option<Instant>,
    popups: Vec<PopupKind>,
}

/// Picks a smart default time for `day`: next whole hour if today, else 09:00.
fn default_time_for_day(day: Day, now: i64) -> u16 {
    let today = Day::from_number(now.div_euclid(DAY_MIN));
    if day == today {
        let mins = now.rem_euclid(DAY_MIN) as u16;
        let next_hour = ((mins / 60) + 1) * 60;
        next_hour.min(23 * 60 + 45)
    } else {
        9 * 60
    }
}

impl CalendarPanel {
    /// Without reminders.
    fn bare() -> Self {
        let today = Day::today();
        CalendarPanel {
            month: Month::of(today),
            picked: today,
            week_starts: 0,
            wheel: 0,
            month_pos: None,
            grid_h: 0.0,
            request: None,
            reminders: Reminders::default(),
            field: Field::default(),
            composing: false,
            pick_time_min: 9 * 60,
            duration_min: 60,
            all_day: false,
            save_to_google: true,
            first: 0,
            over_day: false,
            over_time: false,
            day_area: RectF::default(),
            time_area: RectF::default(),
            sync_flash_until: None,
            popups: Vec::new(),
        }
    }

    /// Renders the real `CalendarPanel` with two in-memory PT-BR reminders for
    /// the Design Lab and offscreen WIC PNG exporter.
    #[cfg(feature = "design_lab")]
    pub fn paint_preview(p: &mut Painter, area: RectF) {
        let mut panel = Self::bare();
        let today = Day::today();
        let base = today.number() * DAY_MIN;
        panel.reminders = Reminders::preview(vec![
            Reminder { what: "Revisão de design".into(), at: base + 14 * 60 + 30, said: false, seen: false },
            Reminder { what: "Publicar v1.2".into(), at: base + 17 * 60, said: false, seen: false },
        ]);
        let mut hits = Vec::new();
        panel.draw(p, area, &mut hits);
    }

    /// They are waited for from the start, whether the tab is opened or not.
    pub fn new(tx: &EventSender) -> Self {
        feeds::start(tx.clone());
        CalendarPanel { reminders: Reminders::load(data_dir().join("reminders.json"), Some(tx.clone())), ..Self::bare() }
    }

    fn open_composer(&mut self, hwnd: windows::Win32::Foundation::HWND, now: i64) {
        if !self.composing {
            self.composing = true;
            self.all_day = false;
            self.duration_min = 60;
            self.pick_time_min = default_time_for_day(self.picked, now);
        }
        self.field.focus(hwnd);
    }

    fn close_composer(&mut self) {
        self.composing = false;
        self.field.text.clear();
        self.field.release();
    }

    /// Enter or Save button: creates a Google Calendar event (if connected & selected)
    /// or local reminder. In visual composer mode, uses the picked day + visual time
    /// automatically even when only a title is typed (zero date/time typing required!).
    fn set_reminder(&mut self, now: i64) {
        let raw = self.field.text.trim();
        if raw.is_empty() {
            return;
        }
        let google_on = self.save_to_google && crate::services::google_calendar::is_connected();

        if self.composing {
            let today = Day::from_number(now.div_euclid(DAY_MIN));
            // Only override the visual picker if the user explicitly typed a time/date word in the title.
            let parsed_explicit = words::read(raw, today, now).ok().filter(|(w, _)| !w.eq_ignore_ascii_case(raw));
            let (what, at, all_day) = match parsed_explicit {
                Some((w, t)) => (w, t, false),
                None => {
                    let start = self.picked.number() * DAY_MIN
                        + if self.all_day {
                            if google_on { 0 } else { 9 * 60 }
                        } else {
                            i64::from(self.pick_time_min)
                        };
                    (raw.to_string(), start, self.all_day)
                }
            };
            let day = Day::from_number(at.div_euclid(DAY_MIN));
            if google_on {
                crate::services::google_calendar::create_event(what, at, i64::from(self.duration_min), all_day);
                self.close_composer();
                self.go_to(day);
            } else if self.reminders.add(&what, at) {
                self.close_composer();
                self.go_to(day);
                let mine = self.reminders.on(day).iter().position(|r| r.at == at && r.what == what).unwrap_or(0);
                self.first = mine;
            }
            return;
        }

        let Ok((what, at)) = words::read(raw, self.picked, now) else { return };
        if google_on {
            crate::services::google_calendar::create_event(what, at, 60, false);
            self.field.text.clear();
            let day = Day::from_number(at.div_euclid(DAY_MIN));
            self.go_to(day);
            return;
        }
        if self.reminders.add(&what, at) {
            self.field.text.clear();
            let day = Day::from_number(at.div_euclid(DAY_MIN));
            self.go_to(day);
            let mine = self.reminders.on(day).iter().position(|r| r.at == at && r.what == what).unwrap_or(0);
            self.first = mine;
        }
    }

    fn say_due(&mut self, now: i64) -> bool {
        let due = self.reminders.take_due(now);
        if due.is_empty() {
            return false;
        }
        self.popups.extend(due.iter().map(|r| PopupKind::Reminder { what: r.what.clone(), when: when_text(r.at, now) }));
        unsafe {
            let _ = MessageBeep(MB_ICONINFORMATION);
        }
        true
    }

    fn go_to(&mut self, d: Day) {
        self.picked = d;
        self.month = Month::of(d);
        self.month_pos = None;
        self.request = Some(Request::Stop);
        // Those still to come are what matters (events come first).
        let events = feeds::on(d).len();
        self.first = if events > 0 { 0 } else { self.reminders.on(d).iter().position(|r| !r.said).unwrap_or(0) };
    }

    fn draw_day(&self, p: &mut Painter, r: RectF, today: Day) {
        let theme = p.theme.clone();
        let is_hw = p.style().style == crate::config::VisualStyle::Hardware;
        let d = self.picked;
        let line = |size: f32, weight: u16, color: Rgba| TextStyle { size, weight, color, ..TextStyle::default() };
        let day_str = d.day.to_string();
        let nw = if is_hw {
            crate::ui::dotmatrix::measure(&day_str, 34.0).ceil() + 4.0
        } else {
            let number = line(50.0, 600, theme.text);
            p.text_width(&day_str, &number).ceil() + 2.0
        };
        if is_hw {
            crate::ui::dotmatrix::draw(p, &day_str, RectF { x: r.x, y: r.y, w: nw, h: 46.0 }, 34.0, theme.text, Align::Left);
        } else {
            let number = line(50.0, 600, theme.text);
            p.text(&day_str, RectF { y: r.y - 4.0, w: nw, ..r }, &number);
        }
        let side = RectF { x: r.x + nw + 10.0, w: r.w - nw - 10.0, ..r };
        let wday = if is_hw { d.text("dddd").to_uppercase() } else { d.text("dddd") };
        p.text(&wday, RectF { h: 20.0, ..side }, &line(14.5, 600, theme.accent));
        p.text(&format!("{}  ·  {}", distance(d, today), trf("W{}", &[&d.week()])), RectF { y: r.y + 19.0, h: 17.0, ..side }, &line(12.0, 400, theme.subtext));
        p.text(&clock_text().0, RectF { y: r.y + 35.0, h: 19.0, ..side }, &line(13.5, 600, theme.text));
    }

    fn draw_reminders(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let of_day = self.reminders.on(self.picked);
        let events = feeds::on(self.picked);
        if of_day.is_empty() && events.is_empty() {
            let st = TextStyle { size: 12.0, color: theme.subtext, ..TextStyle::default() };
            let next = self.reminders.next().next().map(|n| (when_text(n.at, remind::now()), n.what.clone()));
            p.text(tr("Nothing on this day"), RectF { h: 20.0, ..r }, &st);
            if let Some((when, what)) = next {
                p.text(&trf("Next: {}", &[&when]), RectF { y: r.y + 28.0, h: 17.0, ..r }, &TextStyle { weight: 600, ..st });
                p.text(&what, RectF { y: r.y + 45.0, h: 18.0, ..r }, &TextStyle { color: theme.text, ..st });
            }
            return;
        }
        let mut items: Vec<Item> = events.into_iter().map(|(c, e)| Item::Event(c, e)).chain(of_day.iter().map(|one| Item::Mine(one))).collect();
        items.sort_by_key(Item::order);
        let rows: Vec<Row> = items.iter().map(|i| i.row(p, r.w, self.picked)).collect();
        let heights: Vec<f32> = rows.iter().map(|w| w.h).collect();
        let (first, shown) = fitting(&heights, self.first, r.h, MORE_H);
        self.first = first;
        let mut y = r.y;
        for ((item, row), h) in items.iter().zip(&rows).zip(&heights).skip(first).take(shown) {
            let at = RectF { y, h: *h, ..r };
            match item {
                Item::Mine(one) => {
                    row.draw(p, at, one);
                    let x = RectF { x: r.x + r.w - 22.0, w: 22.0, h: ROW_H, ..at };
                    p.icon(GLYPH_REMOVE, x, 9.0, theme.subtext);
                    hits.push(HitRegion { rect: x, action: Action::Cal(CalAction::Remove(one.at, one.what.clone())), drag: false });
                }
                Item::Event(colour, e) => {
                    let deletable = crate::services::google_calendar::google_event_id(e.start, &e.title).is_some();
                    draw_event(p, at, *colour, e, self.picked, row, deletable);
                    if deletable {
                        let x = RectF { x: r.x + r.w - 22.0, w: 22.0, h: ROW_H, ..at };
                        p.icon(GLYPH_REMOVE, x, 9.0, theme.subtext);
                        hits.push(HitRegion { rect: x, action: Action::Cal(CalAction::DeleteGoogle(e.start, e.title.to_string())), drag: false });
                    }
                }
            }
            y += h;
        }
        let hidden = items.len() - shown;
        if hidden > 0 {
            let st = TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() };
            p.text(&trf("{} more, scroll here", &[&hidden]), RectF { x: r.x + 20.0, y, w: r.w - 20.0, h: MORE_H }, &st);
        }
    }

    /// The trigger button in normal day view to open the visual event composer.
    fn draw_write(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        if p.style().style == crate::config::VisualStyle::Hardware {
            p.round_rect(r, 4.0, Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x16));
            p.round_rect_dashed(r, 4.0, 1.0, theme.accent);
        } else {
            p.panel_button(r, false);
        }
        p.icon(GLYPH_ADD, RectF { x: r.x + 10.0, w: 14.0, ..r }, 10.5, theme.accent);
        let g_connected = crate::services::google_calendar::is_connected();
        let pill_w = if g_connected { 50.0 } else { 0.0 };
        let label_w = r.w - 38.0 - if g_connected { pill_w + 4.0 } else { 0.0 };
        let label = if g_connected && self.save_to_google { tr("New event") } else { tr("Add reminder") };
        let st = TextStyle { size: 12.0, weight: 500, color: theme.subtext, align: Align::Left, ellipsis: true, ..TextStyle::default() };
        p.text(label, RectF { x: r.x + 29.0, w: label_w, ..r }, &st);
        hits.push(HitRegion { rect: RectF { w: r.w - pill_w, ..r }, action: Action::Cal(CalAction::Write), drag: false });
        if g_connected {
            let pill = RectF { x: r.x + r.w - pill_w - 3.0, y: r.y + 4.0, w: pill_w, h: r.h - 8.0 };
            let fill = if self.save_to_google { Rgba(0x42, 0x85, 0xF4, 0xCC) } else { Rgba(theme.text.0, theme.text.1, theme.text.2, 0x22) };
            p.round_rect(pill, pill.h / 2.0, fill);
            let tag = if self.save_to_google { "Google" } else { tr("Local") };
            let ink = if self.save_to_google { Rgba(0xFF, 0xFF, 0xFF, 0xFF) } else { theme.text };
            let st_p = TextStyle { size: 10.0, weight: 700, color: ink, align: Align::Center, ..TextStyle::default() };
            p.text(tag, pill, &st_p);
            hits.push(HitRegion { rect: pill, action: Action::Cal(CalAction::ToggleGoogle), drag: false });
        }
    }

    /// Zero-friction visual event composer inside the left column (right month grid stays clickable!).
    fn draw_composer(&mut self, p: &mut Painter, r: RectF, today: Day, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let faint = |a: u8| Rgba(theme.text.0, theme.text.1, theme.text.2, a);
        let accent = theme.accent;
        let g_connected = crate::services::google_calendar::is_connected();
        let mut y = r.y;

        // Row 1: Selected date badge + Google/Local toggle + Close (×)
        let close_r = RectF { x: r.x + r.w - 22.0, y, w: 22.0, h: 22.0 };
        p.round_rect(close_r, 6.0, faint(0x14));
        p.icon(GLYPH_REMOVE, close_r, 9.5, theme.subtext);
        hits.push(HitRegion { rect: close_r, action: Action::Cal(CalAction::CancelCompose), drag: false });

        let pill_w = if g_connected { 50.0 } else { 0.0 };
        if g_connected {
            let pill = RectF { x: close_r.x - pill_w - 5.0, y: y + 1.0, w: pill_w, h: 20.0 };
            let fill = if self.save_to_google { Rgba(0x42, 0x85, 0xF4, 0xD4) } else { faint(0x20) };
            p.round_rect(pill, pill.h / 2.0, fill);
            let tag = if self.save_to_google { "Google" } else { tr("Local") };
            let ink = if self.save_to_google { Rgba(0xFF, 0xFF, 0xFF, 0xFF) } else { theme.text };
            let st = TextStyle { size: 9.5, weight: 700, color: ink, align: Align::Center, ..TextStyle::default() };
            p.text(tag, pill, &st);
            hits.push(HitRegion { rect: pill, action: Action::Cal(CalAction::ToggleGoogle), drag: false });
        }

        let date_label = format!("{} · {}", self.picked.text("ddd"), self.picked.text("d MMM"));
        let date_w = (r.w - 26.0 - if g_connected { pill_w + 8.0 } else { 0.0 }).max(60.0);
        let st_d = TextStyle { size: 12.5, weight: 700, color: accent, align: Align::Left, ellipsis: true, ..TextStyle::default() };
        p.text(&date_label, RectF { x: r.x + 2.0, y, w: date_w, h: 22.0 }, &st_d);
        y += 28.0;

        // Row 2: Title input field (no date/time needed!)
        let spec = p.style();
        let fr = spec.control_radius.min(10.0);
        let field_r = RectF { x: r.x, y, w: r.w, h: 30.0 };
        p.round_rect(field_r, fr, spec.well_bg);
        p.round_rect_stroke(field_r, fr, 1.0, if self.field.active() { accent } else { spec.inner_border });
        self.field.draw(p, RectF { x: field_r.x + 10.0, w: field_r.w - 20.0, ..field_r }, tr("Event title…"), 12.5);
        hits.push(HitRegion { rect: field_r, action: Action::Cal(CalAction::Write), drag: false });
        y += 37.0;

        // Row 3: Quick day chips — Today | Tomorrow | All day
        let gap3 = 5.0;
        let cw3 = (r.w - 2.0 * gap3) / 3.0;
        let tomorrow = Day::from_number(today.number() + 1);
        let chips3: [(&str, bool, CalAction); 3] = [
            (tr("Today"), self.picked == today, CalAction::QuickDay(0)),
            (tr("Tomorrow"), self.picked == tomorrow, CalAction::QuickDay(1)),
            (tr("All day"), self.all_day, CalAction::ToggleAllDay),
        ];
        for (idx, (lbl, active, act)) in chips3.into_iter().enumerate() {
            let cr = RectF { x: r.x + idx as f32 * (cw3 + gap3), y, w: cw3, h: 24.0 };
            p.panel_button(cr, active);
            let col = if active { p.panel_button_ink(true) } else { theme.subtext };
            let st = TextStyle { size: 10.5, weight: if active { 700 } else { 500 }, color: col, align: Align::Center, ellipsis: true, ..TextStyle::default() };
            p.text(lbl, cr, &st);
            hits.push(HitRegion { rect: cr, action: Action::Cal(act), drag: false });
        }
        y += 30.0;

        // Row 4: Time stepper (− 14:00 +) + Duration chip (or All-day indicator)
        if self.all_day {
            self.time_area = RectF::default();
            let banner = RectF { x: r.x, y, w: r.w, h: 28.0 };
            p.round_rect(banner, 8.0, faint(0x10));
            let st = TextStyle { size: 11.5, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
            p.text(tr("All-day event on selected date"), banner, &st);
            y += 34.0 + 30.0; // keep Save button aligned cleanly near bottom
        } else {
            let minus_r = RectF { x: r.x, y, w: 28.0, h: 28.0 };
            let time_r = RectF { x: minus_r.x + minus_r.w + 3.0, y, w: 66.0, h: 28.0 };
            let plus_r = RectF { x: time_r.x + time_r.w + 3.0, y, w: 28.0, h: 28.0 };
            let dur_r = RectF { x: plus_r.x + plus_r.w + 6.0, y, w: r.x + r.w - (plus_r.x + plus_r.w + 6.0), h: 28.0 };
            self.time_area = RectF { x: minus_r.x, y, w: plus_r.x + plus_r.w - minus_r.x, h: 28.0 };

            let st_pm = TextStyle { size: 15.0, weight: 700, color: theme.text, align: Align::Center, ..TextStyle::default() };
            p.round_rect(minus_r, 7.0, faint(0x18));
            p.text("−", minus_r, &st_pm);
            hits.push(HitRegion { rect: minus_r, action: Action::Cal(CalAction::StepTime(-15)), drag: false });

            p.round_rect(time_r, 7.0, faint(0x12));
            let st_t = TextStyle { size: 13.5, weight: 700, color: theme.text, align: Align::Center, mono: true, ..TextStyle::default() };
            p.text(&time_of(self.pick_time_min), time_r, &st_t);

            p.round_rect(plus_r, 7.0, faint(0x18));
            p.text("+", plus_r, &st_pm);
            hits.push(HitRegion { rect: plus_r, action: Action::Cal(CalAction::StepTime(15)), drag: false });

            let dur_label = match self.duration_min {
                30 => "30m",
                120 => "2h",
                _ => "1h",
            };
            p.round_rect(dur_r, 7.0, faint(0x16));
            let st_dur = TextStyle { size: 11.5, weight: 600, color: accent, align: Align::Center, mono: true, ..TextStyle::default() };
            p.text(dur_label, dur_r, &st_dur);
            hits.push(HitRegion { rect: dur_r, action: Action::Cal(CalAction::CycleDuration), drag: false });
            y += 34.0;

            // Row 5: 4 one-click time preset chips (09:00 | 14:00 | 18:00 | 20:00)
            let gap4 = 4.0;
            let cw4 = (r.w - 3.0 * gap4) / 4.0;
            for (idx, preset) in [9u16 * 60, 14 * 60, 18 * 60, 20 * 60].into_iter().enumerate() {
                let pr = RectF { x: r.x + idx as f32 * (cw4 + gap4), y, w: cw4, h: 24.0 };
                let on = self.pick_time_min == preset;
                p.panel_button(pr, on);
                let col = if on { p.panel_button_ink(true) } else { theme.subtext };
                let st_p = TextStyle { size: 10.5, weight: if on { 700 } else { 500 }, color: col, align: Align::Center, mono: true, ..TextStyle::default() };
                p.text(&time_of(preset), pr, &st_p);
                hits.push(HitRegion { rect: pr, action: Action::Cal(CalAction::SetTime(preset)), drag: false });
            }
            y += 30.0;
        }

        // Row 6: Big primary Save button
        let save_y = y.min(r.y + r.h - 30.0);
        let save_r = RectF { x: r.x, y: save_y, w: r.w, h: 30.0 };
        let ready = !self.field.text.trim().is_empty();
        let bg = if ready { accent } else { Rgba(accent.0, accent.1, accent.2, 0x38) };
        let fg = if ready { on_accent(accent) } else { theme.subtext };
        p.round_rect(save_r, 9.0, bg);
        let st_s = TextStyle { size: 12.5, weight: 700, color: fg, align: Align::Center, ..TextStyle::default() };
        p.text(tr("Save"), save_r, &st_s);
        hits.push(HitRegion { rect: save_r, action: Action::Cal(CalAction::SaveCompose), drag: false });
    }

    fn understood(&self, now: i64) -> Option<(String, bool)> {
        if !self.field.active() || self.field.text.trim().is_empty() {
            return None;
        }
        Some(match words::read(&self.field.text, self.picked, now) {
            Ok((_, at)) => (format!("{}  ·  Enter", when_text(at, now)), true),
            Err(Why::NoTime) => (tr("Add a time, like 6pm or tomorrow").into(), false),
            Err(Why::Past) => (tr("That time is over").into(), false),
        })
    }

    fn draw_head(&self, p: &mut Painter, r: RectF, today: Day, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let on = RectF { x: r.x + r.w - BUTTON, w: BUTTON, ..r };
        let back = RectF { x: on.x - BUTTON, ..on };
        let sync = RectF { x: back.x - BUTTON, ..on };
        let mut left_limit = sync.x - 4.0;

        let syncing = self.sync_flash_until.is_some_and(|until| Instant::now() < until);
        if syncing {
            let pill = sync.inset(2.0);
            p.round_rect(pill, pill.h / 2.0, Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x2A));
        }
        p.icon(GLYPH_SYNC, sync, 11.0, if syncing { theme.accent } else { theme.subtext });
        hits.push(HitRegion { rect: sync, action: Action::Cal(CalAction::Sync), drag: false });

        for (cell, glyph, by) in [(back, GLYPH_BACK, -1), (on, GLYPH_ON, 1)] {
            p.icon(glyph, cell, 11.0, theme.text);
            hits.push(HitRegion { rect: cell, action: Action::Cal(CalAction::Move(by)), drag: false });
        }
        if self.month != Month::of(today) || self.picked != today {
            let st = TextStyle { size: 11.5, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
            // As wide as its word needs, at least as before.
            let w = (p.text_width(tr("Today"), &st).ceil() + 20.0).max(54.0);
            let b = RectF { x: sync.x - 4.0 - w, y: r.y + 2.0, w, h: r.h - 4.0 };
            p.round_rect(b, b.h / 2.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x1F));
            p.text(tr("Today"), b, &st);
            hits.push(HitRegion { rect: b, action: Action::Cal(CalAction::Today), drag: false });
            left_limit = b.x - 6.0;
        }
        let title = TextStyle { size: 14.0, weight: 600, color: theme.text, ..TextStyle::default() };
        let title_w = (left_limit - (r.x + 12.0)).max(60.0);
        p.text(&self.month.first().text("MMMM yyyy"), RectF { x: r.x + 12.0, w: title_w, ..r }, &title);
    }

    fn draw_month(&self, p: &mut Painter, r: RectF, today: Day, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let cw = r.w / 7.0;
        let name = TextStyle { size: 10.5, weight: 600, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
        for (i, d) in self.month.grid(self.week_starts)[..7].iter().enumerate() {
            p.text(&d.text("ddd"), RectF { x: r.x + i as f32 * cw, y: r.y, w: cw, h: NAMES_H }, &name);
        }
        // The months lie one under the other; the wheel glides along them and
        // the one that is nearest is the one the title names.
        let grid = RectF { y: r.y + NAMES_H, h: r.h - NAMES_H, ..r };
        let at = self.month_pos.unwrap_or(month_number(self.month) as f32);
        if (FIRST_MONTH..=LAST_MONTH).contains(&(at.round() as i32)) {
            let months = (LAST_MONTH - FIRST_MONTH + 1) as f32;
            crate::ui::scroll::report_paged(grid, (at - FIRST_MONTH as f32) * grid.h, months * grid.h, grid.h);
        }
        let first_hit = hits.len();
        p.push_clip(grid);
        let base = at.floor() as i32;
        for n in base..=base + 1 {
            let dy = (n as f32 - at) * grid.h;
            if dy.abs() < grid.h {
                self.draw_grid(p, grid, month_from(n), dy, today, hits);
            }
        }
        p.pop_clip();
        // Days scrolled out of view must not take clicks.
        let tail: Vec<HitRegion> = hits.split_off(first_hit);
        let (top, bottom) = (grid.y, grid.y + grid.h);
        hits.extend(tail.into_iter().filter_map(|h| {
            let (y0, y1) = (h.rect.y.max(top), (h.rect.y + h.rect.h).min(bottom));
            (y1 - y0 > 1.0).then_some(HitRegion { rect: RectF { y: y0, h: y1 - y0, ..h.rect }, ..h })
        }));
    }

    /// The six weeks of `month`, `dy` lower than `grid`'s top.
    fn draw_grid(&self, p: &mut Painter, grid: RectF, month: Month, dy: f32, today: Day, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let days = month.grid(self.week_starts);
        let (cw, ch) = (grid.w / 7.0, grid.h / 6.0);
        for (i, d) in days.iter().enumerate() {
            let cell = RectF { x: grid.x + (i % 7) as f32 * cw, y: grid.y + dy + (i / 7) as f32 * ch, w: cw, h: ch };
            let mark = RectF { x: cell.x + (cw - MARK) / 2.0, y: cell.y + (ch - MARK) / 2.0, w: MARK, h: MARK };
            p.light_as(mark, MARK / 2.0);
            let ours = Month::of(*d) == month;
            let color = if *d == today {
                p.round_rect(mark, MARK / 2.0, theme.accent);
                on_accent(theme.accent)
            } else {
                if *d == self.picked {
                    p.round_rect(mark, MARK / 2.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x2E));
                }
                let dim = Rgba(theme.subtext.0, theme.subtext.1, theme.subtext.2, theme.subtext.3 / 2);
                if ours { theme.text } else { dim }
            };
            let weight = if *d == today || *d == self.picked { 700 } else { 400 };
            let mine = self.reminders.on(*d).iter().any(|r| !r.said).then_some(theme.accent);
            let dots: Vec<Rgba> = mine.into_iter().chain(feeds::colours_on(*d)).take(MOST_DOTS).collect();
            let dots: Vec<Rgba> = if *d == today { dots.iter().map(|_| on_accent(theme.accent)).collect() } else { dots };
            for (k, c) in dots.iter().enumerate() {
                let x = cell.x + cw / 2.0 + (k as f32 - (dots.len() as f32 - 1.0) / 2.0) * DOT_GAP;
                p.circle(x, mark.y + MARK - 3.5, 1.8, *c);
            }
            p.text(&d.day.to_string(), cell, &TextStyle { size: 12.0, weight, color, align: Align::Center, ..TextStyle::default() });
            hits.push(HitRegion { rect: cell, action: Action::Cal(CalAction::Pick(*d)), drag: false });
        }
    }
}

/// The most dots under a day: a reminder's, then one per calendar.
const MOST_DOTS: usize = 3;
const DOT_GAP: f32 = 4.5;

/// One line of the day's list.
enum Item<'a> {
    /// An event of a followed calendar, in its colour.
    Event(Rgba, Event),
    Mine(&'a Reminder),
}

impl Item<'_> {
    /// All-day events first, then everything by time.
    fn order(&self) -> (bool, i64) {
        match self {
            Item::Event(_, e) => (!e.all_day, e.start),
            Item::Mine(r) => (true, r.at),
        }
    }

    /// How it is laid out in a list `w` wide.
    fn row(&self, p: &Painter, w: f32, day: Day) -> Row {
        match self {
            Item::Event(_, e) => Row::fit(p, &event_time(e, day), &e.title, w, EVENT_SPARE, &event_style(p)),
            Item::Mine(one) => Row::fit(p, &Row::time(one), &one.what, w, REMOVE_W, &Row::style(p, one)),
        }
    }
}

/// When an event is, as the day's list says it.
fn event_time(e: &Event, day: Day) -> String {
    let midnight = day.number() * DAY_MIN;
    match () {
        _ if e.all_day => tr("All day").into(),
        _ if e.start < midnight => trf("Until {}", &[&time_of((e.end - midnight).clamp(0, DAY_MIN - 1) as u16)]),
        _ => time_of((e.start - midnight) as u16),
    }
}

fn event_style(p: &Painter) -> TextStyle {
    TextStyle { size: 12.0, weight: 600, color: p.theme.text, ..TextStyle::default() }
}

/// An event: its calendar's colour, when, and what; a long title goes below.
fn draw_event(p: &mut Painter, r: RectF, colour: Rgba, e: &Event, day: Day, row: &Row, deletable: bool) {
    let line = RectF { h: ROW_H, ..r };
    p.round_rect(RectF { x: r.x + 5.0, y: line.y + 6.0, w: 3.0, h: r.h - 12.0 }, 1.5, colour);
    let when = event_time(e, day);
    let bold = event_style(p);
    let tw = p.text_width(&when, &bold).ceil() + 1.0;
    p.text(&when, RectF { x: r.x + 20.0, w: tw, ..line }, &bold);
    if row.draw_words(p, r, bold.color) {
        return;
    }
    let x = r.x + 20.0 + tw + 7.0;
    let right_pad = if deletable { REMOVE_W } else { 0.0 };
    p.text(&e.title, RectF { x, w: (r.x + r.w - right_pad - x).max(10.0), ..line }, &TextStyle { weight: 400, ellipsis: true, ..bold });
}

/// Which of the rows show from `first` on in `room`, as (first, how many).
/// When not all do, `more` is kept free for saying so.
fn fitting(heights: &[f32], first: usize, room: f32, more: f32) -> (usize, usize) {
    if heights.iter().sum::<f32>() <= room {
        return (0, heights.len());
    }
    let fits = |h: &mut f32, row: &f32| {
        *h += row;
        (*h <= room - more).then_some(())
    };
    // The last page is full.
    let last = heights.iter().rev().scan(0.0, fits).count().max(1);
    let first = first.min(heights.len() - last);
    (first, heights[first..].iter().scan(0.0, fits).count().max(1))
}

/// A line of the day's list: on one line, or its words below the time.
struct Row {
    h: f32,
    lines: Option<IDWriteTextLayout>,
}

impl Row {
    fn time(one: &Reminder) -> String {
        time_of(one.at.rem_euclid(DAY_MIN) as u16)
    }

    fn style(p: &Painter, one: &Reminder) -> TextStyle {
        TextStyle { size: 12.0, weight: 600, color: if one.said { p.theme.subtext } else { p.theme.text }, ..TextStyle::default() }
    }

    /// `spare` is what is kept free at the end of the first line.
    fn fit(p: &Painter, when: &str, words: &str, w: f32, spare: f32, bold: &TextStyle) -> Row {
        let soft = TextStyle { weight: 400, ..*bold };
        let used = p.text_width(when, bold) + p.text_width(words, &soft);
        let lines = (used + 28.0 + spare > w).then(|| p.lines(words, w - 24.0, &soft)).flatten();
        let mut m = DWRITE_TEXT_METRICS::default();
        match lines {
            Some(l) if unsafe { l.GetMetrics(&mut m) }.is_ok() => Row { h: ROW_H + m.height.min(WORDS_MOST) + 1.0, lines: Some(l) },
            _ => Row { h: ROW_H, lines: None },
        }
    }

    fn draw(&self, p: &mut Painter, r: RectF, one: &Reminder) {
        let theme = p.theme.clone();
        let line = RectF { h: ROW_H, ..r };
        let (glyph, color) = if one.said { (GLYPH_DONE, theme.subtext) } else { (GLYPH_BELL, theme.accent) };
        p.icon(glyph, RectF { w: 14.0, ..line }, 11.0, color);
        let (time, at) = (Self::style(p, one), Self::time(one));
        let tw = p.text_width(&at, &time).ceil() + 1.0;
        p.text(&at, RectF { x: r.x + 20.0, w: tw, ..line }, &time);
        if !self.draw_words(p, r, time.color) {
            let x = r.x + 20.0 + tw + 7.0;
            p.text(&one.what, RectF { x, w: r.x + r.w - REMOVE_W - x, ..line }, &TextStyle { weight: 400, ..time });
        }
    }

    /// The words below the time; false when they go beside it.
    fn draw_words(&self, p: &mut Painter, r: RectF, color: Rgba) -> bool {
        let Some(l) = &self.lines else { return false };
        p.push_clip(RectF { y: r.y + ROW_H - 4.0, h: r.h - ROW_H + 3.0, ..r });
        p.draw_lines(l, r.x + 20.0, r.y + ROW_H - 4.0, color);
        p.pop_clip();
        true
    }
}

/// Black or white, whichever reads better on the accent.
fn on_accent(c: Rgba) -> Rgba {
    let light = 0.299 * f32::from(c.0) + 0.587 * f32::from(c.1) + 0.114 * f32::from(c.2);
    if light > 140.0 { Rgba(0x10, 0x10, 0x12, 0xFF) } else { Rgba(0xFF, 0xFF, 0xFF, 0xFF) }
}

impl Panel for CalendarPanel {
    fn id(&self) -> PanelId {
        PanelId::Calendar
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {
        self.week_starts = week_start();
        self.wheel = 0;
        self.go_to(Day::today());
        self.reminders.see();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.composing = false;
        self.field.release();
        self.reminders.see();
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let today = Day::today();
        let left = RectF { w: DAY_W, ..area };
        self.day_area = left;
        if self.composing {
            self.draw_composer(p, left, today, hits);
        } else {
            self.time_area = RectF::default();
            self.draw_day(p, RectF { h: DAY_H, ..left }, today);
            let write = RectF { y: left.y + left.h - WRITE_H, h: WRITE_H, ..left };
            let list = RectF { y: left.y + DAY_H, h: left.h - DAY_H - WRITE_H - 6.0, ..left };
            match self.understood(remind::now()) {
                Some((words, good)) => {
                    let h = 18.0;
                    self.draw_reminders(p, RectF { h: list.h - h, ..list }, hits);
                    let color = if good { p.theme.accent } else { p.theme.subtext };
                    p.text(&words, RectF { x: list.x + 4.0, y: write.y - h - 3.0, w: list.w - 4.0, h }, &TextStyle { size: 11.5, weight: 600, color, ..TextStyle::default() });
                }
                None => self.draw_reminders(p, list, hits),
            }
            self.draw_write(p, write, hits);
        }
        let right = RectF { x: area.x + DAY_W + GAP, w: area.w - DAY_W - GAP, ..area };
        self.grid_h = (right.h - HEAD_H - 2.0 - NAMES_H).max(1.0);
        if let Some(at) = self.month_pos {
            self.month = month_from(at.round() as i32);
        }
        self.draw_head(p, RectF { h: HEAD_H, ..right }, today, hits);
        self.draw_month(p, RectF { y: right.y + HEAD_H + 2.0, h: right.h - HEAD_H - 2.0, ..right }, today, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Cal(a) = a else { return false };
        match a {
            CalAction::Move(by) => {
                let slides = (FIRST_MONTH..=LAST_MONTH).contains(&month_number(self.month.moved(*by)));
                if slides && self.grid_h > 1.0 && crate::ui::hover::animations_on() {
                    // Glides there; a second press goes on from where the first is going.
                    self.request = Some(Request::By(*by as f32 * self.grid_h));
                } else {
                    self.month = self.month.moved(*by);
                    self.month_pos = None;
                    self.request = Some(Request::Stop);
                }
            }
            CalAction::Pick(d) => self.go_to(*d),
            CalAction::Today => self.go_to(Day::today()),
            CalAction::Sync => {
                self.sync_flash_until = Some(Instant::now() + Duration::from_millis(1200));
                if crate::services::google_calendar::is_connected() {
                    crate::services::google_calendar::sync_now();
                }
                feeds::refresh_now();
            }
            CalAction::Write => self.open_composer(ctx.hwnd, remind::now()),
            CalAction::CancelCompose => self.close_composer(),
            CalAction::QuickDay(offset) => {
                let d = Day::from_number(Day::today().number() + *offset);
                self.go_to(d);
                self.field.focus(ctx.hwnd);
            }
            CalAction::ToggleAllDay => {
                self.all_day = !self.all_day;
                self.field.focus(ctx.hwnd);
            }
            CalAction::StepTime(delta) => {
                let cur = i32::from(self.pick_time_min);
                self.pick_time_min = (cur + *delta).rem_euclid(DAY_MIN as i32) as u16;
                self.field.focus(ctx.hwnd);
            }
            CalAction::SetTime(mins) => {
                self.pick_time_min = (*mins).min(23 * 60 + 45);
                self.all_day = false;
                self.field.focus(ctx.hwnd);
            }
            CalAction::CycleDuration => {
                self.duration_min = match self.duration_min {
                    30 => 60,
                    60 => 120,
                    _ => 30,
                };
                self.field.focus(ctx.hwnd);
            }
            CalAction::SaveCompose => self.set_reminder(remind::now()),
            CalAction::ToggleGoogle => {
                self.save_to_google = !self.save_to_google;
                if self.composing {
                    self.field.focus(ctx.hwnd);
                }
            }
            CalAction::Remove(at, what) => self.reminders.remove(*at, what),
            CalAction::DeleteGoogle(start, title) => crate::services::google_calendar::delete_event(*start, title.clone()),
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, _ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::ReminderDue => self.say_due(remind::now()),
            AppEvent::CalendarsChanged => true,
            AppEvent::EventSoon { what, at } => {
                let day = Day::from_number(at.div_euclid(DAY_MIN));
                let url = feeds::on(day)
                    .into_iter()
                    .find(|(_, ev)| ev.start == *at && ev.title.as_ref() == what.as_str())
                    .and_then(|(_, ev)| ev.meeting_url.map(|u| u.to_string()));
                self.popups.push(PopupKind::Meeting {
                    title: what.clone(),
                    when: when_text(*at, remind::now()),
                    url,
                });
                true
            }
            _ => false,
        }
    }

    fn on_char(&mut self, c: char, _ctx: &mut Ctx) -> bool {
        if !self.field.active() {
            return false;
        }
        match c {
            '\r' => self.set_reminder(remind::now()),
            '\u{1b}' => {
                if self.composing {
                    self.close_composer();
                } else if self.field.text.is_empty() {
                    self.field.release();
                }
            }
            c => self.field.type_char(c),
        }
        true
    }

    fn holds_open(&self) -> bool {
        self.composing || self.field.has_keyboard()
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }

    /// One was said that the user may have missed.
    fn strip_indicator(&self) -> Option<StripIndicator> {
        self.reminders.unseen().then_some(StripIndicator { glyph: GLYPH_BELL, color: MISSED, badge: None })
    }

    fn on_hover(&mut self, x: f32, y: f32) {
        self.over_day = self.day_area.contains(x, y);
        self.over_time = self.composing && !self.all_day && self.time_area.contains(x, y);
    }

    fn tick_ms(&self) -> Option<u32> {
        Some(TICK_MS)
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, offset: f32) {
        if self.grid_h > 0.0 {
            self.month_pos = Some(FIRST_MONTH as f32 + offset / self.grid_h);
        }
    }

    fn glide_request(&mut self) -> Option<Request> {
        self.request.take()
    }

    /// One notch, one month; touchpads send notches in small pieces. (Over the
    /// months the wheel glides instead, unless animations are off.)
    fn on_wheel(&mut self, delta: i32) -> bool {
        self.wheel += delta;
        let notches = self.wheel / WHEEL_NOTCH;
        self.wheel -= notches * WHEEL_NOTCH;
        if self.over_time {
            if notches != 0 {
                let cur = i32::from(self.pick_time_min);
                self.pick_time_min = (cur + notches * 15).rem_euclid(DAY_MIN as i32) as u16;
            }
            return notches != 0;
        }
        if self.over_day {
            self.first = self.first.saturating_add_signed(-notches as isize);
            return notches != 0;
        }
        self.month = self.month.moved(-notches);
        self.month_pos = None;
        notches != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_says_when_it_is_on_the_day_shown() {
        let d = Day { year: 2026, month: 12, day: 10 };
        let midnight = d.number() * DAY_MIN;
        let ev = |start: i64, end: i64, all_day| Event { title: "".into(), start, end, all_day, meeting_url: None };
        assert_eq!(event_time(&ev(midnight, midnight + DAY_MIN, true), d), "All day");
        assert_eq!(event_time(&ev(midnight + 570, midnight + 600, false), d), time_of(570));
        assert_eq!(event_time(&ev(midnight - 60, midnight + 90, false), d), format!("Until {}", time_of(90)));
    }

    #[test]
    fn a_long_event_title_goes_on_below_its_time() {
        let e = |title: &str| Item::Event(Rgba(0, 0, 0, 0xFF), Event { title: title.into(), start: 600, end: 660, all_day: false, meeting_url: None });
        let mut heights = Vec::new();
        crate::ui::painter::shot::take("event-rows", 196, 60, |p| {
            heights = ["Stand-up", "Assignment 2: compare two sorting algorithms"].map(|t| e(t).row(p, DAY_W, Day::from_number(0)).h).to_vec();
        });
        assert_eq!(heights[0], ROW_H);
        assert!(heights[1] > ROW_H + 20.0, "{heights:?}");
    }

    #[test]
    fn the_wheel_moves_whole_months_and_collects_small_steps() {
        let mut c = CalendarPanel::bare();
        c.month = Month { year: 2026, month: 12 };
        assert!(c.on_wheel(-120));
        assert_eq!(c.month, Month { year: 2027, month: 1 });
        assert!(!c.on_wheel(60));
        assert!(c.on_wheel(60));
        assert_eq!(c.month, Month { year: 2026, month: 12 });
    }

    #[test]
    fn months_are_counted_and_named_back() {
        for (y, m) in [(1990, 1), (2026, 12), (2060, 12)] {
            let month = Month { year: y, month: m };
            assert_eq!(month_from(month_number(month)), month);
        }
        assert_eq!(month_number(Month { year: 2027, month: 1 }), month_number(Month { year: 2026, month: 12 }) + 1);
    }

    #[test]
    fn a_month_that_glides_is_named_by_the_nearest() {
        let mut c = CalendarPanel::bare();
        c.grid_h = 100.0;
        c.set_scroll((month_number(Month { year: 2026, month: 12 }) - FIRST_MONTH) as f32 * 100.0 + 60.0);
        assert_eq!(month_from(c.month_pos.unwrap().round() as i32), Month { year: 2027, month: 1 });
    }

    #[test]
    fn picking_a_neighbouring_months_day_goes_there() {
        let mut c = CalendarPanel::bare();
        c.go_to(Day { year: 2027, month: 1, day: 2 });
        assert_eq!((c.month, c.picked.day), (Month { year: 2027, month: 1 }, 2));
    }

    #[test]
    fn a_reminder_goes_to_its_day_and_words_without_a_time_stay() {
        let now = 20_794 * DAY_MIN + 14 * 60;
        let mut c = CalendarPanel::bare();
        c.picked = Day::from_number(20_794);
        c.field.text = "call mum".into();
        c.set_reminder(now);
        assert_eq!(c.field.text, "call mum");
        c.field.text = "call mum tomorrow 6pm".into();
        c.set_reminder(now);
        assert_eq!((c.field.text.as_str(), c.picked.number()), ("", 20_795));
        assert_eq!(c.reminders.on(c.picked).len(), 1);
    }

    #[test]
    fn visual_composer_saves_title_without_typing_date_or_time() {
        let now = 20_794 * DAY_MIN + 11 * 60 + 12;
        let mut c = CalendarPanel::bare();
        c.picked = Day::from_number(20_796);
        c.composing = true;
        c.pick_time_min = 14 * 60;
        c.save_to_google = false;
        c.field.text = "Dentista".into();
        c.set_reminder(now);
        assert!(!c.composing);
        assert!(c.field.text.is_empty());
        let saved = c.reminders.on(Day::from_number(20_796));
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].what, "Dentista");
        assert_eq!(saved[0].at, 20_796 * DAY_MIN + 14 * 60);
    }

    #[test]
    fn a_full_day_scrolls_to_its_last_reminder_and_no_further() {
        assert_eq!(fitting(&[25.0, 25.0], 5, 100.0, 15.0), (0, 2));
        let many = [25.0; 7];
        assert_eq!(fitting(&many, 0, 100.0, 15.0), (0, 3));
        assert_eq!(fitting(&many, 2, 100.0, 15.0), (2, 3));
        assert_eq!(fitting(&many, 99, 100.0, 15.0), (4, 3));
        // Long ones: at least one always shows.
        assert_eq!(fitting(&[25.0, 89.0, 25.0], 1, 80.0, 15.0), (1, 1));
    }

    #[test]
    fn numbers_stay_readable_on_any_accent() {
        assert_eq!(on_accent(Rgba(0x2B, 0xE4, 0xEA, 0xFF)).0, 0x10);
        assert_eq!(on_accent(Rgba(0x10, 0x20, 0x90, 0xFF)).0, 0xFF);
    }

    /// Its other looks: typing with a full day, and an empty day.
    #[test]
    #[ignore = "pictures to look at"]
    fn look_calendar() {
        let small = std::env::var("NP_WIDTH").is_ok_and(|w| w == "520");
        let mut c = CalendarPanel::bare();
        let today = Day::today().number() * DAY_MIN;
        c.reminders.add("Ask the landlord about the broken window in the kitchen", today + 2 * DAY_MIN + 600);
        if small {
            c.picked = Day::from_number(Day::today().number() + 2);
            c.field = Field::typed("");
        } else {
            for (i, what) in ["Stretch", "Ask the landlord about the broken window", "Water the plants", "Call Mum", "Read", "Sleep"].iter().enumerate() {
                c.reminders.add(what, today + i as i64 * 60);
            }
            c.reminders.take_due(today + 100);
            c.field = Field::typed("ask about the broken window in the kitchen tomorrow at 18:30");
        }
        crate::ui::painter::shot::tab(PanelId::Calendar, |p, area, hits| c.draw(p, area, hits));
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn look_calendar_with_events() {
        let mut c = CalendarPanel::bare();
        let today = Day::today().number() * DAY_MIN;
        c.reminders.add("Call Mum", today + 18 * 60);
        let ev = |title: &str, start: i64, len: i64, all_day| Event { title: title.into(), start, end: start + len, all_day, meeting_url: None };
        feeds::pretend(
            &["Work", "Todoist"],
            vec![
                (0, ev("Stand-up", today + 9 * 60 + 30, 15, false)),
                (0, ev("Design review with the whole team", today + 14 * 60, 60, false)),
                (1, ev("Pay rent", today, DAY_MIN, true)),
                (0, ev("Sync", today + 3 * DAY_MIN + 600, 30, false)),
                (1, ev("Groceries", today + 3 * DAY_MIN, DAY_MIN, true)),
            ],
        );
        crate::ui::painter::shot::tab_as("tab-calendar-events", PanelId::Calendar, |p, area, hits| c.draw(p, area, hits));
    }

    /// A reminder being typed, letter by letter, and then set.
    #[test]
    #[ignore = "for scripts/film.py"]
    fn film_calendar() {
        use crate::ui::painter::shot;
        let text = "call mum tomorrow 6pm";
        let mut c = CalendarPanel::bare();
        for i in 0..=text.len() {
            c.field = Field::typed(&text[..i]);
            shot::tab_as(&format!("film-calendar-{i:03}"), PanelId::Calendar, |p, area, hits| c.draw(p, area, hits));
        }
        c.set_reminder(remind::now());
        shot::tab_as(&format!("film-calendar-{:03}", text.len() + 1), PanelId::Calendar, |p, area, hits| c.draw(p, area, hits));
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_calendar() {
        let mut c = CalendarPanel::bare();
        let today = Day::today().number() * DAY_MIN;
        for (what, day, hour) in [("Water the plants", 0, 19), ("Call Mum", 0, 21), ("Dentist", 3, 10), ("Hand in the report", 8, 9), ("Film night", 12, 20)] {
            c.reminders.add(what, today + day * DAY_MIN + hour * 60);
        }
        crate::ui::painter::shot::tab(PanelId::Calendar, |p, area, hits| c.draw(p, area, hits));
    }
}
