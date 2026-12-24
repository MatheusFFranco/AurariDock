//! Native Direct2D UI for the **Design Lab** and **Asset Exporter** tabs
//! hosted inside Configurações 2.0 behind `#[cfg(feature = "design_lab")]`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::Foundation::Numerics::Matrix3x2;

use crate::config::preview::PreviewState;
use crate::config::tokens::{self, ThemeTokens};
use crate::config::{Config, Rgba, Theme};
use crate::design_lab::{self, ComponentKind, ExportMode, Scale};
use crate::layout::RectF;
use crate::settings::edit::{save_keys, toml_string};
use crate::ui::camera::Camera2D;
use crate::ui::painter::{Align, Painter, TextStyle};

const INSPECTOR_W: f32 = 280.0;
const SAVE_DEBOUNCE: Duration = Duration::from_millis(60);

const QUICK_COLORS: [Rgba; 10] = [
    Rgba(0xD9, 0xB9, 0xAE, 0xFF), // Rose Champagne
    Rgba(0x12, 0x14, 0x1C, 0xFF), // Obsidian
    Rgba(0x2B, 0xE4, 0xEA, 0xFF), // Cyan
    Rgba(0x6C, 0xA8, 0xFF, 0xFF), // Sky
    Rgba(0x83, 0xE3, 0xA2, 0xFF), // Emerald
    Rgba(0xFF, 0xA5, 0x6E, 0xFF), // Amber
    Rgba(0xFF, 0x98, 0xC8, 0xFF), // Rose
    Rgba(0xBE, 0xA6, 0xFF, 0xFF), // Violet
    Rgba(0xF7, 0xE7, 0xCE, 0xFF), // Cream
    Rgba(0xFF, 0xFF, 0xFF, 0xFF), // Pure White
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabTab {
    Canvas,
    Exporter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackdropPreview {
    Checkerboard,
    Dark,
    Wallpaper,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorSlot {
    Tint,
    #[default]
    Accent,
    Text,
    Border,
}

impl ColorSlot {
    const ALL: [ColorSlot; 4] = [ColorSlot::Tint, ColorSlot::Accent, ColorSlot::Text, ColorSlot::Border];

    fn label(self) -> &'static str {
        match self {
            ColorSlot::Tint => "Fundo",
            ColorSlot::Accent => "Destaque",
            ColorSlot::Text => "Texto",
            ColorSlot::Border => "Borda",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LabFocus {
    #[default]
    None,
    HexInput,
    ThemeName,
}

/// Result returned to `settings::window` after a pointer/key interaction.
#[derive(Clone, Copy, Debug, Default)]
pub struct LabAction {
    pub capture: bool,
    pub reload_cfg: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliderId {
    GlassOpacity,
    DockRadius,
    IslandRadius,
    PillRadius,
    SheenAlpha,
    GlowIntensity,
    GlowRadius,
    FontScale,
}

impl SliderId {
    const ALL: [SliderId; 8] = [
        SliderId::GlassOpacity,
        SliderId::DockRadius,
        SliderId::IslandRadius,
        SliderId::PillRadius,
        SliderId::SheenAlpha,
        SliderId::GlowIntensity,
        SliderId::GlowRadius,
        SliderId::FontScale,
    ];

    fn label(self) -> &'static str {
        match self {
            SliderId::GlassOpacity => "Glass opacity",
            SliderId::DockRadius => "Dock radius",
            SliderId::IslandRadius => "Island radius",
            SliderId::PillRadius => "Pill radius",
            SliderId::SheenAlpha => "Sheen alpha",
            SliderId::GlowIntensity => "Glow intensity",
            SliderId::GlowRadius => "Glow radius",
            SliderId::FontScale => "Font scale",
        }
    }

    fn range(self) -> (f32, f32) {
        match self {
            SliderId::GlassOpacity => (0.2, 1.0),
            SliderId::DockRadius => (0.0, 32.0),
            SliderId::IslandRadius => (0.0, 36.0),
            SliderId::PillRadius => (0.0, 24.0),
            SliderId::SheenAlpha => (0.0, 2.5),
            SliderId::GlowIntensity => (0.0, 2.5),
            SliderId::GlowRadius => (0.3, 2.5),
            SliderId::FontScale => (0.75, 1.45),
        }
    }

    fn get(self, t: &ThemeTokens) -> f32 {
        match self {
            SliderId::GlassOpacity => t.glass_opacity.unwrap_or(0.80),
            SliderId::DockRadius => t.dock_radius.unwrap_or(18.0),
            SliderId::IslandRadius => t.island_radius.unwrap_or(24.0),
            SliderId::PillRadius => t.pill_radius.unwrap_or(14.0),
            SliderId::SheenAlpha => t.sheen_alpha.unwrap_or(1.0),
            SliderId::GlowIntensity => t.glow_intensity.unwrap_or(1.0),
            SliderId::GlowRadius => t.glow_radius_scale.unwrap_or(1.0),
            SliderId::FontScale => t.font_scale.unwrap_or(1.0),
        }
    }

    fn set(self, t: &mut ThemeTokens, v: f32) {
        let (min, max) = self.range();
        let v = v.clamp(min, max);
        match self {
            SliderId::GlassOpacity => t.glass_opacity = Some(v),
            SliderId::DockRadius => t.dock_radius = Some(v),
            SliderId::IslandRadius => t.island_radius = Some(v),
            SliderId::PillRadius => t.pill_radius = Some(v),
            SliderId::SheenAlpha => t.sheen_alpha = Some(v),
            SliderId::GlowIntensity => t.glow_intensity = Some(v),
            SliderId::GlowRadius => t.glow_radius_scale = Some(v),
            SliderId::FontScale => t.font_scale = Some(v),
        }
    }
}

/// Parses `#RGB`, `#RRGGBB`, `#RRGGBBAA` (with or without leading `#`) into `Rgba`.
pub fn parse_hex_rgba(input: &str, fallback_alpha: u8) -> Option<Rgba> {
    let s = input.trim().strip_prefix('#').unwrap_or(input.trim());
    let c = Rgba::parse_hex(s)?;
    Some(if s.len() == 8 { c } else { c.with_alpha(fallback_alpha) })
}

pub fn format_hex_rgb(c: Rgba) -> String {
    format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2)
}

fn format_hex_rgba(c: Rgba) -> String {
    format!("#{:02X}{:02X}{:02X}{:02X}", c.0, c.1, c.2, c.3)
}

/// Turns a user-entered theme name into a clean TOML key slug (e.g. `"Meu Tema!" -> "meu-tema"`).
pub fn sanitize_theme_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch == '-' || ch == '_' || ch.is_whitespace()) && !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 24 {
            break;
        }
    }
    out.trim_matches('-').to_string()
}

fn theme_title_case(name: &str) -> String {
    let mut c = name.chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn is_light(c: Rgba) -> bool {
    (c.0 as u32 * 299 + c.1 as u32 * 587 + c.2 as u32 * 114) / 1000 >= 128
}

#[derive(Clone, Debug)]
enum LabHit {
    Slider(SliderId, RectF),
    RgbSlider(u8, RectF),
    Preset(u8),
    SelectStyle(crate::config::VisualStyle),
    SelectTheme(String, Theme),
    ResetColors,
    ColorSlotBtn(ColorSlot),
    FocusHex,
    QuickColor(Rgba),
    FocusThemeName,
    SaveNewTheme,
    ToggleGuides,
    ToggleWeather,
    FitCanvas,
    CopySpec,
    ExportKind(ComponentKind),
    ExportBackdrop(BackdropPreview),
    ExportScale(Scale),
    ExportMode(ExportMode),
    ExportOne,
    ExportBatch,
}

pub struct LabState {
    pub active: Option<LabTab>,
    pub camera: Camera2D,
    pub fitted: bool,
    last_canvas_size: (f32, f32),
    insp_scroll: f32,
    insp_max_scroll: f32,
    pub show_guides: bool,
    pub weather_loaded: bool,
    pub space_down: bool,
    pub active_theme_name: String,
    pub color_slot: ColorSlot,
    pub focus: LabFocus,
    pub hex_buf: String,
    pub theme_name_buf: String,
    pan_drag: Option<(f32, f32)>,
    slider_drag: Option<(SliderId, RectF)>,
    rgb_drag: Option<(u8, RectF)>,
    pending_save: Option<Instant>,
    pub tokens: ThemeTokens,
    pub status: Option<String>,
    // Exporter tab state
    pub exp_kind: ComponentKind,
    pub exp_backdrop: BackdropPreview,
    pub exp_scale: Scale,
    pub exp_mode: ExportMode,
    hits: Vec<(RectF, LabHit)>,
}

impl Default for LabState {
    fn default() -> Self {
        Self {
            active: None,
            camera: Camera2D { offset_x: 40.0, offset_y: 40.0, zoom: 0.72 },
            fitted: false,
            last_canvas_size: (0.0, 0.0),
            insp_scroll: 0.0,
            insp_max_scroll: 0.0,
            show_guides: true,
            weather_loaded: false,
            space_down: false,
            active_theme_name: String::new(),
            color_slot: ColorSlot::Accent,
            focus: LabFocus::None,
            hex_buf: "#D9B9AE".into(),
            theme_name_buf: "meu-tema".into(),
            pan_drag: None,
            slider_drag: None,
            rgb_drag: None,
            pending_save: None,
            tokens: tokens::get(),
            status: None,
            exp_kind: ComponentKind::SmartDock,
            exp_backdrop: BackdropPreview::Checkerboard,
            exp_scale: Scale::X2,
            exp_mode: ExportMode::PureAsset,
            hits: Vec::new(),
        }
    }
}

impl LabState {
    pub fn enter(&mut self, tab: LabTab) {
        self.active = Some(tab);
        self.tokens = tokens::get();
        self.fitted = false;
        self.focus = LabFocus::None;
        self.status = None;
    }

    pub fn leave(&mut self) {
        self.flush_save();
        self.active = None;
        self.focus = LabFocus::None;
        self.pan_drag = None;
        self.slider_drag = None;
        self.rgb_drag = None;
    }

    pub fn is_typing(&self) -> bool {
        self.focus != LabFocus::None
    }

    pub fn unfocus(&mut self) {
        self.focus = LabFocus::None;
    }

    pub fn flush_save(&mut self) {
        if let Some(at) = self.pending_save
            && Instant::now() >= at
        {
            self.pending_save = None;
            if let Err(e) = tokens::save_to_dir(&crate::config::data_dir(), &self.tokens) {
                self.status = Some(format!("Save error: {e}"));
            }
        }
    }

    fn mark_dirty(&mut self) {
        tokens::set_live(self.tokens.clone());
        self.pending_save = Some(Instant::now() + SAVE_DEBOUNCE);
    }

    fn current_slot_color(&self, base_theme: &Theme) -> Rgba {
        let eff = self.tokens.apply_to_theme(base_theme);
        match self.color_slot {
            ColorSlot::Tint => eff.tint,
            ColorSlot::Accent => eff.accent,
            ColorSlot::Text => eff.text,
            ColorSlot::Border => self.tokens.border_color.unwrap_or(Rgba(eff.text.0, eff.text.1, eff.text.2, 0x26)),
        }
    }

    fn sync_hex_from_slot(&mut self, base_theme: &Theme) {
        let c = self.current_slot_color(base_theme);
        self.hex_buf = format_hex_rgb(c);
    }

    fn set_slot_color(&mut self, c: Rgba, base_theme: &Theme, sync_hex: bool) {
        let cur = self.current_slot_color(base_theme);
        match self.color_slot {
            ColorSlot::Tint => {
                self.tokens.tint = Some(Rgba(c.0, c.1, c.2, cur.3));
            }
            ColorSlot::Accent => {
                self.tokens.accent = Some(Rgba(c.0, c.1, c.2, 0xFF));
            }
            ColorSlot::Text => {
                self.tokens.text = Some(Rgba(c.0, c.1, c.2, 0xFF));
                self.tokens.subtext = Some(Rgba(c.0, c.1, c.2, 0xA8));
            }
            ColorSlot::Border => {
                self.tokens.border_color = Some(Rgba(c.0, c.1, c.2, if c.3 < 0xFF { c.3 } else { cur.3.max(0x28) }));
            }
        }
        if sync_hex {
            self.hex_buf = format_hex_rgb(c);
        }
        self.mark_dirty();
    }

    fn apply_theme_swatch(&mut self, name: String, theme: &Theme) {
        self.active_theme_name = name.clone();
        self.tokens.tint = Some(theme.tint);
        self.tokens.accent = Some(theme.accent);
        self.tokens.text = Some(theme.text);
        self.tokens.subtext = Some(theme.subtext);
        self.tokens.glass_opacity = Some((theme.tint.3 as f32 / 255.0).clamp(0.2, 1.0));
        self.tokens.border_color = None;
        self.sync_hex_from_slot(theme);
        self.mark_dirty();
        self.status = Some(format!("Tema: {}", theme_title_case(&name)));
    }

    fn preserve_colors_with_preset(&mut self, preset: ThemeTokens, label: &str) {
        self.tokens = ThemeTokens {
            tint: self.tokens.tint,
            accent: self.tokens.accent,
            text: self.tokens.text,
            subtext: self.tokens.subtext,
            border_color: self.tokens.border_color,
            ..preset
        };
        self.mark_dirty();
        self.status = Some(format!("Preset: {label}"));
    }

    fn save_new_theme(&mut self, base_theme: &Theme) -> bool {
        let slug = sanitize_theme_slug(&self.theme_name_buf);
        if slug.is_empty() {
            self.status = Some("Digite um nome válido (ex: aurora-rosa).".into());
            return false;
        }
        let eff = self.tokens.apply_to_theme(base_theme);
        let backdrop = if eff.tint.3 >= 0xFA { "solid" } else { "glass" };
        let sub = if is_light(eff.tint) && self.tokens.subtext.is_none() {
            Rgba(0x1C, 0x1C, 0x1E, 0x99)
        } else {
            eff.subtext
        };
        let table = format!("themes.{slug}");
        let tint_hex = format_hex_rgba(eff.tint);
        let text_hex = format_hex_rgba(eff.text);
        let sub_hex = format_hex_rgba(sub);
        let acc_hex = format_hex_rgba(eff.accent);
        let res = save_keys(
            &table,
            &[
                ("backdrop", &toml_string(backdrop)),
                ("tint", &toml_string(&tint_hex)),
                ("text", &toml_string(&text_hex)),
                ("subtext", &toml_string(&sub_hex)),
                ("accent", &toml_string(&acc_hex)),
            ],
        )
        .and_then(|_| save_keys("", &[("theme", &toml_string(&slug))]));

        match res {
            Ok(_) => {
                self.active_theme_name = slug.clone();
                self.theme_name_buf = slug.clone();
                self.focus = LabFocus::None;
                self.status = Some(format!("Tema '{slug}' salvo em config.toml!"));
                true
            }
            Err(e) => {
                self.status = Some(format!("Erro ao salvar tema: {e}"));
                false
            }
        }
    }

    pub fn on_char(&mut self, ch: char, cfg: &Config) -> LabAction {
        let base = cfg.active_theme();
        match self.focus {
            LabFocus::None => LabAction::default(),
            LabFocus::HexInput => {
                if ch == '\u{08}' {
                    self.hex_buf.pop();
                } else if ch == '\r' || ch == '\u{1b}' {
                    if let Some(c) = parse_hex_rgba(&self.hex_buf, self.current_slot_color(base).3) {
                        self.set_slot_color(c, base, true);
                    } else {
                        self.sync_hex_from_slot(base);
                    }
                    self.focus = LabFocus::None;
                } else if (ch == '#' || ch.is_ascii_hexdigit()) && self.hex_buf.len() < 9 {
                    if ch == '#' && self.hex_buf.contains('#') {
                        return LabAction::default();
                    }
                    self.hex_buf.push(ch.to_ascii_uppercase());
                    let raw = self.hex_buf.trim_start_matches('#');
                    if (raw.len() == 6 || raw.len() == 8)
                        && let Some(c) = parse_hex_rgba(&self.hex_buf, self.current_slot_color(base).3)
                    {
                        self.set_slot_color(c, base, false);
                    }
                }
                LabAction::default()
            }
            LabFocus::ThemeName => {
                if ch == '\u{08}' {
                    self.theme_name_buf.pop();
                    LabAction::default()
                } else if ch == '\r' {
                    let saved = self.save_new_theme(base);
                    LabAction { capture: false, reload_cfg: saved }
                } else if ch == '\u{1b}' {
                    self.focus = LabFocus::None;
                    LabAction::default()
                } else if !ch.is_control() && self.theme_name_buf.len() < 24 {
                    if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == ' ' {
                        self.theme_name_buf.push(if ch == ' ' { '-' } else { ch.to_ascii_lowercase() });
                    }
                    LabAction::default()
                } else {
                    LabAction::default()
                }
            }
        }
    }

    pub fn on_paste(&mut self, text: &str, base_theme: &Theme) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return false;
        }
        match self.focus {
            LabFocus::HexInput => {
                if let Some(c) = parse_hex_rgba(trimmed, self.current_slot_color(base_theme).3) {
                    self.set_slot_color(c, base_theme, true);
                    self.status = Some(format!("Cor aplicada: {}", self.hex_buf));
                    return true;
                }
                false
            }
            LabFocus::ThemeName => {
                let slug = sanitize_theme_slug(trimmed);
                if !slug.is_empty() {
                    self.theme_name_buf = slug;
                    return true;
                }
                false
            }
            LabFocus::None => false,
        }
    }

    fn artboards(&self) -> [(ComponentKind, PreviewState, RectF, &'static str); 15] {
        let base = PreviewState { weather_loaded: self.weather_loaded, ..PreviewState::sample() };
        [
            // Row 1 — Dock & Ilha Mini
            (ComponentKind::SmartDock, base, RectF { x: 40.0, y: 40.0, w: 920.0, h: 54.0 }, "Smart Dock (real)"),
            (ComponentKind::IslandCollapsed, base, RectF { x: 1000.0, y: 50.0, w: 220.0, h: 34.0 }, "Ilha (recolhida)"),
            // Row 2 — Popups interativos v1.3.0
            (ComponentKind::PopupMeeting, base, RectF { x: 40.0, y: 148.0, w: 380.0, h: 60.0 }, "Popup — Reunião (10 min)"),
            (ComponentKind::PopupOcr, base, RectF { x: 450.0, y: 148.0, w: 380.0, h: 60.0 }, "Popup — OCR Nativo"),
            (ComponentKind::PopupFileLock, base, RectF { x: 860.0, y: 148.0, w: 380.0, h: 60.0 }, "Popup — File Locksmith"),
            // Row 3 — Ilha Expandida (Abas)
            (ComponentKind::IslandWidgets, base, RectF { x: 40.0, y: 262.0, w: 540.0, h: 244.0 }, "Ilha — Widgets"),
            (ComponentKind::IslandMusic, base, RectF { x: 620.0, y: 262.0, w: 540.0, h: 244.0 }, "Ilha — Música"),
            (ComponentKind::IslandCalendar, base, RectF { x: 1200.0, y: 262.0, w: 540.0, h: 244.0 }, "Ilha — Calendário"),
            (ComponentKind::IslandNotes, base, RectF { x: 40.0, y: 546.0, w: 540.0, h: 244.0 }, "Ilha — Notas (Hoje)"),
            (ComponentKind::IslandShelf, base, RectF { x: 620.0, y: 546.0, w: 540.0, h: 244.0 }, "Ilha — Estante (Shelf)"),
            (ComponentKind::IslandTools, base, RectF { x: 1200.0, y: 546.0, w: 540.0, h: 244.0 }, "Ilha — Ferramentas (OCR/Pin)"),
            // Row 4 — Janelas flutuantes & Aurari Studio
            (ComponentKind::SearchPalette, base, RectF { x: 40.0, y: 844.0, w: 640.0, h: 360.0 }, "Paleta Alt+Space"),
            (ComponentKind::ClipsPopup, base, RectF { x: 720.0, y: 844.0, w: 364.0, h: 448.0 }, "Clips Flutuante (Alt+V)"),
            (ComponentKind::StudioSidebar, base, RectF { x: 1124.0, y: 844.0, w: 248.0, h: 360.0 }, "Studio — Sidebar (Grupos)"),
            (ComponentKind::StudioCanvas, base, RectF { x: 1412.0, y: 844.0, w: 520.0, h: 280.0 }, "Studio — Canvas"),
        ]
    }

    pub fn fit_all(&mut self, canvas: RectF) {
        let boards = self.artboards();
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;
        for (_, _, r, _) in boards {
            min_x = min_x.min(r.x);
            min_y = min_y.min(r.y - 22.0);
            max_x = max_x.max(r.x + r.w);
            max_y = max_y.max(r.y + r.h);
        }
        let bw = (max_x - min_x).max(1.0);
        let bh = (max_y - min_y).max(1.0);
        let zoom = ((canvas.w / bw).min(canvas.h / bh) * 0.78).clamp(0.15, 3.0);
        self.camera.zoom = zoom;
        self.camera.offset_x = canvas.x + (canvas.w - bw * zoom) * 0.5 - min_x * zoom;
        self.camera.offset_y = canvas.y + (canvas.h - bh * zoom) * 0.5 - min_y * zoom;
        self.last_canvas_size = (canvas.w, canvas.h);
        self.fitted = true;
    }

    pub fn on_wheel(&mut self, x: f32, y: f32, delta: i32) {
        if self.active != Some(LabTab::Canvas) {
            return;
        }
        let factor = if delta > 0 { 1.12 } else { 1.0 / 1.12 };
        self.camera.zoom_at(x, y, factor);
    }

    pub fn on_inspector_wheel(&mut self, delta: i32) {
        if self.active != Some(LabTab::Canvas) {
            return;
        }
        self.insp_scroll = (self.insp_scroll - delta as f32 / 120.0 * 44.0).clamp(0.0, self.insp_max_scroll);
    }

    pub fn on_middle_down(&mut self, x: f32, y: f32) {
        if self.active == Some(LabTab::Canvas) {
            self.pan_drag = Some((x, y));
        }
    }

    pub fn on_left_down(&mut self, x: f32, y: f32, cfg: &Config, canvas: RectF) -> LabAction {
        let mut act = LabAction::default();
        if self.active.is_none() {
            return act;
        }
        let base_theme = cfg.active_theme();
        if self.active == Some(LabTab::Canvas) && self.space_down && canvas.contains(x, y) {
            self.pan_drag = Some((x, y));
            act.capture = true;
            return act;
        }
        let hit = self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| h.clone());
        if !matches!(hit, Some(LabHit::FocusHex) | Some(LabHit::FocusThemeName)) {
            self.focus = LabFocus::None;
        }
        let Some(hit) = hit else { return act };
        match hit {
            LabHit::Slider(id, track) => {
                let frac = ((x - track.x) / track.w.max(1.0)).clamp(0.0, 1.0);
                let (min, max) = id.range();
                id.set(&mut self.tokens, min + frac * (max - min));
                self.mark_dirty();
                self.slider_drag = Some((id, track));
                act.capture = true;
            }
            LabHit::RgbSlider(ch, track) => {
                let val = (((x - track.x) / track.w.max(1.0)).clamp(0.0, 1.0) * 255.0).round() as u8;
                let mut c = self.current_slot_color(base_theme);
                match ch {
                    0 => c.0 = val,
                    1 => c.1 = val,
                    _ => c.2 = val,
                }
                self.set_slot_color(c, base_theme, true);
                self.rgb_drag = Some((ch, track));
                act.capture = true;
            }
            LabHit::SelectStyle(s) => {
                crate::config::style::set_current(s);
                let sig = s.signature_theme();
                if let Some(th) = cfg.themes.get(sig).cloned() {
                    self.apply_theme_swatch(sig.to_string(), &th);
                }
                let _ = save_keys("", &[("style", &toml_string(s.code())), ("theme", &toml_string(sig))]);
                act.reload_cfg = true;
                self.status = Some(format!("Estilo: {}", s.label()));
            }
            LabHit::SelectTheme(name, theme) => {
                self.apply_theme_swatch(name, &theme);
            }
            LabHit::ResetColors => {
                self.tokens.tint = None;
                self.tokens.accent = None;
                self.tokens.text = None;
                self.tokens.subtext = None;
                self.tokens.border_color = None;
                self.tokens.glass_opacity = None;
                self.active_theme_name = cfg.theme.clone();
                self.sync_hex_from_slot(base_theme);
                self.mark_dirty();
                self.status = Some("Cores restauradas para o tema atual.".into());
            }
            LabHit::ColorSlotBtn(slot) => {
                self.color_slot = slot;
                self.sync_hex_from_slot(base_theme);
            }
            LabHit::FocusHex => {
                self.focus = LabFocus::HexInput;
                self.sync_hex_from_slot(base_theme);
            }
            LabHit::QuickColor(c) => {
                self.set_slot_color(c, base_theme, true);
            }
            LabHit::FocusThemeName => {
                self.focus = LabFocus::ThemeName;
            }
            LabHit::SaveNewTheme => {
                act.reload_cfg = self.save_new_theme(base_theme);
            }
            LabHit::Preset(0) => self.preserve_colors_with_preset(ThemeTokens::preset_glass(), "Glass"),
            LabHit::Preset(1) => self.preserve_colors_with_preset(ThemeTokens::preset_minimal(), "Minimal"),
            LabHit::Preset(_) => self.preserve_colors_with_preset(ThemeTokens::preset_compact(), "Compact"),
            LabHit::ToggleGuides => self.show_guides = !self.show_guides,
            LabHit::ToggleWeather => self.weather_loaded = !self.weather_loaded,
            LabHit::FitCanvas => self.fit_all(canvas),
            LabHit::CopySpec => {
                let ok = design_lab::copy_text_to_clipboard(&self.tokens.spec_markdown());
                self.status = Some(if ok { "Spec copiada para a área de transferência!" } else { "Falha ao copiar." }.into());
            }
            LabHit::ExportKind(k) => self.exp_kind = k,
            LabHit::ExportBackdrop(b) => self.exp_backdrop = b,
            LabHit::ExportScale(s) => self.exp_scale = s,
            LabHit::ExportMode(m) => self.exp_mode = m,
            LabHit::ExportOne => {
                let out = PathBuf::from("docs/assets-lab");
                let _ = std::fs::create_dir_all(&out);
                let preview = PreviewState { weather_loaded: self.weather_loaded, ..PreviewState::sample() };
                let tag = if self.exp_mode == ExportMode::PresentationCard { "-card" } else { "" };
                let path = out.join(format!("{}{tag}{}.png", self.exp_kind.slug(), self.exp_scale.suffix()));
                match design_lab::render_component_to_png(self.exp_kind, &preview, self.exp_mode, self.exp_scale, base_theme) {
                    Ok(bytes) => {
                        let res = std::fs::write(&path, bytes);
                        self.status = Some(if res.is_ok() {
                            format!("Exportado: {}", path.display())
                        } else {
                            "Erro ao gravar arquivo.".into()
                        });
                    }
                    Err(e) => self.status = Some(format!("Erro: {e}")),
                }
            }
            LabHit::ExportBatch => {
                let out = PathBuf::from("docs/assets-lab");
                match design_lab::export_batch(&out, base_theme) {
                    Ok(list) => self.status = Some(format!("{} PNGs exportados em docs/assets-lab", list.len())),
                    Err(e) => self.status = Some(format!("Erro: {e}")),
                }
            }
        }
        act
    }

    pub fn on_move(&mut self, x: f32, y: f32, base_theme: &Theme) -> bool {
        if let Some((lx, ly)) = self.pan_drag {
            self.camera.pan_by(x - lx, y - ly);
            self.pan_drag = Some((x, y));
            return true;
        }
        if let Some((id, track)) = self.slider_drag {
            let frac = ((x - track.x) / track.w.max(1.0)).clamp(0.0, 1.0);
            let (min, max) = id.range();
            id.set(&mut self.tokens, min + frac * (max - min));
            self.mark_dirty();
            return true;
        }
        if let Some((ch, track)) = self.rgb_drag {
            let val = (((x - track.x) / track.w.max(1.0)).clamp(0.0, 1.0) * 255.0).round() as u8;
            let mut c = self.current_slot_color(base_theme);
            match ch {
                0 => c.0 = val,
                1 => c.1 = val,
                _ => c.2 = val,
            }
            self.set_slot_color(c, base_theme, true);
            return true;
        }
        false
    }

    pub fn on_up(&mut self) -> bool {
        let had = self.pan_drag.take().is_some() || self.slider_drag.take().is_some() || self.rgb_drag.take().is_some();
        self.flush_save();
        had
    }

    pub fn canvas_rect(area: RectF) -> RectF {
        RectF { x: area.x, y: area.y, w: (area.w - INSPECTOR_W).max(160.0), h: area.h }
    }

    pub fn draw(&mut self, p: &mut Painter, area: RectF, cfg: &Config) {
        self.hits.clear();
        self.flush_save();
        if self.active_theme_name.is_empty() {
            self.active_theme_name = cfg.theme.clone();
            self.sync_hex_from_slot(cfg.active_theme());
        }
        match self.active {
            Some(LabTab::Canvas) => self.draw_canvas(p, area, cfg),
            Some(LabTab::Exporter) => self.draw_exporter(p, area, cfg),
            None => {}
        }
    }

    fn draw_canvas(&mut self, p: &mut Painter, area: RectF, cfg: &Config) {
        let canvas = Self::canvas_rect(area);
        let size_changed = (canvas.w - self.last_canvas_size.0).abs() > 2.0 || (canvas.h - self.last_canvas_size.1).abs() > 2.0;
        if !self.fitted || size_changed {
            self.fit_all(canvas);
        }
        let t = p.theme.clone();
        let base_theme = cfg.active_theme();
        p.round_rect(canvas, 0.0, Rgba(0x0B, 0x0D, 0x13, 0xFF));

        // Artboards transformed by Camera2D
        p.push_clip(canvas);
        let prev = p.push_transform(Matrix3x2 {
            m11: self.camera.zoom,
            m12: 0.0,
            m21: 0.0,
            m22: self.camera.zoom,
            m31: self.camera.offset_x,
            m32: self.camera.offset_y,
        });
        let artboards = self.artboards();
        let lbl_st = TextStyle { size: 11.5, weight: 500, color: t.subtext, align: Align::Left, ellipsis: true, ..TextStyle::default() };
        for (kind, prev_state, r, label) in artboards {
            design_lab::draw_component(p, kind, r, &prev_state, &self.tokens, base_theme);
            p.text(label, RectF { x: r.x, y: r.y - 22.0, w: r.w, h: 18.0 }, &lbl_st);
            if self.show_guides {
                p.round_rect_stroke(r, 0.0, 1.0 / self.camera.zoom.max(0.25), Rgba(t.accent.0, t.accent.1, t.accent.2, 0x60));
            }
        }
        p.pop_transform(prev);
        p.pop_clip();

        // Bottom-left HUD hint
        let hud = RectF { x: canvas.x + 14.0, y: canvas.y + canvas.h - 30.0, w: canvas.w - 28.0, h: 20.0 };
        let hint_st = TextStyle { size: 11.0, weight: 400, color: t.subtext, align: Align::Left, ellipsis: true, ..TextStyle::default() };
        p.text(&format!("Zoom {:.0}%  ·  Middle/Space+Drag: Pan  ·  Wheel: Zoom  ·  0: Fit", self.camera.zoom * 100.0), hud, &hint_st);

        // Right scrollable Inspector
        let insp = RectF { x: canvas.x + canvas.w, y: area.y, w: INSPECTOR_W, h: area.h };
        p.round_rect(insp, 0.0, Rgba(0x13, 0x16, 0x22, 0xFF));
        p.push_clip(insp);

        let visible = |r: RectF| r.y + r.h > insp.y && r.y < insp.y + insp.h;
        let x = insp.x + 14.0;
        let w = insp.w - 28.0;
        let y0 = insp.y + 14.0 - self.insp_scroll;
        let mut y = y0;

        let hdr_st = TextStyle { size: 12.5, weight: 600, color: t.text, ..TextStyle::default() };
        let sub_st = TextStyle { size: 10.5, weight: 500, color: t.subtext, ..TextStyle::default() };

        // --- SECTION 0: ESTILO VISUAL (4 distinct architectures) ---
        p.text("Estilo Visual", RectF { x, y, w, h: 20.0 }, &hdr_st);
        y += 24.0;
        let sg = 6.0;
        let sw_st = (w - sg) / 2.0;
        let sh_st = 28.0;
        let cur_style = crate::config::style::current();
        for (i, st_kind) in crate::config::VisualStyle::ALL.into_iter().enumerate() {
            let col = i % 2;
            let row = i / 2;
            let sr = RectF { x: x + col as f32 * (sw_st + sg), y: y + row as f32 * (sh_st + sg), w: sw_st, h: sh_st };
            if visible(sr) {
                let on = cur_style == st_kind;
                let spec = st_kind.spec(false);
                let cr = spec.control_radius.min(8.0);
                p.round_rect(sr, cr, if on { t.accent } else { Rgba(t.text.0, t.text.1, t.text.2, 0x10) });
                if !on {
                    p.round_rect_stroke(sr, cr, 1.0, Rgba(t.text.0, t.text.1, t.text.2, 0x20));
                }
                p.text(
                    st_kind.label(),
                    sr,
                    &TextStyle {
                        size: 11.0,
                        weight: if on { 700 } else { 500 },
                        color: if on { Rgba(0x0E, 0x10, 0x17, 0xFF) } else { t.text },
                        align: Align::Center,
                        ..TextStyle::default()
                    },
                );
                self.hits.push((sr, LabHit::SelectStyle(st_kind)));
            }
        }
        y += 2.0 * (sh_st + sg) + 10.0;
        p.round_rect(RectF { x, y, w, h: 1.0 }, 0.0, Rgba(t.text.0, t.text.1, t.text.2, 0x16));
        y += 10.0;

        // --- SECTION 1: TEMAS DO APP (all 16 built-ins + custom themes in config.toml) ---
        p.text("Temas", RectF { x, y, w: w - 66.0, h: 20.0 }, &hdr_st);
        let rst = RectF { x: x + w - 62.0, y: y - 1.0, w: 62.0, h: 22.0 };
        p.round_rect(rst, 6.0, Rgba(t.text.0, t.text.1, t.text.2, 0x10));
        p.text("Resetar", rst, &TextStyle { size: 10.5, weight: 500, color: t.subtext, align: Align::Center, ..TextStyle::default() });
        if visible(rst) {
            self.hits.push((rst, LabHit::ResetColors));
        }
        y += 26.0;

        let cols = 3;
        let gap = 6.0;
        let sw = (w - (cols - 1) as f32 * gap) / cols as f32;
        let sh = 30.0;
        let names = cfg.theme_names();
        for (i, name) in names.iter().enumerate() {
            let Some(th) = cfg.themes.get(*name) else { continue };
            let col = i % cols;
            let row = i / cols;
            let sr = RectF { x: x + col as f32 * (sw + gap), y: y + row as f32 * (sh + gap), w: sw, h: sh };
            if visible(sr) {
                let selected = *name == self.active_theme_name;
                let bg = Rgba(th.tint.0, th.tint.1, th.tint.2, th.tint.3.max(0xD8));
                p.round_rect(sr, 7.0, bg);
                p.round_rect_stroke(
                    sr,
                    7.0,
                    if selected { 1.8 } else { 1.0 },
                    if selected { t.accent } else { Rgba(t.text.0, t.text.1, t.text.2, 0x22) },
                );
                p.circle(sr.x + 10.0, sr.y + sr.h * 0.5, 4.0, th.accent);
                let lbl_col = if is_light(th.tint) { Rgba(0x1C, 0x1C, 0x1E, 0xFF) } else { th.text };
                p.text(
                    &theme_title_case(name),
                    RectF { x: sr.x + 18.0, y: sr.y, w: sr.w - 22.0, h: sr.h },
                    &TextStyle { size: 10.0, weight: if selected { 600 } else { 500 }, color: lbl_col, ellipsis: true, ..TextStyle::default() },
                );
                self.hits.push((sr, LabHit::SelectTheme((*name).to_string(), th.clone())));
            }
        }
        let theme_rows = names.len().div_ceil(cols);
        y += theme_rows as f32 * (sh + gap) + 10.0;

        // --- SECTION 2: CORES (HEX / RGB) ---
        p.round_rect(RectF { x, y, w, h: 1.0 }, 0.0, Rgba(t.text.0, t.text.1, t.text.2, 0x16));
        y += 10.0;
        p.text("Cores (HEX / RGB)", RectF { x, y, w, h: 20.0 }, &hdr_st);
        y += 24.0;

        // Channel selector pills
        let cw = (w - 3.0 * 4.0) / 4.0;
        for (i, slot) in ColorSlot::ALL.into_iter().enumerate() {
            let cr = RectF { x: x + i as f32 * (cw + 4.0), y, w: cw, h: 24.0 };
            let on = self.color_slot == slot;
            p.round_rect(cr, 6.0, if on { t.accent } else { Rgba(t.text.0, t.text.1, t.text.2, 0x12) });
            p.text(
                slot.label(),
                cr,
                &TextStyle {
                    size: 10.0,
                    weight: if on { 600 } else { 500 },
                    color: if on { Rgba(0x12, 0x14, 0x1C, 0xFF) } else { t.text },
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
            if visible(cr) {
                self.hits.push((cr, LabHit::ColorSlotBtn(slot)));
            }
        }
        y += 32.0;

        // Live color swatch + editable HEX box + RGB summary
        let cur = self.current_slot_color(base_theme);
        let preview_sq = RectF { x, y, w: 30.0, h: 30.0 };
        p.round_rect(preview_sq, 8.0, Rgba(cur.0, cur.1, cur.2, 0xFF));
        p.round_rect_stroke(preview_sq, 8.0, 1.0, Rgba(t.text.0, t.text.1, t.text.2, 0x38));

        let hex_box = RectF { x: x + 38.0, y, w: 96.0, h: 30.0 };
        let hex_focused = self.focus == LabFocus::HexInput;
        p.round_rect(hex_box, 7.0, Rgba(0x0B, 0x0D, 0x13, 0xE6));
        p.round_rect_stroke(hex_box, 7.0, if hex_focused { 1.4 } else { 1.0 }, if hex_focused { t.accent } else { Rgba(t.text.0, t.text.1, t.text.2, 0x26) });
        p.text(
            &self.hex_buf,
            RectF { x: hex_box.x + 8.0, y: hex_box.y, w: hex_box.w - 16.0, h: hex_box.h },
            &TextStyle { size: 12.0, weight: 600, color: t.text, mono: true, align: Align::Center, ..TextStyle::default() },
        );
        if visible(hex_box) {
            self.hits.push((hex_box, LabHit::FocusHex));
        }

        let rgb_lbl = format!("{} · {} · {}", cur.0, cur.1, cur.2);
        p.text(
            &rgb_lbl,
            RectF { x: hex_box.x + hex_box.w + 8.0, y, w: (x + w) - (hex_box.x + hex_box.w + 8.0), h: 30.0 },
            &TextStyle { size: 10.5, weight: 500, color: t.subtext, mono: true, align: Align::Right, ..TextStyle::default() },
        );
        y += 38.0;

        // 3 native RGB sliders
        let rgb_spec = [
            (0u8, "R", cur.0, Rgba(0xFF, 0x6B, 0x6B, 0xFF)),
            (1u8, "G", cur.1, Rgba(0x6E, 0xE7, 0x9C, 0xFF)),
            (2u8, "B", cur.2, Rgba(0x6C, 0xA8, 0xFF, 0xFF)),
        ];
        for (ch, lbl, val, col) in rgb_spec {
            let frac = val as f32 / 255.0;
            p.text(lbl, RectF { x, y, w: 14.0, h: 16.0 }, &TextStyle { size: 11.0, weight: 600, color: col, mono: true, ..TextStyle::default() });
            let track = RectF { x: x + 18.0, y: y + 3.0, w: w - 52.0, h: 10.0 };
            p.round_rect(RectF { x: track.x, y: track.y + 3.0, w: track.w, h: 4.0 }, 2.0, Rgba(t.text.0, t.text.1, t.text.2, 0x20));
            p.round_rect(RectF { x: track.x, y: track.y + 3.0, w: (track.w * frac).max(3.0), h: 4.0 }, 2.0, col);
            p.circle(track.x + track.w * frac, track.y + 5.0, 5.0, t.text);
            p.text(
                &val.to_string(),
                RectF { x: x + w - 30.0, y, w: 30.0, h: 16.0 },
                &TextStyle { size: 10.5, weight: 500, color: t.text, align: Align::Right, mono: true, ..TextStyle::default() },
            );
            if visible(track) {
                self.hits.push((RectF { x: track.x - 4.0, y: y - 2.0, w: track.w + 8.0, h: 20.0 }, LabHit::RgbSlider(ch, track)));
            }
            y += 22.0;
        }
        y += 4.0;

        // 10 quick curated color dots
        let dot_gap = (w - 10.0 * 18.0) / 9.0;
        for (i, qc) in QUICK_COLORS.into_iter().enumerate() {
            let cx = x + i as f32 * (18.0 + dot_gap) + 9.0;
            let cy = y + 9.0;
            let dr = RectF { x: cx - 9.0, y: cy - 9.0, w: 18.0, h: 18.0 };
            p.circle(cx, cy, 8.0, qc);
            if cur.0 == qc.0 && cur.1 == qc.1 && cur.2 == qc.2 {
                p.round_rect_stroke(dr, 9.0, 1.8, t.text);
            } else {
                p.round_rect_stroke(dr, 9.0, 0.8, Rgba(0, 0, 0, 0x45));
            }
            if visible(dr) {
                self.hits.push((dr, LabHit::QuickColor(qc)));
            }
        }
        y += 28.0;

        // --- SECTION 3: CRIAR NOVO TEMA ---
        p.round_rect(RectF { x, y, w, h: 1.0 }, 0.0, Rgba(t.text.0, t.text.1, t.text.2, 0x16));
        y += 10.0;
        p.text("Criar novo tema", RectF { x, y, w, h: 18.0 }, &hdr_st);
        y += 22.0;
        let name_box = RectF { x, y, w: w - 74.0, h: 28.0 };
        let name_focused = self.focus == LabFocus::ThemeName;
        p.round_rect(name_box, 7.0, Rgba(0x0B, 0x0D, 0x13, 0xE6));
        p.round_rect_stroke(name_box, 7.0, if name_focused { 1.4 } else { 1.0 }, if name_focused { t.accent } else { Rgba(t.text.0, t.text.1, t.text.2, 0x24) });
        let shown_name = if self.theme_name_buf.is_empty() { "meu-tema" } else { &self.theme_name_buf };
        p.text(
            shown_name,
            RectF { x: name_box.x + 8.0, y: name_box.y, w: name_box.w - 16.0, h: name_box.h },
            &TextStyle {
                size: 11.5,
                weight: 500,
                color: if self.theme_name_buf.is_empty() { t.subtext } else { t.text },
                mono: true,
                ellipsis: true,
                ..TextStyle::default()
            },
        );
        if visible(name_box) {
            self.hits.push((name_box, LabHit::FocusThemeName));
        }
        let sbtn = RectF { x: name_box.x + name_box.w + 6.0, y, w: 68.0, h: 28.0 };
        p.round_rect(sbtn, 7.0, t.accent);
        p.text("Salvar", sbtn, &TextStyle { size: 11.5, weight: 600, color: Rgba(0x12, 0x14, 0x1C, 0xFF), align: Align::Center, ..TextStyle::default() });
        if visible(sbtn) {
            self.hits.push((sbtn, LabHit::SaveNewTheme));
        }
        y += 38.0;

        // --- SECTION 4: TOKENS & PRESETS ---
        p.round_rect(RectF { x, y, w, h: 1.0 }, 0.0, Rgba(t.text.0, t.text.1, t.text.2, 0x16));
        y += 10.0;
        p.text("ThemeTokens", RectF { x, y, w, h: 20.0 }, &hdr_st);
        y += 26.0;

        let pw = (w - 12.0) / 3.0;
        for (i, name) in ["Glass", "Minimal", "Compact"].into_iter().enumerate() {
            let br = RectF { x: x + i as f32 * (pw + 6.0), y, w: pw, h: 26.0 };
            p.round_rect(br, 7.0, Rgba(t.text.0, t.text.1, t.text.2, 0x12));
            p.text(name, br, &TextStyle { size: 11.0, weight: 500, color: t.text, align: Align::Center, ..TextStyle::default() });
            if visible(br) {
                self.hits.push((br, LabHit::Preset(i as u8)));
            }
        }
        y += 36.0;

        for id in SliderId::ALL {
            let (min, max) = id.range();
            let v = id.get(&self.tokens);
            let frac = ((v - min) / (max - min)).clamp(0.0, 1.0);
            p.text(id.label(), RectF { x, y, w: w - 46.0, h: 16.0 }, &sub_st);
            p.text(&format!("{v:.2}"), RectF { x: x + w - 46.0, y, w: 46.0, h: 16.0 }, &TextStyle { size: 10.5, weight: 500, color: t.text, align: Align::Right, mono: true, ..TextStyle::default() });
            y += 17.0;
            let track = RectF { x, y, w, h: 10.0 };
            p.round_rect(RectF { x, y: y + 3.0, w, h: 4.0 }, 2.0, Rgba(t.text.0, t.text.1, t.text.2, 0x22));
            p.round_rect(RectF { x, y: y + 3.0, w: (w * frac).max(4.0), h: 4.0 }, 2.0, t.accent);
            p.circle(x + w * frac, y + 5.0, 5.0, t.text);
            if visible(track) {
                self.hits.push((RectF { x: track.x - 4.0, y: track.y - 4.0, w: track.w + 8.0, h: 18.0 }, LabHit::Slider(id, track)));
            }
            y += 21.0;
        }

        y += 6.0;
        let gbtn = RectF { x, y, w: (w - 8.0) / 2.0, h: 28.0 };
        p.round_rect(gbtn, 8.0, if self.show_guides { Rgba(t.accent.0, t.accent.1, t.accent.2, 0x35) } else { Rgba(t.text.0, t.text.1, t.text.2, 0x10) });
        p.text("Guides", gbtn, &TextStyle { size: 11.5, weight: 500, color: t.text, align: Align::Center, ..TextStyle::default() });
        if visible(gbtn) {
            self.hits.push((gbtn, LabHit::ToggleGuides));
        }

        let fbtn = RectF { x: gbtn.x + gbtn.w + 8.0, y, w: gbtn.w, h: 28.0 };
        p.round_rect(fbtn, 8.0, Rgba(t.text.0, t.text.1, t.text.2, 0x10));
        p.text(&format!("Fit All ({:.0}%)", self.camera.zoom * 100.0), fbtn, &TextStyle { size: 11.5, weight: 500, color: t.text, align: Align::Center, ..TextStyle::default() });
        if visible(fbtn) {
            self.hits.push((fbtn, LabHit::FitCanvas));
        }
        y += 34.0;

        let wbtn = RectF { x, y, w, h: 28.0 };
        let wlbl = if self.weather_loaded { "Clima: 24°C" } else { "Clima: Cidade" };
        p.round_rect(wbtn, 8.0, if self.weather_loaded { Rgba(t.accent.0, t.accent.1, t.accent.2, 0x35) } else { Rgba(t.text.0, t.text.1, t.text.2, 0x10) });
        p.text(wlbl, wbtn, &TextStyle { size: 11.5, weight: 500, color: t.text, align: Align::Center, ..TextStyle::default() });
        if visible(wbtn) {
            self.hits.push((wbtn, LabHit::ToggleWeather));
        }
        y += 34.0;

        let cbtn = RectF { x, y, w, h: 32.0 };
        p.round_rect(cbtn, 9.0, t.accent);
        p.text("Copiar Spec para IA", cbtn, &TextStyle { size: 12.0, weight: 600, color: Rgba(0x12, 0x14, 0x1C, 0xFF), align: Align::Center, ..TextStyle::default() });
        if visible(cbtn) {
            self.hits.push((cbtn, LabHit::CopySpec));
        }
        y += 38.0;

        if let Some(ref s) = self.status {
            p.text(s, RectF { x, y, w, h: 34.0 }, &TextStyle { size: 10.5, weight: 400, color: t.accent, ..TextStyle::default() });
            y += 36.0;
        }

        let total_h = (y - y0) + 28.0;
        self.insp_max_scroll = (total_h - insp.h).max(0.0);
        self.insp_scroll = self.insp_scroll.clamp(0.0, self.insp_max_scroll);

        // Subtle scrollbar indicator when Inspector overflows
        if self.insp_max_scroll > 1.0 {
            let track_h = insp.h - 16.0;
            let thumb_h = ((insp.h / total_h) * track_h).clamp(28.0, track_h);
            let frac = (self.insp_scroll / self.insp_max_scroll).clamp(0.0, 1.0);
            let thumb = RectF { x: insp.x + insp.w - 5.0, y: insp.y + 8.0 + frac * (track_h - thumb_h), w: 3.0, h: thumb_h };
            p.round_rect(thumb, 1.5, Rgba(t.text.0, t.text.1, t.text.2, 0x38));
        }

        p.pop_clip();
    }

    fn draw_exporter(&mut self, p: &mut Painter, area: RectF, cfg: &Config) {
        let t = p.theme.clone();
        let base_theme = cfg.active_theme();
        let stage = RectF { x: area.x + 20.0, y: area.y + 20.0, w: (area.w - 40.0).max(200.0), h: (area.h - 242.0).max(150.0) };

        // Preview backdrop
        match self.exp_backdrop {
            BackdropPreview::Dark => p.round_rect(stage, 14.0, Rgba(0x0E, 0x10, 0x17, 0xFF)),
            BackdropPreview::Wallpaper => {
                p.round_rect(stage, 14.0, Rgba(0x18, 0x1A, 0x26, 0xFF));
                p.sheen(stage, 14.0, t.accent, 0x2E);
            }
            BackdropPreview::Checkerboard => {
                p.round_rect(stage, 14.0, Rgba(0x20, 0x22, 0x2A, 0xFF));
                p.push_clip(stage);
                let cell = 16.0;
                let cols = (stage.w / cell).ceil() as i32;
                let rows = (stage.h / cell).ceil() as i32;
                for row in 0..rows {
                    for col in 0..cols {
                        if (row + col) % 2 == 0 {
                            p.round_rect(
                                RectF { x: stage.x + col as f32 * cell, y: stage.y + row as f32 * cell, w: cell, h: cell },
                                0.0,
                                Rgba(0x2D, 0x30, 0x3A, 0xFF),
                            );
                        }
                    }
                }
                p.pop_clip();
            }
        }
        p.round_rect_stroke(stage, 14.0, 1.0, Rgba(t.text.0, t.text.1, t.text.2, 0x24));

        // Centered component preview
        let preview = PreviewState { weather_loaded: self.weather_loaded, ..PreviewState::sample() };
        let (cw, ch) = self.exp_kind.content_size(&preview);
        let fit = ((stage.w - 48.0) / cw).min((stage.h - 48.0) / ch).min(1.0);
        let draw_r = RectF {
            x: stage.x + (stage.w - cw * fit) / 2.0,
            y: stage.y + (stage.h - ch * fit) / 2.0,
            w: cw * fit,
            h: ch * fit,
        };
        if fit < 0.99 {
            let prev = p.push_transform(Matrix3x2 { m11: fit, m12: 0.0, m21: 0.0, m22: fit, m31: draw_r.x * (1.0 - fit), m32: draw_r.y * (1.0 - fit) });
            design_lab::draw_component(p, self.exp_kind, RectF { x: draw_r.x / fit, y: draw_r.y / fit, w: cw, h: ch }, &preview, &self.tokens, base_theme);
            p.pop_transform(prev);
        } else {
            design_lab::draw_component(p, self.exp_kind, draw_r, &preview, &self.tokens, base_theme);
        }

        // Bottom controls (Row 1: component selectors, Row 2: backdrop + weather toggle, Row 3: scale + mode + export)
        let mut y = stage.y + stage.h + 14.0;
        let x = stage.x;
        let mut bx = x;
        let max_bx = stage.x + stage.w;
        for (k, lbl, bw) in [
            (ComponentKind::SmartDock, "Dock", 54.0),
            (ComponentKind::IslandCollapsed, "Ilha Mini", 70.0),
            (ComponentKind::PopupMeeting, "Reunião", 68.0),
            (ComponentKind::PopupOcr, "OCR", 50.0),
            (ComponentKind::PopupFileLock, "Locksmith", 76.0),
            (ComponentKind::IslandWidgets, "Widgets", 68.0),
            (ComponentKind::IslandMusic, "Música", 62.0),
            (ComponentKind::IslandCalendar, "Calendário", 80.0),
            (ComponentKind::IslandNotes, "Notas", 56.0),
            (ComponentKind::IslandShelf, "Estante", 64.0),
            (ComponentKind::IslandTools, "Tools", 54.0),
            (ComponentKind::SearchPalette, "Paleta", 58.0),
            (ComponentKind::ClipsPopup, "Clips Alt+V", 86.0),
            (ComponentKind::StudioSidebar, "Sidebar", 64.0),
            (ComponentKind::StudioCanvas, "Canvas", 62.0),
        ] {
            if bx > x && bx + bw > max_bx {
                bx = x;
                y += 34.0;
            }
            let r = RectF { x: bx, y, w: bw, h: 28.0 };
            let on = self.exp_kind == k;
            p.round_rect(r, 8.0, if on { t.accent } else { Rgba(t.text.0, t.text.1, t.text.2, 0x12) });
            p.text(lbl, r, &TextStyle { size: 11.5, weight: 500, color: if on { Rgba(0x12, 0x14, 0x1C, 0xFF) } else { t.text }, align: Align::Center, ..TextStyle::default() });
            self.hits.push((r, LabHit::ExportKind(k)));
            bx += bw + 6.0;
        }

        y += 36.0;
        bx = x;
        for (b, lbl) in [
            (BackdropPreview::Checkerboard, "Alpha"),
            (BackdropPreview::Dark, "Obsidian"),
            (BackdropPreview::Wallpaper, "Wallpaper"),
        ] {
            let r = RectF { x: bx, y, w: 80.0, h: 28.0 };
            let on = self.exp_backdrop == b;
            p.round_rect(r, 8.0, if on { Rgba(t.accent.0, t.accent.1, t.accent.2, 0x35) } else { Rgba(t.text.0, t.text.1, t.text.2, 0x12) });
            p.text(lbl, r, &TextStyle { size: 11.5, weight: 500, color: t.text, align: Align::Center, ..TextStyle::default() });
            self.hits.push((r, LabHit::ExportBackdrop(b)));
            bx += 86.0;
        }
        bx += 10.0;
        let wbtn = RectF { x: bx, y, w: 108.0, h: 28.0 };
        let wlbl = if self.weather_loaded { "Clima: 24°C" } else { "Clima: Cidade" };
        p.round_rect(wbtn, 8.0, if self.weather_loaded { Rgba(t.accent.0, t.accent.1, t.accent.2, 0x35) } else { Rgba(t.text.0, t.text.1, t.text.2, 0x12) });
        p.text(wlbl, wbtn, &TextStyle { size: 11.5, weight: 500, color: t.text, align: Align::Center, ..TextStyle::default() });
        self.hits.push((wbtn, LabHit::ToggleWeather));

        y += 36.0;
        bx = x;
        for (s, lbl) in [(Scale::X1, "1x"), (Scale::X2, "2x"), (Scale::X4, "4x")] {
            let r = RectF { x: bx, y, w: 48.0, h: 28.0 };
            let on = self.exp_scale == s;
            p.round_rect(r, 8.0, if on { t.accent } else { Rgba(t.text.0, t.text.1, t.text.2, 0x12) });
            p.text(lbl, r, &TextStyle { size: 11.5, weight: 600, color: if on { Rgba(0x12, 0x14, 0x1C, 0xFF) } else { t.text }, align: Align::Center, ..TextStyle::default() });
            self.hits.push((r, LabHit::ExportScale(s)));
            bx += 54.0;
        }
        bx += 10.0;
        for (m, lbl) in [(ExportMode::PureAsset, "Asset Puro"), (ExportMode::PresentationCard, "Card")] {
            let r = RectF { x: bx, y, w: 92.0, h: 28.0 };
            let on = self.exp_mode == m;
            p.round_rect(r, 8.0, if on { Rgba(t.accent.0, t.accent.1, t.accent.2, 0x35) } else { Rgba(t.text.0, t.text.1, t.text.2, 0x12) });
            p.text(lbl, r, &TextStyle { size: 11.5, weight: 500, color: t.text, align: Align::Center, ..TextStyle::default() });
            self.hits.push((r, LabHit::ExportMode(m)));
            bx += 98.0;
        }
        bx += 12.0;
        let e1 = RectF { x: bx, y, w: 112.0, h: 30.0 };
        p.round_rect(e1, 8.0, t.accent);
        p.text("Exportar Item", e1, &TextStyle { size: 11.5, weight: 600, color: Rgba(0x12, 0x14, 0x1C, 0xFF), align: Align::Center, ..TextStyle::default() });
        self.hits.push((e1, LabHit::ExportOne));

        let eb = RectF { x: e1.x + e1.w + 8.0, y, w: 112.0, h: 30.0 };
        p.round_rect(eb, 8.0, Rgba(t.text.0, t.text.1, t.text.2, 0x16));
        p.text("Exportar Kit", eb, &TextStyle { size: 11.5, weight: 500, color: t.text, align: Align::Center, ..TextStyle::default() });
        self.hits.push((eb, LabHit::ExportBatch));

        y += 38.0;
        if let Some(ref s) = self.status {
            p.text(s, RectF { x, y, w: stage.w, h: 22.0 }, &TextStyle { size: 11.5, weight: 400, color: t.accent, ..TextStyle::default() });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_formats() {
        assert_eq!(parse_hex_rgba("#D9B9AE", 0xFF), Some(Rgba(0xD9, 0xB9, 0xAE, 0xFF)));
        assert_eq!(parse_hex_rgba("6ca8ff", 0xCC), Some(Rgba(0x6C, 0xA8, 0xFF, 0xCC)));
        assert_eq!(parse_hex_rgba("#12141CCC", 0xFF), Some(Rgba(0x12, 0x14, 0x1C, 0xCC)));
        assert_eq!(parse_hex_rgba("#F0A", 0x80), Some(Rgba(0xFF, 0x00, 0xAA, 0x80)));
        assert_eq!(parse_hex_rgba("invalid", 0xFF), None);
        assert_eq!(parse_hex_rgba("#12345", 0xFF), None);
        assert_eq!(parse_hex_rgba("ééé", 0xFF), None);
        assert_eq!(parse_hex_rgba("🔥🔥", 0xFF), None);
    }

    #[test]
    fn sanitizes_theme_slug() {
        assert_eq!(sanitize_theme_slug("Aurora Rosa!"), "aurora-rosa");
        assert_eq!(sanitize_theme_slug("  __meu  tema__ "), "meu-tema");
        assert_eq!(sanitize_theme_slug("Neon2026"), "neon2026");
        assert_eq!(sanitize_theme_slug("!!!"), "");
    }
}
