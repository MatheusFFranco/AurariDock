//! Visual Style engine (`Obsidian`, `Minimalist Zen`, `Frosted Spatial Glass`, `Neo-Brutalist Hardware`).
//!
//! Styles are orthogonal to colour palettes (`Theme`): selecting a style in Settings
//! or Design Lab applies its signature palette alongside geometry, borders, sheen,
//! corner halos, active contrast polarity, and embedded typography — and users can
//! still swap palettes freely afterward without losing the style.

use std::sync::atomic::{AtomicU8, Ordering};

use serde::Deserialize;

use super::Rgba;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VisualStyle {
    #[default]
    Obsidian,
    Zen,
    Spatial,
    Hardware,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderStyle {
    /// Clean subtle 1px solid hairline.
    Hairline(Rgba),
    /// Crisp high-contrast 1px outer hardware border.
    Crisp(Rgba),
    /// Vertical 3-stop rim-light gradient (top bright -> mid subtle -> bottom dim).
    RimGradient { top: Rgba, mid: Rgba, bottom: Rgba },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StyleSpec {
    pub style: VisualStyle,
    pub island_radius: f32,
    pub dock_radius: f32,
    pub popup_radius: f32,
    pub card_radius: f32,
    pub control_radius: f32,
    pub pill_radius: f32,
    pub border: BorderStyle,
    pub well_bg: Rgba,
    pub inner_border: Rgba,
    pub sheen_alpha: u8,
    pub corner_halos: bool,
    pub gradient_bars: bool,
    pub solid_active: bool,
    pub uppercase_labels: bool,
    pub accent_secondary: Option<Rgba>,
    pub ui_font: &'static str,
    pub mono_font: &'static str,
    /// Adaptive glass opacity override (`None` = use theme tint alpha).
    pub adaptive_opacity: Option<u8>,
}

impl VisualStyle {
    pub const ALL: [VisualStyle; 4] = [
        VisualStyle::Obsidian,
        VisualStyle::Zen,
        VisualStyle::Spatial,
        VisualStyle::Hardware,
    ];

    pub fn code(self) -> &'static str {
        match self {
            VisualStyle::Obsidian => "obsidian",
            VisualStyle::Zen => "zen",
            VisualStyle::Spatial => "spatial",
            VisualStyle::Hardware => "hardware",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim().to_ascii_lowercase().as_str() {
            "obsidian" => Some(VisualStyle::Obsidian),
            "zen" => Some(VisualStyle::Zen),
            "spatial" => Some(VisualStyle::Spatial),
            "hardware" => Some(VisualStyle::Hardware),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            VisualStyle::Obsidian => "Obsidian",
            VisualStyle::Zen => "Zen",
            VisualStyle::Spatial => "Spatial",
            VisualStyle::Hardware => "Hardware",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            VisualStyle::Obsidian => "Rose & Halos",
            VisualStyle::Zen => "Flat & Hairline",
            VisualStyle::Spatial => "Frosted Rim",
            VisualStyle::Hardware => "Brutalist Orange",
        }
    }

    /// Signature built-in theme name applied when selecting this style.
    pub fn signature_theme(self) -> &'static str {
        match self {
            VisualStyle::Obsidian => "aurari",
            VisualStyle::Zen => "zen",
            VisualStyle::Spatial => "spatial",
            VisualStyle::Hardware => "hardware",
        }
    }

    pub fn spec(self, windows_light: bool) -> StyleSpec {
        match self {
            VisualStyle::Obsidian => StyleSpec {
                style: self,
                island_radius: 22.0,
                dock_radius: 24.0,
                popup_radius: 16.0,
                card_radius: 14.0,
                control_radius: 9.0,
                pill_radius: 999.0,
                border: BorderStyle::Hairline(Rgba(0xFF, 0xFF, 0xFF, 0x1A)),
                well_bg: Rgba(0x10, 0x13, 0x1B, 0xCC),
                inner_border: Rgba(0xFF, 0xFF, 0xFF, 0x16),
                sheen_alpha: 0x14,
                corner_halos: true,
                gradient_bars: true,
                solid_active: false,
                uppercase_labels: false,
                accent_secondary: Some(Rgba(0xA8, 0x55, 0xF7, 0xFF)),
                ui_font: "Segoe UI Variable Text",
                mono_font: "Consolas",
                adaptive_opacity: None,
            },
            VisualStyle::Zen => StyleSpec {
                style: self,
                island_radius: 16.0,
                dock_radius: 999.0,
                popup_radius: 14.0,
                card_radius: 10.0,
                control_radius: 7.0,
                pill_radius: 999.0,
                border: BorderStyle::Hairline(Rgba(0x23, 0x25, 0x2C, 0xFF)),
                well_bg: Rgba(0x0C, 0x0D, 0x11, 0xE8),
                inner_border: Rgba(0x23, 0x25, 0x2C, 0xFF),
                sheen_alpha: 0x00,
                corner_halos: false,
                gradient_bars: false,
                solid_active: false,
                uppercase_labels: false,
                accent_secondary: None,
                ui_font: "Inter",
                mono_font: "Cascadia Mono",
                adaptive_opacity: None,
            },
            VisualStyle::Spatial => StyleSpec {
                style: self,
                island_radius: 26.0,
                dock_radius: 999.0,
                popup_radius: 999.0,
                card_radius: 14.0,
                control_radius: 999.0,
                pill_radius: 999.0,
                border: BorderStyle::RimGradient {
                    top: Rgba(0xFF, 0xFF, 0xFF, 0x62),
                    mid: Rgba(0xFF, 0xFF, 0xFF, 0x20),
                    bottom: Rgba(0xFF, 0xFF, 0xFF, 0x10),
                },
                well_bg: Rgba(0xFF, 0xFF, 0xFF, 0x12),
                inner_border: Rgba(0xFF, 0xFF, 0xFF, 0x22),
                sheen_alpha: 0x22,
                corner_halos: false,
                gradient_bars: true,
                solid_active: false,
                uppercase_labels: false,
                accent_secondary: Some(Rgba(0xFF, 0xFF, 0xFF, 0xFF)),
                ui_font: "Inter",
                mono_font: "Space Mono",
                // Adaptive frosted glass: 46% on dark Windows mode, ~68% on light Windows mode.
                adaptive_opacity: Some(if windows_light { 0xAD } else { 0x76 }),
            },
            VisualStyle::Hardware => StyleSpec {
                style: self,
                island_radius: 10.0,
                dock_radius: 999.0,
                popup_radius: 8.0,
                card_radius: 4.0,
                control_radius: 4.0,
                pill_radius: 4.0,
                border: BorderStyle::Crisp(Rgba(0xA2, 0xA5, 0xAD, 0xFF)),
                well_bg: Rgba(0x11, 0x13, 0x17, 0xF2),
                inner_border: Rgba(0x2C, 0x2F, 0x38, 0xFF),
                sheen_alpha: 0x00,
                corner_halos: false,
                gradient_bars: false,
                solid_active: true,
                uppercase_labels: true,
                accent_secondary: None,
                ui_font: "Space Grotesk",
                mono_font: "Space Mono",
                adaptive_opacity: None,
            },
        }
    }

    fn to_u8(self) -> u8 {
        match self {
            VisualStyle::Obsidian => 0,
            VisualStyle::Zen => 1,
            VisualStyle::Spatial => 2,
            VisualStyle::Hardware => 3,
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => VisualStyle::Zen,
            2 => VisualStyle::Spatial,
            3 => VisualStyle::Hardware,
            _ => VisualStyle::Obsidian,
        }
    }
}

static ACTIVE_STYLE: AtomicU8 = AtomicU8::new(0);
/// 0 = unknown/dark, 1 = dark, 2 = light.
static WIN_LIGHT_CACHE: AtomicU8 = AtomicU8::new(0);

pub fn current() -> VisualStyle {
    VisualStyle::from_u8(ACTIVE_STYLE.load(Ordering::Relaxed))
}

pub fn set_current(s: VisualStyle) {
    let prev = ACTIVE_STYLE.swap(s.to_u8(), Ordering::Relaxed);
    if prev != s.to_u8() {
        super::tokens::bump_generation();
    }
}

pub fn current_spec() -> StyleSpec {
    current().spec(windows_is_light_mode())
}

/// Reads cached Windows `AppsUseLightTheme` (0% CPU; call `refresh_windows_light_mode` on config/theme change).
pub fn windows_is_light_mode() -> bool {
    let cached = WIN_LIGHT_CACHE.load(Ordering::Relaxed);
    if cached == 0 {
        refresh_windows_light_mode()
    } else {
        cached == 2
    }
}

/// Refreshes cached `AppsUseLightTheme` from `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`.
pub fn refresh_windows_light_mode() -> bool {
    let light = read_apps_use_light_theme();
    WIN_LIGHT_CACHE.store(if light { 2 } else { 1 }, Ordering::Relaxed);
    light
}

fn read_apps_use_light_theme() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;
    let mut val = 0u32;
    let mut len = size_of::<u32>() as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut val).cast()),
            Some(&mut len),
        )
    };
    ok.is_ok() && val != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spatial_opacity_adapts_to_windows_theme() {
        let dark = VisualStyle::Spatial.spec(false);
        let light = VisualStyle::Spatial.spec(true);
        assert_eq!(dark.adaptive_opacity, Some(0x76)); // ~46%
        assert_eq!(light.adaptive_opacity, Some(0xAD)); // ~68%
        assert!(light.adaptive_opacity > dark.adaptive_opacity);
    }

    #[test]
    fn style_code_roundtrip() {
        for s in VisualStyle::ALL {
            assert_eq!(VisualStyle::from_code(s.code()), Some(s));
        }
        assert_eq!(VisualStyle::from_code("unknown"), None);
    }

    #[test]
    fn hardware_uses_solid_active_and_crisp_border() {
        let spec = VisualStyle::Hardware.spec(false);
        assert!(spec.solid_active);
        assert!(spec.uppercase_labels);
        assert!(matches!(spec.border, BorderStyle::Crisp(_)));
        assert_eq!(spec.control_radius, 4.0);
    }
}
