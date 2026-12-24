//! Optional visual design tokens loaded from `<exe dir>\data\theme.json`.
//!
//! Keeps functional settings in `config.toml` while allowing live visual editing
//! of radii, glass tint/opacity, glow/sheen intensity, colours, and typography
//! (including using `"Jost"` or any installed Windows font without bundling `.ttf`
//! assets into the binary). Missing file = exact built-in defaults.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

use serde::Deserialize;

use super::{Rgba, Theme};
use crate::log;

pub const THEME_FILE: &str = "theme.json";

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ThemeTokens {
    // Radii & glass surface
    pub island_radius: Option<f32>,
    pub dock_radius: Option<f32>,
    pub pill_radius: Option<f32>,
    pub glass_opacity: Option<f32>,
    pub tint: Option<Rgba>,
    pub border_color: Option<Rgba>,
    pub border_alpha: Option<f32>,

    // Glow / sheen halos
    pub sheen_alpha: Option<f32>,
    pub glow_intensity: Option<f32>,
    pub glow_radius_scale: Option<f32>,

    // Core colours
    pub accent: Option<Rgba>,
    pub text: Option<Rgba>,
    pub subtext: Option<Rgba>,

    // Typography (defaults to "Segoe UI Variable Text"; set "Jost" if installed)
    pub font_family: Option<String>,
    pub font_scale: Option<f32>,
    pub font_weight_bias: Option<i16>,
}

impl ThemeTokens {
    /// Parses `theme.json`. An empty string means all defaults.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(Self::default());
        }
        serde_json::from_str(trimmed).map_err(|e| format!("invalid theme.json: {e}"))
    }

    /// Returns the effective font family name for body/UI text.
    pub fn effective_font_family(&self) -> &str {
        self.font_family
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Segoe UI Variable Text")
    }

    /// Clamped global font size multiplier (0.7 ..= 1.6).
    pub fn effective_font_scale(&self) -> f32 {
        self.font_scale.unwrap_or(1.0).clamp(0.7, 1.6)
    }

    /// Clamped global font weight adjustment (-300 ..= 300).
    pub fn effective_weight_bias(&self) -> i32 {
        self.font_weight_bias.unwrap_or(0).clamp(-300, 300) as i32
    }

    /// Multiplier for `Painter::sheen` alpha (0.0 ..= 3.0).
    pub fn effective_sheen_scale(&self) -> f32 {
        self.sheen_alpha.unwrap_or(1.0).clamp(0.0, 3.0)
    }

    /// Multiplier for `Painter::pill_glow` intensity (0.0 ..= 3.0).
    pub fn effective_glow_intensity(&self) -> f32 {
        self.glow_intensity.unwrap_or(1.0).clamp(0.0, 3.0)
    }

    /// Multiplier for `Painter::pill_glow` radius (0.3 ..= 2.5).
    pub fn effective_glow_radius_scale(&self) -> f32 {
        self.glow_radius_scale.unwrap_or(1.0).clamp(0.3, 2.5)
    }

    /// Applies any explicitly set colour/opacity overrides onto `base`.
    pub fn apply_to_theme(&self, base: &Theme) -> Theme {
        let mut out = base.clone();
        if let Some(c) = self.tint {
            out.tint = c;
        }
        if let Some(op) = self.glass_opacity {
            out.tint.3 = (op.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
        if let Some(c) = self.accent {
            out.accent = c;
        }
        if let Some(c) = self.text {
            out.text = c;
        }
        if let Some(c) = self.subtext {
            out.subtext = c;
        }
        out
    }

    /// Serializes only explicitly set tokens as pretty JSON (no extra deps).
    pub fn to_json_pretty(&self) -> String {
        let mut fields: Vec<String> = Vec::new();
        let hex = |c: Rgba| {
            if c.3 == 0xFF {
                format!("\"#{:02X}{:02X}{:02X}\"", c.0, c.1, c.2)
            } else {
                format!("\"#{:02X}{:02X}{:02X}{:02X}\"", c.0, c.1, c.2, c.3)
            }
        };
        if let Some(v) = self.island_radius { fields.push(format!("  \"island_radius\": {v:.1}")); }
        if let Some(v) = self.dock_radius { fields.push(format!("  \"dock_radius\": {v:.1}")); }
        if let Some(v) = self.pill_radius { fields.push(format!("  \"pill_radius\": {v:.1}")); }
        if let Some(v) = self.glass_opacity { fields.push(format!("  \"glass_opacity\": {v:.2}")); }
        if let Some(c) = self.tint { fields.push(format!("  \"tint\": {}", hex(c))); }
        if let Some(c) = self.border_color { fields.push(format!("  \"border_color\": {}", hex(c))); }
        if let Some(v) = self.border_alpha { fields.push(format!("  \"border_alpha\": {v:.2}")); }
        if let Some(v) = self.sheen_alpha { fields.push(format!("  \"sheen_alpha\": {v:.2}")); }
        if let Some(v) = self.glow_intensity { fields.push(format!("  \"glow_intensity\": {v:.2}")); }
        if let Some(v) = self.glow_radius_scale { fields.push(format!("  \"glow_radius_scale\": {v:.2}")); }
        if let Some(c) = self.accent { fields.push(format!("  \"accent\": {}", hex(c))); }
        if let Some(c) = self.text { fields.push(format!("  \"text\": {}", hex(c))); }
        if let Some(c) = self.subtext { fields.push(format!("  \"subtext\": {}", hex(c))); }
        if let Some(ref f) = self.font_family {
            let escaped = f.replace('\\', "\\\\").replace('"', "\\\"");
            fields.push(format!("  \"font_family\": \"{escaped}\""));
        }
        if let Some(v) = self.font_scale { fields.push(format!("  \"font_scale\": {v:.2}")); }
        if let Some(v) = self.font_weight_bias { fields.push(format!("  \"font_weight_bias\": {v}")); }

        if fields.is_empty() {
            "{\n}\n".to_string()
        } else {
            format!("{{\n{}\n}}\n", fields.join(",\n"))
        }
    }

    /// Generates a concise Markdown + JSON diff summary ready to paste into AI prompts.
    pub fn spec_markdown(&self) -> String {
        let json = self.to_json_pretty();
        format!(
            "### Aurari Dock — ThemeTokens Spec (`data/theme.json`)\n\
             Only overridden tokens are listed below (omitted keys keep built-in defaults).\n\
             ```json\n{json}```\n"
        )
    }

    pub fn preset_glass() -> Self {
        Self {
            glass_opacity: Some(0.76),
            dock_radius: Some(20.0),
            island_radius: Some(26.0),
            pill_radius: Some(14.0),
            sheen_alpha: Some(1.35),
            glow_intensity: Some(1.2),
            glow_radius_scale: Some(1.1),
            ..Self::default()
        }
    }

    pub fn preset_minimal() -> Self {
        Self {
            glass_opacity: Some(0.92),
            dock_radius: Some(14.0),
            island_radius: Some(20.0),
            pill_radius: Some(10.0),
            sheen_alpha: Some(0.6),
            glow_intensity: Some(0.4),
            glow_radius_scale: Some(0.85),
            ..Self::default()
        }
    }

    pub fn preset_compact() -> Self {
        Self {
            glass_opacity: Some(0.84),
            dock_radius: Some(12.0),
            island_radius: Some(18.0),
            pill_radius: Some(9.0),
            font_scale: Some(0.92),
            sheen_alpha: Some(0.8),
            glow_intensity: Some(0.75),
            ..Self::default()
        }
    }
}

/// Immediately updates in-memory tokens (used during smooth live slider drags).
pub fn set_live(tokens: ThemeTokens) {
    if let Ok(mut h) = holder().write() {
        h.tokens = tokens;
        GENERATION.fetch_add(1, Ordering::Relaxed);
    }
}

/// Invalidates cached DirectWrite text formats (e.g. when switching `VisualStyle`).
pub fn bump_generation() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// Atomically writes `tokens` to `<dir>\theme.json` and updates the cached raw string.
pub fn save_to_dir(dir: &Path, tokens: &ThemeTokens) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let json = tokens.to_json_pretty();
    let path = dir.join(THEME_FILE);
    let tmp = dir.join("theme.json.tmp");
    std::fs::write(&tmp, &json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    if let Ok(mut h) = holder().write() {
        h.tokens = tokens.clone();
        h.raw = json;
        GENERATION.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

struct Holder {
    tokens: ThemeTokens,
    raw: String,
}

static HOLDER: OnceLock<RwLock<Holder>> = OnceLock::new();
static GENERATION: AtomicU64 = AtomicU64::new(1);

fn holder() -> &'static RwLock<Holder> {
    HOLDER.get_or_init(|| {
        RwLock::new(Holder {
            tokens: ThemeTokens::default(),
            raw: String::new(),
        })
    })
}

/// Returns a snapshot of the active `ThemeTokens`.
pub fn get() -> ThemeTokens {
    holder()
        .read()
        .map(|h| h.tokens.clone())
        .unwrap_or_default()
}

/// Monotonically incremented whenever `theme.json` changes on disk.
/// Used by `TextCache` to invalidate DirectWrite formats cheaply.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// Loads or reloads `<dir>\theme.json`. Returns `true` if the effective tokens changed.
/// If the file is missing, reverts to defaults cleanly. If JSON is invalid, keeps the
/// previous tokens and logs the error without panicking.
pub fn reload_from_dir(dir: &Path) -> bool {
    let path = dir.join(THEME_FILE);
    let raw = std::fs::read_to_string(&path).unwrap_or_default();

    let unchanged = holder()
        .read()
        .map(|h| h.raw == raw)
        .unwrap_or(false);
    if unchanged {
        return false;
    }

    let parsed = match ThemeTokens::parse(&raw) {
        Ok(t) => t,
        Err(e) => {
            log::debug(&format!("theme.json ignored: {e}"));
            if let Ok(mut h) = holder().write() {
                h.raw = raw;
            }
            return false;
        }
    };

    if let Ok(mut h) = holder().write() {
        h.tokens = parsed;
        h.raw = raw;
        GENERATION.fetch_add(1, Ordering::Relaxed);
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_theme_json_uses_defaults() {
        let t = ThemeTokens::parse("").expect("empty parses");
        assert_eq!(t.effective_font_family(), "Segoe UI Variable Text");
        assert!((t.effective_font_scale() - 1.0).abs() < f32::EPSILON);
        assert_eq!(t.effective_weight_bias(), 0);
        assert!((t.effective_glow_intensity() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn parses_partial_tokens_and_clamps_ranges() {
        let json = r##"{
            "font_family": "Jost",
            "font_scale": 9.0,
            "font_weight_bias": 500,
            "glass_opacity": 0.72,
            "accent": "#E2C6BC",
            "glow_intensity": 1.4,
            "glow_radius_scale": 10.0
        }"##;
        let t = ThemeTokens::parse(json).expect("valid json");
        assert_eq!(t.effective_font_family(), "Jost");
        assert!((t.effective_font_scale() - 1.6).abs() < f32::EPSILON);
        assert_eq!(t.effective_weight_bias(), 300);
        assert!((t.effective_glow_intensity() - 1.4).abs() < f32::EPSILON);
        assert!((t.effective_glow_radius_scale() - 2.5).abs() < f32::EPSILON);
        let applied = t.apply_to_theme(&Theme::default());
        assert_eq!(applied.accent, Rgba(0xE2, 0xC6, 0xBC, 0xFF));
        assert_eq!(applied.tint.3, 184);
    }

    #[test]
    fn invalid_json_returns_error() {
        assert!(ThemeTokens::parse("{not valid").is_err());
    }
}
