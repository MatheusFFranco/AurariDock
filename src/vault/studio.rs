//! Standalone resizable Windows 11 Mica + Direct2D `Aurari Studio` window:
//! - Notes mode: Read (`Ctrl+E` to toggle), Edit, and live Split View (`◫`) with
//!   inline design-study images, PDF links, clickable `[[wikilinks]]`, `#tags`, and Backlinks.
//! - Canvas mode: Obsidian JSON Canvas 1.0 viewer/editor with infinite dot grid,
//!   pan/zoom, dragging cards, Bezier curves, inline text card editor, and Fit-to-View.
//! - Graph mode: Local & Global Force-Directed Graph View with tag filter and auto-sleep.
//!
//! Frees all GPU bitmaps and trims working set immediately on close (`WM_NCDESTROY`).

use std::cell::Cell;
use std::path::PathBuf;
use std::time::Instant;

use windows::Foundation::Numerics::Vector2;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionDrawingSurface, CompositionStretch, SpriteVisual};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_CONTROL,
    VK_DELETE, VK_ESCAPE, VK_RETURN, VK_SHIFT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DestroyWindow, GWLP_USERDATA, GetClientRect, GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, HICON,
    IDC_ARROW, IMAGE_ICON, IsIconic, IsWindow, KillTimer, LR_DEFAULTCOLOR, LoadCursorW, LoadIconW, LoadImageW, MF_SEPARATOR,
    MF_STRING, MINMAXINFO, RegisterClassExW, SM_CXSMICON, SM_CYSMICON, SW_RESTORE, SW_SHOWNORMAL, SWP_NOACTIVATE,
    SWP_NOZORDER, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, WM_ACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_CONTEXTMENU, WM_DPICHANGED,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SIZE, WM_TIMER, WNDCLASSEXW,
    WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW,
};
use windows::core::{HSTRING, Interface, PCWSTR, Result, w};

use crate::config::{Backdrop, Config, Rgba, Theme};
use crate::events::{AppEvent, EventSender};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::log;
use crate::render::device::RenderDevice;
use crate::settings::window::{cursor_work_area, glass, raise, window_work_area};
use crate::ui::camera::Camera2D;
use crate::ui::field::Field;
use crate::ui::glide::{Frames, Glide};
use crate::ui::painter::{Align, Painter, TextCache, TextStyle, draw_on};
use crate::ui::textbox::TextBox;
use crate::vault::groups::{SidebarRow, StudioGroupsStore, VaultGroups};
use crate::vault::canvas::{
    CanvasDoc, canvas_color_rgba, hit_test_node, load_canvas, new_arrow_edge, new_node_id, new_text_node, save_canvas,
    toggle_card_bold, toggle_card_heading, toggle_card_italic, toggle_card_list,
};
use crate::vault::graph::ForceGraph;
use crate::vault::markdown::{ParsedMd, parse_markdown};
use crate::vault::render_canvas::{
    canvas_bounds, draw_canvas_board, draw_connecting_preview, draw_force_graph, graph_bounds, hit_test_graph_node,
    opaque_board_bg, opaque_card_bg, opaque_surface_bg,
};
use crate::vault::render_md::{BitmapCache, MdPreviewHit, draw_markdown_preview};
use crate::vault::{
    self, FileKind, VaultConfig, VaultIndex, append_quick_capture, delete_note, ensure_default_vault, safe_join,
    unique_canvas_name, unique_note_name, vault_display_name, write_note,
};

const CLASS: PCWSTR = w!("AurariDockStudio");
const START_W: f32 = 1180.0;
const START_H: f32 = 760.0;
const MIN_W: f32 = 700.0;
const MIN_H: f32 = 440.0;
const WM_APP_FRAME: u32 = WM_APP + 52;
const TOP_H: f32 = 52.0;
const SIDEBAR_W: f32 = 248.0;
const PAD: f32 = 14.0;
const ROW_H: f32 = 30.0;
const WHEEL_STEP: f32 = 54.0;
const WM_MOUSELEAVE: u32 = 0x02A3;
const MK_LBUTTON: usize = 0x0001;
const MK_MBUTTON: usize = 0x0010;
const MAX_CANVAS_UNDO: usize = 60;

const TIMER_PHYSICS: usize = 1;
const PHYSICS_MS: u32 = 16;
const TIMER_SAVE: usize = 2;
const SAVE_DEBOUNCE_MS: u32 = 900;

thread_local! {
    static OPEN: Cell<isize> = const { Cell::new(0) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StudioTab {
    Notes,
    Canvas,
    Graph,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoteViewMode {
    Read,
    Edit,
    Split,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CardFmt {
    Heading,
    Bold,
    Italic,
    List,
}

#[derive(Clone, Debug)]
enum CanvasMenuTarget {
    Node(usize),
    Empty { wx: f32, wy: f32 },
}

#[derive(Clone, Debug)]
struct CanvasContextMenu {
    pos: (f32, f32),
    target: CanvasMenuTarget,
}

#[derive(Clone, Debug)]
enum Hit {
    PickVault,
    ToggleSidebar,
    Tab(StudioTab),
    NoteMode(NoteViewMode),
    NewNote,
    DailyNote,
    NewCanvas,
    NewGroup,
    ToggleGroup(String),
    RefreshVault,
    OpenExplorer,
    SelectEntry(String),
    DeleteEntry(String),
    FilterTag(Option<String>),
    ToggleGraphScope(bool),
    CanvasAddCard,
    FitCamera,
    SaveCardEdit,
    CancelCardEdit,
    CardFormat(usize, CardFmt),
    CardEdit(usize),
    CardStartConnect(usize),
    CardClearEdges(usize),
    CardColor(usize, Option<String>),
    CardDuplicate(usize),
    CardDelete(usize),
    CanvasAddCardAt(f32, f32),
    CanvasUndo,
    Preview(MdPreviewHit),
}

#[derive(Clone, Debug)]
enum SidebarDropTarget {
    Group(String),
    Item { rel_path: String, group_id: Option<String> },
    RootZone,
}

enum DragOp {
    Pan { start: (f32, f32), orig_x: f32, orig_y: f32 },
    CanvasNode { idx: usize, start_w: (f32, f32), orig_x: f32, orig_y: f32, orig_doc: Option<CanvasDoc>, moved: bool },
    GraphNode { idx: usize, moved: bool },
    SidebarItem { rel_path: String, start_y: f32, moved: bool },
}

struct StudioWin {
    hwnd: HWND,
    dev: RenderDevice,
    tx: EventSender,
    _target: DesktopWindowTarget,
    content: SpriteVisual,
    surface: CompositionDrawingSurface,
    text: TextCache,
    bitmaps: BitmapCache,
    scale: f32,
    size: (f32, f32),
    surface_px: (f32, f32),
    tracking: bool,
    pointer: (f32, f32),
    cfg: Config,
    frames: Option<Frames>,
    last_frame: Option<Instant>,
    md_glide: Glide,
    sb_glide: Glide,
    sb_w_glide: Glide,
    cam_zoom_glide: Glide,
    cam_x_glide: Glide,
    cam_y_glide: Glide,
    cam_anim_tab: Option<StudioTab>,
    toolbar_hover: Option<usize>,
    canvas_hovered: Option<usize>,

    root: PathBuf,
    index: VaultIndex,
    tab: StudioTab,
    note_mode: NoteViewMode,
    active_note: Option<String>,
    parsed_note: ParsedMd,
    note_editor: TextBox,
    note_dirty: bool,
    md_scroll: f32,
    md_total_h: f32,
    sidebar_scroll: f32,
    sidebar_collapsed: bool,
    sidebar_hovered: bool,
    confirm_delete_entry: Option<String>,
    groups: VaultGroups,
    renaming_group: Option<(String, Field)>,
    sidebar_drop_targets: Vec<(RectF, SidebarDropTarget)>,

    active_canvas: Option<String>,
    canvas_doc: CanvasDoc,
    canvas_cam: Camera2D,
    canvas_selected: Option<usize>,
    canvas_dirty: bool,
    canvas_undo: Vec<CanvasDoc>,
    canvas_redo: Vec<CanvasDoc>,
    editing_card: Option<(usize, TextBox)>,
    connecting_from: Option<usize>,
    context_menu: Option<CanvasContextMenu>,

    graph_local: bool,
    graph_tag: Option<String>,
    graph: ForceGraph,
    graph_cam: Camera2D,
    graph_hovered: Option<usize>,
    graph_selected: Option<usize>,

    drag: Option<DragOp>,
    hits: Vec<(RectF, Hit)>,
}

/// Opens the `Aurari Studio` window (or brings it forward and navigates to `initial_rel`).
pub fn open(dev: &RenderDevice, tx: EventSender, initial_rel: Option<String>) {
    let existing = OPEN.with(Cell::get);
    if existing != 0 {
        let h = HWND(existing as *mut _);
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            raise(h);
        }
        if let (Some(cell), Some(rel)) = (state(h), initial_rel)
            && let Ok(mut w) = cell.try_borrow_mut()
        {
            w.open_vault_path(&rel);
            w.redraw();
        }
        return;
    }
    if let Err(e) = create(dev, tx, initial_rel) {
        log::debug(&format!("studio window failed: {e}"));
    }
}

/// Reloads Vault contents / active theme if `Aurari Studio` is open.
pub fn refresh() {
    if let Some(cell) = state(HWND(OPEN.with(Cell::get) as *mut _))
        && let Ok(mut w) = cell.try_borrow_mut()
    {
        w.cfg = crate::config::load_or_default();
        let latest = VaultConfig::load().active_root();
        if latest != w.root {
            w.flush_all_saves();
            w.load_vault_root(latest);
        } else if !w.note_dirty && !w.canvas_dirty {
            w.rescan();
        }
        w.redraw();
    }
}

fn ctrl_held() -> bool {
    unsafe { GetKeyState(VK_CONTROL.0.into()) < 0 }
}

fn shift_held() -> bool {
    unsafe { GetKeyState(VK_SHIFT.0.into()) < 0 }
}

fn create(dev: &RenderDevice, tx: EventSender, initial_rel: Option<String>) -> Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default(),
            hIconSm: LoadImageW(
                Some(instance.into()),
                PCWSTR(1 as _),
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_DEFAULTCOLOR,
            )
            .map(|h| HICON(h.0))
            .unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            &HSTRING::from(tr("Aurari Studio")),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            START_W as i32,
            START_H as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let scale = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let work = cursor_work_area();
        let (ww, wh) = ((work.right - work.left).max(400), (work.bottom - work.top).max(300));
        let pw = ((START_W * scale).round() as i32).min(ww - 32).max(320);
        let ph = ((START_H * scale).round() as i32).min(wh - 32).max(240);
        let x = work.left + (ww - pw) / 2;
        let y = work.top + (wh - ph) / 2;
        let _ = SetWindowPos(hwnd, None, x, y, pw, ph, SWP_NOZORDER | SWP_NOACTIVATE);
        glass(hwnd);
        let mut win = StudioWin::new(hwnd, dev.clone(), tx, scale)?;
        if let Some(rel) = initial_rel {
            win.open_vault_path(&rel);
        } else {
            win.open_first_available();
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(std::cell::RefCell::new(win))) as isize);
        OPEN.with(|o| o.set(hwnd.0 as isize));
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        raise(hwnd);
        if let Some(cell) = state(hwnd)
            && let Ok(mut w) = cell.try_borrow_mut()
        {
            w.layout();
        }
    }
    Ok(())
}

fn state(hwnd: HWND) -> Option<&'static std::cell::RefCell<StudioWin>> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const std::cell::RefCell<StudioWin>;
    unsafe { p.as_ref() }
}

/// Closes the Aurari Studio window if it is currently open.
pub fn close() {
    let open = OPEN.with(|o| o.get());
    if open != 0 {
        let h = HWND(open as *mut _);
        unsafe {
            if IsWindow(Some(h)).as_bool() {
                let _ = DestroyWindow(h);
            }
        }
        OPEN.with(|o| o.set(0));
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCDESTROY {
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_PHYSICS);
            let _ = KillTimer(Some(hwnd), TIMER_SAVE);
        }
        let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut std::cell::RefCell<StudioWin>;
        if !p.is_null() {
            let mut win = unsafe { Box::from_raw(p).into_inner() };
            win.flush_all_saves();
            win.bitmaps.clear();
            drop(win);
        }
        OPEN.with(|o| o.set(0));
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_CLOSE {
        if let Some(cell) = state(hwnd)
            && let Ok(mut w) = cell.try_borrow_mut()
        {
            w.flush_all_saves();
        }
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return LRESULT(0);
    }
    if msg == WM_GETMINMAXINFO {
        let scale = (unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0).max(1.0);
        let work = window_work_area(hwnd);
        let max_min_w = (work.right - work.left - 16).max(320);
        let max_min_h = (work.bottom - work.top - 16).max(240);
        let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
        info.ptMinTrackSize.x = ((MIN_W * scale) as i32).min(max_min_w);
        info.ptMinTrackSize.y = ((MIN_H * scale) as i32).min(max_min_h);
        return LRESULT(0);
    }
    if let Some(cell) = state(hwnd)
        && let Ok(mut w) = cell.try_borrow_mut()
    {
        return w.handle(msg, wparam, lparam).unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) });
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

impl StudioWin {
    fn new(hwnd: HWND, dev: RenderDevice, tx: EventSender, scale: f32) -> Result<Self> {
        let c = &dev.compositor;
        let interop: ICompositorDesktopInterop = c.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
        let root_v = c.CreateContainerVisual()?;
        root_v.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        target.SetRoot(&root_v)?;
        let content = c.CreateSpriteVisual()?;
        root_v.Children()?.InsertAtTop(&content)?;
        let surface = dev.create_surface(1.0, 1.0)?;

        let root = VaultConfig::load().active_root();
        ensure_default_vault(&root);
        let index = VaultIndex::scan(&root);

        Ok(Self {
            hwnd,
            dev,
            tx,
            _target: target,
            content,
            surface,
            text: TextCache::default(),
            bitmaps: BitmapCache::default(),
            scale,
            size: (START_W, START_H),
            surface_px: (1.0, 1.0),
            tracking: false,
            pointer: (0.0, 0.0),
            cfg: crate::config::load_or_default(),
            frames: None,
            last_frame: None,
            md_glide: Glide::default(),
            sb_glide: Glide::default(),
            sb_w_glide: {
                let mut g = Glide::default();
                g.jump(SIDEBAR_W);
                g
            },
            cam_zoom_glide: Glide::default(),
            cam_x_glide: Glide::default(),
            cam_y_glide: Glide::default(),
            cam_anim_tab: None,
            toolbar_hover: None,
            canvas_hovered: None,
            root: root.clone(),
            index,
            tab: StudioTab::Notes,
            note_mode: NoteViewMode::Read,
            active_note: None,
            parsed_note: ParsedMd::default(),
            note_editor: TextBox::default(),
            note_dirty: false,
            md_scroll: 0.0,
            md_total_h: 0.0,
            sidebar_scroll: 0.0,
            sidebar_collapsed: false,
            sidebar_hovered: false,
            confirm_delete_entry: None,
            groups: StudioGroupsStore::load_for_vault(&root),
            renaming_group: None,
            sidebar_drop_targets: Vec::new(),
            active_canvas: None,
            canvas_doc: CanvasDoc::default(),
            canvas_cam: Camera2D::default(),
            canvas_selected: None,
            canvas_dirty: false,
            canvas_undo: Vec::new(),
            canvas_redo: Vec::new(),
            editing_card: None,
            connecting_from: None,
            context_menu: None,
            graph_local: false,
            graph_tag: None,
            graph: ForceGraph::default(),
            graph_cam: Camera2D::default(),
            graph_hovered: None,
            graph_selected: None,
            drag: None,
            hits: Vec::new(),
        })
    }

    fn load_vault_root(&mut self, root: PathBuf) {
        self.bitmaps.clear();
        self.root = root;
        ensure_default_vault(&self.root);
        self.active_note = None;
        self.active_canvas = None;
        self.editing_card = None;
        self.connecting_from = None;
        self.context_menu = None;
        self.confirm_delete_entry = None;
        self.renaming_group = None;
        self.groups = StudioGroupsStore::load_for_vault(&self.root);
        self.canvas_undo.clear();
        self.canvas_redo.clear();
        self.rescan();
        self.open_first_available();
    }

    fn rescan(&mut self) {
        self.index = VaultIndex::scan(&self.root);
        let live: std::collections::HashSet<&str> = self
            .index
            .entries
            .iter()
            .filter(|e| matches!(e.kind, FileKind::Markdown | FileKind::Canvas))
            .map(|e| e.rel_path.as_str())
            .collect();
        if self.groups.prune_missing(&live) {
            StudioGroupsStore::save_for_vault(&self.root, &self.groups);
        }
        if self.tab == StudioTab::Graph {
            self.rebuild_graph(false);
        }
    }

    fn save_groups(&self) {
        StudioGroupsStore::save_for_vault(&self.root, &self.groups);
    }

    fn commit_group_rename(&mut self) {
        if let Some((gid, field)) = self.renaming_group.take() {
            let text = field.text.trim();
            if !text.is_empty() {
                self.groups.rename_group(&gid, text);
                self.save_groups();
            }
        }
    }

    fn start_group_rename(&mut self, gid: String) {
        let cur = self
            .groups
            .groups
            .iter()
            .find(|g| g.id == gid)
            .map(|g| g.name.clone())
            .unwrap_or_default();
        let mut f = Field::default();
        f.text = cur;
        f.focus(self.hwnd);
        self.renaming_group = Some((gid, f));
    }

    fn open_group_menu(&mut self, gid: &str) {
        let Some(g) = self.groups.groups.iter().find(|g| g.id == gid).cloned() else { return };
        let mut pt = windows::Win32::Foundation::POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }
        const CMD_RENAME: usize = 1;
        const CMD_TOGGLE: usize = 2;
        const CMD_UP: usize = 3;
        const CMD_DOWN: usize = 4;
        const CMD_DEL: usize = 99;
        let cmd = unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            let _ = AppendMenuW(menu, MF_STRING, CMD_RENAME, w!("Renomear grupo"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE, if g.collapsed { w!("Expandir") } else { w!("Recolher") });
            let _ = AppendMenuW(menu, MF_STRING, CMD_UP, w!("Subir grupo"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_DOWN, w!("Descer grupo"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_DEL, w!("Excluir grupo (mantém arquivos)"));
            let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, None, self.hwnd, None).0 as usize;
            let _ = DestroyMenu(menu);
            picked
        };
        match cmd {
            CMD_RENAME => self.start_group_rename(gid.to_string()),
            CMD_TOGGLE => {
                self.groups.toggle_collapse(gid);
                self.save_groups();
            }
            CMD_UP => {
                self.groups.move_group_step(gid, -1);
                self.save_groups();
            }
            CMD_DOWN => {
                self.groups.move_group_step(gid, 1);
                self.save_groups();
            }
            CMD_DEL => {
                self.groups.delete_group(gid);
                self.save_groups();
            }
            _ => {}
        }
        self.redraw();
    }

    fn open_entry_menu(&mut self, rel: &str) {
        let mut pt = windows::Win32::Foundation::POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }
        const CMD_OPEN: usize = 1;
        const CMD_TO_ROOT: usize = 2;
        const CMD_UP: usize = 3;
        const CMD_DOWN: usize = 4;
        const CMD_MOVE_BASE: usize = 100;
        const CMD_DEL: usize = 99;
        let in_group = self.groups.group_of(rel).map(str::to_string);
        let group_list: Vec<(String, String)> = self
            .groups
            .groups
            .iter()
            .take(16)
            .map(|g| (g.id.clone(), g.name.clone()))
            .collect();

        let cmd = unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN, w!("Abrir"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            for (idx, (_, gname)) in group_list.iter().enumerate() {
                let lbl = HSTRING::from(format!("Mover para: {gname}"));
                let _ = AppendMenuW(menu, MF_STRING, CMD_MOVE_BASE + idx, PCWSTR(lbl.as_ptr()));
            }
            if in_group.is_some() {
                let _ = AppendMenuW(menu, MF_STRING, CMD_TO_ROOT, w!("Remover do grupo (raiz)"));
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_UP, w!("Subir"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_DOWN, w!("Descer"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_DEL, w!("Excluir arquivo"));
            let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, None, self.hwnd, None).0 as usize;
            let _ = DestroyMenu(menu);
            picked
        };

        let live_entries: Vec<_> = self
            .index
            .entries
            .iter()
            .filter(|e| matches!(e.kind, FileKind::Markdown | FileKind::Canvas))
            .collect();
        match cmd {
            CMD_OPEN => self.open_vault_path(rel),
            CMD_TO_ROOT => {
                self.groups.move_item_to_group(rel, None, None);
                self.save_groups();
            }
            CMD_UP => {
                if in_group.is_none() {
                    self.groups.sync_root_order(&live_entries);
                }
                self.groups.move_item_step(rel, -1);
                self.save_groups();
            }
            CMD_DOWN => {
                if in_group.is_none() {
                    self.groups.sync_root_order(&live_entries);
                }
                self.groups.move_item_step(rel, 1);
                self.save_groups();
            }
            CMD_DEL => {
                self.confirm_delete_entry = Some(rel.to_string());
            }
            n if n >= CMD_MOVE_BASE && n < CMD_MOVE_BASE + group_list.len() => {
                let gid = &group_list[n - CMD_MOVE_BASE].0;
                self.groups.move_item_to_group(rel, Some(gid), None);
                self.save_groups();
            }
            _ => {}
        }
        self.redraw();
    }

    fn open_first_available(&mut self) {
        if let Some(md) = self.index.entries.iter().find(|e| e.kind == FileKind::Markdown).map(|e| e.rel_path.clone()) {
            self.open_note_rel(&md);
        }
        if let Some(cv) = self.index.entries.iter().find(|e| e.kind == FileKind::Canvas).map(|e| e.rel_path.clone()) {
            self.open_canvas_rel(&cv);
        }
    }

    fn open_vault_path(&mut self, rel: &str) {
        let kind = self.index.resolve_wikilink(rel).map(|e| (e.rel_path.clone(), e.kind));
        match kind {
            Some((resolved, FileKind::Canvas)) => self.open_canvas_rel(&resolved),
            Some((resolved, FileKind::Markdown)) => self.open_note_rel(&resolved),
            Some((resolved, _)) => self.shell_open_rel(&resolved),
            None => {
                if FileKind::from_path(std::path::Path::new(rel)) == FileKind::Canvas {
                    self.open_canvas_rel(rel);
                } else {
                    self.open_note_rel(rel);
                }
            }
        }
    }

    fn open_note_rel(&mut self, rel: &str) {
        self.flush_note_save();
        self.tab = StudioTab::Notes;
        self.editing_card = None;
        self.active_note = Some(rel.to_string());
        self.md_scroll = 0.0;
        let text = safe_join(&self.root, rel)
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_else(|| format!("# {}\n\n", rel.trim_end_matches(".md")));
        self.parsed_note = parse_markdown(&text);
        self.note_editor.set(&text);
        self.note_editor.keys.release();
        self.note_dirty = false;
    }

    fn open_canvas_rel(&mut self, rel: &str) {
        self.flush_canvas_save();
        self.tab = StudioTab::Canvas;
        self.editing_card = None;
        self.connecting_from = None;
        self.context_menu = None;
        self.canvas_selected = None;
        self.canvas_undo.clear();
        self.canvas_redo.clear();
        self.active_canvas = Some(rel.to_string());
        self.canvas_doc = safe_join(&self.root, rel)
            .and_then(|p| load_canvas(&p).ok())
            .unwrap_or_default();
        self.canvas_dirty = false;
        let vp = self.main_rect();
        self.canvas_cam.fit_bounds(canvas_bounds(&self.canvas_doc), vp, 48.0);
    }

    fn create_new_note(&mut self) {
        self.flush_note_save();
        let name = unique_note_name(&self.root, "Untitled");
        let title = name.trim_end_matches(".md");
        let body = format!("# {title}\n\n");
        if write_note(&self.root, &name, &body).is_ok() {
            self.rescan();
            self.open_note_rel(&name);
            self.note_mode = NoteViewMode::Edit;
            self.note_editor.keys.focus(self.hwnd);
            self.tx.send(AppEvent::VaultChanged);
        }
    }

    fn create_new_canvas(&mut self) {
        self.flush_canvas_save();
        let rel = unique_canvas_name(&self.root, "Design Board");
        let mut doc = CanvasDoc::default();
        doc.nodes.push(new_text_node(-130.0, -75.0, 260.0, 150.0, "# Design Board\n\nDouble-click to edit, or drag cards freely."));
        if let Some(full) = safe_join(&self.root, &rel)
            && save_canvas(&full, &doc).is_ok()
        {
            self.rescan();
            self.open_canvas_rel(&rel);
            self.tx.send(AppEvent::VaultChanged);
        }
    }

    fn flush_note_save(&mut self) {
        if !self.note_dirty {
            return;
        }
        let Some(rel) = self.active_note.clone() else { return };
        let body = self.note_editor.text().to_string();
        if write_note(&self.root, &rel, &body).is_ok() {
            self.note_dirty = false;
            self.parsed_note = parse_markdown(&body);
            self.rescan();
            self.tx.send(AppEvent::VaultChanged);
        }
    }

    fn flush_canvas_save(&mut self) {
        if !self.canvas_dirty {
            return;
        }
        let Some(rel) = self.active_canvas.clone() else { return };
        if let Some(full) = safe_join(&self.root, &rel)
            && save_canvas(&full, &self.canvas_doc).is_ok()
        {
            self.canvas_dirty = false;
            self.tx.send(AppEvent::VaultChanged);
        }
    }

    fn flush_all_saves(&mut self) {
        self.apply_card_editor(false);
        self.flush_note_save();
        self.flush_canvas_save();
    }

    fn schedule_save(&self) {
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_SAVE, SAVE_DEBOUNCE_MS, None);
        }
    }

    fn rebuild_graph(&mut self, fit: bool) {
        self.graph_hovered = None;
        self.graph_selected = None;
        self.graph = if self.graph_local {
            let center = self
                .active_note
                .as_deref()
                .or_else(|| self.active_canvas.as_deref())
                .unwrap_or("");
            let g = self.index.graph_local(center, 2);
            if g.nodes.is_empty() {
                self.index.graph_global(self.graph_tag.as_deref(), None)
            } else {
                g
            }
        } else {
            self.index.graph_global(self.graph_tag.as_deref(), None)
        };
        if fit {
            let vp = self.main_rect();
            self.graph_cam.fit_bounds(graph_bounds(&self.graph), vp, 64.0);
        }
        if self.graph.active {
            self.start_physics();
        } else {
            self.stop_physics();
        }
    }

    fn start_physics(&self) {
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_PHYSICS, PHYSICS_MS, None);
        }
    }

    fn stop_physics(&self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_PHYSICS);
        }
    }

    fn shell_open_rel(&self, rel: &str) {
        if let Some(full) = safe_join(&self.root, rel) {
            unsafe {
                ShellExecuteW(None, w!("open"), &HSTRING::from(full.as_os_str()), None, None, SW_SHOWNORMAL);
            }
        }
    }

    fn push_canvas_undo(&mut self) {
        if self.canvas_undo.len() >= MAX_CANVAS_UNDO {
            self.canvas_undo.remove(0);
        }
        self.canvas_undo.push(self.canvas_doc.clone());
        self.canvas_redo.clear();
    }

    fn undo_canvas(&mut self) -> bool {
        let Some(prev) = self.canvas_undo.pop() else { return false };
        if self.canvas_redo.len() >= MAX_CANVAS_UNDO {
            self.canvas_redo.remove(0);
        }
        self.canvas_redo.push(self.canvas_doc.clone());
        self.canvas_doc = prev;
        self.canvas_selected = None;
        self.editing_card = None;
        self.connecting_from = None;
        self.context_menu = None;
        self.canvas_dirty = true;
        self.schedule_save();
        true
    }

    fn redo_canvas(&mut self) -> bool {
        let Some(next) = self.canvas_redo.pop() else { return false };
        if self.canvas_undo.len() >= MAX_CANVAS_UNDO {
            self.canvas_undo.remove(0);
        }
        self.canvas_undo.push(self.canvas_doc.clone());
        self.canvas_doc = next;
        self.canvas_selected = None;
        self.editing_card = None;
        self.connecting_from = None;
        self.context_menu = None;
        self.canvas_dirty = true;
        self.schedule_save();
        true
    }

    fn open_card_editor(&mut self, idx: usize) {
        if let Some(node) = self.canvas_doc.nodes.get(idx)
            && node.node_type == "text"
        {
            let mut tb = TextBox::default();
            tb.set(node.text.as_deref().unwrap_or(""));
            tb.keys.focus(self.hwnd);
            self.editing_card = Some((idx, tb));
        }
    }

    fn delete_canvas_node(&mut self, idx: usize) {
        if idx >= self.canvas_doc.nodes.len() {
            return;
        }
        self.push_canvas_undo();
        self.editing_card = None;
        self.connecting_from = None;
        let removed_id = self.canvas_doc.nodes.remove(idx).id;
        self.canvas_doc.edges.retain(|e| e.from_node != removed_id && e.to_node != removed_id);
        self.canvas_selected = None;
        self.canvas_dirty = true;
        self.flush_canvas_save();
    }

    fn delete_vault_entry(&mut self, rel: &str) {
        self.confirm_delete_entry = None;
        if self.active_canvas.as_deref() == Some(rel) {
            self.canvas_dirty = false;
            self.active_canvas = None;
            self.canvas_doc = CanvasDoc::default();
            self.canvas_selected = None;
            self.editing_card = None;
            self.connecting_from = None;
            self.context_menu = None;
            self.canvas_undo.clear();
            self.canvas_redo.clear();
        }
        if self.active_note.as_deref() == Some(rel) {
            self.note_dirty = false;
            self.active_note = None;
            self.parsed_note = ParsedMd::default();
            self.note_editor.set("");
            self.note_editor.keys.release();
        }
        let _ = delete_note(&self.root, rel);
        self.rescan();
        if self.tab == StudioTab::Canvas
            && self.active_canvas.is_none()
            && let Some(cv) = self.index.entries.iter().find(|e| e.kind == FileKind::Canvas).map(|e| e.rel_path.clone())
        {
            self.open_canvas_rel(&cv);
        }
        if self.tab == StudioTab::Notes
            && self.active_note.is_none()
            && let Some(md) = self.index.entries.iter().find(|e| e.kind == FileKind::Markdown).map(|e| e.rel_path.clone())
        {
            self.open_note_rel(&md);
        }
        self.tx.send(AppEvent::VaultChanged);
    }

    fn toggle_sidebar(&mut self) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        let cur = self.sidebar_width();
        let target = if self.sidebar_collapsed { 0.0 } else { SIDEBAR_W };
        self.sb_w_glide.jump(cur);
        self.sb_w_glide.shift(target - cur, SIDEBAR_W);
        let shift = (target - cur) * 0.5;
        self.canvas_cam.pan_by(shift, 0.0);
        self.graph_cam.pan_by(shift, 0.0);
        self.start_frames();
    }

    fn apply_card_editor(&mut self, rescan_after: bool) {
        let Some((idx, tb)) = self.editing_card.take() else { return };
        let txt = tb.text().to_string();
        if self.canvas_doc.nodes.get(idx).is_some_and(|n| n.text.as_deref() != Some(txt.as_str())) {
            self.push_canvas_undo();
            if let Some(node) = self.canvas_doc.nodes.get_mut(idx) {
                node.text = Some(txt);
                self.canvas_dirty = true;
                self.flush_canvas_save();
                if rescan_after {
                    self.rescan();
                }
            }
        }
    }

    fn sidebar_width(&self) -> f32 {
        self.sb_w_glide.pos().clamp(0.0, SIDEBAR_W)
    }

    fn main_rect(&self) -> RectF {
        let sb = self.sidebar_width();
        RectF {
            x: sb,
            y: TOP_H,
            w: (self.size.0 - sb).max(1.0),
            h: (self.size.1 - TOP_H).max(1.0),
        }
    }

    fn card_drawer_rect(&self) -> RectF {
        let main = self.main_rect();
        let h = (main.h * 0.35).clamp(96.0, 138.0).min((main.h - 24.0).max(60.0));
        RectF {
            x: main.x + 16.0,
            y: main.y + main.h - h - 16.0,
            w: (main.w - 32.0).max(120.0),
            h,
        }
    }

    fn start_frames(&mut self) {
        if self.frames.is_none() {
            self.last_frame = Some(Instant::now());
            self.frames = Some(Frames::start(self.hwnd.0 as isize, WM_APP_FRAME));
        }
    }

    fn on_frame(&mut self) {
        let now = Instant::now();
        let dt = self.last_frame.map_or(1.0 / 60.0, |t| now.duration_since(t).as_secs_f32());
        self.last_frame = Some(now);
        let mut any = false;

        if self.sb_w_glide.moving() {
            self.sb_w_glide.step(dt);
            any = true;
        }
        if self.md_glide.moving() {
            self.md_scroll = self.md_glide.step(dt);
            any = true;
        }
        if self.sb_glide.moving() {
            self.sidebar_scroll = self.sb_glide.step(dt);
            any = true;
        }
        if let Some(tab) = self.cam_anim_tab {
            let m = self.cam_zoom_glide.moving() || self.cam_x_glide.moving() || self.cam_y_glide.moving();
            let z = self.cam_zoom_glide.step(dt);
            let ox = self.cam_x_glide.step(dt);
            let oy = self.cam_y_glide.step(dt);
            let cam = match tab {
                StudioTab::Canvas => Some(&mut self.canvas_cam),
                StudioTab::Graph => Some(&mut self.graph_cam),
                StudioTab::Notes => None,
            };
            if let Some(c) = cam {
                c.zoom = z.clamp(0.05, 4.0);
                c.offset_x = ox;
                c.offset_y = oy;
            }
            if m {
                any = true;
            } else {
                self.cam_anim_tab = None;
            }
        }

        self.redraw();
        if any {
            if let Some(f) = &self.frames {
                f.done();
            }
        } else {
            self.frames = None;
            self.last_frame = None;
        }
    }

    fn dip(&self, lparam: LPARAM) -> (f32, f32) {
        let x = (lparam.0 & 0xFFFF) as i16 as f32;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        (x / self.scale, y / self.scale)
    }

    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_SIZE => self.layout(),
            WM_DPICHANGED => {
                self.scale = ((wparam.0 & 0xFFFF) as f32 / 96.0).max(1.0);
                let r = unsafe { &*(lparam.0 as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(self.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                self.layout();
            }
            WM_ACTIVATE => {
                self.cfg = crate::config::load_or_default();
                self.redraw();
                return None;
            }
            WM_APP_FRAME => self.on_frame(),
            WM_TIMER if wparam.0 == TIMER_PHYSICS => {
                if self.tab == StudioTab::Graph && self.graph.step(0.016) {
                    self.redraw();
                } else {
                    self.stop_physics();
                    self.redraw();
                }
            }
            WM_TIMER if wparam.0 == TIMER_SAVE => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_SAVE);
                }
                self.flush_all_saves();
                self.redraw();
            }
            WM_LBUTTONDOWN => {
                let at = self.dip(lparam);
                self.on_left_down(at);
            }
            WM_LBUTTONDBLCLK => {
                let at = self.dip(lparam);
                self.on_double_click(at);
            }
            WM_RBUTTONDOWN => {
                let at = self.dip(lparam);
                self.on_right_down(at);
            }
            WM_RBUTTONUP | WM_CONTEXTMENU => {}
            WM_MBUTTONDOWN => {
                let at = self.dip(lparam);
                self.start_pan(at);
            }
            WM_MOUSEMOVE => {
                let at = self.dip(lparam);
                let btn_down = (wparam.0 & (MK_LBUTTON | MK_MBUTTON)) != 0;
                self.on_move(at, btn_down);
            }
            WM_LBUTTONUP | WM_MBUTTONUP => self.end_drag(),
            WM_CAPTURECHANGED => {
                self.drag = None;
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                let had_hover = self.graph_hovered.take().is_some()
                    || self.canvas_hovered.take().is_some()
                    || self.toolbar_hover.take().is_some()
                    || std::mem::take(&mut self.sidebar_hovered);
                if had_hover {
                    self.redraw();
                }
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
                self.on_wheel(delta);
            }
            WM_KEYDOWN => {
                let key = VIRTUAL_KEY(wparam.0 as u16);
                if self.on_keydown(key) {
                    self.redraw();
                } else {
                    return None;
                }
            }
            WM_CHAR => {
                if let Some(c) = char::from_u32(wparam.0 as u32)
                    && self.on_char(c)
                {
                    self.redraw();
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn start_pan(&mut self, at: (f32, f32)) {
        let main = self.main_rect();
        if !main.contains(at.0, at.1) {
            return;
        }
        let cam = match self.tab {
            StudioTab::Canvas => self.canvas_cam,
            StudioTab::Graph => self.graph_cam,
            StudioTab::Notes => return,
        };
        self.cam_anim_tab = None;
        unsafe {
            SetCapture(self.hwnd);
        }
        self.drag = Some(DragOp::Pan { start: at, orig_x: cam.offset_x, orig_y: cam.offset_y });
    }

    fn on_left_down(&mut self, at: (f32, f32)) {
        self.pointer = at;
        // Commit inline group rename if clicking outside the rename field.
        if self.renaming_group.is_some() {
            let inside_hit = self.hits.iter().rev().find(|(r, _)| r.contains(at.0, at.1)).map(|(_, h)| h.clone());
            if !matches!(inside_hit, Some(Hit::ToggleGroup(_))) {
                self.commit_group_rename();
            }
        }
        // 1. UI buttons / links / sidebar items / context menu items take priority
        if let Some((_, hit)) = self.hits.iter().rev().find(|(r, _)| r.contains(at.0, at.1)).cloned() {
            if let Hit::SelectEntry(ref rel) = hit
                && self.tab != StudioTab::Graph
            {
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.drag = Some(DragOp::SidebarItem { rel_path: rel.clone(), start_y: at.1, moved: false });
                return;
            }
            self.activate_hit(hit);
            self.redraw();
            return;
        }
        let had_confirm = self.confirm_delete_entry.take().is_some();
        if self.context_menu.take().is_some() || had_confirm {
            self.redraw();
            if self.tab != StudioTab::Canvas || at.0 < self.sidebar_width() || at.1 < TOP_H {
                return;
            }
        }

        let main = self.main_rect();
        if !main.contains(at.0, at.1) {
            return;
        }

        match self.tab {
            StudioTab::Notes => {
                if self.note_mode != NoteViewMode::Read && self.note_editor.press(at.0, at.1) {
                    self.note_editor.keys.focus(self.hwnd);
                    unsafe {
                        SetCapture(self.hwnd);
                    }
                    self.redraw();
                }
            }
            StudioTab::Canvas => {
                let dr = self.card_drawer_rect();
                if let Some((_, tb)) = &mut self.editing_card {
                    if dr.contains(at.0, at.1) && tb.press(at.0, at.1) {
                        tb.keys.focus(self.hwnd);
                        self.redraw();
                        return;
                    }
                    self.apply_card_editor(true);
                }
                if self.active_canvas.is_none() {
                    return;
                }
                let (wx, wy) = self.canvas_cam.screen_to_world(at.0, at.1);
                if let Some(from_idx) = self.connecting_from.take() {
                    if let Some(to_idx) = hit_test_node(&self.canvas_doc.nodes, wx, wy)
                        && to_idx != from_idx
                        && let (Some(from_node), Some(to_node)) = (
                            self.canvas_doc.nodes.get(from_idx).cloned(),
                            self.canvas_doc.nodes.get(to_idx).cloned(),
                        )
                    {
                        self.push_canvas_undo();
                        self.canvas_doc.edges.push(new_arrow_edge(&from_node, &to_node));
                        self.canvas_selected = Some(to_idx);
                        self.canvas_dirty = true;
                        self.flush_canvas_save();
                    }
                    self.redraw();
                    return;
                }
                if let Some(idx) = hit_test_node(&self.canvas_doc.nodes, wx, wy) {
                    self.canvas_selected = Some(idx);
                    let n = &self.canvas_doc.nodes[idx];
                    unsafe {
                        SetCapture(self.hwnd);
                    }
                    self.drag = Some(DragOp::CanvasNode {
                        idx,
                        start_w: (wx, wy),
                        orig_x: n.x,
                        orig_y: n.y,
                        orig_doc: Some(self.canvas_doc.clone()),
                        moved: false,
                    });
                } else {
                    self.canvas_selected = None;
                    self.start_pan(at);
                }
                self.redraw();
            }
            StudioTab::Graph => {
                let (wx, wy) = self.graph_cam.screen_to_world(at.0, at.1);
                if let Some(idx) = hit_test_graph_node(&self.graph, wx, wy, self.graph_cam.zoom) {
                    self.graph_selected = Some(idx);
                    self.graph.nodes[idx].pinned = true;
                    self.graph.wake();
                    self.start_physics();
                    unsafe {
                        SetCapture(self.hwnd);
                    }
                    self.drag = Some(DragOp::GraphNode { idx, moved: false });
                } else {
                    self.graph_selected = None;
                    self.start_pan(at);
                }
                self.redraw();
            }
        }
    }

    fn on_right_down(&mut self, at: (f32, f32)) {
        self.pointer = at;
        if self.sidebar_width() > 4.0 && at.0 < self.sidebar_width() && at.1 >= TOP_H && self.tab != StudioTab::Graph {
            if let Some((_, hit)) = self.hits.iter().rev().find(|(r, _)| r.x < self.sidebar_width() && r.contains(at.0, at.1)).cloned() {
                match hit {
                    Hit::ToggleGroup(gid) => {
                        self.open_group_menu(&gid);
                        return;
                    }
                    Hit::SelectEntry(rel) => {
                        self.open_entry_menu(&rel);
                        return;
                    }
                    _ => {}
                }
            }
        }
        if self.tab != StudioTab::Canvas || self.active_canvas.is_none() {
            return;
        }
        let main = self.main_rect();
        if !main.contains(at.0, at.1) {
            return;
        }
        if self.connecting_from.take().is_some() {
            self.redraw();
            return;
        }
        self.apply_card_editor(true);
        let (wx, wy) = self.canvas_cam.screen_to_world(at.0, at.1);
        let target = if let Some(idx) = hit_test_node(&self.canvas_doc.nodes, wx, wy) {
            self.canvas_selected = Some(idx);
            CanvasMenuTarget::Node(idx)
        } else {
            CanvasMenuTarget::Empty { wx, wy }
        };
        self.context_menu = Some(CanvasContextMenu { pos: at, target });
        self.redraw();
    }

    fn on_double_click(&mut self, at: (f32, f32)) {
        if self.sidebar_width() > 4.0 && at.0 < self.sidebar_width() && at.1 >= TOP_H && self.tab != StudioTab::Graph {
            if let Some((_, Hit::ToggleGroup(gid))) = self.hits.iter().rev().find(|(r, _)| r.x < self.sidebar_width() && r.contains(at.0, at.1)).cloned() {
                self.start_group_rename(gid);
                self.redraw();
                return;
            }
        }
        let main = self.main_rect();
        if !main.contains(at.0, at.1) {
            return;
        }
        match self.tab {
            StudioTab::Notes => {
                if self.note_mode == NoteViewMode::Read && self.active_note.is_some() {
                    self.note_mode = NoteViewMode::Edit;
                    self.note_editor.keys.focus(self.hwnd);
                    self.redraw();
                }
            }
            StudioTab::Canvas => {
                let (wx, wy) = self.canvas_cam.screen_to_world(at.0, at.1);
                if let Some(idx) = hit_test_node(&self.canvas_doc.nodes, wx, wy)
                    && let Some(node) = self.canvas_doc.nodes.get(idx).cloned()
                {
                    match node.node_type.as_str() {
                        "text" => {
                            let mut tb = TextBox::default();
                            tb.set(node.text.as_deref().unwrap_or(""));
                            tb.keys.focus(self.hwnd);
                            self.editing_card = Some((idx, tb));
                            self.redraw();
                        }
                        "file" => {
                            if let Some(file) = node.file {
                                self.open_vault_path(&file);
                                self.redraw();
                            }
                        }
                        "link" => {
                            if let Some(url) = node.url {
                                unsafe {
                                    ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            StudioTab::Graph => {
                let (wx, wy) = self.graph_cam.screen_to_world(at.0, at.1);
                if let Some(idx) = hit_test_graph_node(&self.graph, wx, wy, self.graph_cam.zoom)
                    && let Some(id) = self.graph.nodes.get(idx).map(|n| n.id.clone())
                {
                    self.open_vault_path(&id);
                    self.redraw();
                }
            }
        }
    }

    fn on_move(&mut self, at: (f32, f32), btn_down: bool) {
        self.pointer = at;
        if !self.tracking {
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            self.tracking = unsafe { TrackMouseEvent(&mut t).is_ok() };
        }

        if let Some(op) = &mut self.drag {
            match op {
                DragOp::Pan { start, orig_x, orig_y } => {
                    let dx = at.0 - start.0;
                    let dy = at.1 - start.1;
                    match self.tab {
                        StudioTab::Canvas => {
                            self.canvas_cam.offset_x = *orig_x + dx;
                            self.canvas_cam.offset_y = *orig_y + dy;
                        }
                        StudioTab::Graph => {
                            self.graph_cam.offset_x = *orig_x + dx;
                            self.graph_cam.offset_y = *orig_y + dy;
                        }
                        StudioTab::Notes => {}
                    }
                    self.redraw();
                }
                DragOp::CanvasNode { idx, start_w, orig_x, orig_y, orig_doc, moved } => {
                    let (wx, wy) = self.canvas_cam.screen_to_world(at.0, at.1);
                    let dx = wx - start_w.0;
                    let dy = wy - start_w.1;
                    if !*moved && (dx.abs() > 0.5 || dy.abs() > 0.5) {
                        if let Some(snap) = orig_doc.take() {
                            if self.canvas_undo.len() >= MAX_CANVAS_UNDO {
                                self.canvas_undo.remove(0);
                            }
                            self.canvas_undo.push(snap);
                            self.canvas_redo.clear();
                        }
                        *moved = true;
                    }
                    if *moved
                        && let Some(n) = self.canvas_doc.nodes.get_mut(*idx)
                    {
                        n.x = *orig_x + dx;
                        n.y = *orig_y + dy;
                        self.canvas_dirty = true;
                    }
                    self.redraw();
                }
                DragOp::GraphNode { idx, moved } => {
                    let (wx, wy) = self.graph_cam.screen_to_world(at.0, at.1);
                    if let Some(n) = self.graph.nodes.get_mut(*idx) {
                        n.x = wx;
                        n.y = wy;
                        n.vx = 0.0;
                        n.vy = 0.0;
                        *moved = true;
                    }
                    self.graph.wake();
                    self.start_physics();
                    self.redraw();
                }
                DragOp::SidebarItem { start_y, moved, .. } => {
                    if (at.1 - *start_y).abs() > 6.0 {
                        *moved = true;
                    }
                    if *moved {
                        self.redraw();
                    }
                }
            }
            return;
        }

        if btn_down && self.tab == StudioTab::Notes && self.note_mode != NoteViewMode::Read && self.note_editor.keys.active() {
            self.note_editor.drag(at.0, at.1);
            self.redraw();
            return;
        }

        let th = if at.1 < TOP_H {
            self.hits.iter().enumerate().rev().find(|(_, (r, _))| r.y < TOP_H && r.contains(at.0, at.1)).map(|(i, _)| i)
        } else {
            None
        };
        if th != self.toolbar_hover {
            self.toolbar_hover = th;
            self.redraw();
            return;
        }

        let in_sb = self.sidebar_width() > 4.0 && at.0 < self.sidebar_width() && at.1 >= TOP_H;
        if in_sb || self.sidebar_hovered {
            self.sidebar_hovered = in_sb;
            self.redraw();
            return;
        }

        if self.tab == StudioTab::Canvas {
            if self.connecting_from.is_some() || self.context_menu.is_some() {
                self.redraw();
                return;
            }
            let main = self.main_rect();
            let hov = if main.contains(at.0, at.1) {
                let (wx, wy) = self.canvas_cam.screen_to_world(at.0, at.1);
                hit_test_node(&self.canvas_doc.nodes, wx, wy)
            } else {
                None
            };
            if hov != self.canvas_hovered {
                self.canvas_hovered = hov;
                self.redraw();
            }
            return;
        }

        if self.tab == StudioTab::Graph {
            let main = self.main_rect();
            let hov = if main.contains(at.0, at.1) {
                let (wx, wy) = self.graph_cam.screen_to_world(at.0, at.1);
                hit_test_graph_node(&self.graph, wx, wy, self.graph_cam.zoom)
            } else {
                None
            };
            if hov != self.graph_hovered {
                self.graph_hovered = hov;
                self.redraw();
            }
        }
    }

    fn end_drag(&mut self) {
        let drag = self.drag.take();
        unsafe {
            let _ = ReleaseCapture();
        }
        match drag {
            Some(DragOp::CanvasNode { moved: true, .. }) => self.schedule_save(),
            Some(DragOp::GraphNode { idx, .. }) => {
                if let Some(n) = self.graph.nodes.get_mut(idx) {
                    n.pinned = false;
                }
            }
            Some(DragOp::SidebarItem { rel_path, moved, .. }) => {
                if !moved {
                    self.open_vault_path(&rel_path);
                } else {
                    let at = self.pointer;
                    if let Some((_, target)) = self.sidebar_drop_targets.iter().rev().find(|(r, _)| r.contains(at.0, at.1)).cloned() {
                        match target {
                            SidebarDropTarget::Group(gid) => {
                                self.groups.move_item_to_group(&rel_path, Some(&gid), None);
                            }
                            SidebarDropTarget::Item { rel_path: before, group_id } => {
                                self.groups.move_item_to_group(&rel_path, group_id.as_deref(), Some(&before));
                            }
                            SidebarDropTarget::RootZone => {
                                self.groups.move_item_to_group(&rel_path, None, None);
                            }
                        }
                        self.save_groups();
                    }
                }
                self.redraw();
            }
            _ => {}
        }
    }

    fn on_wheel(&mut self, delta: f32) {
        let at = self.pointer;
        let sb_w = self.sidebar_width();
        if sb_w > 0.0 {
            let sidebar = RectF { x: 0.0, y: TOP_H, w: sb_w, h: (self.size.1 - TOP_H).max(1.0) };
            if sidebar.contains(at.0, at.1) {
                let max_sb = ((self.index.entries.len() + 2) as f32 * (ROW_H + 3.0) - (sidebar.h - 46.0)).max(0.0);
                if self.frames.is_none() || !self.sb_glide.moving() {
                    self.sb_glide.jump(self.sidebar_scroll);
                }
                self.sb_glide.wheel(delta as i32, WHEEL_STEP, max_sb);
                self.start_frames();
                return;
            }
        }
        let main = self.main_rect();
        if !main.contains(at.0, at.1) {
            return;
        }
        let factor = if delta > 0.0 { 1.12 } else { 1.0 / 1.12 };
        match self.tab {
            StudioTab::Notes => {
                if self.note_mode == NoteViewMode::Edit || (self.note_mode == NoteViewMode::Split && at.0 < main.x + main.w * 0.5) {
                    self.note_editor.on_wheel(delta as i32);
                    self.redraw();
                } else {
                    let max_md = (self.md_total_h - main.h).max(0.0);
                    if self.frames.is_none() || !self.md_glide.moving() {
                        self.md_glide.jump(self.md_scroll);
                    }
                    self.md_glide.wheel(delta as i32, WHEEL_STEP, max_md);
                    self.start_frames();
                }
            }
            StudioTab::Canvas => {
                let cur = self.canvas_cam;
                let mut target = if self.cam_anim_tab == Some(StudioTab::Canvas) {
                    Camera2D { offset_x: self.cam_x_glide.pos(), offset_y: self.cam_y_glide.pos(), zoom: self.cam_zoom_glide.pos() }
                } else {
                    cur
                };
                target.zoom_at(at.0, at.1, factor);
                self.animate_cam_to(StudioTab::Canvas, cur, target);
            }
            StudioTab::Graph => {
                let cur = self.graph_cam;
                let mut target = if self.cam_anim_tab == Some(StudioTab::Graph) {
                    Camera2D { offset_x: self.cam_x_glide.pos(), offset_y: self.cam_y_glide.pos(), zoom: self.cam_zoom_glide.pos() }
                } else {
                    cur
                };
                target.zoom_at(at.0, at.1, factor);
                self.animate_cam_to(StudioTab::Graph, cur, target);
            }
        }
    }

    fn animate_cam_to(&mut self, tab: StudioTab, cur: Camera2D, target: Camera2D) {
        self.cam_zoom_glide.jump(cur.zoom);
        self.cam_zoom_glide.goto_unbounded(target.zoom.clamp(0.05, 4.0));
        self.cam_x_glide.jump(cur.offset_x);
        self.cam_x_glide.goto_unbounded(target.offset_x);
        self.cam_y_glide.jump(cur.offset_y);
        self.cam_y_glide.goto_unbounded(target.offset_y);
        self.cam_anim_tab = Some(tab);
        self.start_frames();
    }

    fn on_keydown(&mut self, key: VIRTUAL_KEY) -> bool {
        if self.renaming_group.is_some() {
            if key == VK_RETURN {
                self.commit_group_rename();
                return true;
            }
            if key == VK_ESCAPE {
                self.renaming_group = None;
                return true;
            }
            return false;
        }
        let ctrl = ctrl_held();
        // Global Studio shortcuts
        if ctrl && key.0 == b'B' as u16 && self.editing_card.is_none() && !self.note_editor.keys.active() {
            self.toggle_sidebar();
            return true;
        }
        if ctrl && key.0 == b'E' as u16 && self.tab == StudioTab::Notes {
            self.note_mode = match self.note_mode {
                NoteViewMode::Read => {
                    self.note_editor.keys.focus(self.hwnd);
                    NoteViewMode::Edit
                }
                NoteViewMode::Edit | NoteViewMode::Split => {
                    self.note_editor.keys.release();
                    NoteViewMode::Read
                }
            };
            return true;
        }
        if ctrl && key.0 == b'S' as u16 {
            self.flush_all_saves();
            return true;
        }
        if ctrl && key.0 == b'N' as u16 {
            if self.tab == StudioTab::Canvas {
                self.create_new_canvas();
            } else {
                self.create_new_note();
            }
            return true;
        }
        if ctrl && key.0 == b'Z' as u16 {
            if let Some((_, tb)) = &mut self.editing_card
                && tb.keys.active()
            {
                return tb.undo();
            }
            if self.tab == StudioTab::Notes && self.note_mode != NoteViewMode::Read && self.note_editor.keys.active() {
                if self.note_editor.undo() {
                    self.parsed_note = parse_markdown(self.note_editor.text());
                    self.note_dirty = true;
                    self.schedule_save();
                }
                return true;
            }
            if self.tab == StudioTab::Canvas {
                return if shift_held() { self.redo_canvas() } else { self.undo_canvas() };
            }
        }
        if ctrl && key.0 == b'Y' as u16 && self.tab == StudioTab::Canvas && self.editing_card.is_none() {
            return self.redo_canvas();
        }
        if key == VK_ESCAPE {
            if self.confirm_delete_entry.take().is_some() {
                return true;
            }
            if self.context_menu.take().is_some() {
                return true;
            }
            if self.connecting_from.take().is_some() {
                return true;
            }
            if self.editing_card.is_some() {
                self.apply_card_editor(true);
                return true;
            }
            self.note_editor.keys.release();
            return true;
        }
        if key == VK_DELETE
            && self.tab == StudioTab::Canvas
            && self.editing_card.is_none()
            && self.context_menu.is_none()
            && let Some(idx) = self.canvas_selected
        {
            self.delete_canvas_node(idx);
            return true;
        }
        if let Some((_, tb)) = &mut self.editing_card
            && tb.keys.active()
        {
            return tb.on_key(key);
        }
        if self.tab == StudioTab::Notes && self.note_mode != NoteViewMode::Read && self.note_editor.keys.active() {
            let handled = self.note_editor.on_key(key);
            if handled {
                self.parsed_note = parse_markdown(self.note_editor.text());
                self.note_dirty = true;
                self.schedule_save();
            }
            return handled;
        }
        false
    }

    fn on_char(&mut self, c: char) -> bool {
        if let Some((_, field)) = &mut self.renaming_group {
            if c == '\r' || c == '\n' {
                self.commit_group_rename();
            } else if c == '\u{1b}' {
                self.renaming_group = None;
            } else {
                field.type_char(c);
            }
            return true;
        }
        // Ignore Ctrl+B/E/N/S/Y/Z control echoes handled in WM_KEYDOWN
        if matches!(c, '\u{2}' | '\u{5}' | '\u{E}' | '\u{13}' | '\u{19}' | '\u{1A}') {
            return false;
        }
        if let Some((_, tb)) = &mut self.editing_card
            && tb.keys.active()
        {
            tb.on_char(c, self.hwnd);
            return true;
        }
        if self.tab == StudioTab::Notes && self.note_mode != NoteViewMode::Read && self.note_editor.keys.active() {
            self.note_editor.on_char(c, self.hwnd);
            self.parsed_note = parse_markdown(self.note_editor.text());
            self.note_dirty = true;
            self.schedule_save();
            return true;
        }
        false
    }

    fn activate_hit(&mut self, hit: Hit) {
        self.context_menu = None;
        if !matches!(hit, Hit::DeleteEntry(_)) {
            self.confirm_delete_entry = None;
        }
        if !matches!(hit, Hit::CardStartConnect(_)) {
            self.connecting_from = None;
        }
        match hit {
            Hit::PickVault => {
                if let Some(dir) = vault::pick_vault_folder(self.hwnd) {
                    self.flush_all_saves();
                    let mut vc = VaultConfig::load();
                    vc.set_root(dir.clone());
                    self.load_vault_root(dir);
                    self.tx.send(AppEvent::VaultChanged);
                }
            }
            Hit::ToggleSidebar => self.toggle_sidebar(),
            Hit::Tab(t) => {
                self.flush_all_saves();
                self.tab = t;
                if t == StudioTab::Graph {
                    self.rebuild_graph(true);
                } else {
                    self.stop_physics();
                }
                if t == StudioTab::Canvas && self.active_canvas.is_none()
                    && let Some(cv) = self.index.entries.iter().find(|e| e.kind == FileKind::Canvas).map(|e| e.rel_path.clone())
                {
                    self.open_canvas_rel(&cv);
                }
            }
            Hit::NoteMode(m) => {
                self.note_mode = m;
                if m == NoteViewMode::Read {
                    self.note_editor.keys.release();
                } else {
                    self.note_editor.keys.focus(self.hwnd);
                }
            }
            Hit::NewNote => self.create_new_note(),
            Hit::DailyNote => {
                self.flush_note_save();
                if let Ok((_, rel)) = vault::ensure_daily_note(&self.root) {
                    self.rescan();
                    self.open_note_rel(&rel);
                    self.tx.send(AppEvent::VaultChanged);
                }
            }
            Hit::NewCanvas => self.create_new_canvas(),
            Hit::NewGroup => {
                let gid = self.groups.create_group("");
                self.save_groups();
                self.start_group_rename(gid);
            }
            Hit::ToggleGroup(gid) => {
                self.groups.toggle_collapse(&gid);
                self.save_groups();
            }
            Hit::RefreshVault => {
                self.flush_all_saves();
                self.rescan();
            }
            Hit::OpenExplorer => {
                let target = self
                    .active_note
                    .as_deref()
                    .filter(|_| self.tab == StudioTab::Notes)
                    .or(self.active_canvas.as_deref().filter(|_| self.tab == StudioTab::Canvas))
                    .and_then(|rel| safe_join(&self.root, rel))
                    .unwrap_or_else(|| self.root.clone());
                unsafe {
                    ShellExecuteW(None, w!("open"), &HSTRING::from(target.as_os_str()), None, None, SW_SHOWNORMAL);
                }
            }
            Hit::SelectEntry(rel) => self.open_vault_path(&rel),
            Hit::DeleteEntry(rel) => {
                if self.confirm_delete_entry.as_deref() == Some(rel.as_str()) {
                    self.delete_vault_entry(&rel);
                } else {
                    self.confirm_delete_entry = Some(rel);
                }
            }
            Hit::FilterTag(tag) => {
                self.graph_tag = tag;
                self.graph_local = false;
                self.rebuild_graph(true);
            }
            Hit::ToggleGraphScope(local) => {
                self.graph_local = local;
                self.rebuild_graph(true);
            }
            Hit::CanvasAddCard => {
                if self.active_canvas.is_none() {
                    self.create_new_canvas();
                }
                let vp = self.main_rect();
                let (cx, cy) = self.canvas_cam.screen_to_world(vp.x + vp.w / 2.0, vp.y + vp.h / 2.0);
                self.push_canvas_undo();
                let node = new_text_node(cx - 130.0, cy - 75.0, 260.0, 150.0, "# New Card\n\nDouble-click to edit.");
                self.canvas_doc.nodes.push(node);
                self.canvas_selected = Some(self.canvas_doc.nodes.len() - 1);
                self.canvas_dirty = true;
                self.flush_canvas_save();
            }
            Hit::CanvasAddCardAt(wx, wy) => {
                if self.active_canvas.is_none() {
                    self.create_new_canvas();
                }
                self.push_canvas_undo();
                let node = new_text_node(wx - 130.0, wy - 75.0, 260.0, 150.0, "# New Card\n\nDouble-click to edit.");
                self.canvas_doc.nodes.push(node);
                self.canvas_selected = Some(self.canvas_doc.nodes.len() - 1);
                self.canvas_dirty = true;
                self.flush_canvas_save();
            }
            Hit::CanvasUndo => {
                self.undo_canvas();
            }
            Hit::FitCamera => {
                let vp = self.main_rect();
                match self.tab {
                    StudioTab::Canvas => {
                        let cur = self.canvas_cam;
                        let mut target = cur;
                        target.fit_bounds(canvas_bounds(&self.canvas_doc), vp, 48.0);
                        self.animate_cam_to(StudioTab::Canvas, cur, target);
                    }
                    StudioTab::Graph => {
                        let cur = self.graph_cam;
                        let mut target = cur;
                        target.fit_bounds(graph_bounds(&self.graph), vp, 64.0);
                        self.animate_cam_to(StudioTab::Graph, cur, target);
                    }
                    StudioTab::Notes => {}
                }
            }
            Hit::SaveCardEdit => self.apply_card_editor(true),
            Hit::CancelCardEdit => {
                self.editing_card = None;
            }
            Hit::CardFormat(idx, fmt) => {
                if self.canvas_doc.nodes.get(idx).is_some_and(|n| n.node_type == "text") {
                    self.push_canvas_undo();
                    if let Some(node) = self.canvas_doc.nodes.get_mut(idx) {
                        let cur = node.text.as_deref().unwrap_or("");
                        let next = match fmt {
                            CardFmt::Heading => toggle_card_heading(cur),
                            CardFmt::Bold => toggle_card_bold(cur),
                            CardFmt::Italic => toggle_card_italic(cur),
                            CardFmt::List => toggle_card_list(cur),
                        };
                        node.text = Some(next);
                        self.canvas_dirty = true;
                        self.flush_canvas_save();
                    }
                }
            }
            Hit::CardEdit(idx) => {
                self.open_card_editor(idx);
            }
            Hit::CardStartConnect(idx) => {
                if idx < self.canvas_doc.nodes.len() {
                    self.connecting_from = Some(idx);
                    self.canvas_selected = Some(idx);
                }
            }
            Hit::CardClearEdges(idx) => {
                if let Some(id) = self.canvas_doc.nodes.get(idx).map(|n| n.id.clone())
                    && self.canvas_doc.edges.iter().any(|e| e.from_node == id || e.to_node == id)
                {
                    self.push_canvas_undo();
                    self.canvas_doc.edges.retain(|e| e.from_node != id && e.to_node != id);
                    self.canvas_dirty = true;
                    self.flush_canvas_save();
                }
            }
            Hit::CardColor(idx, col) => {
                if self.canvas_doc.nodes.get(idx).is_some_and(|n| n.color != col) {
                    self.push_canvas_undo();
                    if let Some(node) = self.canvas_doc.nodes.get_mut(idx) {
                        node.color = col;
                        self.canvas_dirty = true;
                        self.flush_canvas_save();
                    }
                }
            }
            Hit::CardDuplicate(idx) => {
                if let Some(mut clone) = self.canvas_doc.nodes.get(idx).cloned() {
                    self.push_canvas_undo();
                    clone.id = new_node_id();
                    clone.x += 28.0;
                    clone.y += 28.0;
                    self.canvas_doc.nodes.push(clone);
                    self.canvas_selected = Some(self.canvas_doc.nodes.len() - 1);
                    self.canvas_dirty = true;
                    self.flush_canvas_save();
                }
            }
            Hit::CardDelete(idx) => {
                self.delete_canvas_node(idx);
            }
            Hit::Preview(ph) => match ph {
                MdPreviewHit::WikiLink(target) => {
                    if let Some(entry) = self.index.resolve_wikilink(&target).cloned() {
                        self.open_vault_path(&entry.rel_path);
                    } else {
                        let name = unique_note_name(&self.root, &target);
                        let _ = write_note(&self.root, &name, &format!("# {target}\n\n"));
                        let _ = append_quick_capture(&self.root, &format!("Created [[{target}]]"));
                        self.rescan();
                        self.open_note_rel(&name);
                        self.tx.send(AppEvent::VaultChanged);
                    }
                }
                MdPreviewHit::WebLink(url) => unsafe {
                    ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL);
                },
                MdPreviewHit::Tag(tag) => {
                    self.tab = StudioTab::Graph;
                    self.graph_local = false;
                    self.graph_tag = Some(tag);
                    self.rebuild_graph(true);
                }
                MdPreviewHit::OpenAttachment(target) => {
                    let resolved = self
                        .index
                        .resolve_wikilink(&target)
                        .map(|e| e.rel_path.clone())
                        .unwrap_or(target);
                    self.shell_open_rel(&resolved);
                }
                MdPreviewHit::ToggleTask(line_idx) => {
                    if let Some(updated) = crate::vault::markdown::toggle_checkbox_line(self.note_editor.text(), line_idx) {
                        self.note_editor.set(&updated);
                        self.parsed_note = parse_markdown(&updated);
                        if let Some(rel) = self.active_note.clone() {
                            let _ = write_note(&self.root, &rel, &updated);
                        }
                        self.note_dirty = false;
                        self.tx.send(AppEvent::VaultChanged);
                        self.redraw();
                    }
                }
            },
        }
    }

    fn layout(&mut self) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
        }
        let pw = (r.right - r.left).max(1) as f32;
        let ph = (r.bottom - r.top).max(1) as f32;
        if (pw, ph) != self.surface_px {
            if let Ok(surf) = self.dev.create_surface(pw, ph) {
                self.surface = surf;
                if let Ok(brush) = self.dev.compositor.CreateSurfaceBrushWithSurface(&self.surface) {
                    let _ = brush.SetStretch(CompositionStretch::None);
                    let _ = brush.SetHorizontalAlignmentRatio(0.0);
                    let _ = brush.SetVerticalAlignmentRatio(0.0);
                    let _ = self.content.SetBrush(&brush);
                    let _ = self.content.SetSize(Vector2 { x: pw, y: ph });
                }
                self.surface_px = (pw, ph);
            }
        }
        self.size = (pw / self.scale, ph / self.scale);
        if self.size.0 < 760.0 && !self.sidebar_collapsed {
            self.sidebar_collapsed = true;
            self.sb_w_glide.jump(0.0);
        }
        self.redraw();
    }

    fn redraw(&mut self) {
        let active = self.cfg.active_theme().clone();
        let theme = Theme {
            backdrop: Backdrop::Solid,
            tint: Rgba(active.tint.0, active.tint.1, active.tint.2, 0xFF),
            ..active
        };
        let surface = self.surface.clone();
        let dwrite = self.dev.dwrite.clone();
        let mut hits = Vec::new();
        let mut md_total_h = self.md_total_h;

        let text_cache = std::mem::take(&mut self.text);
        let res = draw_on(&surface, &dwrite, &text_cache, &theme, self.scale, |p| {
            md_total_h = self.draw(p, &mut hits);
        });
        self.text = text_cache;
        self.hits = hits;
        self.md_total_h = md_total_h;
        if let Err(e) = res {
            log::debug(&format!("studio redraw failed: {e}"));
        }
    }

    fn draw(&mut self, p: &mut Painter, hits: &mut Vec<(RectF, Hit)>) -> f32 {
        let theme = p.theme.clone();
        let (w, h) = self.size;
        let surface_bg = opaque_surface_bg(&theme);
        let board_bg = opaque_board_bg(&theme);

        p.round_rect(RectF { x: 0.0, y: 0.0, w, h }, 0.0, surface_bg);
        self.draw_toolbar(p, w, &theme, hits);
        let sb_w = self.sidebar_width();
        if sb_w > 1.0 {
            p.push_clip(RectF { x: 0.0, y: TOP_H, w: sb_w, h: (h - TOP_H).max(0.0) });
            self.draw_sidebar(p, h, &theme, hits);
            p.pop_clip();
        }

        let main = self.main_rect();
        p.round_rect(main, 0.0, board_bg);
        if sb_w > 1.0 {
            p.round_rect(RectF { x: main.x, y: main.y, w: 1.0, h: main.h }, 0.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x1A));
        }
        p.round_rect(RectF { x: 0.0, y: TOP_H, w, h: 1.0 }, 0.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x1A));

        let mut total_h = self.md_total_h;
        match self.tab {
            StudioTab::Notes => {
                total_h = self.draw_notes_area(p, main, &theme, hits);
            }
            StudioTab::Canvas => self.draw_canvas_area(p, main, &theme, hits),
            StudioTab::Graph => self.draw_graph_area(p, main, &theme, hits),
        }
        total_h
    }

    fn draw_toolbar(&self, p: &mut Painter, w: f32, theme: &Theme, hits: &mut Vec<(RectF, Hit)>) {
        // Left: Aurari brand mark + sidebar collapse toggle + active Vault picker pill
        crate::ui::brand::draw_aurari_mark(p, RectF { x: 14.0, y: 12.0, w: 28.0, h: 28.0 });

        let spec = p.style();
        let sb_btn = RectF { x: 50.0, y: 11.0, w: 30.0, h: 30.0 };
        let sb_hov = sb_btn.contains(self.pointer.0, self.pointer.1);
        p.panel_button(sb_btn, self.sidebar_collapsed);
        if sb_hov && !self.sidebar_collapsed {
            p.round_rect(sb_btn, spec.control_radius.min(15.0), theme.text.with_alpha(0x10));
        }
        p.icon(
            if self.sidebar_collapsed { '\u{E76C}' } else { '\u{E76B}' },
            sb_btn,
            12.0,
            if self.sidebar_collapsed { p.panel_button_ink(true) } else { theme.text },
        );
        hits.push((sb_btn, Hit::ToggleSidebar));

        let compact_bar = w < 900.0;
        let vault_w = if compact_bar { 108.0 } else { 152.0 };
        let vault_r = RectF { x: 86.0, y: 11.0, w: vault_w, h: 30.0 };
        let vault_hov = vault_r.contains(self.pointer.0, self.pointer.1);
        p.panel_button(vault_r, false);
        if vault_hov {
            p.round_rect(vault_r, spec.control_radius.min(15.0), theme.text.with_alpha(0x10));
        }
        p.icon('\u{E8B7}', RectF { x: vault_r.x + 10.0, w: 16.0, ..vault_r }, 12.5, theme.accent);
        p.text(
            &vault_display_name(&self.root),
            RectF { x: vault_r.x + 30.0, w: vault_r.w - 38.0, ..vault_r },
            &TextStyle { size: 12.5, weight: 600, color: theme.text, ellipsis: true, ..TextStyle::default() },
        );
        hits.push((vault_r, Hit::PickVault));
        let left_end = vault_r.x + vault_r.w + 10.0;

        // Right contextual controls (measure first so center tabs never collide)
        let mut right_specs: Vec<(&str, Option<char>, bool, Hit)> = vec![
            ("", Some('\u{E8A7}'), false, Hit::OpenExplorer),
            (if compact_bar { "" } else { "Hoje" }, Some('\u{E787}'), false, Hit::DailyNote),
        ];
        match self.tab {
            StudioTab::Notes => {
                for (mode, lbl) in [
                    (NoteViewMode::Split, tr("Split")),
                    (NoteViewMode::Edit, tr("Edit")),
                    (NoteViewMode::Read, tr("Read")),
                ] {
                    right_specs.push((lbl, None, self.note_mode == mode, Hit::NoteMode(mode)));
                }
            }
            StudioTab::Canvas => {
                right_specs.push((tr("Fit"), None, false, Hit::FitCamera));
                right_specs.push((if compact_bar { "" } else { tr("Add card") }, Some('\u{E710}'), false, Hit::CanvasAddCard));
            }
            StudioTab::Graph => {
                right_specs.push((tr("Fit"), None, false, Hit::FitCamera));
                right_specs.push((tr("Global"), None, !self.graph_local, Hit::ToggleGraphScope(false)));
                right_specs.push((tr("Local"), None, self.graph_local, Hit::ToggleGraphScope(true)));
            }
        }
        let pill_st = TextStyle { size: 11.8, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
        let right_widths: Vec<f32> = right_specs
            .iter()
            .map(|(label, glyph, _, _)| {
                let tw = if label.is_empty() { 0.0 } else { p.text_width(label, &pill_st).ceil() + 14.0 };
                let gw = if glyph.is_some() { 20.0 } else { 0.0 };
                (tw + gw + 8.0).max(32.0)
            })
            .collect();
        let total_right_w: f32 = right_widths.iter().map(|bw| bw + 6.0).sum::<f32>() + 14.0;
        let max_seg_w = (w - left_end - total_right_w - 8.0).max(120.0);

        // Center: Segmented Studio tabs (uses live sidebar width and shrinks cleanly when tight)
        let tabs = [
            (StudioTab::Notes, tr("Notes"), '\u{E70B}'),
            (StudioTab::Canvas, tr("Canvas"), '\u{E8A9}'),
            (StudioTab::Graph, tr("Graph"), '\u{E9D2}'),
        ];
        let seg_w = 294.0_f32.min(max_seg_w);
        let icon_only_tabs = seg_w < 210.0;
        let min_seg_x = (self.sidebar_width() + 10.0).max(left_end).min((w - total_right_w - seg_w - 4.0).max(left_end));
        let seg_x = ((w - seg_w) / 2.0).clamp(left_end, (w - total_right_w - seg_w - 4.0).max(left_end)).max(min_seg_x);
        let seg_r = RectF { x: seg_x, y: 10.0, w: seg_w, h: 32.0 };
        let spec = p.style();
        let seg_rad = spec.control_radius.min(16.0);
        let tab_rad = spec.control_radius.min(14.0);
        let pill_rad = spec.control_radius.min(15.0);
        if spec.style == crate::config::VisualStyle::Obsidian {
            p.round_rect(seg_r, seg_rad, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10));
        } else {
            p.round_rect(seg_r, seg_rad, p.well_bg());
            p.round_rect_stroke(seg_r, seg_rad, 1.0, p.inner_border());
        }
        let item_w = seg_w / 3.0;
        for (i, (tab, lbl, glyph)) in tabs.into_iter().enumerate() {
            let r = RectF { x: seg_x + i as f32 * item_w + 2.0, y: 12.0, w: item_w - 4.0, h: 28.0 };
            let on = self.tab == tab;
            let hov = r.contains(self.pointer.0, self.pointer.1);
            if on {
                p.panel_button(r, true);
            } else if hov {
                p.round_rect(r, tab_rad, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x12));
            }
            let active_fg = p.panel_button_ink(true);
            let icon_col = if on {
                if spec.style == crate::config::VisualStyle::Obsidian { theme.accent } else { active_fg }
            } else {
                theme.subtext
            };
            let text_col = if on { active_fg } else { theme.subtext };
            if icon_only_tabs {
                p.icon(glyph, r, 12.5, icon_col);
            } else {
                p.icon(glyph, RectF { x: r.x + 10.0, w: 14.0, ..r }, 12.0, icon_col);
                p.text(
                    lbl,
                    RectF { x: r.x + 26.0, w: (r.w - 32.0).max(0.0), ..r },
                    &TextStyle { size: 12.2, weight: if on { 700 } else { 500 }, color: text_col, ellipsis: true, ..TextStyle::default() },
                );
            }
            hits.push((r, Hit::Tab(tab)));
        }

        let mut rx = w - 14.0;
        for ((label, glyph, active, hit), bw) in right_specs.into_iter().zip(right_widths) {
            let gw = if glyph.is_some() { 20.0 } else { 0.0 };
            rx -= bw;
            let r = RectF { x: rx, y: 11.0, w: bw, h: 30.0 };
            let hov = r.contains(self.pointer.0, self.pointer.1);
            p.panel_button(r, active);
            if hov && !active {
                p.round_rect(r, pill_rad, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10));
            }
            let fg = p.panel_button_ink(active);
            if let Some(g) = glyph {
                let gcol = if active && spec.style == crate::config::VisualStyle::Obsidian { theme.accent } else { fg };
                p.icon(g, if label.is_empty() { r } else { RectF { x: r.x + 8.0, w: 16.0, ..r } }, 12.5, gcol);
            }
            if !label.is_empty() {
                let st = TextStyle { color: fg, ..pill_st };
                p.text(label, RectF { x: r.x + gw, w: r.w - gw, ..r }, &st);
            }
            hits.push((r, hit));
            rx -= 6.0;
        }
    }

    fn draw_sidebar(&mut self, p: &mut Painter, h: f32, theme: &Theme, hits: &mut Vec<(RectF, Hit)>) {
        // Top action row in sidebar: Nova nota, Canvas, + Grupo, Refresh
        let y0 = TOP_H + PAD;
        let grp_w = 28.0;
        let ref_w = 26.0;
        let btn_w = ((SIDEBAR_W - 2.0 * PAD - grp_w - ref_w - 18.0) / 2.0).max(52.0);
        let b_note = RectF { x: PAD, y: y0, w: btn_w, h: 30.0 };
        let b_cv = RectF { x: b_note.x + btn_w + 6.0, y: y0, w: btn_w, h: 30.0 };
        let b_grp = RectF { x: b_cv.x + btn_w + 6.0, y: y0, w: grp_w, h: 30.0 };
        let b_ref = RectF { x: b_grp.x + grp_w + 6.0, y: y0, w: ref_w, h: 30.0 };

        let spec = p.style();
        let row_r = spec.control_radius.min(8.0);
        let crisp_cards = matches!(spec.style, crate::config::VisualStyle::Hardware | crate::config::VisualStyle::Zen);

        for (r, glyph, lbl, hit) in [
            (b_note, '\u{E70B}', tr("New note"), Hit::NewNote),
            (b_cv, '\u{E8A9}', tr("Canvas"), Hit::NewCanvas),
        ] {
            p.panel_button(r, false);
            p.icon(glyph, RectF { x: r.x + 6.0, w: 13.0, ..r }, 11.0, theme.accent);
            p.text(lbl, RectF { x: r.x + 21.0, w: (r.w - 24.0).max(20.0), ..r }, &TextStyle { size: 11.2, weight: 600, color: theme.text, ellipsis: true, ..TextStyle::default() });
            hits.push((r, hit));
        }
        p.panel_button(b_grp, b_grp.contains(self.pointer.0, self.pointer.1));
        p.icon('\u{E8F4}', b_grp, 12.0, if b_grp.contains(self.pointer.0, self.pointer.1) { p.panel_button_ink(true) } else { theme.accent });
        hits.push((b_grp, Hit::NewGroup));

        p.panel_button(b_ref, false);
        p.icon('\u{E72C}', b_ref, 11.5, theme.subtext);
        hits.push((b_ref, Hit::RefreshVault));

        let dragging_rel = match &self.drag {
            Some(DragOp::SidebarItem { rel_path, moved: true, .. }) => Some(rel_path.clone()),
            _ => None,
        };
        let root_zone_h = if dragging_rel.is_some() { 30.0 } else { 0.0 };
        let list = RectF { x: PAD, y: y0 + 38.0, w: SIDEBAR_W - 2.0 * PAD, h: (h - y0 - 46.0 - root_zone_h).max(40.0) };
        self.sidebar_drop_targets.clear();
        p.push_clip(list);

        if self.tab == StudioTab::Graph {
            let tags = self.index.all_tags();
            let total = (tags.len() + 1) as f32 * (ROW_H + 3.0);
            self.sidebar_scroll = self.sidebar_scroll.min((total - list.h).max(0.0)).max(0.0);
            let mut ry = list.y - self.sidebar_scroll;

            let all_on = self.graph_tag.is_none();
            let all_r = RectF { x: list.x, y: ry, w: list.w, h: ROW_H };
            if all_on {
                p.round_rect(all_r, row_r, p.active_fill());
            }
            p.text(tr("All tags"), RectF { x: all_r.x + 10.0, w: all_r.w - 20.0, ..all_r }, &TextStyle { size: 12.2, weight: 600, color: if all_on { p.active_ink() } else { theme.text }, ..TextStyle::default() });
            hits.push((all_r, Hit::FilterTag(None)));
            ry += ROW_H + 3.0;

            for t in tags {
                let row = RectF { x: list.x, y: ry, w: list.w, h: ROW_H };
                if row.y + row.h > list.y && row.y < list.y + list.h {
                    let on = self.graph_tag.as_deref() == Some(t.as_str());
                    if on {
                        p.round_rect(row, row_r, p.active_fill());
                    }
                    p.text(&format!("#{t}"), RectF { x: row.x + 10.0, w: row.w - 20.0, ..row }, &TextStyle { size: 12.0, color: if on { p.active_ink() } else { theme.subtext }, ..TextStyle::default() });
                    hits.push((row, Hit::FilterTag(Some(t))));
                }
                ry += ROW_H + 3.0;
            }
        } else {
            let entries: Vec<_> = self
                .index
                .entries
                .iter()
                .filter(|e| matches!(e.kind, FileKind::Markdown | FileKind::Canvas))
                .collect();
            let entry_map: std::collections::HashMap<&str, _> = entries.iter().map(|e| (e.rel_path.as_str(), *e)).collect();
            let rows = self.groups.build_rows(&entries);
            let total = rows.len() as f32 * (ROW_H + 3.0);
            self.sidebar_scroll = self.sidebar_scroll.min((total - list.h).max(0.0)).max(0.0);
            let mut ry = list.y - self.sidebar_scroll;

            for sr in rows {
                let row = RectF { x: list.x, y: ry, w: list.w, h: ROW_H };
                if row.y + row.h > list.y && row.y < list.y + list.h {
                    let top = row.y.max(list.y);
                    let clipped = RectF { y: top, h: (row.y + row.h).min(list.y + list.h) - top, ..row };
                    match sr {
                        SidebarRow::GroupHeader { id, name, collapsed, count } => {
                            let hovered = row.contains(self.pointer.0, self.pointer.1);
                            let drop_hi = dragging_rel.is_some() && hovered;
                            if drop_hi {
                                p.round_rect(row, row_r, Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x3A));
                                p.round_rect_stroke(row, row_r, 1.2, theme.accent);
                            } else if crisp_cards {
                                p.round_rect(row, row_r, if hovered { Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10) } else { p.well_bg() });
                                p.round_rect_stroke(row, row_r, 1.0, p.inner_border());
                            } else if hovered {
                                p.round_rect(row, row_r, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10));
                            } else {
                                p.round_rect(row, row_r, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x07));
                            }
                            let chev = if collapsed { '\u{E76C}' } else { '\u{E70D}' };
                            p.icon(chev, RectF { x: row.x + 6.0, w: 12.0, ..row }, 9.5, theme.subtext);
                            p.icon('\u{E8B7}', RectF { x: row.x + 20.0, w: 14.0, ..row }, 11.5, theme.accent);
                            let is_renaming = self.renaming_group.as_ref().is_some_and(|(gid, _)| gid == &id);
                            if is_renaming
                                && let Some((_, field)) = &self.renaming_group
                            {
                                let fr = RectF { x: row.x + 38.0, y: row.y + 3.0, w: (row.w - 44.0).max(40.0), h: row.h - 6.0 };
                                p.round_rect(fr, 6.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x1A));
                                field.draw(p, RectF { x: fr.x + 6.0, w: fr.w - 12.0, ..fr }, "Nome do grupo", 11.8);
                            } else {
                                let cnt_txt = format!("{count}");
                                let cst = TextStyle { size: 10.5, weight: 600, color: theme.subtext, align: Align::Right, ..TextStyle::default() };
                                p.text(&cnt_txt, RectF { x: row.x + row.w - 28.0, w: 20.0, ..row }, &cst);
                                p.text(
                                    &name,
                                    RectF { x: row.x + 38.0, w: (row.w - 68.0).max(24.0), ..row },
                                    &TextStyle { size: 12.0, weight: 700, color: theme.text, ellipsis: true, ..TextStyle::default() },
                                );
                            }
                            hits.push((clipped, Hit::ToggleGroup(id.clone())));
                            self.sidebar_drop_targets.push((clipped, SidebarDropTarget::Group(id)));
                        }
                        SidebarRow::Entry { rel_path, group_id } => {
                            let Some(e) = entry_map.get(rel_path.as_str()).copied() else {
                                ry += ROW_H + 3.0;
                                continue;
                            };
                            let indent = if group_id.is_some() { 14.0 } else { 0.0 };
                            let erow = RectF { x: row.x + indent, w: (row.w - indent).max(60.0), ..row };
                            let on = match self.tab {
                                StudioTab::Notes => self.active_note.as_deref() == Some(e.rel_path.as_str()),
                                StudioTab::Canvas => self.active_canvas.as_deref() == Some(e.rel_path.as_str()),
                                StudioTab::Graph => false,
                            };
                            let hovered = erow.contains(self.pointer.0, self.pointer.1);
                            let is_dragged = dragging_rel.as_deref() == Some(e.rel_path.as_str());
                            let confirming = self.confirm_delete_entry.as_deref() == Some(e.rel_path.as_str());
                            let show_del = dragging_rel.is_none() && (confirming || hovered || on);

                            if on {
                                let af = p.active_fill();
                                let fill = if is_dragged { Rgba(af.0, af.1, af.2, af.3 / 2) } else { af };
                                p.round_rect(erow, row_r, fill);
                            } else if hovered && dragging_rel.is_none() {
                                p.round_rect(erow, row_r, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10));
                            }
                            if dragging_rel.is_some() && !is_dragged && hovered {
                                p.round_rect(RectF { x: erow.x + 4.0, y: erow.y, w: erow.w - 8.0, h: 2.0 }, 1.0, theme.accent);
                            }

                            let del_st = TextStyle { size: 10.8, weight: 700, color: Rgba(0xFF, 0xFF, 0xFF, 0xFF), align: Align::Center, ..TextStyle::default() };
                            let del_w = if confirming {
                                (p.text_width(tr("Delete"), &del_st).ceil() + 14.0).clamp(48.0, 74.0)
                            } else if show_del {
                                24.0
                            } else {
                                0.0
                            };
                            let title_pad = if del_w > 0.0 { del_w + 6.0 } else { 8.0 };

                            let active_fg = p.active_ink();
                            let glyph = if e.kind == FileKind::Canvas { '\u{E8A9}' } else { '\u{E70B}' };
                            let icon_col = if on && spec.solid_active {
                                active_fg
                            } else if e.kind == FileKind::Canvas {
                                theme.accent
                            } else if on {
                                active_fg
                            } else {
                                theme.subtext
                            };
                            p.icon(glyph, RectF { x: erow.x + 8.0, w: 14.0, ..erow }, 11.5, icon_col);
                            p.text(
                                &e.title,
                                RectF { x: erow.x + 28.0, w: (erow.w - 28.0 - title_pad).max(24.0), ..erow },
                                &TextStyle { size: 12.2, weight: if on { 600 } else { 400 }, color: if on { active_fg } else { theme.subtext }, ellipsis: true, ..TextStyle::default() },
                            );

                            let e_clipped = RectF { y: top, h: (erow.y + erow.h).min(list.y + list.h) - top, ..erow };
                            hits.push((e_clipped, Hit::SelectEntry(e.rel_path.clone())));
                            self.sidebar_drop_targets.push((e_clipped, SidebarDropTarget::Item { rel_path: e.rel_path.clone(), group_id }));

                            if show_del {
                                let del_r = RectF {
                                    x: erow.x + erow.w - del_w - 3.0,
                                    y: erow.y + (erow.h - 22.0) / 2.0,
                                    w: del_w,
                                    h: 22.0,
                                };
                                let del_rad = spec.control_radius.min(6.0);
                                if confirming {
                                    p.round_rect(del_r, del_rad, Rgba(0xE8, 0x45, 0x45, 0xE8));
                                    p.text(tr("Delete"), del_r, &del_st);
                                } else {
                                    let del_hov = del_r.contains(self.pointer.0, self.pointer.1);
                                    if del_hov {
                                        p.round_rect(del_r, del_rad, Rgba(0xFB, 0x6E, 0x6E, 0x2A));
                                    }
                                    p.icon(
                                        '\u{E74D}',
                                        del_r,
                                        11.5,
                                        if del_hov { Rgba(0xFB, 0x6E, 0x6E, 0xFF) } else if on && spec.solid_active { active_fg } else { theme.subtext },
                                    );
                                }
                                let dtop = del_r.y.max(list.y);
                                let dh = ((del_r.y + del_r.h).min(list.y + list.h) - dtop).max(0.0);
                                if dh > 0.0 {
                                    hits.push((RectF { y: dtop, h: dh, ..del_r }, Hit::DeleteEntry(e.rel_path.clone())));
                                }
                            }
                        }
                    }
                }
                ry += ROW_H + 3.0;
            }
        }
        p.pop_clip();

        if dragging_rel.is_some() {
            let rz = RectF { x: PAD, y: list.y + list.h + 4.0, w: SIDEBAR_W - 2.0 * PAD, h: 26.0 };
            let rz_hov = rz.contains(self.pointer.0, self.pointer.1);
            p.round_rect(rz, 7.0, Rgba(theme.accent.0, theme.accent.1, theme.accent.2, if rz_hov { 0x36 } else { 0x16 }));
            p.round_rect_stroke(rz, 7.0, 1.0, theme.accent);
            p.text("Soltar na raiz (sem grupo)", rz, &TextStyle { size: 11.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() });
            self.sidebar_drop_targets.push((rz, SidebarDropTarget::RootZone));
        }
    }

    fn draw_notes_area(&mut self, p: &mut Painter, main: RectF, theme: &Theme, hits: &mut Vec<(RectF, Hit)>) -> f32 {
        let Some(rel) = self.active_note.clone() else {
            let cy = main.y + main.h / 2.0 - 28.0;
            p.icon('\u{E70B}', RectF { x: main.x, y: cy, w: main.w, h: 32.0 }, 24.0, theme.accent);
            p.text(
                tr("Select or create a Markdown note"),
                RectF { x: main.x, y: cy + 38.0, w: main.w, h: 24.0 },
                &TextStyle { size: 14.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() },
            );
            return 0.0;
        };

        let backlinks = self.index.backlinks(&rel);
        match self.note_mode {
            NoteViewMode::Read => {
                let (h, phits) = draw_markdown_preview(
                    p,
                    main.inset(6.0),
                    self.md_scroll,
                    &self.parsed_note,
                    &backlinks,
                    &self.root,
                    &self.index,
                    &mut self.bitmaps,
                );
                for (r, act) in phits {
                    hits.push((r, Hit::Preview(act)));
                }
                h
            }
            NoteViewMode::Edit => {
                let edit_r = main.inset(16.0);
                p.round_rect(edit_r, 12.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x0A));
                self.note_editor.draw(p, edit_r.inset(14.0), tr("Write Markdown here…"), 13.5);
                0.0
            }
            NoteViewMode::Split => {
                let half_w = (main.w - 1.0) / 2.0;
                let left = RectF { w: half_w, ..main };
                let right = RectF { x: main.x + half_w + 1.0, w: half_w, ..main };
                p.round_rect(RectF { x: main.x + half_w, y: main.y, w: 1.0, h: main.h }, 0.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x16));
                let edit_r = left.inset(12.0);
                p.round_rect(edit_r, 12.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x0A));
                self.note_editor.draw(p, edit_r.inset(12.0), tr("Write Markdown here…"), 13.0);

                let (h, phits) = draw_markdown_preview(
                    p,
                    right.inset(6.0),
                    self.md_scroll,
                    &self.parsed_note,
                    &backlinks,
                    &self.root,
                    &self.index,
                    &mut self.bitmaps,
                );
                for (r, act) in phits {
                    hits.push((r, Hit::Preview(act)));
                }
                h
            }
        }
    }

    fn draw_canvas_area(&mut self, p: &mut Painter, main: RectF, theme: &Theme, hits: &mut Vec<(RectF, Hit)>) {
        if self.active_canvas.is_none() {
            let cy = main.y + main.h * 0.4;
            p.icon('\u{E8A9}', RectF { x: main.x, y: cy - 30.0, w: main.w, h: 32.0 }, 28.0, theme.accent);
            p.text(
                tr("No Canvas open in this Vault"),
                RectF { x: main.x, y: cy + 8.0, w: main.w, h: 24.0 },
                &TextStyle { size: 14.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() },
            );
            let btn = RectF { x: main.x + (main.w - 140.0) / 2.0, y: cy + 44.0, w: 140.0, h: 32.0 };
            p.round_rect(btn, 16.0, Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x38));
            p.text(tr("New canvas"), btn, &TextStyle { size: 12.5, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() });
            hits.push((btn, Hit::NewCanvas));
            return;
        }

        draw_canvas_board(
            p,
            main,
            &self.canvas_cam,
            &self.canvas_doc,
            self.canvas_selected,
            self.canvas_hovered,
            &self.root,
            &self.index,
            &mut self.bitmaps,
            theme,
        );

        let surface_bg = opaque_surface_bg(theme);
        if let Some(from_idx) = self.connecting_from
            && let Some(from_node) = self.canvas_doc.nodes.get(from_idx)
        {
            let to_world = self.canvas_cam.screen_to_world(self.pointer.0, self.pointer.1);
            let snap_idx = hit_test_node(&self.canvas_doc.nodes, to_world.0, to_world.1).filter(|&i| i != from_idx);
            draw_connecting_preview(
                p,
                main,
                &self.canvas_cam,
                from_node,
                to_world,
                snap_idx.and_then(|i| self.canvas_doc.nodes.get(i)),
                theme,
            );
            let tip = tr("Click another card to connect · Esc to cancel");
            let tip_st = TextStyle { size: 11.8, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
            let tw = (p.text_width(tip, &tip_st).ceil() + 28.0).min((main.w - 32.0).max(160.0));
            let banner = RectF { x: main.x + (main.w - tw) / 2.0, y: main.y + 12.0, w: tw, h: 28.0 };
            p.round_rect(banner, 14.0, surface_bg);
            p.round_rect_stroke(banner, 14.0, 1.2, theme.accent);
            p.text(tip, banner, &tip_st);
        }

        let zoom_pct = format!("{}%", (self.canvas_cam.zoom * 100.0).round() as i32);
        let badge = RectF { x: main.x + main.w - 70.0, y: main.y + 12.0, w: 56.0, h: 24.0 };
        p.round_rect(badge, 12.0, surface_bg);
        p.round_rect_stroke(badge, 12.0, 1.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x24));
        p.text(&zoom_pct, badge, &TextStyle { size: 11.0, weight: 600, mono: true, color: theme.subtext, align: Align::Center, ..TextStyle::default() });

        let dr = self.card_drawer_rect();
        if let Some((_, tb)) = &mut self.editing_card {
            p.round_rect(RectF { x: dr.x + 2.0, y: dr.y + 8.0, w: dr.w, h: dr.h }, 14.0, Rgba(0, 0, 0, 0x22));
            p.round_rect(RectF { x: dr.x + 1.0, y: dr.y + 3.0, w: dr.w, h: dr.h }, 14.0, Rgba(0, 0, 0, 0x30));
            p.round_rect(dr, 14.0, opaque_card_bg(theme));
            p.round_rect_stroke(dr, 14.0, 1.2, Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x88));
            let btn_st = TextStyle { size: 12.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
            let btn_w = (p.text_width(tr("Save"), &btn_st).max(p.text_width(tr("Cancel"), &btn_st)).ceil() + 26.0).clamp(80.0, 128.0);
            let text_r = RectF { x: dr.x + 14.0, y: dr.y + 10.0, w: (dr.w - btn_w - 40.0).max(80.0), h: dr.h - 20.0 };
            tb.draw(p, text_r, tr("Edit card text…"), 13.0);

            let save_r = RectF { x: dr.x + dr.w - btn_w - 14.0, y: dr.y + 14.0, w: btn_w, h: 30.0 };
            let cancel_r = RectF { x: save_r.x, y: save_r.y + 38.0, w: btn_w, h: 30.0 };
            p.round_rect(save_r, 8.0, Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x42));
            p.text(tr("Save"), save_r, &btn_st);
            p.round_rect(cancel_r, 8.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x14));
            p.text(tr("Cancel"), cancel_r, &TextStyle { size: 12.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() });
            hits.push((save_r, Hit::SaveCardEdit));
            hits.push((cancel_r, Hit::CancelCardEdit));
        }

        if let Some(menu) = self.context_menu.clone() {
            self.draw_canvas_context_menu(p, main, &menu, theme, hits);
        }
    }

    fn draw_canvas_context_menu(
        &self,
        p: &mut Painter,
        main: RectF,
        menu: &CanvasContextMenu,
        theme: &Theme,
        hits: &mut Vec<(RectF, Hit)>,
    ) {
        const MENU_W: f32 = 210.0;
        const ITEM_H: f32 = 29.0;
        const DIV_H: f32 = 9.0;
        const PAD_M: f32 = 8.0;

        let spec = p.style();
        let menu_r = spec.popup_radius.min(12.0);
        let row_r = spec.control_radius.min(7.0);
        let menu_bg = opaque_surface_bg(theme);
        let div_col = Rgba(theme.text.0, theme.text.1, theme.text.2, 0x1E);

        match &menu.target {
            CanvasMenuTarget::Node(idx) => {
                let Some(node) = self.canvas_doc.nodes.get(*idx) else { return };
                let is_text = node.node_type == "text";
                let has_edges = self.canvas_doc.edges.iter().any(|e| e.from_node == node.id || e.to_node == node.id);
                let fmt_strip_h = 34.0;
                let menu_h = PAD_M * 2.0
                    + if is_text { fmt_strip_h + ITEM_H + DIV_H } else { 0.0 }
                    + ITEM_H
                    + if has_edges { ITEM_H } else { 0.0 }
                    + DIV_H + 18.0 + 30.0
                    + DIV_H + ITEM_H * 2.0;

                let mx = menu.pos.0.clamp(main.x + 8.0, (main.x + main.w - MENU_W - 8.0).max(main.x + 8.0));
                let my = menu.pos.1.clamp(main.y + 8.0, (main.y + main.h - menu_h - 8.0).max(main.y + 8.0));
                let box_r = RectF { x: mx, y: my, w: MENU_W, h: menu_h };
                p.round_rect(RectF { x: box_r.x + 2.0, y: box_r.y + 8.0, w: box_r.w, h: box_r.h }, menu_r, Rgba(0, 0, 0, 0x22));
                p.round_rect(RectF { x: box_r.x + 1.0, y: box_r.y + 3.0, w: box_r.w, h: box_r.h }, menu_r, Rgba(0, 0, 0, 0x32));
                p.round_rect(box_r, menu_r, menu_bg);
                p.draw_surface_chrome(box_r, menu_r, theme.accent);

                let mut cy = my + PAD_M;
                let draw_item = |p: &mut Painter, cy: &mut f32, hits: &mut Vec<(RectF, Hit)>, glyph: char, label: &str, col: Rgba, hit: Hit| {
                    let row = RectF { x: mx + 6.0, y: *cy, w: MENU_W - 12.0, h: ITEM_H };
                    if row.contains(self.pointer.0, self.pointer.1) {
                        p.round_rect(row, row_r, Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x2E));
                    }
                    p.icon(glyph, RectF { x: row.x + 8.0, w: 16.0, ..row }, 12.5, col);
                    p.text(label, RectF { x: row.x + 30.0, w: row.w - 36.0, ..row }, &TextStyle { size: 12.2, weight: 500, color: col, ..TextStyle::default() });
                    hits.push((row, hit));
                    *cy += ITEM_H;
                };
                let draw_divider = |p: &mut Painter, cy: &mut f32| {
                    p.round_rect(RectF { x: mx + 10.0, y: *cy + 4.0, w: MENU_W - 20.0, h: 1.0 }, 0.0, div_col);
                    *cy += DIV_H;
                };

                if is_text {
                    // Compact single horizontal formatting strip: H | B | I | List (~116 DIP shorter)
                    let fmt_btns = [
                        ("H", CardFmt::Heading),
                        ("B", CardFmt::Bold),
                        ("I", CardFmt::Italic),
                        ("•", CardFmt::List),
                    ];
                    let gap = 4.0;
                    let bw = (MENU_W - 12.0 - gap * 3.0) / 4.0;
                    for (fi, (lbl, fmt)) in fmt_btns.into_iter().enumerate() {
                        let br = RectF { x: mx + 6.0 + fi as f32 * (bw + gap), y: cy + 2.0, w: bw, h: 28.0 };
                        let hov = br.contains(self.pointer.0, self.pointer.1);
                        p.round_rect(
                            br,
                            7.0,
                            if hov {
                                Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x36)
                            } else {
                                Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10)
                            },
                        );
                        p.text(
                            lbl,
                            br,
                            &TextStyle { size: 13.0, weight: 700, color: theme.text, align: Align::Center, ..TextStyle::default() },
                        );
                        hits.push((br, Hit::CardFormat(*idx, fmt)));
                    }
                    cy += fmt_strip_h;
                    draw_item(p, &mut cy, hits, '\u{E70F}', tr("Edit text"), theme.text, Hit::CardEdit(*idx));
                    draw_divider(p, &mut cy);
                }

                draw_item(p, &mut cy, hits, '\u{E72A}', tr("Add arrow"), theme.accent, Hit::CardStartConnect(*idx));
                if has_edges {
                    draw_item(p, &mut cy, hits, '\u{E74D}', tr("Remove arrows"), theme.subtext, Hit::CardClearEdges(*idx));
                }
                draw_divider(p, &mut cy);

                p.text(
                    tr("Card color"),
                    RectF { x: mx + 14.0, y: cy, w: MENU_W - 28.0, h: 18.0 },
                    &TextStyle { size: 10.8, weight: 600, color: theme.subtext, ..TextStyle::default() },
                );
                cy += 18.0;

                let swatches: [Option<&str>; 7] = [None, Some("1"), Some("2"), Some("3"), Some("4"), Some("5"), Some("6")];
                let step_w = (MENU_W - 24.0) / 7.0;
                for (si, spec) in swatches.into_iter().enumerate() {
                    let cx = mx + 12.0 + step_w * (si as f32 + 0.5);
                    let sw_cy = cy + 15.0;
                    let selected = node.color.as_deref() == spec;
                    if let Some(rgba) = spec.and_then(canvas_color_rgba) {
                        p.circle(cx, sw_cy, 7.5, rgba);
                    } else {
                        p.circle(cx, sw_cy, 7.5, opaque_card_bg(theme));
                        p.round_rect_stroke(RectF { x: cx - 7.5, y: sw_cy - 7.5, w: 15.0, h: 15.0 }, 7.5, 1.2, theme.subtext);
                    }
                    if selected {
                        p.round_rect_stroke(RectF { x: cx - 10.0, y: sw_cy - 10.0, w: 20.0, h: 20.0 }, 10.0, 1.6, theme.text);
                    }
                    let sr = RectF { x: cx - 12.0, y: cy + 2.0, w: 24.0, h: 26.0 };
                    hits.push((sr, Hit::CardColor(*idx, spec.map(str::to_string))));
                }
                cy += 30.0;
                draw_divider(p, &mut cy);

                draw_item(p, &mut cy, hits, '\u{E8C8}', tr("Duplicate"), theme.text, Hit::CardDuplicate(*idx));
                draw_item(p, &mut cy, hits, '\u{E74D}', tr("Delete"), Rgba(0xFB, 0x6E, 0x6E, 0xFF), Hit::CardDelete(*idx));
            }
            CanvasMenuTarget::Empty { wx, wy } => {
                let has_undo = !self.canvas_undo.is_empty();
                let menu_h = PAD_M * 2.0 + ITEM_H * if has_undo { 3.0 } else { 2.0 };
                let mx = menu.pos.0.clamp(main.x + 8.0, (main.x + main.w - MENU_W - 8.0).max(main.x + 8.0));
                let my = menu.pos.1.clamp(main.y + 8.0, (main.y + main.h - menu_h - 8.0).max(main.y + 8.0));
                let box_r = RectF { x: mx, y: my, w: MENU_W, h: menu_h };
                p.round_rect(RectF { x: box_r.x + 2.0, y: box_r.y + 8.0, w: box_r.w, h: box_r.h }, menu_r, Rgba(0, 0, 0, 0x22));
                p.round_rect(RectF { x: box_r.x + 1.0, y: box_r.y + 3.0, w: box_r.w, h: box_r.h }, menu_r, Rgba(0, 0, 0, 0x32));
                p.round_rect(box_r, menu_r, menu_bg);
                p.draw_surface_chrome(box_r, menu_r, theme.accent);

                let mut cy = my + PAD_M;
                let mut item = |glyph: char, label: &str, hit: Hit| {
                    let row = RectF { x: mx + 6.0, y: cy, w: MENU_W - 12.0, h: ITEM_H };
                    if row.contains(self.pointer.0, self.pointer.1) {
                        p.round_rect(row, row_r, Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x2E));
                    }
                    p.icon(glyph, RectF { x: row.x + 8.0, w: 16.0, ..row }, 12.5, theme.text);
                    p.text(label, RectF { x: row.x + 30.0, w: row.w - 36.0, ..row }, &TextStyle { size: 12.2, weight: 500, color: theme.text, ..TextStyle::default() });
                    hits.push((row, hit));
                    cy += ITEM_H;
                };

                item('\u{E710}', tr("Add card here"), Hit::CanvasAddCardAt(*wx, *wy));
                item('\u{E9A6}', tr("Fit"), Hit::FitCamera);
                if has_undo {
                    item('\u{E7A7}', tr("Undo"), Hit::CanvasUndo);
                }
            }
        }
    }

    fn draw_graph_area(&self, p: &mut Painter, main: RectF, theme: &Theme, _hits: &mut Vec<(RectF, Hit)>) {
        if self.graph.nodes.is_empty() {
            let cy = main.y + main.h / 2.0 - 28.0;
            p.icon('\u{E9D2}', RectF { x: main.x, y: cy, w: main.w, h: 32.0 }, 24.0, theme.accent);
            p.text(
                tr("No linked notes or cards found yet"),
                RectF { x: main.x, y: cy + 38.0, w: main.w, h: 24.0 },
                &TextStyle { size: 14.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() },
            );
            return;
        }
        let active_id = self.active_note.as_deref().or(self.active_canvas.as_deref());
        draw_force_graph(p, main, &self.graph_cam, &self.graph, active_id, self.graph_hovered, self.graph_selected, theme);

        let info = format!("{} nodes · {} links", self.graph.nodes.len(), self.graph.edges.len());
        let badge = RectF { x: main.x + 14.0, y: main.y + main.h - 34.0, w: 170.0, h: 24.0 };
        p.round_rect(badge, 12.0, opaque_surface_bg(theme));
        p.round_rect_stroke(badge, 12.0, 1.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x24));
        p.text(&info, badge, &TextStyle { size: 11.0, weight: 600, mono: true, color: theme.subtext, align: Align::Center, ..TextStyle::default() });
    }
}

#[cfg(feature = "design_lab")]
pub fn paint_sidebar_preview(p: &mut Painter, r: RectF, theme: &Theme) {
    let spec = p.style();
    let card_r = spec.card_radius.max(4.0);
    let row_r = spec.control_radius.min(8.0);
    let crisp_cards = matches!(spec.style, crate::config::VisualStyle::Hardware | crate::config::VisualStyle::Zen);
    let surface = opaque_surface_bg(theme);
    p.round_rect(r, card_r, surface);
    p.draw_surface_chrome(r, card_r, theme.accent);

    let ox = r.x;
    let oy = r.y;
    let sw = r.w;
    let y0 = oy + PAD;

    // Header bar matching Studio top action row: New note, Canvas, + Grupo, Refresh
    let grp_w = 28.0;
    let ref_w = 26.0;
    let btn_w = ((sw - 2.0 * PAD - grp_w - ref_w - 18.0) / 2.0).max(52.0);
    let b_note = RectF { x: ox + PAD, y: y0, w: btn_w, h: 30.0 };
    let b_cv = RectF { x: b_note.x + btn_w + 6.0, y: y0, w: btn_w, h: 30.0 };
    let b_grp = RectF { x: b_cv.x + btn_w + 6.0, y: y0, w: grp_w, h: 30.0 };
    let b_ref = RectF { x: b_grp.x + grp_w + 6.0, y: y0, w: ref_w, h: 30.0 };

    for (br, glyph, lbl) in [
        (b_note, '\u{E70B}', tr("New note")),
        (b_cv, '\u{E8A9}', tr("Canvas")),
    ] {
        p.panel_button(br, false);
        p.icon(glyph, RectF { x: br.x + 6.0, w: 13.0, ..br }, 11.0, theme.accent);
        p.text(lbl, RectF { x: br.x + 21.0, w: (br.w - 24.0).max(20.0), ..br }, &TextStyle { size: 11.2, weight: 600, color: theme.text, ellipsis: true, ..TextStyle::default() });
    }
    p.panel_button(b_grp, false);
    p.icon('\u{E8F4}', b_grp, 12.0, theme.accent);
    p.panel_button(b_ref, false);
    p.icon('\u{E72C}', b_ref, 11.5, theme.subtext);

    // Virtual subsections + entries
    let mut ry = y0 + 38.0;
    let lw = sw - 2.0 * PAD;
    let lx = ox + PAD;

    let draw_group = |p: &mut Painter, ry: &mut f32, name: &str, count: usize, collapsed: bool| {
        let row = RectF { x: lx, y: *ry, w: lw, h: ROW_H };
        if crisp_cards {
            p.round_rect(row, row_r, spec.well_bg);
            p.round_rect_stroke(row, row_r, 1.0, spec.inner_border);
        } else {
            p.round_rect(row, row_r, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x09));
        }
        let chev = if collapsed { '\u{E76C}' } else { '\u{E70D}' };
        p.icon(chev, RectF { x: row.x + 6.0, w: 12.0, ..row }, 9.5, theme.subtext);
        p.icon('\u{E8B7}', RectF { x: row.x + 20.0, w: 14.0, ..row }, 11.5, theme.accent);
        p.text(&format!("{count}"), RectF { x: row.x + row.w - 28.0, w: 20.0, ..row }, &TextStyle { size: 10.5, weight: 600, color: theme.subtext, align: Align::Right, ..TextStyle::default() });
        p.text(name, RectF { x: row.x + 38.0, w: (row.w - 68.0).max(24.0), ..row }, &TextStyle { size: 12.0, weight: 700, color: theme.text, ellipsis: true, ..TextStyle::default() });
        *ry += ROW_H + 3.0;
    };

    let draw_entry = |p: &mut Painter, ry: &mut f32, title: &str, is_canvas: bool, indented: bool, active: bool| {
        let indent = if indented { 14.0 } else { 0.0 };
        let row = RectF { x: lx + indent, y: *ry, w: (lw - indent).max(60.0), h: ROW_H };
        let active_fg = p.active_ink();
        if active {
            p.round_rect(row, row_r, p.active_fill());
        }
        let glyph = if is_canvas { '\u{E8A9}' } else { '\u{E70B}' };
        let icon_col = if active && spec.solid_active {
            active_fg
        } else if is_canvas {
            theme.accent
        } else if active {
            active_fg
        } else {
            theme.subtext
        };
        p.icon(glyph, RectF { x: row.x + 8.0, w: 14.0, ..row }, 11.5, icon_col);
        p.text(
            title,
            RectF { x: row.x + 28.0, w: (row.w - 36.0).max(24.0), ..row },
            &TextStyle { size: 12.2, weight: if active { 600 } else { 400 }, color: if active { active_fg } else { theme.subtext }, ellipsis: true, ..TextStyle::default() },
        );
        *ry += ROW_H + 3.0;
    };

    draw_group(p, &mut ry, "Design System", 3, false);
    draw_entry(p, &mut ry, "Paleta Obsidian", false, true, true);
    draw_entry(p, &mut ry, "Fluxo Aurari Hub", true, true, false);
    draw_entry(p, &mut ry, "Tipografia Jost", false, true, false);

    draw_group(p, &mut ry, "Reuniões", 2, true);

    ry += 6.0;
    p.round_rect(RectF { x: lx, y: ry, w: lw, h: 1.0 }, 0.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x12));
    ry += 8.0;

    draw_entry(p, &mut ry, "2026-12-23 (Hoje)", false, false, false);
    draw_entry(p, &mut ry, "Capturas", true, false, false);
    draw_entry(p, &mut ry, "Ideias v1.4", false, false, false);
}
