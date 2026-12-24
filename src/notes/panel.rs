//! The Notes tab: Obsidian-compatible `.md` & `.canvas` Vault at the left,
//! quick Markdown editor or Canvas summary at the right, with 1-click Vault
//! folder switching and Expand hook for the standalone Studio window.

use std::path::PathBuf;

use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

use crate::clipboard::panel::{clear_confirmed, now_unix_ms, relative_time, tick_ms};
use crate::config::Rgba;
use crate::events::{AppEvent, EventSender};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::textbox::TextBox;
use crate::vault::canvas::load_canvas;
use crate::vault::{
    self, FileKind, VaultConfig, VaultIndex, ensure_default_vault, migrate_legacy_notes_if_needed, safe_join, vault_display_name,
};

const LIST_W: f32 = 166.0;
const GAP: f32 = 10.0;
const TOP_H: f32 = 28.0;
const ROW_H: f32 = 28.0;
const ROW_GAP: f32 = 3.0;
const RADIUS: f32 = 14.0;
const PAD: f32 = 12.0;
const FOOT_H: f32 = 24.0;
const TEXT: f32 = 13.5;
const WHEEL_STEP: f32 = 31.0;
/// What was written is kept this long after at the latest.
const SAVE_MS: u64 = 1000;
const DANGER: Rgba = Rgba(0xFF, 0x6B, 0x62, 0xFF);

const GLYPH_NEW: char = '\u{E710}';
const GLYPH_DELETE: char = '\u{E74D}';
const GLYPH_FOLDER: char = '\u{E8B7}';
const GLYPH_NOTE: char = '\u{E70B}';
const GLYPH_CANVAS: char = '\u{E8A9}';
const GLYPH_REFRESH: char = '\u{E72C}';
const GLYPH_EXPAND: char = '\u{E740}';
const GLYPH_DAILY: char = '\u{E787}';

#[derive(Clone, Debug, PartialEq)]
pub enum NoteAction {
    New,
    DailyNote,
    Open(usize),
    /// The open one; only the second click does it.
    Delete,
    /// Open native folder picker to switch Vault (or connect an existing Obsidian vault).
    PickVault,
    Refresh,
    OpenFolder,
    Expand,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct VaultNoteRow {
    rel_path: Option<String>,
    title: String,
    kind: FileKind,
    at_ms: i64,
    backlinks: usize,
}

#[derive(Clone, Debug)]
struct CanvasSummary {
    title: String,
    nodes: usize,
    edges: usize,
}

#[derive(Default)]
pub struct NotesPanel {
    root: Option<PathBuf>,
    rows: Vec<VaultNoteRow>,
    open: usize,
    text: TextBox,
    canvas: Option<CanvasSummary>,
    dirty: bool,
    saved_at: u64,
    delete_armed: Option<u64>,
    scroll: f32,
    list: RectF,
    over_list: bool,
    picking_folder: bool,
    tx: Option<EventSender>,
}


fn draft_title(text: &str) -> String {
    let first = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.trim_start_matches('#').trim())
        .filter(|l| !l.is_empty());
    first.unwrap_or(tr("New note")).to_string()
}

impl NotesPanel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Loads a Vault folder into the panel (rescanning `.md` & `.canvas` files and backlinks).
    pub fn load_vault(&mut self, root: PathBuf) {
        self.root = Some(root);
        self.dirty = false;
        self.scroll = 0.0;
        self.reload_from_disk(None);
    }

    fn reload_from_disk(&mut self, prefer_rel: Option<&str>) {
        let Some(root) = self.root.clone() else { return };
        let keep_rel = prefer_rel
            .map(str::to_string)
            .or_else(|| self.rows.get(self.open).and_then(|r| r.rel_path.clone()));

        let index = VaultIndex::scan(&root);
        let mut rows: Vec<VaultNoteRow> = index
            .entries
            .iter()
            .filter(|e| matches!(e.kind, FileKind::Markdown | FileKind::Canvas))
            .map(|e| VaultNoteRow {
                rel_path: Some(e.rel_path.clone()),
                title: e.title.clone(),
                kind: e.kind,
                at_ms: e.modified_ms,
                backlinks: index.backlinks(&e.rel_path).len(),
            })
            .collect();

        if rows.is_empty() {
            rows.push(VaultNoteRow {
                rel_path: None,
                title: tr("New note").to_string(),
                kind: FileKind::Markdown,
                at_ms: now_unix_ms(),
                backlinks: 0,
            });
        }

        let target_idx = keep_rel
            .as_deref()
            .and_then(|rel| rows.iter().position(|r| r.rel_path.as_deref() == Some(rel)))
            .unwrap_or(0);
        self.rows = rows;
        self.open_item(target_idx);
    }

    fn open_item(&mut self, i: usize) {
        if self.rows.is_empty() {
            self.rows.push(VaultNoteRow {
                rel_path: None,
                title: tr("New note").to_string(),
                kind: FileKind::Markdown,
                at_ms: now_unix_ms(),
                backlinks: 0,
            });
        }
        self.open = i.min(self.rows.len() - 1);
        self.delete_armed = None;
        let row = self.rows[self.open].clone();
        match (row.kind, row.rel_path.as_deref(), self.root.as_deref()) {
            (FileKind::Canvas, Some(rel), Some(root)) => {
                self.text.set("");
                let (nodes, edges) = safe_join(root, rel)
                    .and_then(|p| load_canvas(&p).ok())
                    .map_or((0, 0), |doc| (doc.nodes.len(), doc.edges.len()));
                self.canvas = Some(CanvasSummary { title: row.title, nodes, edges });
            }
            (_, Some(rel), Some(root)) => {
                self.canvas = None;
                let body = safe_join(root, rel)
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .unwrap_or_default();
                self.text.set(&body);
            }
            _ => {
                self.canvas = None;
                self.text.set("");
            }
        }
        self.dirty = false;
    }

    /// Captures edits from the `TextBox` into the active `.md` row.
    fn written(&mut self) {
        if self.canvas.is_some() {
            return;
        }
        let Some(row) = self.rows.get_mut(self.open) else { return };
        row.title = draft_title(self.text.text());
        row.at_ms = now_unix_ms();
        self.dirty = true;
    }

    fn save(&mut self, at_once: bool) {
        if !self.dirty || self.canvas.is_some() {
            return;
        }
        if !at_once && tick_ms().saturating_sub(self.saved_at) < SAVE_MS {
            return;
        }
        let Some(root) = self.root.clone() else { return };
        let Some(row) = self.rows.get(self.open).cloned() else { return };
        let body = self.text.text().to_string();

        if row.rel_path.is_none() && body.trim().is_empty() {
            self.dirty = false;
            return;
        }

        let rel = row.rel_path.unwrap_or_else(|| vault::unique_note_name(&root, &body));
        self.saved_at = tick_ms();
        match vault::write_note(&root, &rel, &body) {
            Ok(_) => {
                if let Some(cur) = self.rows.get_mut(self.open) {
                    cur.rel_path = Some(rel.clone());
                    cur.title = draft_title(&body);
                    cur.at_ms = now_unix_ms();
                }
                self.dirty = false;
                if let Some(tx) = &self.tx {
                    tx.send(AppEvent::VaultChanged);
                }
            }
            Err(e) => log::debug(&format!("saving vault note failed: {e}")),
        }
    }

    fn new_note(&mut self) {
        self.save(true);
        // Reuse existing unsaved blank draft if present
        if let Some(pos) = self.rows.iter().position(|r| r.rel_path.is_none()) {
            self.scroll = 0.0;
            self.open_item(pos);
            return;
        }
        self.rows.insert(
            0,
            VaultNoteRow {
                rel_path: None,
                title: tr("New note").to_string(),
                kind: FileKind::Markdown,
                at_ms: now_unix_ms(),
                backlinks: 0,
            },
        );
        self.scroll = 0.0;
        self.open_item(0);
    }

    fn delete(&mut self) {
        if !clear_confirmed(self.delete_armed, tick_ms()) {
            self.delete_armed = Some(tick_ms());
            return;
        }
        self.delete_armed = None;
        let removed = self.rows.remove(self.open);
        if let (Some(root), Some(rel)) = (&self.root, removed.rel_path.as_deref()) {
            if let Err(e) = vault::delete_note(root, rel) {
                log::debug(&format!("deleting vault note failed: {e}"));
            }
        }
        self.dirty = false;
        self.open_item(self.open);
        if let Some(tx) = &self.tx {
            tx.send(AppEvent::VaultChanged);
        }
    }

    fn vault_label(&self) -> String {
        self.root
            .as_deref()
            .map(vault_display_name)
            .unwrap_or_else(|| tr("Vault").to_string())
    }

    fn draw_list(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        // Top row: Vault folder selector pill + Daily Note button + compact New note button
        let add_w = TOP_H;
        let vault_r = RectF { w: (r.w - add_w * 2.0 - 10.0).max(52.0), h: TOP_H, ..r };
        p.panel_button(vault_r, false);
        p.icon(GLYPH_FOLDER, RectF { x: vault_r.x + 8.0, w: 15.0, ..vault_r }, 11.5, theme.accent);
        p.text(
            &self.vault_label(),
            RectF { x: vault_r.x + 28.0, w: (vault_r.w - 34.0).max(20.0), ..vault_r },
            &TextStyle { size: 12.0, weight: 600, color: theme.text, ..TextStyle::default() },
        );
        hits.push(HitRegion { rect: vault_r, action: Action::Note(NoteAction::PickVault), drag: false });

        let daily_r = RectF { x: vault_r.x + vault_r.w + 5.0, y: r.y, w: add_w, h: TOP_H };
        p.panel_button(daily_r, false);
        p.icon(GLYPH_DAILY, daily_r, 11.5, theme.accent);
        hits.push(HitRegion { rect: daily_r, action: Action::Note(NoteAction::DailyNote), drag: false });

        let add_r = RectF { x: daily_r.x + daily_r.w + 5.0, y: r.y, w: add_w, h: TOP_H };
        p.panel_button(add_r, true);
        p.icon(GLYPH_NEW, add_r, 12.0, p.panel_button_ink(true));
        hits.push(HitRegion { rect: add_r, action: Action::Note(NoteAction::New), drag: false });

        let list = RectF { y: r.y + TOP_H + 6.0, h: (r.h - TOP_H - 6.0).max(0.0), ..r };
        self.list = list;
        let all = (self.rows.len() as f32 * (ROW_H + ROW_GAP) - ROW_GAP).max(0.0);
        self.scroll = self.scroll.min(all - list.h).max(0.0);
        crate::ui::scroll::report(list, self.scroll, all, false, WHEEL_STEP);

        p.push_clip(list);
        for (i, row_item) in self.rows.iter().enumerate() {
            let row = RectF { y: list.y + i as f32 * (ROW_H + ROW_GAP) - self.scroll, h: ROW_H, ..list };
            if row.y + row.h <= list.y || row.y >= list.y + list.h {
                continue;
            }
            let on = i == self.open;
            let rr = p.style().control_radius.min(9.0);
            if on {
                p.round_rect(row, rr, p.active_fill());
            }
            let glyph = if row_item.kind == FileKind::Canvas { GLYPH_CANVAS } else { GLYPH_NOTE };
            let icon_c = if on { p.active_ink() } else if row_item.kind == FileKind::Canvas { theme.accent } else { theme.subtext };
            p.icon(glyph, RectF { x: row.x + 8.0, w: 14.0, ..row }, 11.0, icon_c);
            let color = if on { p.active_ink() } else { theme.subtext };
            p.text(
                &row_item.title,
                RectF { x: row.x + 26.0, w: (row.w - 34.0).max(20.0), ..row },
                &TextStyle { size: 12.2, weight: if on { 600 } else { 400 }, color, ..TextStyle::default() },
            );
            let top = row.y.max(list.y);
            let seen = RectF { y: top, h: (row.y + row.h).min(list.y + list.h) - top, ..row };
            hits.push(HitRegion { rect: seen, action: Action::Note(NoteAction::Open(i)), drag: false });
        }
        p.pop_clip();
    }

    fn draw_note(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.panel_card(r);
        let foot = RectF { x: r.x + PAD, y: r.y + r.h - FOOT_H - 6.0, w: r.w - 2.0 * PAD, h: FOOT_H };
        let area = RectF { x: r.x + PAD, y: r.y + PAD - 2.0, w: r.w - 2.0 * PAD, h: (foot.y - r.y - PAD - 2.0).max(20.0) };

        if let Some(c) = &self.canvas {
            let cy = area.y + area.h * 0.25;
            p.icon(GLYPH_CANVAS, RectF { x: area.x, y: cy - 6.0, w: area.w, h: 28.0 }, 24.0, theme.accent);
            p.text(&c.title, RectF { x: area.x, y: cy + 26.0, w: area.w, h: 22.0 }, &TextStyle { size: 14.5, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() });
            let stats = format!("{} cards · {} edges", c.nodes, c.edges);
            p.text(&stats, RectF { x: area.x, y: cy + 50.0, w: area.w, h: 18.0 }, &TextStyle { size: 12.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() });
            let btn = RectF { x: area.x + (area.w - 116.0) / 2.0, y: cy + 78.0, w: 116.0, h: 28.0 };
            p.round_rect(btn, 14.0, theme.accent.with_alpha(0x3A));
            p.text(tr("Expand"), btn, &TextStyle { size: 12.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() });
            hits.push(HitRegion { rect: btn, action: Action::Note(NoteAction::Expand), drag: false });
        } else {
            self.text.draw(p, area, tr("Write Markdown here…"), TEXT);
        }

        let small = TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() };
        let armed = clear_confirmed(self.delete_armed, tick_ms());
        let right_reserved = if armed { 104.0 } else { 88.0 };

        if let Some(row) = self.rows.get(self.open)
            && (row.rel_path.is_some() || !self.text.text().trim().is_empty())
        {
            let now = now_unix_ms();
            let mut words = if self.dirty {
                "…".to_string()
            } else if now - row.at_ms < 60_000 {
                tr("Saved just now").to_string()
            } else {
                trf("Saved {} ago", &[&relative_time(now, row.at_ms)])
            };
            if row.backlinks > 0 {
                words.push_str(&format!(" · ⇄ {}", row.backlinks));
            }
            p.text(&words, RectF { w: (foot.w - right_reserved).max(40.0), ..foot }, &small);
        }

        if armed {
            let b = RectF { x: foot.x + foot.w - 96.0, w: 96.0, ..foot };
            p.round_rect(b, b.h / 2.0, DANGER.with_alpha(0x33));
            p.text(tr("Delete it?"), b, &TextStyle { weight: 600, color: DANGER, align: Align::Center, ..small });
            hits.push(HitRegion { rect: b, action: Action::Note(NoteAction::Delete), drag: false });
        } else {
            let btn_w = 24.0;
            let gap = 4.0;
            let del_r = RectF { x: foot.x + foot.w - btn_w, w: btn_w, ..foot };
            let exp_r = RectF { x: del_r.x - btn_w - gap, w: btn_w, ..foot };
            let ref_r = RectF { x: exp_r.x - btn_w - gap, w: btn_w, ..foot };
            p.icon(GLYPH_REFRESH, ref_r, 11.5, theme.subtext);
            p.icon(GLYPH_EXPAND, exp_r, 11.5, theme.accent);
            p.icon(GLYPH_DELETE, del_r, 12.0, theme.subtext);
            hits.push(HitRegion { rect: ref_r, action: Action::Note(NoteAction::Refresh), drag: false });
            hits.push(HitRegion { rect: exp_r, action: Action::Note(NoteAction::Expand), drag: false });
            hits.push(HitRegion { rect: del_r, action: Action::Note(NoteAction::Delete), drag: false });
        }
    }
}

impl Panel for NotesPanel {
    fn id(&self) -> PanelId {
        PanelId::Notes
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.tx = Some(ctx.tx.clone());
        if self.root.is_none() {
            let root = VaultConfig::load().active_root();
            ensure_default_vault(&root);
            migrate_legacy_notes_if_needed(&root);
            self.load_vault(root);
        } else if !self.dirty {
            self.reload_from_disk(None);
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.text.keys.release();
        self.save(true);
        self.scroll = 0.0;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.save(false);
        self.delete_armed = self.delete_armed.filter(|t| clear_confirmed(Some(*t), tick_ms()));
        self.draw_list(p, RectF { w: LIST_W, ..area }, hits);
        self.draw_note(p, RectF { x: area.x + LIST_W + GAP, w: (area.w - LIST_W - GAP).max(80.0), ..area }, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Note(a) = a else { return false };
        match a {
            NoteAction::New => {
                self.new_note();
                self.text.keys.focus(ctx.hwnd);
            }
            NoteAction::DailyNote => {
                self.save(true);
                let root = self.root.clone().unwrap_or_else(|| VaultConfig::load().active_root());
                ensure_default_vault(&root);
                if let Ok((_, rel)) = vault::ensure_daily_note(&root) {
                    self.root = Some(root);
                    self.reload_from_disk(Some(&rel));
                    ctx.tx.send(AppEvent::VaultChanged);
                }
            }
            NoteAction::Open(i) => {
                self.save(true);
                self.open_item(*i);
            }
            NoteAction::Delete => self.delete(),
            NoteAction::PickVault => {
                self.save(true);
                self.picking_folder = true;
                let picked = vault::pick_vault_folder(ctx.hwnd);
                self.picking_folder = false;
                if let Some(dir) = picked {
                    let mut cfg = VaultConfig::load();
                    cfg.set_root(dir.clone());
                    self.load_vault(dir);
                    ctx.tx.send(AppEvent::VaultChanged);
                }
            }
            NoteAction::Refresh => {
                self.save(true);
                self.reload_from_disk(None);
            }
            NoteAction::OpenFolder => {
                ctx.tx.send(AppEvent::OpenVaultStudio { rel_path: None });
            }
            NoteAction::Expand => {
                self.save(true);
                let rel_path = self.rows.get(self.open).and_then(|r| r.rel_path.clone());
                ctx.tx.send(AppEvent::OpenVaultStudio { rel_path });
            }
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, _ctx: &mut Ctx) -> bool {
        if matches!(e, AppEvent::VaultChanged) && !self.dirty {
            let latest_root = VaultConfig::load().active_root();
            if self.root.as_ref() != Some(&latest_root) {
                self.load_vault(latest_root);
            } else {
                self.reload_from_disk(None);
            }
            return true;
        }
        false
    }

    /// Only until what was written is kept, or the question is gone.
    fn tick_ms(&self) -> Option<u32> {
        (self.dirty || self.delete_armed.is_some()).then_some(500)
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if !self.text.keys.active() || self.canvas.is_some() {
            return false;
        }
        if c == '\u{1b}' {
            self.text.keys.release();
            return true;
        }
        self.text.on_char(c, ctx.hwnd);
        self.written();
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        if !self.text.keys.active() || self.canvas.is_some() {
            return false;
        }
        let meant = self.text.on_key(key);
        if meant {
            self.written();
        }
        meant
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.canvas.is_some() || !self.text.press(x, y) {
            return false;
        }
        self.text.keys.focus(ctx.hwnd);
        true
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        if self.canvas.is_none() {
            self.text.drag(x, y);
        }
    }

    fn on_hover(&mut self, x: f32, y: f32) {
        self.over_list = self.list.contains(x, y);
    }

    fn holds_open(&self) -> bool {
        self.text.keys.has_keyboard() || self.picking_folder
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, v: f32) {
        self.scroll = v;
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if self.over_list {
            self.scroll -= delta as f32 / 120.0 * WHEEL_STEP;
        } else if self.canvas.is_none() {
            self.text.on_wheel(delta);
        }
        true
    }
}

impl Drop for NotesPanel {
    fn drop(&mut self) {
        self.save(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::HWND;

    fn panel(name: &str) -> (PathBuf, NotesPanel) {
        let dir = std::env::temp_dir().join(format!("aurari_notes_panel_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut n = NotesPanel::new();
        n.load_vault(dir.clone());
        (dir, n)
    }

    fn write(n: &mut NotesPanel, s: &str) {
        s.chars().for_each(|c| n.text.on_char(c, HWND::default()));
        n.written();
    }

    fn titles(n: &NotesPanel) -> Vec<&str> {
        n.rows.iter().map(|r| r.title.as_str()).collect()
    }

    #[test]
    fn what_is_written_is_there_again_next_time() {
        let (dir, mut n) = panel("again");
        write(&mut n, "Milk");
        n.new_note();
        write(&mut n, "Call\nthe bank");
        drop(n);

        let mut n2 = NotesPanel::new();
        n2.load_vault(dir.clone());
        assert_eq!(titles(&n2).len(), 2);
        assert!(titles(&n2).contains(&"Call") && titles(&n2).contains(&"Milk"));
        assert!(dir.join("Milk.md").is_file() && dir.join("Call.md").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_ones_dont_pile_up_while_blank() {
        let (dir, mut n) = panel("blank");
        n.new_note();
        n.new_note();
        assert_eq!(n.rows.len(), 1);
        write(&mut n, "Alpha");
        n.new_note();
        assert_eq!((n.rows.len(), n.open), (2, 0));
        n.dirty = false;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_asks_first_and_opens_the_next() {
        let (dir, mut n) = panel("delete");
        write(&mut n, "a");
        n.new_note();
        write(&mut n, "b");
        n.save(true);
        n.reload_from_disk(Some("b.md"));
        n.delete();
        assert_eq!(n.rows.len(), 2);
        n.delete();
        assert_eq!((titles(&n), n.text.text()), (vec!["a"], "a"));
        n.delete();
        n.delete();
        assert_eq!((n.rows.len(), n.text.text()), (1, ""));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_notes() {
        let ago = |title: &str, m: i64| VaultNoteRow {
            rel_path: Some(format!("{title}.md")),
            title: title.into(),
            kind: FileKind::Markdown,
            at_ms: now_unix_ms() - m * 60_000,
            backlinks: 2,
        };
        let mut n = NotesPanel::new();
        n.rows = vec![
            ago("Trip to the hills", 2),
            ago("Design moodboard", 90),
            ago("Typography pairings", 60 * 26),
        ];
        n.text.set("# Trip to the hills\n\nTickets: coach B, seats 14 and 15\n[[Design moodboard]] #travel");
        crate::ui::painter::shot::tab(PanelId::Notes, |p, area, hits| n.draw(p, area, hits));
    }
}

#[cfg(feature = "design_lab")]
impl NotesPanel {
    /// Renders the real Notes tab layout for Design Lab & offscreen PNG export.
    pub fn paint_preview(p: &mut Painter, area: RectF) {
        let now = now_unix_ms();
        let mut n = NotesPanel::new();
        n.root = Some(PathBuf::from("Obsidian"));
        n.rows = vec![
            VaultNoteRow {
                rel_path: Some("Diário/2026-12-23.md".into()),
                title: "2026-12-23".into(),
                kind: FileKind::Markdown,
                at_ms: now - 120_000,
                backlinks: 2,
            },
            VaultNoteRow {
                rel_path: Some("Design System.md".into()),
                title: "Design System".into(),
                kind: FileKind::Markdown,
                at_ms: now - 3_600_000,
                backlinks: 4,
            },
            VaultNoteRow {
                rel_path: Some("Roadmap v1.3.canvas".into()),
                title: "Roadmap v1.3".into(),
                kind: FileKind::Canvas,
                at_ms: now - 7_200_000,
                backlinks: 1,
            },
        ];
        n.text.set("# 2026-12-23\n\n## Tarefas\n- [x] Clips flutuante (Alt+V)\n- [ ] Revisar [[Design System]]\n\n## Capturas\n- OCR nativo e Pin na tela");
        let mut hits = Vec::new();
        n.draw_list(p, RectF { w: LIST_W, ..area }, &mut hits);
        n.draw_note(p, RectF { x: area.x + LIST_W + GAP, w: (area.w - LIST_W - GAP).max(80.0), ..area }, &mut hits);
    }
}
