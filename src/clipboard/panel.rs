//! The clipboard panel: a scrolling strip of cards (text, links, pictures,
//! files) with tabs, search, pin, delete, copy back and drag out.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::Ole::DROPEFFECT_COPY;
use windows::Win32::System::SystemInformation::GetTickCount64;

use super::dragout::{self, DragPayload};
use super::service::{self, MenuOutcome};
use crate::i18n::{tr, trf};
use super::store::{ClipItem, ClipKind, parse_color_text};
use super::watch;
use crate::config::Rgba;
use crate::events::AppEvent;
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::render::device::RenderDevice;
use crate::render::image::{decode_art, exe_icon};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

const HEAD_H: f32 = 26.0;
const CARD_W: f32 = 132.0;
const CARD_GAP: f32 = 10.0;
const CARD_R: f32 = 14.0;
const FOOT_H: f32 = 26.0;
const SEARCH_W: f32 = 120.0;
const THUMB_PX: u32 = 256;
const MAX_THUMBS: usize = 24;
const SAVE_EVERY_MS: u64 = 1000;
/// How long the bin waits for the confirming second click.
const CLEAR_CONFIRM_MS: u64 = 3000;
const DANGER: Rgba = Rgba(0xFF, 0x45, 0x3A, 0xFF);
const WHEEL_STEP: f32 = 60.0;

const GLYPH_TEXT: char = '\u{E8A5}';
const GLYPH_LINK: char = '\u{E71B}';
const GLYPH_COLOR: char = '\u{E790}';
const GLYPH_IMAGE: char = '\u{EB9F}';
const GLYPH_FILES: char = '\u{E8B7}';
const GLYPH_PIN: char = '\u{E718}';
const GLYPH_MORE: char = '\u{E712}';
const GLYPH_QUEUE: char = '\u{E8FD}';
const GLYPH_PINNED: char = '\u{E840}';
const GLYPH_DELETE: char = '\u{E74D}';
const GLYPH_SEARCH: char = '\u{E721}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_RECORD: char = '\u{E768}';
const GLYPH_EMPTY: char = '\u{E77F}';
const GLYPH_LOCK: char = '\u{E72E}';

const TABS: [(&str, Option<ClipKind>); 6] = [
    (k!("All"), None),
    (k!("Text"), Some(ClipKind::Text)),
    (k!("Links"), Some(ClipKind::Link)),
    (k!("Colors"), Some(ClipKind::Color)),
    (k!("Images"), Some(ClipKind::Image)),
    (k!("Files"), Some(ClipKind::Files)),
];

#[derive(Clone, Debug, PartialEq)]
pub enum ClipAction {
    Tab(Option<ClipKind>),
    FocusSearch,
    Copy(u64),
    Menu(u64),
    Pin(u64, bool),
    Delete(u64),
    ClearUnpinned,
    TogglePause,
    PasteNext,
    ClearQueue,
    /// Keep no more copies from the app item `0` came from (#22).
    SkipApp(u64),
    DragStart(u64),
}

const MENU_COPY_PLAIN: usize = 1;
const MENU_COPY_HEX: usize = 2;
const MENU_COPY_RGB: usize = 3;
const MENU_FMT_JSON: usize = 10;
const MENU_HTML_MD: usize = 11;
const MENU_SEND_DAILY: usize = 12;
const MENU_SEND_CANVAS: usize = 13;
const MENU_QUEUE_TOGGLE: usize = 20;
const MENU_PIN_TOGGLE: usize = 21;
const MENU_SKIP_APP: usize = 22;
const MENU_DELETE: usize = 99;

/// Short "how long ago" for a card footer.
pub fn relative_time(now_ms: i64, at_ms: i64) -> String {
    let s = (now_ms - at_ms).max(0) / 1000;
    match s {
        0..60 => tr("now").into(),
        60..3600 => trf("{}m", &[&(s / 60)]),
        3600..86_400 => trf("{}h", &[&(s / 3600)]),
        _ => trf("{}d", &[&(s / 86_400)]),
    }
}

/// Keeps the strip's scroll offset between the first and last card.
pub fn clamp_scroll(offset: f32, count: usize, card: f32, gap: f32, view: f32) -> f32 {
    let content = count as f32 * (card + gap) - gap;
    offset.clamp(0.0, (content - view).max(0.0))
}

/// The bin clears only on a second click made soon after the first.
pub fn clear_confirmed(armed_at: Option<u64>, now: u64) -> bool {
    armed_at.is_some_and(|t| now.saturating_sub(t) <= CLEAR_CONFIRM_MS)
}

/// The host of a link, for the card's headline.
pub fn link_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.strip_prefix("www.").unwrap_or(host)
}

pub fn now_unix_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

pub fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

fn dir() -> PathBuf {
    let d = crate::config::data_dir().join("clipboard");
    let _ = std::fs::create_dir_all(d.join("images"));
    d
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

pub struct ClipPanel {
    tab: Option<ClipKind>,
    search: Field,
    scroll: f32,
    thumbs: HashMap<u64, ID2D1Bitmap1>,
    /// When the bin was clicked once; a second click soon after clears.
    clear_armed: Option<u64>,
    /// True while a Win32 card context menu is open (keeps the Island expanded).
    menu_open: bool,
}

impl ClipPanel {
    pub fn new() -> Self {
        ClipPanel {
            tab: None,
            search: Field::default(),
            scroll: 0.0,
            thumbs: HashMap::new(),
            clear_armed: None,
            menu_open: false,
        }
    }

    fn open_card_menu(&mut self, id: u64, ctx: &mut Ctx) {
        self.menu_open = true;
        let outcome = service::show_card_menu(id, ctx.hwnd, &ctx.cfg.clipboard, ctx.tx);
        self.menu_open = false;
        match outcome {
            MenuOutcome::PasteSelected(pid) => {
                self.search.release();
                if service::with_mut(|s| s.copy_back(pid, ctx.hwnd)) {
                    let (fg, class) = watch::foreground();
                    if watch::should_paste(ctx.cfg.clipboard.paste_on_click, class.as_deref(), fg == ctx.hwnd) {
                        watch::send_paste();
                    }
                }
            }
            MenuOutcome::Changed => {
                self.thumbs.retain(|k, _| service::with(|s| s.store.items.iter().any(|i| i.id == *k)));
                super::popup::refresh_if_open();
            }
            MenuOutcome::None => {}
        }
    }

    fn load_thumb(&mut self, id: u64, dev: &RenderDevice) {
        if self.thumbs.contains_key(&id) {
            return;
        }
        let meta = service::with(|s| {
            s.store.items.iter().find(|i| i.id == id).map(|i| (i.kind, i.image_file.clone(), i.files.first().cloned()))
        });
        let Some((kind, image_file, first_file)) = meta else { return };
        let bmp = match (kind, image_file, first_file) {
            (ClipKind::Image, Some(f), _) => std::fs::read(service::data_dir().join("images").join(f))
                .ok()
                .and_then(|b| decode_art(dev, &b, THUMB_PX).ok())
                .map(|a| a.bitmap),
            (ClipKind::Files, _, Some(path)) => exe_icon(dev, &path).ok(),
            _ => None,
        };
        if let Some(b) = bmp {
            if self.thumbs.len() >= MAX_THUMBS {
                let keep: Vec<u64> = service::with(|s| s.store.items.iter().take(MAX_THUMBS / 2).map(|i| i.id).collect());
                self.thumbs.retain(|k, _| keep.contains(k));
            }
            self.thumbs.insert(id, b);
        }
    }

    fn drag_out(&mut self, id: u64) {
        let Some(item) = service::with(|s| s.store.items.iter().find(|i| i.id == id).cloned()) else { return };
        let image_path: Vec<String> =
            item.image_file.iter().map(|f| service::data_dir().join("images").join(f).to_string_lossy().into_owned()).collect();
        let res = match item.kind {
            ClipKind::Text | ClipKind::Link | ClipKind::Color => dragout::drag(DragPayload::Text(item.text.as_deref().unwrap_or("")), DROPEFFECT_COPY),
            ClipKind::Files => dragout::drag(DragPayload::Files(&item.files), DROPEFFECT_COPY),
            ClipKind::Image => dragout::drag(DragPayload::Files(&image_path), DROPEFFECT_COPY),
        };
        if let Err(e) = res {
            log::debug(&format!("drag out failed: {e}"));
        }
    }

    fn draw_head(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mut x = r.x;
        for (label, kind) in TABS {
            let label = tr(label);
            let on = self.tab == kind;
            let st = TextStyle {
                size: 11.5,
                weight: 600,
                color: if on { theme.text } else { theme.subtext },
                align: Align::Center,
                ..TextStyle::default()
            };
            let w = 12.0 + p.text_width(label, &st).ceil();
            let pill = RectF { x, y: r.y, w, h: r.h };
            if on {
                p.round_rect(pill, r.h / 2.0, faint(theme.text, 0x1F));
            }
            p.text(label, pill, &st);
            hits.push(HitRegion { rect: pill, action: Action::Clip(ClipAction::Tab(kind)), drag: false });
            x += w + 2.0;
        }
        // Right side: pause, clear, search.
        let right = r.x + r.w;
        let armed = clear_confirmed(self.clear_armed, tick_ms());
        let clear = if armed {
            let st = TextStyle { size: 11.0, weight: 600, color: DANGER, align: Align::Center, ..TextStyle::default() };
            let words = tr("Clear unpinned?");
            let w = (p.text_width(words, &st).ceil() + 20.0).max(104.0);
            let c = RectF { x: right - w, y: r.y, w, h: r.h };
            p.round_rect(c, r.h / 2.0, faint(DANGER, 0x33));
            p.text(words, c, &st);
            c
        } else {
            let c = RectF { x: right - 24.0, y: r.y, w: 24.0, h: r.h };
            p.icon(GLYPH_DELETE, c, 12.0, theme.subtext);
            c
        };
        hits.push(HitRegion { rect: clear, action: Action::Clip(ClipAction::ClearUnpinned), drag: false });
        let pause = RectF { x: clear.x - 26.0, w: 24.0, ..clear };
        let paused = service::with(|s| s.paused);
        let queue_len = service::with(|s| s.queue.len());
        let (g, c) = if paused { (GLYPH_RECORD, theme.accent) } else { (GLYPH_PAUSE, theme.subtext) };
        p.icon(g, pause, 12.0, c);
        hits.push(HitRegion { rect: pause, action: Action::Clip(ClipAction::TogglePause), drag: false });
        let search = RectF { x: pause.x - 6.0 - SEARCH_W, y: r.y, w: SEARCH_W, h: r.h };
        p.round_rect(search, r.h / 2.0, faint(theme.text, if self.search.active() { 0x24 } else { 0x14 }));
        p.icon(GLYPH_SEARCH, RectF { x: search.x + 6.0, w: 18.0, ..search }, 11.0, theme.subtext);
        let field = RectF { x: search.x + 26.0, w: search.w - 32.0, ..search };
        self.search.draw(p, field, tr("Search"), 12.0);
        hits.push(HitRegion { rect: search, action: Action::Clip(ClipAction::FocusSearch), drag: false });
        if queue_len > 0 {
            let room = search.x - x - 8.0;
            if room >= 68.0 {
                let lbl = format!("Fila ({queue_len})");
                let st = TextStyle { size: 11.0, weight: 700, color: Rgba(0x12, 0x14, 0x1C, 0xFF), align: Align::Center, ..TextStyle::default() };
                let qw = (p.text_width(&lbl, &st).ceil() + 18.0).min(room - 24.0).max(48.0);
                let clear_q = RectF { x: search.x - 6.0 - 20.0, y: r.y + 3.0, w: 20.0, h: r.h - 6.0 };
                let qp = RectF { x: clear_q.x - qw - 4.0, y: r.y, w: qw, h: r.h };
                p.round_rect(qp, r.h / 2.0, theme.accent);
                p.text(&lbl, qp, &st);
                p.round_rect(clear_q, clear_q.h / 2.0, faint(theme.text, 0x1C));
                p.icon('\u{E711}', clear_q, 9.0, theme.subtext);
                hits.push(HitRegion { rect: qp, action: Action::Clip(ClipAction::PasteNext), drag: false });
                hits.push(HitRegion { rect: clear_q, action: Action::Clip(ClipAction::ClearQueue), drag: false });
            }
        } else if paused {
            let note = RectF { x: x + 6.0, w: search.x - x - 12.0, ..r };
            p.text(tr("Paused"), note, &TextStyle { size: 11.0, weight: 600, color: theme.accent, ..TextStyle::default() });
        }
    }

    fn draw_card(&self, p: &mut Painter, r: RectF, it: &ClipItem, now: i64, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, CARD_R, faint(theme.text, 0x12));
        let body = RectF { x: r.x + 10.0, y: r.y + 10.0, w: r.w - 20.0, h: r.h - FOOT_H - 12.0 };
        hits.push(HitRegion { rect: RectF { h: r.h - FOOT_H, ..r }, action: Action::Clip(ClipAction::Copy(it.id)), drag: false });
        match it.kind {
            ClipKind::Image => match self.thumbs.get(&it.id) {
                Some(b) => p.image(b, RectF { x: r.x + 4.0, y: r.y + 4.0, w: r.w - 8.0, h: r.h - FOOT_H - 6.0 }, CARD_R - 4.0),
                None => p.icon(GLYPH_IMAGE, body, 22.0, theme.subtext),
            },
            ClipKind::Text | ClipKind::Link | ClipKind::Color if it.private => {
                p.icon(GLYPH_LOCK, RectF { w: 20.0, h: 20.0, ..body }, 14.0, theme.accent);
                let dots = TextStyle { size: 16.0, weight: 700, color: theme.text, ..TextStyle::default() };
                p.text(&"\u{2022}".repeat(8), RectF { y: body.y + 28.0, h: 22.0, ..body }, &dots);
                let st = TextStyle { size: 11.0, color: theme.subtext, ellipsis: false, ..TextStyle::default() };
                p.text(tr("Hidden (password). Click to copy it again."), RectF { y: body.y + 54.0, h: body.h - 54.0, ..body }, &st);
            }
            ClipKind::Text => {
                let st = TextStyle { size: 12.0, color: theme.text, ellipsis: false, ..TextStyle::default() };
                let t: String = it.text.as_deref().unwrap_or("").chars().take(400).collect();
                p.text(t.trim(), body, &st);
            }
            ClipKind::Link => {
                let url = it.text.as_deref().unwrap_or("").trim();
                p.icon(GLYPH_LINK, RectF { w: 20.0, h: 20.0, ..body }, 14.0, theme.accent);
                let host = TextStyle { size: 13.0, weight: 700, color: theme.text, ..TextStyle::default() };
                p.text(link_host(url), RectF { y: body.y + 24.0, h: 20.0, ..body }, &host);
                let st = TextStyle { size: 11.0, color: theme.accent, ellipsis: false, ..TextStyle::default() };
                p.text(url, RectF { y: body.y + 46.0, h: body.h - 46.0, ..body }, &st);
            }
            ClipKind::Color => {
                let raw = it.text.as_deref().unwrap_or("").trim();
                let (cr, cg, cb) = parse_color_text(raw).unwrap_or((0x88, 0x88, 0x88));
                let swatch = RectF { x: body.x, y: body.y, w: body.w, h: 48.0 };
                p.round_rect(swatch, 10.0, Rgba(cr, cg, cb, 0xFF));
                p.round_rect_stroke(swatch, 10.0, 1.0, faint(theme.text, 0x28));
                let hex = format!("#{cr:02X}{cg:02X}{cb:02X}");
                let hst = TextStyle { size: 13.0, weight: 700, color: theme.text, mono: true, ..TextStyle::default() };
                p.text(&hex, RectF { y: swatch.y + swatch.h + 8.0, h: 18.0, ..body }, &hst);
                let rgb = format!("rgb({cr}, {cg}, {cb})");
                let rst = TextStyle { size: 10.5, color: theme.subtext, mono: true, ellipsis: true, ..TextStyle::default() };
                p.text(&rgb, RectF { y: swatch.y + swatch.h + 27.0, h: 16.0, ..body }, &rst);
            }
            ClipKind::Files => {
                let icon = RectF { x: body.x, y: body.y, w: 32.0, h: 32.0 };
                match self.thumbs.get(&it.id) {
                    Some(b) => p.image(b, icon, 0.0),
                    None => p.icon(GLYPH_FILES, icon, 22.0, theme.accent),
                }
                let first = it.files.first().map_or("", |f| file_name(f));
                let name = TextStyle { size: 12.0, weight: 600, color: theme.text, ellipsis: false, ..TextStyle::default() };
                p.text(first, RectF { y: body.y + 38.0, h: 34.0, ..body }, &name);
                if it.files.len() > 1 {
                    let more = trf("+{} more", &[&(it.files.len() - 1)]);
                    let st = TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() };
                    p.text(&more, RectF { y: body.y + 74.0, h: 16.0, ..body }, &st);
                }
            }
        }
        // Numbered badge when queued for sequential paste.
        if let Some(pos) = service::with(|s| s.queue_pos(it.id)) {
            let tag = format!("#{}", pos + 1);
            let bst = TextStyle { size: 10.0, weight: 700, color: Rgba(0x12, 0x14, 0x1C, 0xFF), align: Align::Center, ..TextStyle::default() };
            let bw = (p.text_width(&tag, &bst).ceil() + 10.0).max(22.0);
            let br = RectF { x: r.x + r.w - bw - 6.0, y: r.y + 6.0, w: bw, h: 18.0 };
            p.round_rect(br, 9.0, theme.accent);
            p.text(&tag, br, &bst);
        }
        // Footer: kind + age, `···` menu, pin and delete.
        let foot = RectF { x: r.x + 10.0, y: r.y + r.h - FOOT_H, w: r.w - 14.0, h: FOOT_H - 4.0 };
        let glyph = match it.kind {
            ClipKind::Text => GLYPH_TEXT,
            ClipKind::Link => GLYPH_LINK,
            ClipKind::Color => GLYPH_COLOR,
            ClipKind::Image => GLYPH_IMAGE,
            ClipKind::Files => GLYPH_FILES,
        };
        p.icon(glyph, RectF { w: 14.0, ..foot }, 10.0, theme.subtext);
        let age = TextStyle { size: 10.5, weight: 600, color: theme.subtext, ..TextStyle::default() };
        p.text(&relative_time(now, it.at_ms), RectF { x: foot.x + 18.0, w: 34.0, ..foot }, &age);
        let del = RectF { x: foot.x + foot.w - 22.0, w: 22.0, ..foot };
        p.icon(GLYPH_DELETE, del, 11.0, theme.subtext);
        hits.push(HitRegion { rect: del, action: Action::Clip(ClipAction::Delete(it.id)), drag: false });
        let pin = RectF { x: del.x - 22.0, ..del };
        let (g, c) = if it.pinned { (GLYPH_PINNED, theme.accent) } else { (GLYPH_PIN, theme.subtext) };
        p.icon(g, pin, 11.0, c);
        hits.push(HitRegion { rect: pin, action: Action::Clip(ClipAction::Pin(it.id, !it.pinned)), drag: false });
        let more = RectF { x: pin.x - 22.0, ..pin };
        p.icon(GLYPH_MORE, more, 11.5, theme.subtext);
        hits.push(HitRegion { rect: more, action: Action::Clip(ClipAction::Menu(it.id)), drag: false });
    }

    fn draw_empty(&self, p: &mut Painter, r: RectF) {
        let theme = p.theme.clone();
        let mid = r.y + r.h / 2.0;
        p.icon(GLYPH_EMPTY, RectF { y: mid - 46.0, h: 30.0, ..r }, 22.0, theme.subtext);
        let (title, sub) = if self.search.text.is_empty() {
            (tr("Nothing copied yet"), tr("Copy text, links, pictures or files and they show up here"))
        } else {
            (tr("No matches"), tr("Try another word, or another tab"))
        };
        let t = TextStyle { size: 14.0, weight: 700, color: theme.text, align: Align::Center, ..TextStyle::default() };
        p.text(title, RectF { y: mid - 10.0, h: 20.0, ..r }, &t);
        let s = TextStyle { size: 12.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
        p.text(sub, RectF { y: mid + 12.0, h: 18.0, ..r }, &s);
    }
}

impl Panel for ClipPanel {
    fn id(&self) -> PanelId {
        PanelId::Clipboard
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        let ids: Vec<u64> = service::with(|s| s.store.items.iter().take(MAX_THUMBS).map(|i| i.id).collect());
        for id in ids {
            self.load_thumb(id, ctx.dev);
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.search.release();
        self.clear_armed = None;
        service::with_mut(|s| s.save(true));
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let head = RectF { h: HEAD_H, ..area };
        self.draw_head(p, head, hits);
        let strip = RectF { y: area.y + HEAD_H + 10.0, h: area.h - HEAD_H - 12.0, ..area };
        let shown: Vec<ClipItem> = service::with(|s| s.store.search(&self.search.text, self.tab).into_iter().cloned().collect());
        if shown.is_empty() {
            self.draw_empty(p, strip);
            return;
        }
        self.scroll = clamp_scroll(self.scroll, shown.len(), CARD_W, CARD_GAP, strip.w);
        crate::ui::scroll::report(strip, self.scroll, shown.len() as f32 * (CARD_W + CARD_GAP) - CARD_GAP, true, WHEEL_STEP);
        let now = now_unix_ms();
        p.push_clip(strip);
        for (i, it) in shown.iter().enumerate() {
            let x = strip.x + i as f32 * (CARD_W + CARD_GAP) - self.scroll;
            if x + CARD_W < strip.x || x > strip.x + strip.w {
                continue;
            }
            self.draw_card(p, RectF { x, w: CARD_W, ..strip }, it, now, hits);
        }
        p.pop_clip();
        // Cards cut off at the edges must not take clicks outside the strip.
        hits.retain(|h| !matches!(h.action, Action::Clip(_)) || h.rect.y < strip.y || overlaps(h.rect, strip));
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Clip(a) = a else { return false };
        match a {
            ClipAction::Tab(k) => {
                self.tab = *k;
                self.scroll = 0.0;
            }
            ClipAction::FocusSearch => self.search.focus(ctx.hwnd),
            ClipAction::Copy(id) => {
                self.search.release();
                if service::with_mut(|s| s.copy_back(*id, ctx.hwnd)) {
                    let (fg, class) = watch::foreground();
                    if watch::should_paste(ctx.cfg.clipboard.paste_on_click, class.as_deref(), fg == ctx.hwnd) {
                        watch::send_paste();
                    }
                    super::popup::refresh_if_open();
                }
            }
            ClipAction::Menu(id) => self.open_card_menu(*id, ctx),
            ClipAction::PasteNext => {
                service::with_mut(|s| s.paste_next(ctx.hwnd, &ctx.cfg.clipboard, ctx.tx, None));
                super::popup::refresh_if_open();
            }
            ClipAction::ClearQueue => {
                service::with_mut(|s| s.clear_queue());
                super::popup::refresh_if_open();
            }
            ClipAction::SkipApp(id) => {
                let gone = service::with_mut(|s| s.skip_app(*id, &ctx.cfg.clipboard));
                for gid in gone {
                    self.thumbs.remove(&gid);
                }
                super::popup::refresh_if_open();
            }
            ClipAction::Pin(id, on) => {
                service::with_mut(|s| s.pin(*id, *on));
                super::popup::refresh_if_open();
            }
            ClipAction::Delete(id) => {
                service::with_mut(|s| s.remove(*id));
                self.thumbs.remove(id);
                super::popup::refresh_if_open();
            }
            ClipAction::ClearUnpinned => {
                if !clear_confirmed(self.clear_armed, tick_ms()) {
                    self.clear_armed = Some(tick_ms());
                    return true;
                }
                self.clear_armed = None;
                service::with_mut(|s| s.clear_unpinned());
                self.thumbs.clear();
                super::popup::refresh_if_open();
            }
            ClipAction::TogglePause => {
                service::with_mut(|s| s.paused = !s.paused);
                super::popup::refresh_if_open();
            }
            ClipAction::DragStart(id) => self.drag_out(*id),
        }
        true
    }

    fn on_right_click(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        if let Action::Clip(ClipAction::Copy(id)) = a {
            self.open_card_menu(*id, ctx);
            return true;
        }
        false
    }

    fn holds_open(&self) -> bool {
        self.search.active() || self.menu_open
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        if matches!(e, AppEvent::ClipPasteNext) {
            return service::with_mut(|s| s.paste_next(ctx.hwnd, &ctx.cfg.clipboard, ctx.tx, None));
        }
        if !matches!(e, AppEvent::ClipboardChanged) || !ctx.cfg.clipboard.enabled {
            return false;
        }
        if let Some(top_id) = service::with(|s| s.store.items.first().map(|i| i.id)) {
            self.load_thumb(top_id, ctx.dev);
        }
        self.scroll = 0.0;
        true
    }

    fn on_char(&mut self, c: char, _ctx: &mut Ctx) -> bool {
        if !self.search.active() {
            return false;
        }
        if c == '\u{1b}' && self.search.text.is_empty() {
            self.search.release();
            return true;
        }
        self.search.type_char(c);
        self.scroll = 0.0;
        true
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, v: f32) {
        self.scroll = v;
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        self.scroll -= delta as f32 / 120.0 * WHEEL_STEP;
        true
    }
}

impl Drop for ClipPanel {
    fn drop(&mut self) {
        service::with_mut(|s| s.save(true));
    }
}

fn overlaps(a: RectF, b: RectF) -> bool {
    a.x < b.x + b.w && a.x + a.w > b.x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_times_read_naturally() {
        let now = 10_000_000;
        assert_eq!(relative_time(now, now - 5_000), "now");
        assert_eq!(relative_time(now, now - 3 * 60_000), "3m");
        assert_eq!(relative_time(now, now - 5 * 3_600_000), "5h");
        assert_eq!(relative_time(now + 3 * 86_400_000, now), "3d");
        assert_eq!(relative_time(now, now + 1_000), "now", "clock skew");
    }

    #[test]
    fn scroll_stays_within_the_strip() {
        // 5 cards of 100 + 10 gap = 540 wide content; 300 view.
        assert_eq!(clamp_scroll(-50.0, 5, 100.0, 10.0, 300.0), 0.0);
        assert_eq!(clamp_scroll(1000.0, 5, 100.0, 10.0, 300.0), 240.0);
        assert_eq!(clamp_scroll(100.0, 5, 100.0, 10.0, 300.0), 100.0);
        assert_eq!(clamp_scroll(100.0, 2, 100.0, 10.0, 300.0), 0.0, "fits: no scroll");
    }

    #[test]
    fn clear_needs_a_second_click_soon_after_the_first() {
        assert!(!clear_confirmed(None, 5_000));
        assert!(clear_confirmed(Some(5_000), 6_000));
        assert!(!clear_confirmed(Some(5_000), 5_000 + CLEAR_CONFIRM_MS + 1));
    }

    #[test]
    fn link_host_strips_scheme_path_and_www() {
        assert_eq!(link_host("https://www.example.com/a/b?c"), "example.com");
        assert_eq!(link_host("http://x.y:8080"), "x.y:8080");
        assert_eq!(link_host("https://sub.site.io"), "sub.site.io");
    }

    #[test]
    fn sequential_queue_toggles_orders_and_prunes_stale_ids() {
        service::with_mut(|s| {
            let old = std::mem::take(&mut s.store.items);
            let old_q = std::mem::take(&mut s.queue);
            s.store.items = vec![
                ClipItem { id: 1, kind: ClipKind::Text, text: Some("one".into()), files: vec![], image_file: None, pinned: false, at_ms: 1, private: false, app: None },
                ClipItem { id: 2, kind: ClipKind::Color, text: Some("#D9B9AE".into()), files: vec![], image_file: None, pinned: false, at_ms: 2, private: false, app: None },
                ClipItem { id: 3, kind: ClipKind::Text, text: Some("three".into()), files: vec![], image_file: None, pinned: false, at_ms: 3, private: false, app: None },
            ];
            assert!(s.toggle_queue(1));
            assert!(s.toggle_queue(2));
            assert!(s.toggle_queue(3));
            assert!(!s.toggle_queue(2));
            assert_eq!(s.queue.iter().copied().collect::<Vec<_>>(), vec![1, 3]);
            s.store.remove(1);
            s.prune_queue();
            assert_eq!(s.queue.iter().copied().collect::<Vec<_>>(), vec![3]);
            s.store.items = old;
            s.queue = old_q;
        });
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_clipboard() {
        use crate::ui::painter::shot;
        let now = now_unix_ms();
        let item = |id: u64, kind, text: &str, ago: i64, pinned| ClipItem { id, kind, text: Some(text.into()), files: Vec::new(), image_file: None, pinned, at_ms: now - ago * 60_000, private: false , app: None};
        let mut c = ClipPanel::new();
        service::with_mut(|s| {
            s.store = crate::clipboard::store::ClipStore::new(50);
            s.store.items = vec![
                item(1, ClipKind::Text, "Bread, olive oil, tomatoes and two lemons for Friday", 1, false),
                ClipItem { text: None, image_file: Some("x".into()), ..item(2, ClipKind::Image, "", 6, false) },
                item(3, ClipKind::Link, "https://github.com/Rover1218/PixelPerch", 14, true),
                ClipItem { text: None, files: vec!["D:\\Trip\\Plan.pdf".into()], ..item(4, ClipKind::Files, "", 50, false) },
                item(5, ClipKind::Text, "The train leaves at 9:42 from platform 3", 200, false),
            ];
        });
        shot::tab(PanelId::Clipboard, |p, area, hits| {
            c.thumbs.insert(2, shot::landscape(p, 320, 200, 1));
            c.draw(p, area, hits);
        });
    }
}
