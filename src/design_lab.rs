//! Offscreen Direct2D + DirectWrite + WIC PNG exporter (`--features design_lab`).
//!
//! Zero bytes in default release builds. Invokes the exact same production
//! Direct2D/DirectWrite renderers used by the live Smart Dock, Dynamic Island,
//! Alt+Space Command Palette, and Aurari Studio Canvas so artboards and exported
//! PNGs at `@1x`, `@2x`, and `@4x` match the real app pixel-for-pixel.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1CreateFactory, ID2D1DeviceContext, ID2D1Factory1,
};
use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad};
use windows::core::{Interface, Result};

use crate::config::preview::PreviewState;
use crate::config::tokens::{self, ThemeTokens};
use crate::config::{Rgba, StartLogo, Theme};
use crate::layout::RectF;
use crate::panels::PanelId;
use crate::popups::PopupKind;
use crate::render::picture::{self, Format};
use crate::taskbar::bar::{BarScene, Mic, Net, Sound, TaskCell};
use crate::taskbar::lang::LangLabel;
use crate::taskbar::metrics::{DiskStat, DockTelemetry, MediaBrief};
use crate::taskbar::slots::{self, WidgetData};
use crate::ui::camera::Camera2D;
use crate::ui::painter::{self, TextCache};
use crate::vault::canvas::{CanvasDoc, CanvasEdge, CanvasNode, CanvasSide};
use crate::vault::render_md::BitmapCache;
use crate::vault::VaultIndex;

const ALL_12_PANELS: [PanelId; 12] = [
    PanelId::Music,
    PanelId::Calendar,
    PanelId::Todo,
    PanelId::Notes,
    PanelId::Widgets,
    PanelId::Search,
    PanelId::Tools,
    PanelId::Shelf,
    PanelId::TaskMgr,
    PanelId::Clipboard,
    PanelId::Notifications,
    PanelId::Controls,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportMode {
    /// Transparent background (`0x00000000`) preserving real alpha + halo margin.
    PureAsset,
    /// Editorial Obsidian (`#0E1017`) subtle gradient backdrop ready for web/docs.
    PresentationCard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    X1 = 1,
    X2 = 2,
    X4 = 4,
}

impl Scale {
    pub fn factor(self) -> f32 {
        self as u8 as f32
    }

    pub fn suffix(self) -> &'static str {
        match self {
            Scale::X1 => "@1x",
            Scale::X2 => "@2x",
            Scale::X4 => "@4x",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentKind {
    SmartDock,
    IslandCollapsed,
    PopupMeeting,
    PopupOcr,
    PopupFileLock,
    IslandWidgets,
    IslandMusic,
    IslandCalendar,
    IslandNotes,
    IslandShelf,
    IslandTools,
    SearchPalette,
    ClipsPopup,
    StudioSidebar,
    StudioCanvas,
}

impl ComponentKind {
    pub const ALL: [ComponentKind; 15] = [
        ComponentKind::SmartDock,
        ComponentKind::IslandCollapsed,
        ComponentKind::PopupMeeting,
        ComponentKind::PopupOcr,
        ComponentKind::PopupFileLock,
        ComponentKind::IslandWidgets,
        ComponentKind::IslandMusic,
        ComponentKind::IslandCalendar,
        ComponentKind::IslandNotes,
        ComponentKind::IslandShelf,
        ComponentKind::IslandTools,
        ComponentKind::SearchPalette,
        ComponentKind::ClipsPopup,
        ComponentKind::StudioSidebar,
        ComponentKind::StudioCanvas,
    ];

    pub fn slug(self) -> &'static str {
        match self {
            ComponentKind::SmartDock => "smart-dock",
            ComponentKind::IslandCollapsed => "island-collapsed",
            ComponentKind::PopupMeeting => "popup-meeting",
            ComponentKind::PopupOcr => "popup-ocr",
            ComponentKind::PopupFileLock => "popup-file-lock",
            ComponentKind::IslandWidgets => "island-widgets",
            ComponentKind::IslandMusic => "island-music",
            ComponentKind::IslandCalendar => "island-calendar",
            ComponentKind::IslandNotes => "island-notes",
            ComponentKind::IslandShelf => "island-shelf",
            ComponentKind::IslandTools => "island-tools",
            ComponentKind::SearchPalette => "search-palette",
            ComponentKind::ClipsPopup => "clips-popup",
            ComponentKind::StudioSidebar => "studio-sidebar",
            ComponentKind::StudioCanvas => "studio-canvas",
        }
    }

    /// Logical content size `(width, height)` in DIPs before outer margin.
    pub fn content_size(self, _preview: &PreviewState) -> (f32, f32) {
        match self {
            ComponentKind::SmartDock => (920.0, 54.0),
            ComponentKind::IslandCollapsed => (220.0, 34.0),
            ComponentKind::PopupMeeting | ComponentKind::PopupOcr | ComponentKind::PopupFileLock => (380.0, 60.0),
            ComponentKind::IslandWidgets
            | ComponentKind::IslandMusic
            | ComponentKind::IslandCalendar
            | ComponentKind::IslandNotes
            | ComponentKind::IslandShelf
            | ComponentKind::IslandTools => (540.0, 244.0),
            ComponentKind::SearchPalette => (640.0, 360.0),
            ComponentKind::ClipsPopup => (364.0, 448.0),
            ComponentKind::StudioSidebar => (248.0, 360.0),
            ComponentKind::StudioCanvas => (520.0, 280.0),
        }
    }
}

/// Computes outer padding in DIPs so external halos/glows are never clipped.
pub fn compute_margin_dip(mode: ExportMode, tokens: &ThemeTokens) -> f32 {
    let base = match mode {
        ExportMode::PureAsset => 24.0,
        ExportMode::PresentationCard => 48.0,
    };
    let halo_extra = (tokens.effective_glow_radius_scale() - 1.0).max(0.0) * 20.0;
    (base + halo_extra).ceil()
}

/// Cached raw PBGRA bytes for the user's pinned taskbar app icons (device-independent,
/// so each `ID2D1DeviceContext` uploads its own bitmap safely).
fn pinned_icon_pixels() -> &'static [Option<(u32, u32, Vec<u8>)>] {
    static CACHE: OnceLock<Vec<Option<(u32, u32, Vec<u8>)>>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let cfg = crate::app::load_startup_config().0;
        let pins = cfg.taskbar.pinned.unwrap_or_default();
        if pins.is_empty() {
            return vec![None; 5];
        }
        pins.iter()
            .take(6)
            .map(|pin| crate::taskbar::icons::icon_pixels(pin, 20).ok())
            .collect()
    })
}

fn build_dock_scene(p: &painter::Painter, theme: &Theme, preview: &PreviewState) -> BarScene {
    let tasks: Vec<TaskCell> = pinned_icon_pixels()
        .iter()
        .enumerate()
        .map(|(idx, raw)| {
            let icon = raw.as_ref().and_then(|(w, h, px)| p.upload_bitmap(*w, *h, px));
            TaskCell {
                icon,
                large: None,
                badge: None,
                running: idx < 3,
                active: idx == 1,
                flashing: false,
            }
        })
        .collect();

    let slot_keys = [
        "gpu_temp".to_string(),
        "media".to_string(),
        "storage".to_string(),
        "recycle_bin".to_string(),
        "studio".to_string(),
    ];
    let widgets = slots::parse_slots(&slot_keys);
    let widget_data = WidgetData {
        telemetry: DockTelemetry {
            gpu_temp_c: Some(43),
            cpu_pct: 14,
            ram_pct: 42,
            disks: vec![DiskStat {
                letter: "C:".into(),
                label: "Windows".into(),
                used_bytes: 220u64 << 30,
                total_bytes: 487u64 << 30,
                pct: 45,
            }],
            recycle_items: 12,
            ..DockTelemetry::default()
        },
        media: preview.music_playing.then(|| MediaBrief {
            title: "Algum whisky de...".into(),
            artist: "Spotify".into(),
            playing: true,
            position_ms: 82_000,
            duration_ms: 214_000,
        }),
        volume: Some((0.70, false)),
        ..WidgetData::default()
    };

    BarScene {
        clock: Some(("20:33".into(), "22/12/2026".into())),
        accent: theme.accent,
        hover: None,
        search: true,
        mic: Some(Mic { muted: false, in_use: false }),
        lang: Some(LangLabel { lang: "POR".into(), region: "PTB".into() }),
        start_logo: StartLogo::Accent,
        start: true,
        battery: None,
        net: Some(Net::Wifi(Some(4))),
        net_rates: None,
        sound: Some(Sound::of(0.7, false)),
        quick: true,
        tasks,
        widgets,
        widget_data,
        active_popover: None,
        tray: Vec::new(),
        chevron: Some(false),
        desktop: true,
        desktop_line: true,
    }
}

fn draw_island_shell(
    p: &mut painter::Painter,
    r: RectF,
    tok: &ThemeTokens,
    active_panel: PanelId,
    draw_body: impl FnOnce(&mut painter::Painter, RectF),
) {
    let t = p.theme.clone();
    let spec = p.style();
    let rad = tok.island_radius.unwrap_or(spec.island_radius);
    let alpha = spec.adaptive_opacity.unwrap_or(t.tint.3.max(0xCC));
    let surface = Rgba(t.tint.0, t.tint.1, t.tint.2, alpha);
    p.round_rect(r, rad, surface);
    p.draw_surface_chrome(r, rad, t.accent);
    let mut hits = Vec::new();
    let body = crate::ui::tabs::draw_tabs(p, r, &ALL_12_PANELS, active_panel, None, &mut hits);
    draw_body(p, body);
}

fn sample_canvas_doc() -> CanvasDoc {
    let text_node = |id: &str, x: f32, y: f32, w: f32, h: f32, color: Option<&str>, text: &str| CanvasNode {
        id: id.into(),
        node_type: "text".into(),
        x,
        y,
        width: w,
        height: h,
        color: color.map(str::to_string),
        text: Some(text.into()),
        file: None,
        subpath: None,
        url: None,
        label: None,
        background: None,
        background_style: None,
        extra: serde_json::Map::new(),
    };
    let edge = |id: &str, from: &str, fs: CanvasSide, to: &str, ts: CanvasSide| CanvasEdge {
        id: id.into(),
        from_node: from.into(),
        from_side: Some(fs),
        from_end: None,
        to_node: to.into(),
        to_side: Some(ts),
        to_end: Some("arrow".into()),
        color: None,
        label: None,
        extra: serde_json::Map::new(),
    };
    CanvasDoc {
        nodes: vec![
            text_node("n1", 0.0, 70.0, 175.0, 78.0, Some("4"), "# Aurari Dock\nNativo em Rust\nDirect2D + Mica"),
            text_node("n2", 240.0, 0.0, 185.0, 82.0, Some("5"), "# Smart Dock\nWidgets em tempo real\n0% CPU parado"),
            text_node("n3", 240.0, 118.0, 185.0, 82.0, Some("6"), "# Ilha Dinâmica\nClima, Música e\nCalendário"),
        ],
        edges: vec![
            edge("e1", "n1", CanvasSide::Right, "n2", CanvasSide::Left),
            edge("e2", "n1", CanvasSide::Right, "n3", CanvasSide::Left),
        ],
        extra: serde_json::Map::new(),
    }
}

/// Renders `kind` using `preview` and `theme` to PNG bytes at the given `scale`.
pub fn render_component_to_png(
    kind: ComponentKind,
    preview: &PreviewState,
    mode: ExportMode,
    scale: Scale,
    theme: &Theme,
) -> Result<Vec<u8>> {
    let tok = tokens::get();
    let eff_theme = tok.apply_to_theme(theme);
    let margin = compute_margin_dip(mode, &tok);
    let (cw, ch) = kind.content_size(preview);
    let total_w_dip = cw + margin * 2.0;
    let total_h_dip = ch + margin * 2.0;
    let s = scale.factor();
    let px_w = (total_w_dip * s).round().max(1.0) as u32;
    let px_h = (total_h_dip * s).round().max(1.0) as u32;

    unsafe {
        let wic = picture::factory()?;
        let bitmap = wic.CreateBitmap(px_w, px_h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let d2d_factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0 * s,
            dpiY: 96.0 * s,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            ..Default::default()
        };
        let rt = d2d_factory.CreateWicBitmapRenderTarget(&bitmap, &rt_props)?;
        let ctx: ID2D1DeviceContext = rt.cast()?;
        let cache = TextCache::default();

        ctx.BeginDraw();
        ctx.SetTransform(&Matrix3x2::identity());
        match mode {
            ExportMode::PureAsset => ctx.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 })),
            ExportMode::PresentationCard => ctx.Clear(Some(&D2D1_COLOR_F {
                r: 0x0E as f32 / 255.0,
                g: 0x10 as f32 / 255.0,
                b: 0x17 as f32 / 255.0,
                a: 1.0,
            })),
        }

        let content_rect = RectF { x: margin, y: margin, w: cw, h: ch };
        let res = painter::draw_on_ctx(ctx.clone(), &dwrite, &cache, &eff_theme, |p| {
            if mode == ExportMode::PresentationCard {
                let full = RectF { x: 0.0, y: 0.0, w: total_w_dip, h: total_h_dip };
                p.sheen(full, 0.0, eff_theme.accent, 0x18);
            }
            draw_component(p, kind, content_rect, preview, &tok, &eff_theme);
        });
        let end_res = ctx.EndDraw(None, None);
        res?;
        end_res?;

        let mut pixels = vec![0u8; (px_w * px_h * 4) as usize];
        bitmap.CopyPixels(std::ptr::null(), px_w * 4, &mut pixels)?;
        picture::encode(&wic, px_w, px_h, &pixels, Format::Png)
    }
}

/// Dispatches directly to the real production Direct2D/DirectWrite renderers.
pub fn draw_component(
    p: &mut painter::Painter,
    kind: ComponentKind,
    r: RectF,
    preview: &PreviewState,
    tok: &ThemeTokens,
    base_theme: &Theme,
) {
    let eff_theme = tok.apply_to_theme(base_theme);
    p.with_theme(&eff_theme, |p| match kind {
        ComponentKind::SmartDock => {
            let scene = build_dock_scene(p, &eff_theme, preview);
            let dock_r = tok.dock_radius.unwrap_or(p.style().dock_radius);
            crate::taskbar::bar::paint_preview(p, r, &eff_theme, &scene, dock_r);
        }
        ComponentKind::IslandCollapsed => {
            let spec = p.style();
            let rad = crate::layout::styled_island_radius_dip(
                &crate::config::IslandCfg::default(),
                crate::layout::SizeClass::Collapsed,
                r.h,
            );
            let alpha = spec.adaptive_opacity.unwrap_or(eff_theme.tint.3.max(0xCC));
            let surface = Rgba(eff_theme.tint.0, eff_theme.tint.1, eff_theme.tint.2, alpha);
            p.round_rect(r, rad, surface);
            p.draw_surface_chrome(r, rad, eff_theme.accent);
            crate::app::draw_idle_preview(p, r, &eff_theme);
        }
        ComponentKind::PopupMeeting | ComponentKind::PopupOcr | ComponentKind::PopupFileLock => {
            let spec = p.style();
            let rad = tok.island_radius.unwrap_or(spec.popup_radius).min(r.h * 0.5);
            let alpha = spec.adaptive_opacity.unwrap_or(eff_theme.tint.3.max(0xD8));
            let surface = Rgba(eff_theme.tint.0, eff_theme.tint.1, eff_theme.tint.2, alpha);
            p.round_rect(r, rad, surface);
            p.draw_surface_chrome(r, rad, eff_theme.accent);
            let pop = match kind {
                ComponentKind::PopupMeeting => PopupKind::Meeting {
                    title: "Daily Design Review".into(),
                    when: "Em 10 min · 16:30".into(),
                    url: Some("https://meet.google.com/abc-defg-hij".into()),
                },
                ComponentKind::PopupOcr => PopupKind::Ocr {
                    preview: "Aurari Dock — Native Windows 11".into(),
                    full_text: "Aurari Dock — Native Windows 11".into(),
                },
                _ => PopupKind::FileLock {
                    title: "Aurari-Spec.pdf".into(),
                    detail: "Travado por: WINWORD.EXE (1234)".into(),
                    pids: vec![1234],
                },
            };
            crate::popups::draw(p, r, &pop);
        }
        ComponentKind::IslandWidgets => {
            draw_island_shell(p, r, tok, PanelId::Widgets, |p, body| {
                crate::widgets::panel::WidgetsPanel::paint_preview(p, body, preview.weather_loaded);
            });
        }
        ComponentKind::IslandMusic => {
            draw_island_shell(p, r, tok, PanelId::Music, |p, body| {
                crate::music::panel::paint_preview(
                    p,
                    body,
                    "Algum whisky de...",
                    "Henrique & Juliano",
                    "Spotify",
                    preview.music_playing,
                );
            });
        }
        ComponentKind::IslandCalendar => {
            draw_island_shell(p, r, tok, PanelId::Calendar, |p, body| {
                crate::calendar::panel::CalendarPanel::paint_preview(p, body);
            });
        }
        ComponentKind::IslandNotes => {
            draw_island_shell(p, r, tok, PanelId::Notes, |p, body| {
                crate::notes::panel::NotesPanel::paint_preview(p, body);
            });
        }
        ComponentKind::IslandShelf => {
            draw_island_shell(p, r, tok, PanelId::Shelf, |p, body| {
                crate::shelf::panel::ShelfPanel::paint_preview(p, body);
            });
        }
        ComponentKind::IslandTools => {
            draw_island_shell(p, r, tok, PanelId::Tools, |p, body| {
                crate::tools::panel::ToolsPanel::paint_preview(p, body);
            });
        }
        ComponentKind::SearchPalette => {
            crate::search::palette::paint_preview(p, r, &eff_theme);
        }
        ComponentKind::ClipsPopup => {
            crate::clipboard::popup::paint_preview(p, r, &eff_theme);
        }
        ComponentKind::StudioSidebar => {
            crate::vault::studio::paint_sidebar_preview(p, r, &eff_theme);
        }
        ComponentKind::StudioCanvas => {
            let doc = sample_canvas_doc();
            let mut cam = Camera2D::default();
            cam.fit_bounds(RectF { x: 0.0, y: 0.0, w: 425.0, h: 200.0 }, r, 24.0);
            let index = VaultIndex::default();
            let mut bitmaps = BitmapCache::default();
            let border = tok.border_color.unwrap_or(Rgba(eff_theme.text.0, eff_theme.text.1, eff_theme.text.2, 0x24));
            p.push_clip(r);
            crate::vault::render_canvas::draw_canvas_board(
                p,
                r,
                &cam,
                &doc,
                Some(0),
                None,
                Path::new(""),
                &index,
                &mut bitmaps,
                &eff_theme,
            );
            p.pop_clip();
            p.round_rect_stroke(r, 0.0, 1.0, border);
        }
    });
}

/// Batch exports `@1x` and `@2x` Pure Assets + `@2x` Presentation Cards for all real components.
pub fn export_batch(out_dir: &Path, theme: &Theme) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(out_dir).map_err(|_| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
    let preview = PreviewState::sample();
    let mut written = Vec::new();
    for kind in ComponentKind::ALL {
        for (mode, scale, tag) in [
            (ExportMode::PureAsset, Scale::X1, ""),
            (ExportMode::PureAsset, Scale::X2, ""),
            (ExportMode::PresentationCard, Scale::X2, "-card"),
        ] {
            let bytes = render_component_to_png(kind, &preview, mode, scale, theme)?;
            let name = format!("{}{tag}{}.png", kind.slug(), scale.suffix());
            let path = out_dir.join(name);
            std::fs::write(&path, bytes).map_err(|_| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
            written.push(path);
        }
    }
    Ok(written)
}

/// Exports 10 clean `@2x` PureAsset PNGs showcasing all 4 official Visual Styles
/// (`Obsidian`, `Zen`, `Spatial`, `Hardware`) plus `StudioCanvas` and `ClipsPopup`.
pub fn export_styles_showcase(out_dir: &Path) -> Result<Vec<PathBuf>> {
    use crate::config::VisualStyle;

    std::fs::create_dir_all(out_dir).map_err(|_| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
    let prev_style = crate::config::style::current();
    let preview = PreviewState::sample();
    let obsidian_theme = crate::config::Config::default().effective_theme();
    let styles: [(VisualStyle, &str, Theme); 4] = [
        (VisualStyle::Obsidian, "obsidian", obsidian_theme.clone()),
        (
            VisualStyle::Zen,
            "zen",
            Theme {
                tint: Rgba(0x11, 0x13, 0x17, 0xEB),
                accent: Rgba(0x10, 0xB9, 0x81, 0xFF),
                text: Rgba(0xF5, 0xF5, 0xF7, 0xFF),
                subtext: Rgba(0xA1, 0xA1, 0xAA, 0xFF),
                ..obsidian_theme.clone()
            },
        ),
        (
            VisualStyle::Spatial,
            "spatial",
            Theme {
                tint: Rgba(0x1B, 0x22, 0x33, 0xD8),
                accent: Rgba(0x7D, 0xD3, 0xFC, 0xFF),
                text: Rgba(0xF5, 0xF7, 0xFF, 0xFF),
                subtext: Rgba(0xB8, 0xC4, 0xDC, 0xFF),
                ..obsidian_theme.clone()
            },
        ),
        (
            VisualStyle::Hardware,
            "hardware",
            Theme {
                tint: Rgba(0x12, 0x12, 0x12, 0xF8),
                accent: Rgba(0xFF, 0x4D, 0x00, 0xFF),
                text: Rgba(0xF5, 0xF5, 0xF5, 0xFF),
                subtext: Rgba(0xB0, 0xB0, 0xB0, 0xFF),
                ..obsidian_theme.clone()
            },
        ),
    ];

    let mut written = Vec::new();
    let mut write_one = |kind: ComponentKind, file_name: String, theme: &Theme| -> Result<()> {
        let bytes = render_component_to_png(kind, &preview, ExportMode::PureAsset, Scale::X2, theme)?;
        let path = out_dir.join(file_name);
        std::fs::write(&path, bytes).map_err(|_| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
        written.push(path);
        Ok(())
    };

    for (style, slug, theme) in &styles {
        crate::config::style::set_current(*style);
        write_one(ComponentKind::IslandMusic, format!("{slug}-island.png"), theme)?;
        write_one(ComponentKind::SmartDock, format!("{slug}-dock.png"), theme)?;
    }

    crate::config::style::set_current(VisualStyle::Obsidian);
    write_one(ComponentKind::StudioCanvas, "studio-canvas.png".into(), &obsidian_theme)?;
    write_one(ComponentKind::ClipsPopup, "clips-popup.png".into(), &obsidian_theme)?;

    crate::config::style::set_current(prev_style);
    Ok(written)
}

/// Handles `--export-assets <dir>` and `--export-styles <dir>` CLI invocations when compiled with `--features design_lab`.
pub fn maybe_run_cli(args: &[String]) -> Option<i32> {
    if let Some(idx) = args.iter().position(|a| a == "--export-styles") {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
        let out_dir = args.get(idx + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("docs/assets/styles"));
        return match export_styles_showcase(&out_dir) {
            Ok(paths) => {
                crate::log::debug(&format!("design_lab exported {} style PNGs to {}", paths.len(), out_dir.display()));
                Some(0)
            }
            Err(e) => {
                crate::log::debug(&format!("design_lab styles export failed: {e}"));
                Some(1)
            }
        };
    }
    let idx = args.iter().position(|a| a == "--export-assets")?;
    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
    let out_dir = args.get(idx + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("docs/assets-lab"));
    let (cfg, _) = crate::app::load_startup_config();
    tokens::reload_from_dir(&crate::config::data_dir());
    let theme = cfg.effective_theme();
    match export_batch(&out_dir, &theme) {
        Ok(paths) => {
            crate::log::debug(&format!("design_lab exported {} PNGs to {}", paths.len(), out_dir.display()));
            Some(0)
        }
        Err(e) => {
            crate::log::debug(&format!("design_lab export failed: {e}"));
            Some(1)
        }
    }
}

/// Copies UTF-8 text to the Windows clipboard via `CF_UNICODETEXT` (zero external deps).
pub fn copy_text_to_clipboard(text: &str) -> bool {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;

    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let bytes = wide.len() * 2;
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, bytes) else {
            let _ = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(mem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(Some(mem));
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(mem);
        let ok = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))).is_ok();
        if !ok {
            let _ = GlobalFree(Some(HGLOBAL(mem.0)));
        }
        let _ = CloseClipboard();
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn margin_scales_with_glow_radius() {
        let def = ThemeTokens::default();
        assert!((compute_margin_dip(ExportMode::PureAsset, &def) - 24.0).abs() < f32::EPSILON);
        assert!((compute_margin_dip(ExportMode::PresentationCard, &def) - 48.0).abs() < f32::EPSILON);
        let wide = ThemeTokens { glow_radius_scale: Some(2.0), ..ThemeTokens::default() };
        assert!(compute_margin_dip(ExportMode::PureAsset, &wide) > 24.0);
    }

    #[test]
    fn exports_real_png_with_alpha() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
        let preview = PreviewState::sample();
        for kind in ComponentKind::ALL {
            let png = render_component_to_png(kind, &preview, ExportMode::PureAsset, Scale::X1, &Theme::default())
                .unwrap_or_else(|e| panic!("offscreen png failed for {}: {e}", kind.slug()));
            assert!(png.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]), "bad header for {}", kind.slug());
            assert!(png.len() > 500, "PNG empty for {}", kind.slug());
        }
    }
}
