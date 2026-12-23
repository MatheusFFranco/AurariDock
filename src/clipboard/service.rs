//! Shared UI-thread clipboard service backing both the global `Alt+V` popup
//! and the optional Dynamic Island Clipboard tab. Single owner, zero locks,
//! zero background threads, 0% CPU when idle.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, MF_SEPARATOR, MF_STRING,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
};
use windows::core::{PCWSTR, w};

use super::imaging;
use super::store::{
    ClipItem, ClipKind, ClipStore, MAX_IMAGE_BYTES, MAX_IMAGE_DIR_BYTES, accept_text, classify_text,
    parse_color_text, prune_images,
};
use super::transforms;
use super::watch::{self, Captured, Payload};
use crate::clipboard::panel::now_unix_ms;
use crate::config::ClipboardCfg;
use crate::events::{AppEvent, EventSender};
use crate::log;

const SAVE_EVERY_MS: u64 = 1000;
pub const GLYPH_COLOR: char = '\u{E790}';
pub const GLYPH_TEXT: char = '\u{E8A5}';
pub const GLYPH_QUEUE: char = '\u{E8FD}';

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

/// Outcome of the shared card context menu so callers know whether to close/paste.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuOutcome {
    None,
    Changed,
    PasteSelected(u64),
}

pub fn data_dir() -> PathBuf {
    let d = crate::config::data_dir().join("clipboard");
    let _ = std::fs::create_dir_all(d.join("images"));
    d
}

fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

pub struct ClipService {
    pub store: ClipStore,
    next_id: u64,
    pub paused: bool,
    pub queue: VecDeque<u64>,
    dirty: bool,
    last_save: u64,
    max_items: usize,
}

thread_local! {
    static SERVICE: RefCell<Option<ClipService>> = const { RefCell::new(None) };
}

fn ensure_init(cell: &mut Option<ClipService>) -> &mut ClipService {
    cell.get_or_insert_with(|| {
        let max = ClipboardCfg::default().max_items;
        let store = ClipStore::load(&data_dir().join("history.json"), max);
        let next_id = store.items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        ClipService {
            store,
            next_id,
            paused: false,
            queue: VecDeque::new(),
            dirty: false,
            last_save: 0,
            max_items: max,
        }
    })
}

pub fn with<R>(f: impl FnOnce(&ClipService) -> R) -> R {
    SERVICE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let svc = ensure_init(&mut guard);
        f(svc)
    })
}

pub fn with_mut<R>(f: impl FnOnce(&mut ClipService) -> R) -> R {
    SERVICE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let svc = ensure_init(&mut guard);
        f(svc)
    })
}

impl ClipService {
    pub fn save(&mut self, force: bool) {
        if !self.dirty || (!force && tick_ms().saturating_sub(self.last_save) < SAVE_EVERY_MS) {
            return;
        }
        if let Err(e) = self.store.save(&data_dir().join("history.json")) {
            log::debug(&format!("clipboard save failed: {e}"));
            return;
        }
        self.dirty = false;
        self.last_save = tick_ms();
    }

    fn delete_files(&self, files: Vec<String>) {
        let images = data_dir().join("images");
        for f in files {
            let _ = std::fs::remove_file(images.join(&f));
        }
    }

    fn prune_image_dir(&mut self) {
        let images = data_dir().join("images");
        let sizes: Vec<(String, u64, bool, i64)> = self
            .store
            .items
            .iter()
            .filter_map(|i| {
                let f = i.image_file.clone()?;
                let len = std::fs::metadata(images.join(&f)).map(|m| m.len()).unwrap_or(0);
                Some((f, len, i.pinned, i.at_ms))
            })
            .collect();
        for f in prune_images(&sizes, MAX_IMAGE_DIR_BYTES) {
            if let Some(id) = self.store.items.iter().find(|i| i.image_file.as_deref() == Some(f.as_str())).map(|i| i.id) {
                self.store.remove(id);
            }
            let _ = std::fs::remove_file(images.join(&f));
        }
    }

    fn blank_item(&self, id: u64, kind: ClipKind) -> ClipItem {
        ClipItem {
            id,
            kind,
            text: None,
            files: Vec::new(),
            image_file: None,
            pinned: false,
            at_ms: now_unix_ms(),
            private: false,
            app: None,
        }
    }

    pub fn capture(&mut self, c: Captured, private: bool, app: Option<String>) -> Option<u64> {
        let id = self.next_id;
        let item = match c {
            Captured::Files(files) => ClipItem { files, ..self.blank_item(id, ClipKind::Files) },
            Captured::Text(t) if accept_text(&t) => {
                ClipItem { kind: classify_text(&t), text: Some(t), ..self.blank_item(id, ClipKind::Text) }
            }
            Captured::Text(_) => return None,
            Captured::Image(bytes) => {
                let png = match imaging::to_png(&bytes) {
                    Ok(p) if p.len() <= MAX_IMAGE_BYTES => p,
                    Ok(_) => return None,
                    Err(e) => {
                        log::debug(&format!("clipboard image skipped: {e}"));
                        return None;
                    }
                };
                let name = format!("{id}.png");
                if let Err(e) = std::fs::write(data_dir().join("images").join(&name), &png) {
                    log::debug(&format!("clipboard image save failed: {e}"));
                    return None;
                }
                ClipItem { image_file: Some(name), ..self.blank_item(id, ClipKind::Image) }
            }
        };
        self.next_id += 1;
        let dropped = self.store.add(ClipItem { private, app, ..item });
        self.delete_files(dropped);
        self.prune_image_dir();
        self.prune_queue();
        self.dirty = true;
        self.save(false);
        Some(id)
    }

    pub fn on_clipboard_update(&mut self, hwnd: HWND, cfg: &ClipboardCfg) -> bool {
        if !cfg.enabled {
            return false;
        }
        if self.max_items != cfg.max_items {
            self.max_items = cfg.max_items;
            self.store.set_max(self.max_items);
        }
        match watch::read(hwnd, self.paused, cfg.capture_private, &cfg.skip_apps) {
            Some((c, private, app)) => self.capture(c, private, app).is_some(),
            None => {
                self.save(false);
                false
            }
        }
    }

    pub fn copy_back(&mut self, id: u64, hwnd: HWND) -> bool {
        let Some(item) = self.store.items.iter().find(|i| i.id == id).cloned() else { return false };
        let res = match item.kind {
            ClipKind::Text | ClipKind::Link | ClipKind::Color => {
                watch::write(hwnd, Payload::Text(item.text.as_deref().unwrap_or("")))
            }
            ClipKind::Files => watch::write(hwnd, Payload::Files(&item.files)),
            ClipKind::Image => {
                let Some(f) = &item.image_file else { return false };
                match std::fs::read(data_dir().join("images").join(f)) {
                    Ok(png) => match imaging::png_to_dib(&png) {
                        Ok(dib) => watch::write(hwnd, Payload::Image { png: &png, dib: &dib }),
                        Err(e) => Err(e),
                    },
                    Err(e) => {
                        log::debug(&format!("clipboard image missing: {e}"));
                        return false;
                    }
                }
            }
        };
        if let Err(e) = res {
            log::debug(&format!("copy back failed: {e}"));
            return false;
        }
        if let Some(pos) = self.store.items.iter().position(|i| i.id == id) {
            let mut it = self.store.items.remove(pos);
            it.at_ms = now_unix_ms();
            self.store.items.insert(0, it);
            self.dirty = true;
            self.save(false);
        }
        true
    }

    pub fn pin(&mut self, id: u64, on: bool) {
        self.store.pin(id, on);
        self.dirty = true;
        self.save(false);
    }

    pub fn remove(&mut self, id: u64) -> Option<String> {
        let f = self.store.remove(id);
        self.delete_files(f.clone().into_iter().collect());
        self.prune_queue();
        self.dirty = true;
        self.save(false);
        f
    }

    pub fn clear_unpinned(&mut self) -> Vec<String> {
        let files = self.store.clear_unpinned();
        self.delete_files(files.clone());
        self.prune_queue();
        self.dirty = true;
        self.save(true);
        files
    }

    pub fn skip_app(&mut self, id: u64, cfg: &ClipboardCfg) -> Vec<u64> {
        let Some(app) = self.store.items.iter().find(|i| i.id == id).and_then(|i| i.app.clone()) else {
            return Vec::new();
        };
        let mut skip = cfg.skip_apps.clone();
        if !skip.contains(&app) {
            skip.push(app.clone());
        }
        if let Err(e) = crate::settings::edit::save_key("clipboard", "skip_apps", &crate::settings::edit::toml_array(&skip)) {
            log::debug(&format!("clipboard: {e}"));
        }
        let gone: Vec<u64> = self
            .store
            .items
            .iter()
            .filter(|i| !i.pinned && i.app.as_deref() == Some(&app))
            .map(|i| i.id)
            .collect();
        for gid in &gone {
            let f = self.store.remove(*gid);
            self.delete_files(f.into_iter().collect());
        }
        self.prune_queue();
        self.dirty = true;
        self.save(false);
        gone
    }

    pub fn toggle_queue(&mut self, id: u64) -> bool {
        if let Some(pos) = self.queue.iter().position(|&q| q == id) {
            self.queue.remove(pos);
            false
        } else {
            self.queue.push_back(id);
            true
        }
    }

    pub fn clear_queue(&mut self) {
        self.queue.clear();
    }

    pub fn prune_queue(&mut self) {
        self.queue.retain(|id| self.store.items.iter().any(|it| it.id == *id));
    }

    pub fn queue_pos(&self, id: u64) -> Option<usize> {
        self.queue.iter().position(|&q| q == id)
    }

    pub fn paste_next(&mut self, hwnd: HWND, cfg: &ClipboardCfg, tx: &EventSender, target_hwnd: Option<isize>) -> bool {
        self.prune_queue();
        let Some(id) = self.queue.pop_front() else {
            return false;
        };
        if !self.copy_back(id, hwnd) {
            return false;
        }
        if let Some(target) = target_hwnd {
            tx.send(AppEvent::DeferredPaste { target, paste: cfg.paste_on_click });
        } else {
            let (fg, class) = watch::foreground();
            if watch::should_paste(cfg.paste_on_click, class.as_deref(), fg == hwnd) {
                watch::send_paste();
            }
        }
        let detail = if self.queue.is_empty() {
            "Fila sequencial concluída".to_string()
        } else {
            format!("Restam {} na fila", self.queue.len())
        };
        tx.send(AppEvent::Note { glyph: GLYPH_QUEUE, title: "Colado da fila".into(), detail });
        true
    }
}

/// Shows the shared Phase 3 contextual menu for clipboard item `id`.
/// Caller must keep its window open while this blocking `TrackPopupMenu` runs.
pub fn show_card_menu(id: u64, hwnd: HWND, cfg: &ClipboardCfg, tx: &EventSender) -> MenuOutcome {
    let Some(item) = with(|s| s.store.items.iter().find(|i| i.id == id).cloned()) else {
        return MenuOutcome::None;
    };
    let in_queue = with(|s| s.queue.contains(&id));
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return MenuOutcome::None;
    }
    let is_text_like = matches!(item.kind, ClipKind::Text | ClipKind::Link | ClipKind::Color);
    let raw_txt = item.text.as_deref().unwrap_or("");
    let color_rgb = if item.kind == ClipKind::Color { parse_color_text(raw_txt) } else { None };
    let show_json = is_text_like && !item.private && transforms::is_likely_json(raw_txt);
    let show_html = is_text_like && !item.private && transforms::is_likely_html(raw_txt);

    let cmd = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return MenuOutcome::None };
        let _ = AppendMenuW(menu, MF_STRING, MENU_COPY_PLAIN, if is_text_like { w!("Colar texto puro") } else { w!("Copiar") });
        if color_rgb.is_some() {
            let _ = AppendMenuW(menu, MF_STRING, MENU_COPY_HEX, w!("Copiar #RRGGBB"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_COPY_RGB, w!("Copiar rgb(R, G, B)"));
        }
        if is_text_like && !item.private {
            if show_json {
                let _ = AppendMenuW(menu, MF_STRING, MENU_FMT_JSON, w!("Formatar JSON"));
            }
            if show_html {
                let _ = AppendMenuW(menu, MF_STRING, MENU_HTML_MD, w!("Converter HTML → Markdown"));
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, MENU_SEND_DAILY, w!("Enviar para Nota do Dia"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_SEND_CANVAS, w!("Criar card no Canvas"));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            MENU_QUEUE_TOGGLE,
            if in_queue { w!("Remover da fila sequencial") } else { w!("Adicionar à fila sequencial") },
        );
        let _ = AppendMenuW(menu, MF_STRING, MENU_PIN_TOGGLE, if item.pinned { w!("Desafixar") } else { w!("Fixar") });
        if item.app.is_some() {
            let _ = AppendMenuW(menu, MF_STRING, MENU_SKIP_APP, w!("Ignorar cópias deste app"));
        }
        let _ = AppendMenuW(menu, MF_STRING, MENU_DELETE, w!("Excluir"));
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, None, hwnd, None).0 as usize;
        let _ = DestroyMenu(menu);
        picked
    };

    match cmd {
        MENU_COPY_PLAIN => MenuOutcome::PasteSelected(id),
        MENU_COPY_HEX => {
            if let Some((r, g, b)) = color_rgb {
                let hex = format!("#{r:02X}{g:02X}{b:02X}");
                let _ = watch::write(hwnd, Payload::Text(&hex));
                tx.send(AppEvent::Note { glyph: GLYPH_COLOR, title: "Cor copiada".into(), detail: hex });
            }
            MenuOutcome::Changed
        }
        MENU_COPY_RGB => {
            if let Some((r, g, b)) = color_rgb {
                let rgb = format!("rgb({r}, {g}, {b})");
                let _ = watch::write(hwnd, Payload::Text(&rgb));
                tx.send(AppEvent::Note { glyph: GLYPH_COLOR, title: "Cor copiada".into(), detail: rgb });
            }
            MenuOutcome::Changed
        }
        MENU_FMT_JSON => {
            if let Ok(pretty) = transforms::format_json(raw_txt) {
                let _ = watch::write(hwnd, Payload::Text(&pretty));
                with_mut(|s| {
                    if let Some(slot) = s.store.items.iter_mut().find(|i| i.id == id) {
                        slot.text = Some(pretty);
                        slot.at_ms = now_unix_ms();
                    }
                    s.dirty = true;
                    s.save(true);
                });
                tx.send(AppEvent::Note { glyph: GLYPH_TEXT, title: "JSON formatado".into(), detail: "Copiado para a área de transferência".into() });
            }
            MenuOutcome::Changed
        }
        MENU_HTML_MD => {
            let md = transforms::html_to_markdown(raw_txt);
            let _ = watch::write(hwnd, Payload::Text(&md));
            tx.send(AppEvent::Note { glyph: GLYPH_TEXT, title: "HTML convertido para Markdown".into(), detail: "Copiado para a área de transferência".into() });
            MenuOutcome::Changed
        }
        MENU_SEND_DAILY => {
            let root = crate::vault::VaultConfig::load().active_root();
            crate::vault::ensure_default_vault(&root);
            if crate::vault::append_quick_capture(&root, raw_txt).is_ok() {
                tx.send(AppEvent::VaultChanged);
                tx.send(AppEvent::Note { glyph: '\u{E787}', title: "Enviado para Nota do Dia".into(), detail: "Adicionado em ## Capturas".into() });
            }
            MenuOutcome::None
        }
        MENU_SEND_CANVAS => {
            let root = crate::vault::VaultConfig::load().active_root();
            if let Ok(rel) = transforms::append_card_to_canvas(&root, raw_txt) {
                tx.send(AppEvent::VaultChanged);
                tx.send(AppEvent::OpenVaultStudio { rel_path: Some(rel) });
            }
            MenuOutcome::None
        }
        MENU_QUEUE_TOGGLE => {
            let (added, len) = with_mut(|s| (s.toggle_queue(id), s.queue.len()));
            let msg = if added { format!("Posição #{len} na fila") } else { "Removido da fila".to_string() };
            tx.send(AppEvent::Note { glyph: GLYPH_QUEUE, title: "Fila sequencial".into(), detail: msg });
            MenuOutcome::Changed
        }
        MENU_PIN_TOGGLE => {
            with_mut(|s| s.pin(id, !item.pinned));
            MenuOutcome::Changed
        }
        MENU_SKIP_APP => {
            with_mut(|s| s.skip_app(id, cfg));
            MenuOutcome::Changed
        }
        MENU_DELETE => {
            with_mut(|s| s.remove(id));
            MenuOutcome::Changed
        }
        _ => MenuOutcome::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_queue_and_prune_work() {
        let mut svc = ClipService {
            store: ClipStore::new(10),
            next_id: 1,
            paused: false,
            queue: VecDeque::new(),
            dirty: false,
            last_save: 0,
            max_items: 10,
        };
        let a = ClipItem { id: 1, kind: ClipKind::Text, text: Some("a".into()), files: vec![], image_file: None, pinned: false, at_ms: 1, private: false, app: None };
        let b = ClipItem { id: 2, kind: ClipKind::Color, text: Some("#D9B9AE".into()), files: vec![], image_file: None, pinned: false, at_ms: 2, private: false, app: None };
        svc.store.add(a);
        svc.store.add(b);
        assert!(svc.toggle_queue(1));
        assert!(svc.toggle_queue(2));
        assert_eq!(svc.queue_pos(1), Some(0));
        assert_eq!(svc.queue_pos(2), Some(1));
        svc.store.remove(1);
        svc.prune_queue();
        assert_eq!(svc.queue.iter().copied().collect::<Vec<_>>(), vec![2]);
    }
}
