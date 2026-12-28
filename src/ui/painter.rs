//! Painter: a small drawing toolkit over Direct2D + DirectWrite.
//!
//! All coordinates are DIPs relative to the island content's top-left corner;
//! they are scaled to the monitor's DPI so text stays crisp.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::UI::Composition::CompositionDrawingSurface;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
    D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
    D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_CAP_STYLE_ROUND,
    D2D1_DASH_STYLE_DASH, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_EXTEND_MODE_WRAP, D2D1_GAMMA_2_2,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LINE_JOIN_ROUND,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
    D2D1_TEXT_ANTIALIAS_MODE_DEFAULT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1Bitmap1, ID2D1DeviceContext,
    ID2D1DeviceContext5, ID2D1LinearGradientBrush, ID2D1PathGeometry, ID2D1RenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, ID2D1SvgDocument,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_READING_DIRECTION_RIGHT_TO_LEFT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_RANGE, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, IDWriteFactory,
    IDWriteTextFormat, IDWriteTextLayout,
};
use windows::Win32::System::WinRT::Composition::ICompositionDrawingSurfaceInterop;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{HSTRING, Interface, Result};

use crate::config::{Rgba, Theme};
use crate::i18n::Lang;
use crate::layout::RectF;
use crate::ui::hover::Shape;

/// Drawings are this many units wide and high.
const SVG_SIDE: f32 = 24.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub weight: u16,
    pub color: Rgba,
    pub align: Align,
    /// Single line with "…" when too long; otherwise wraps.
    pub ellipsis: bool,
    /// Monospaced digits (times, counters).
    pub mono: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self { size: 13.0, weight: 400, color: Rgba(0xFF, 0xFF, 0xFF, 0xFF), align: Align::Left, ellipsis: true, mono: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RichSpan {
    pub start_utf16: u32,
    pub len_utf16: u32,
    pub bold: bool,
    pub italic: bool,
    pub size: Option<f32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
enum Family {
    Text,
    Icon,
    Mono,
}

/// Text formats and device-independent stroke styles cached across frames.
/// Invalidated when `theme.json` tokens or `VisualStyle` change.
#[derive(Default)]
pub struct TextCache {
    formats: RefCell<HashMap<(u32, u16, Family, Align, bool, Lang, bool), IDWriteTextFormat>>,
    generation: Cell<u64>,
    fonts: RefCell<Option<Option<crate::ui::fonts::EmbeddedFonts>>>,
    stroke_round: RefCell<Option<ID2D1StrokeStyle>>,
    stroke_dashed: RefCell<Option<ID2D1StrokeStyle>>,
}

/// Encodes `s` into UTF-16 on the stack when short (`<= 64` bytes), falling back to a `Vec`.
fn with_utf16<R>(s: &str, f: impl FnOnce(&[u16]) -> R) -> R {
    if s.len() <= 64 {
        let mut buf = [0u16; 64];
        let mut n = 0;
        for u in s.encode_utf16() {
            buf[n] = u;
            n += 1;
        }
        f(&buf[..n])
    } else {
        let wide: Vec<u16> = s.encode_utf16().collect();
        f(&wide)
    }
}

fn d2d_color(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.0 as f32 / 255.0, g: c.1 as f32 / 255.0, b: c.2 as f32 / 255.0, a: c.3 as f32 / 255.0 }
}

fn d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h }
}

pub struct Painter<'a> {
    pub ctx: ID2D1DeviceContext,
    pub theme: &'a Theme,
    dwrite: &'a IDWriteFactory,
    cache: &'a TextCache,
    brush: ID2D1SolidColorBrush,
    /// Per-frame snapshot of `theme.json` tokens (zero `RwLock` contention per draw call).
    tokens: crate::config::tokens::ThemeTokens,
    /// Per-frame snapshot of active `StyleSpec`.
    spec: crate::config::StyleSpec,
    /// The filled shapes drawn so far, for the light under the pointer; `None`
    /// where nobody asks for them.
    shapes: Option<Vec<Shape>>,
}

/// Sets `ctx` up for DIPs at `scale`. The surface may be an atlas: `offset`
/// (pixels) is where ours starts, another place each time. The scale is in the
/// transform, not the DPI: there Direct2D rounds text to whole DIPs of the
/// atlas, and it would shake from one frame to the next.
fn place(ctx: &ID2D1DeviceContext, scale: f32, offset: POINT) {
    unsafe {
        ctx.SetDpi(96.0, 96.0);
        ctx.SetTransform(&Matrix3x2 { m11: scale, m12: 0.0, m21: 0.0, m22: scale, m31: offset.x as f32, m32: offset.y as f32 });
    }
}

/// Begins drawing on a composition surface, runs `f`, ends drawing.
/// The surface is cleared to transparent first, and `EndDraw` is always called
/// even if brush creation fails.
pub fn draw_on<F: FnOnce(&mut Painter)>(
    surface: &CompositionDrawingSurface,
    dwrite: &IDWriteFactory,
    cache: &TextCache,
    theme: &Theme,
    scale: f32,
    f: F,
) -> Result<()> {
    unsafe {
        let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        let mut offset = POINT::default();
        let ctx: ID2D1DeviceContext = interop.BeginDraw(None, &mut offset)?;
        place(&ctx, scale, offset);
        ctx.Clear(Some(&D2D1_COLOR_F::default()));
        let brush_res = ctx.CreateSolidColorBrush(&d2d_color(theme.text), None);
        if let Ok(brush) = &brush_res {
            let mut p = Painter {
                ctx,
                theme,
                dwrite,
                cache,
                brush: brush.clone(),
                tokens: crate::config::tokens::get(),
                spec: crate::config::style::current_spec(),
                shapes: None,
            };
            f(&mut p);
        }
        let end_res = interop.EndDraw();
        brush_res?;
        end_res
    }
}

/// Runs `f` with a `Painter` bound directly to an existing `ID2D1DeviceContext`
/// (used by the offscreen WIC exporter behind `--features design_lab`).
#[cfg(feature = "design_lab")]
pub fn draw_on_ctx<F: FnOnce(&mut Painter)>(
    ctx: ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
    cache: &TextCache,
    theme: &Theme,
    f: F,
) -> Result<()> {
    unsafe {
        let brush = ctx.CreateSolidColorBrush(&d2d_color(theme.text), None)?;
        let mut p = Painter {
            ctx,
            theme,
            dwrite,
            cache,
            brush,
            tokens: crate::config::tokens::get(),
            spec: crate::config::style::current_spec(),
            shapes: None,
        };
        f(&mut p);
        Ok(())
    }
}

impl Painter<'_> {
    /// From here on, keeps the shapes that are drawn (see `take_shapes`).
    pub fn keep_shapes(&mut self) {
        self.shapes = Some(Vec::new());
    }

    /// The shapes drawn since `keep_shapes`.
    pub fn take_shapes(&mut self) -> Vec<Shape> {
        self.shapes.take().unwrap_or_default()
    }

    /// Says where the light under the pointer goes for something that is not
    /// drawn as a filled shape of its own. Draws nothing.
    pub fn light_as(&mut self, rect: RectF, radius: f32) {
        self.note(Shape { rect, radius, meant: true });
    }

    fn note(&mut self, s: Shape) {
        if let Some(list) = &mut self.shapes {
            list.push(s);
        }
    }

    fn set(&self, c: Rgba) {
        unsafe { self.brush.SetColor(&d2d_color(c)) }
    }

    /// `rtl` lays the text out right to left (Hebrew); `align` still means
    /// the same side of `r`, so layouts made for English stay as they are.
    fn format(&self, size: f32, weight: u16, fam: Family, align: Align, single: bool, rtl: bool) -> Option<IDWriteTextFormat> {
        let token_gen = crate::config::tokens::generation();
        if self.cache.generation.get() != token_gen {
            self.cache.formats.borrow_mut().clear();
            self.cache.generation.set(token_gen);
        }
        let lang = crate::i18n::current();
        let tokens = &self.tokens;
        let spec = &self.spec;
        let eff_size = if fam == Family::Text { (size * tokens.effective_font_scale()).max(6.0) } else { size };
        let eff_weight = if fam == Family::Text {
            (weight as i32 + tokens.effective_weight_bias()).clamp(100, 900) as u16
        } else {
            weight
        };
        let key = ((eff_size * 10.0) as u32, eff_weight, fam, align, single, lang, rtl);
        if let Some(f) = self.cache.formats.borrow().get(&key) {
            return Some(f.clone());
        }
        // Lazy-load embedded SIL OFL font collection once per TextCache.
        if self.cache.fonts.borrow().is_none() {
            let loaded = crate::ui::fonts::EmbeddedFonts::load(self.dwrite);
            *self.cache.fonts.borrow_mut() = Some(loaded);
        }
        let fonts_ref = self.cache.fonts.borrow();
        let embedded = fonts_ref.as_ref().and_then(|o| o.as_ref());

        let wanted_text = tokens
            .font_family
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(spec.ui_font);
        let (family_str, use_col) = match fam {
            Family::Text => {
                if let Some(emb) = embedded
                    && emb.has_family(wanted_text)
                {
                    (wanted_text, Some(&emb.collection))
                } else {
                    (wanted_text, None)
                }
            }
            Family::Icon => ("Segoe Fluent Icons", None),
            Family::Mono => {
                if let Some(emb) = embedded
                    && emb.has_family(spec.mono_font)
                {
                    (spec.mono_font, Some(&emb.collection))
                } else if spec.mono_font == "Cascadia Mono" {
                    ("Cascadia Mono", None)
                } else {
                    ("Consolas", None)
                }
            }
        };
        let family_h = HSTRING::from(family_str);
        unsafe {
            let f = self
                .dwrite
                .CreateTextFormat(
                    windows::core::PCWSTR(family_h.as_ptr()),
                    use_col,
                    DWRITE_FONT_WEIGHT(eff_weight as i32),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    eff_size,
                    &HSTRING::from(lang.locale()),
                )
                .ok()?;
            // Leading is the right side when the text runs right to left.
            if rtl {
                let _ = f.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
            }
            let _ = f.SetTextAlignment(match (align, rtl) {
                (Align::Left, false) | (Align::Right, true) => DWRITE_TEXT_ALIGNMENT_LEADING,
                (Align::Center, _) => DWRITE_TEXT_ALIGNMENT_CENTER,
                (Align::Right, false) | (Align::Left, true) => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            if single {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                if let Ok(sign) = self.dwrite.CreateEllipsisTrimmingSign(&f) {
                    let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                    let _ = f.SetTrimming(&trim, &sign);
                }
            } else {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            }
            self.cache.formats.borrow_mut().insert(key, f.clone());
            Some(f)
        }
    }

    pub fn round_rect(&mut self, r: RectF, radius: f32, c: Rgba) {
        self.note(Shape { rect: r, radius, meant: false });
        self.set(c);
        let rr = D2D1_ROUNDED_RECT { rect: d2d_rect(r), radiusX: radius, radiusY: radius };
        unsafe { self.ctx.FillRoundedRectangle(&rr, &self.brush) }
    }

    /// The outline of a rounded rectangle, `width` thick, just inside `r`.
    pub fn round_rect_stroke(&mut self, r: RectF, radius: f32, width: f32, c: Rgba) {
        self.set(c);
        let half = width / 2.0;
        let rr = D2D1_ROUNDED_RECT { rect: d2d_rect(r.inset(half)), radiusX: (radius - half).max(0.0), radiusY: (radius - half).max(0.0) };
        unsafe { self.ctx.DrawRoundedRectangle(&rr, &self.brush, width, None) }
    }

    /// A rounded rectangle lit from above: `c` at `alpha` at the top fading
    /// to clear at the bottom, as light on glass.
    pub fn sheen(&mut self, r: RectF, radius: f32, c: Rgba, alpha: u8) {
        let eff_alpha = ((alpha as f32) * self.tokens.effective_sheen_scale()).round().clamp(0.0, 255.0) as u8;
        if eff_alpha == 0 {
            return;
        }
        let Some(brush) = self.gradient(c, eff_alpha, Vector2 { x: r.x, y: r.y }, Vector2 { x: r.x, y: r.y + r.h }) else { return };
        let rr = D2D1_ROUNDED_RECT { rect: d2d_rect(r), radiusX: radius, radiusY: radius };
        unsafe { self.ctx.FillRoundedRectangle(&rr, &brush) }
    }

    /// Clips drawing to `r` until `pop_clip`.
    pub fn push_clip(&mut self, r: RectF) {
        unsafe { self.ctx.PushAxisAlignedClip(&d2d_rect(r), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) }
    }

    pub fn pop_clip(&mut self) {
        unsafe { self.ctx.PopAxisAlignedClip() }
    }

    /// Applies `local` BEFORE the current Direct2D transform (preserving monitor DPI
    /// and Windows.UI.Composition atlas offset). Restore with `pop_transform(prev)`.
    pub fn push_transform(&mut self, local: Matrix3x2) -> Matrix3x2 {
        unsafe {
            let mut prev = Matrix3x2::default();
            self.ctx.GetTransform(&mut prev);
            let combined = mul_matrix(local, prev);
            self.ctx.SetTransform(&combined);
            prev
        }
    }

    pub fn pop_transform(&mut self, prev: Matrix3x2) {
        unsafe { self.ctx.SetTransform(&prev) }
    }

    /// Uses grayscale text antialiasing for smooth zooming / acrylic surfaces.
    pub fn set_text_aa_grayscale(&mut self, grayscale: bool) {
        unsafe {
            self.ctx.SetTextAntialiasMode(if grayscale { D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE } else { D2D1_TEXT_ANTIALIAS_MODE_DEFAULT });
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, radius: f32, c: Rgba) {
        self.note(Shape { rect: RectF { x: cx - radius, y: cy - radius, w: 2.0 * radius, h: 2.0 * radius }, radius, meant: false });
        self.set(c);
        let e = D2D1_ELLIPSE { point: Vector2 { x: cx, y: cy }, radiusX: radius, radiusY: radius };
        unsafe { self.ctx.FillEllipse(&e, &self.brush) }
    }

    pub fn text(&mut self, s: &str, r: RectF, st: &TextStyle) {
        let fam = if st.mono { Family::Mono } else { Family::Text };
        self.draw_string(s, r, st.size, st.weight, fam, st.align, st.ellipsis, st.color);
    }

    /// The width `s` takes in style `st` (DIPs), on one line.
    pub fn text_width(&self, s: &str, st: &TextStyle) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        let fam = if st.mono { Family::Mono } else { Family::Text };
        let Some(f) = self.format(st.size, st.weight, fam, Align::Left, true, false) else { return 0.0 };
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let Ok(layout) = self.dwrite.CreateTextLayout(&wide, &f, f32::MAX, st.size * 2.0) else { return 0.0 };
            let mut m = windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
            match layout.GetMetrics(&mut m) {
                Ok(()) => m.widthIncludingTrailingWhitespace,
                Err(_) => 0.0,
            }
        }
    }

    /// Text of several lines, `w` wide, from the top down.
    pub fn lines(&self, s: &str, w: f32, st: &TextStyle) -> Option<IDWriteTextLayout> {
        let f = self.format(st.size, st.weight, Family::Text, Align::Left, false, right_to_left(s))?;
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let layout = self.dwrite.CreateTextLayout(&wide, &f, w, 0.0).ok()?;
            layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR).ok()?;
            Some(layout)
        }
    }

    /// Multi-line text layout with DirectWrite bold, italic, and font-size spans.
    pub fn rich_lines(&self, plain: &str, w: f32, st: &TextStyle, spans: &[RichSpan]) -> Option<IDWriteTextLayout> {
        let layout = self.lines(plain, w, st)?;
        unsafe {
            for sp in spans {
                if sp.len_utf16 == 0 {
                    continue;
                }
                let range = DWRITE_TEXT_RANGE { startPosition: sp.start_utf16, length: sp.len_utf16 };
                if sp.bold {
                    let _ = layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range);
                }
                if sp.italic {
                    let _ = layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range);
                }
                if let Some(sz) = sp.size {
                    let _ = layout.SetFontSize(sz, range);
                }
            }
        }
        Some(layout)
    }

    pub fn draw_lines(&mut self, lines: &IDWriteTextLayout, x: f32, y: f32, c: Rgba) {
        self.set(c);
        unsafe { self.ctx.DrawTextLayout(Vector2 { x, y }, lines, &self.brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) }
    }

    /// A Segoe Fluent Icons glyph centred in `r`.
    pub fn icon(&mut self, glyph: char, r: RectF, size: f32, c: Rgba) {
        let mut buf = [0u8; 4];
        self.draw_string(glyph.encode_utf8(&mut buf), r, size, 400, Family::Icon, Align::Center, true, c);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_string(&mut self, s: &str, r: RectF, size: f32, weight: u16, fam: Family, align: Align, single: bool, c: Rgba) {
        let rtl = fam == Family::Text && right_to_left(s);
        let Some(f) = self.format(size, weight, fam, align, single, rtl) else { return };
        self.set(c);
        with_utf16(s, |wide| unsafe {
            self.ctx.DrawText(wide, &f, &d2d_rect(r), &self.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        });
    }

    /// Draws an icon bitmap at its own pixel size, centred in `r` and on
    /// whole device pixels, so its pixels land 1:1 (fetch it at the size
    /// it will show; see `icons::native_icon_px`).
    pub fn crisp_image(&mut self, bmp: &ID2D1Bitmap1, r: RectF) {
        unsafe {
            let mut t = Matrix3x2::default();
            self.ctx.GetTransform(&mut t);
            let px = bmp.GetPixelSize();
            let r = r.centred_pixels(px.width, px.height, t.m11);
            let _ = self.ctx.DrawBitmap(bmp, Some(&d2d_rect(r)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
        }
    }

    /// Draws a bitmap scaled to exactly `r`.
    pub fn scaled_image(&mut self, bmp: &ID2D1Bitmap1, r: RectF) {
        unsafe {
            let _ = self.ctx.DrawBitmap(bmp, Some(&d2d_rect(r)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
        }
    }

    /// Draws a bitmap scaled to fill `r`, with rounded corners.
    pub fn image(&mut self, bmp: &ID2D1Bitmap1, r: RectF, radius: f32) {
        unsafe {
            let size = bmp.GetSize();
            if size.width <= 0.0 || size.height <= 0.0 {
                return;
            }
            let Ok(brush) = self.ctx.CreateBitmapBrush(bmp, None, None) else { return };
            // Cover: scale evenly to fill `r`, centred, cropping the overflow.
            let s = (r.w / size.width).max(r.h / size.height);
            let (dx, dy) = ((r.w - size.width * s) / 2.0, (r.h - size.height * s) / 2.0);
            brush.SetTransform(&(Matrix3x2 { m11: s, m12: 0.0, m21: 0.0, m22: s, m31: r.x + dx, m32: r.y + dy }));
            let rr = D2D1_ROUNDED_RECT { rect: d2d_rect(r), radiusX: radius, radiusY: radius };
            self.ctx.FillRoundedRectangle(&rr, &brush);
        }
    }

    /// A path through `pts`: filled and closed, or stroked open with round
    /// caps and joins.
    fn geometry(&self, pts: &[Vector2], fill: bool) -> Option<ID2D1PathGeometry> {
        if pts.len() < 2 {
            return None;
        }
        unsafe {
            let geo = self.ctx.GetFactory().ok()?.CreatePathGeometry().ok()?;
            let sink = geo.Open().ok()?;
            let begin = if fill { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW };
            sink.BeginFigure(pts[0], begin);
            sink.AddLines(&pts[1..]);
            sink.EndFigure(if fill { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
            sink.Close().ok()?;
            Some(geo)
        }
    }

    fn stroke_round(&self) -> Option<ID2D1StrokeStyle> {
        if let Some(s) = self.cache.stroke_round.borrow().as_ref() {
            return Some(s.clone());
        }
        let props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            ..Default::default()
        };
        let created = unsafe { self.ctx.GetFactory().ok()?.CreateStrokeStyle(&props, None).ok()? };
        *self.cache.stroke_round.borrow_mut() = Some(created.clone());
        Some(created)
    }

    fn stroke_dashed(&self) -> Option<ID2D1StrokeStyle> {
        if let Some(s) = self.cache.stroke_dashed.borrow().as_ref() {
            return Some(s.clone());
        }
        let props = D2D1_STROKE_STYLE_PROPERTIES {
            dashStyle: D2D1_DASH_STYLE_DASH,
            ..Default::default()
        };
        let created = unsafe { self.ctx.GetFactory().ok()?.CreateStrokeStyle(&props, None).ok()? };
        *self.cache.stroke_dashed.borrow_mut() = Some(created.clone());
        Some(created)
    }

    /// Direct single line segment using `DrawLine` + cached round-cap stroke style (zero `PathGeometry`).
    pub fn line(&mut self, a: (f32, f32), b: (f32, f32), width: f32, c: Rgba) {
        self.set(c);
        let style = self.stroke_round();
        unsafe {
            self.ctx.DrawLine(Vector2 { x: a.0, y: a.1 }, Vector2 { x: b.0, y: b.1 }, &self.brush, width, style.as_ref());
        }
    }

    /// Infinite tiled dot grid rendered in a single GPU `FillRectangle` call via a wrap bitmap brush.
    pub fn dot_grid(&mut self, world_rect: RectF, step: f32, radius: f32, c: Rgba) {
        const TILE: usize = 32;
        if step <= 1.0 || c.3 == 0 {
            return;
        }
        let r_px = (radius / step * TILE as f32).clamp(0.6, 8.0);
        let center = (TILE as f32 - 1.0) * 0.5;
        let mut buf = [0u8; TILE * TILE * 4];
        for py in 0..TILE {
            let dy = py as f32 - center;
            for px in 0..TILE {
                let dx = px as f32 - center;
                let dist = (dx * dx + dy * dy).sqrt();
                let cov = ((r_px + 0.5) - dist).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let a = (c.3 as f32 * cov).round().clamp(0.0, 255.0) as u8;
                let mul = |ch: u8| ((ch as f32 * a as f32) / 255.0).round() as u8;
                let i = (py * TILE + px) * 4;
                buf[i] = mul(c.2);
                buf[i + 1] = mul(c.1);
                buf[i + 2] = mul(c.0);
                buf[i + 3] = a;
            }
        }
        let bmp_props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };
        let brush_props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
            extendModeX: D2D1_EXTEND_MODE_WRAP,
            extendModeY: D2D1_EXTEND_MODE_WRAP,
            interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
        };
        unsafe {
            let Ok(bmp) = self.ctx.CreateBitmap(D2D_SIZE_U { width: TILE as u32, height: TILE as u32 }, Some(buf.as_ptr().cast()), (TILE * 4) as u32, &bmp_props) else {
                return;
            };
            let Ok(brush) = self.ctx.CreateBitmapBrush(&bmp, Some(&brush_props), None) else {
                return;
            };
            let k = step / TILE as f32;
            brush.SetTransform(&Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: -step * 0.5, m32: -step * 0.5 });
            self.ctx.FillRectangle(&d2d_rect(world_rect), &brush);
        }
    }

    fn path(&mut self, pts: &[Vector2], fill: bool, width: f32, c: Rgba) {
        let Some(geo) = self.geometry(pts, fill) else { return };
        self.set(c);
        unsafe {
            if fill {
                self.ctx.FillGeometry(&geo, &self.brush, None);
                return;
            }
            let style = self.stroke_round();
            self.ctx.DrawGeometry(&geo, &self.brush, width, style.as_ref());
        }
    }

    pub fn fill_polygon(&mut self, pts: &[Vector2], c: Rgba) {
        self.path(pts, true, 0.0, c);
    }

    /// A round-capped line (or polyline).
    pub fn stroke(&mut self, pts: &[Vector2], width: f32, c: Rgba) {
        self.path(pts, false, width, c);
    }

    /// True vector elliptical circular arc (`start_deg` 0 = 12 o'clock, clockwise positive).
    #[allow(clippy::too_many_arguments)]
    pub fn arc(&mut self, cx: f32, cy: f32, radius: f32, start_deg: f32, sweep_deg: f32, width: f32, c: Rgba) {
        if radius <= 0.5 || sweep_deg.abs() < 0.25 {
            return;
        }
        let pt = |deg: f32| {
            let (s, co) = deg.to_radians().sin_cos();
            Vector2 { x: cx + radius * s, y: cy - radius * co }
        };
        self.set(c);
        unsafe {
            let Ok(factory) = self.ctx.GetFactory() else { return };
            let Ok(geo) = factory.CreatePathGeometry() else { return };
            let Ok(sink) = geo.Open() else { return };
            let dir = if sweep_deg >= 0.0 {
                D2D1_SWEEP_DIRECTION_CLOCKWISE
            } else {
                D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
            };
            let start = pt(start_deg);
            sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
            let abs_sweep = sweep_deg.abs();
            if abs_sweep >= 359.5 {
                let half = if sweep_deg >= 0.0 { 180.0 } else { -180.0 };
                let mid = pt(start_deg + half);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: mid,
                    size: D2D_SIZE_F { width: radius, height: radius },
                    rotationAngle: 0.0,
                    sweepDirection: dir,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: start,
                    size: D2D_SIZE_F { width: radius, height: radius },
                    rotationAngle: 0.0,
                    sweepDirection: dir,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            } else {
                let end = pt(start_deg + sweep_deg);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: end,
                    size: D2D_SIZE_F { width: radius, height: radius },
                    rotationAngle: 0.0,
                    sweepDirection: dir,
                    arcSize: if abs_sweep > 180.0 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            if sink.Close().is_err() {
                return;
            }
            let style = self.stroke_round();
            self.ctx.DrawGeometry(&geo, &self.brush, width, style.as_ref());
        }
    }

    /// Smooth cubic Bézier curve (for Canvas connections and Graph edges).
    pub fn bezier(&mut self, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), p3: (f32, f32), width: f32, c: Rgba) {
        self.set(c);
        unsafe {
            let Ok(factory) = self.ctx.GetFactory() else { return };
            let Ok(geo) = factory.CreatePathGeometry() else { return };
            let Ok(sink) = geo.Open() else { return };
            sink.BeginFigure(Vector2 { x: p0.0, y: p0.1 }, D2D1_FIGURE_BEGIN_HOLLOW);
            let seg = D2D1_BEZIER_SEGMENT {
                point1: Vector2 { x: p1.0, y: p1.1 },
                point2: Vector2 { x: p2.0, y: p2.1 },
                point3: Vector2 { x: p3.0, y: p3.1 },
            };
            sink.AddBeziers(&[seg]);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_err() {
                return;
            }
            let style = self.stroke_round();
            self.ctx.DrawGeometry(&geo, &self.brush, width, style.as_ref());
        }
    }

    /// A smooth area chart of values in 0..=1, oldest first. The newest value
    /// sits at the right edge; `capacity` readings span the full width, so a
    /// short history fills only the right-hand part.
    pub fn area_chart(&mut self, values: &[f32], capacity: usize, r: RectF, c: Rgba) {
        self.area_chart_dot(values, capacity, r, c, 2.4);
    }

    /// Compact sparkline variant for narrow dock pills (smaller end dot).
    pub fn compact_sparkline(&mut self, values: &[f32], capacity: usize, r: RectF, c: Rgba) {
        self.area_chart_dot(values, capacity, r, c, 1.4);
    }

    fn area_chart_dot(&mut self, values: &[f32], capacity: usize, r: RectF, c: Rgba, dot_r: f32) {
        const PER_SEG: usize = 4;
        if values.len() < 2 || capacity < 2 {
            return;
        }
        let curve = crate::ui::curves::smooth(values, PER_SEG);
        let step = r.w / ((capacity - 1) * PER_SEG) as f32;
        let right = r.x + r.w;
        let last = curve.len() - 1;
        let pts: Vec<Vector2> = curve
            .iter()
            .enumerate()
            .map(|(i, v)| Vector2 { x: right - (last - i) as f32 * step, y: r.y + r.h - v * r.h })
            .collect();
        let bottom = r.y + r.h;
        let mut area = pts.clone();
        area.push(Vector2 { x: right, y: bottom });
        area.push(Vector2 { x: pts[0].x, y: bottom });
        if let Some(fill) = self.fade_brush(r, c) {
            if let Some(geo) = self.geometry(&area, true) {
                unsafe { self.ctx.FillGeometry(&geo, &fill, None) }
            }
        }
        self.stroke(&pts, 1.5, c);
        let end = pts[last];
        self.circle(end.x, end.y, dot_r, c);
    }

    /// A line whose colour fades from `c` at `from` to clear at `to`.
    pub fn fading_stroke(&mut self, pts: &[Vector2], width: f32, c: Rgba, from: Vector2, to: Vector2) {
        if let (Some(geo), Some(brush)) = (self.geometry(pts, false), self.gradient(c, c.3, from, to)) {
            unsafe { self.ctx.DrawGeometry(&geo, &brush, width, None) }
        }
    }

    /// A vertical gradient from `c` (faint) at the top of `r` to clear.
    fn fade_brush(&self, r: RectF, c: Rgba) -> Option<ID2D1LinearGradientBrush> {
        self.gradient(c, 0x55, Vector2 { x: r.x, y: r.y }, Vector2 { x: r.x, y: r.y + r.h })
    }

    /// `c` at `alpha` by `from`, clear by `to`.
    fn gradient(&self, c: Rgba, alpha: u8, from: Vector2, to: Vector2) -> Option<ID2D1LinearGradientBrush> {
        let stop = |position: f32, a: u8| D2D1_GRADIENT_STOP { position, color: d2d_color(Rgba(c.0, c.1, c.2, a)) };
        // The render-target overload (the device context's has more knobs).
        let rt: &ID2D1RenderTarget = &self.ctx;
        unsafe {
            let stops = rt
                .CreateGradientStopCollection(&[stop(0.0, alpha), stop(1.0, 0x00)], D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .ok()?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: from, endPoint: to };
            self.ctx.CreateLinearGradientBrush(&props, None, &stops).ok()
        }
    }

    /// A soft round glow: `c` at the centre fading to clear at `radius`.
    pub fn glow(&mut self, cx: f32, cy: f32, radius: f32, c: Rgba) {
        let stop = |position: f32, a: u8| D2D1_GRADIENT_STOP { position, color: d2d_color(Rgba(c.0, c.1, c.2, a)) };
        let rt: &ID2D1RenderTarget = &self.ctx;
        unsafe {
            let Ok(stops) = rt.CreateGradientStopCollection(
                &[stop(0.0, c.3), stop(0.55, c.3 / 3), stop(1.0, 0)],
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) else {
                return;
            };
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { x: cx, y: cy },
                gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
                radiusX: radius,
                radiusY: radius,
            };
            if let Ok(b) = self.ctx.CreateRadialGradientBrush(&props, None, &stops) {
                let e = D2D1_ELLIPSE { point: Vector2 { x: cx, y: cy }, radiusX: radius, radiusY: radius };
                self.ctx.FillEllipse(&e, &b);
            }
        }
    }

    /// Runs `f` with a scoped `Painter` bound to a different `Theme` (e.g. so
    /// Design Lab artboards reflect the live edited theme while Inspector chrome stays legible).
    #[cfg(feature = "design_lab")]
    pub fn with_theme(&self, theme: &Theme, f: impl FnOnce(&mut Painter)) {
        let mut sub = Painter {
            ctx: self.ctx.clone(),
            theme,
            dwrite: self.dwrite,
            cache: self.cache,
            brush: self.brush.clone(),
            tokens: self.tokens.clone(),
            spec: self.spec,
            shapes: None,
        };
        f(&mut sub);
    }

    /// Uploads premultiplied BGRA pixels directly onto this `Painter`'s own
    /// `ID2D1DeviceContext` so bitmaps work on both live GPU and offscreen WIC targets.
    #[cfg(feature = "design_lab")]
    pub fn upload_bitmap(&self, w: u32, h: u32, pbgra: &[u8]) -> Option<ID2D1Bitmap1> {
        use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U};
        use windows::Win32::Graphics::Direct2D::{D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1};
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
        if w == 0 || h == 0 || pbgra.len() < (w * h * 4) as usize {
            return None;
        }
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };
        unsafe {
            self.ctx
                .CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(pbgra.as_ptr().cast()), w * 4, &props)
                .ok()
        }
    }

    /// Rounded-rect radial glow clipped strictly to the pill's rounded corners (zero bleed).
    pub fn pill_glow(&mut self, pill: RectF, radius: f32, c: Rgba) {
        let tokens = &self.tokens;
        let eff_alpha = ((c.3 as f32) * tokens.effective_glow_intensity()).round().clamp(0.0, 255.0) as u8;
        if eff_alpha == 0 {
            return;
        }
        let cx = pill.x + pill.w * 0.28;
        let cy = pill.y + pill.h * 0.5;
        let rad = pill.w.max(pill.h) * 0.68 * tokens.effective_glow_radius_scale();
        let stop = |position: f32, a: u8| D2D1_GRADIENT_STOP { position, color: d2d_color(Rgba(c.0, c.1, c.2, a)) };
        let rt: &ID2D1RenderTarget = &self.ctx;
        unsafe {
            let Ok(stops) = rt.CreateGradientStopCollection(
                &[stop(0.0, eff_alpha), stop(0.55, eff_alpha / 3), stop(1.0, 0)],
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) else {
                return;
            };
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { x: cx, y: cy },
                gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
                radiusX: rad,
                radiusY: rad,
            };
            if let Ok(b) = self.ctx.CreateRadialGradientBrush(&props, None, &stops) {
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: pill.x, top: pill.y, right: pill.x + pill.w, bottom: pill.y + pill.h },
                    radiusX: radius,
                    radiusY: radius,
                };
                self.ctx.FillRoundedRectangle(&rr, &b);
            }
        }
    }

    /// A drawing in SVG, 24 by 24 as icons are.
    pub fn load_svg(&self, xml: &str) -> Result<ID2D1SvgDocument> {
        self.load_svg_sized(xml, SVG_SIDE, SVG_SIDE)
    }

    /// Loads an SVG document with explicit viewport dimensions (`vw` by `vh`).
    pub fn load_svg_sized(&self, xml: &str, vw: f32, vh: f32) -> Result<ID2D1SvgDocument> {
        unsafe {
            let data = SHCreateMemStream(Some(xml.as_bytes())).ok_or(windows::Win32::Foundation::E_OUTOFMEMORY)?;
            self.ctx.cast::<ID2D1DeviceContext5>()?.CreateSvgDocument(&data, D2D_SIZE_F { width: vw, height: vh })
        }
    }

    pub fn svg(&mut self, doc: &ID2D1SvgDocument, r: RectF) {
        let Ok(ctx) = self.ctx.cast::<ID2D1DeviceContext5>() else { return };
        unsafe {
            let mut was = Matrix3x2::default();
            ctx.GetTransform(&mut was);
            let k = r.w.min(r.h) / SVG_SIDE;
            ctx.SetTransform(&(Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: r.x, m32: r.y } * was));
            ctx.DrawSvgDocument(doc);
            ctx.SetTransform(&was);
        }
    }

    /// Draws an SVG loaded with viewport (`vw`, `vh`) fitted inside `r` while
    /// preserving its aspect ratio.
    pub fn svg_fit(&mut self, doc: &ID2D1SvgDocument, vw: f32, vh: f32, r: RectF, left_align: bool) {
        let Ok(ctx) = self.ctx.cast::<ID2D1DeviceContext5>() else { return };
        if vw <= 0.0 || vh <= 0.0 || r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        unsafe {
            let mut was = Matrix3x2::default();
            ctx.GetTransform(&mut was);
            let k = (r.w / vw).min(r.h / vh);
            let dx = if left_align { 0.0 } else { (r.w - vw * k) / 2.0 };
            let dy = (r.h - vh * k) / 2.0;
            ctx.SetTransform(&(Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: r.x + dx, m32: r.y + dy } * was));
            ctx.DrawSvgDocument(doc);
            ctx.SetTransform(&was);
        }
    }

    /// Active `StyleSpec` for the currently selected `VisualStyle` (per-frame snapshot).
    pub fn style(&self) -> crate::config::StyleSpec {
        self.spec
    }

    /// `true` when the active theme tint is a light surface (e.g. `"white"`).
    pub fn is_light_theme(&self) -> bool {
        self.theme.tint.is_light()
    }

    /// High-contrast foreground ink for text/icons drawn over `bg`.
    pub fn ink_on(&self, bg: Rgba) -> Rgba {
        if bg.is_light() {
            Rgba(0x0E, 0x10, 0x17, 0xFF)
        } else {
            Rgba(0xFF, 0xFF, 0xFF, 0xFF)
        }
    }

    /// Light-aware recessed surface fill matching the active `VisualStyle` and theme polarity.
    pub fn well_bg(&self) -> Rgba {
        if self.is_light_theme() {
            match self.spec.style {
                crate::config::VisualStyle::Hardware => Rgba(0xE8, 0xEA, 0xEE, 0xF2),
                crate::config::VisualStyle::Zen => Rgba(0xEC, 0xEE, 0xF2, 0xE8),
                crate::config::VisualStyle::Spatial => Rgba(0x00, 0x00, 0x00, 0x0D),
                crate::config::VisualStyle::Obsidian => Rgba(0x00, 0x00, 0x00, 0x0C),
            }
        } else {
            self.spec.well_bg
        }
    }

    /// Light-aware inner hairline border matching the active `VisualStyle` and theme polarity.
    pub fn inner_border(&self) -> Rgba {
        if self.is_light_theme() {
            match self.spec.style {
                crate::config::VisualStyle::Hardware => Rgba(0x3A, 0x3D, 0x45, 0x88),
                crate::config::VisualStyle::Zen => Rgba(0x00, 0x00, 0x00, 0x22),
                crate::config::VisualStyle::Spatial => Rgba(0x00, 0x00, 0x00, 0x1E),
                crate::config::VisualStyle::Obsidian => Rgba(0x00, 0x00, 0x00, 0x18),
            }
        } else {
            self.spec.inner_border
        }
    }

    /// Semantic fill colour for an active button, tab, or badge.
    pub fn active_fill(&self) -> Rgba {
        let a = self.theme.accent;
        match self.spec.style {
            crate::config::VisualStyle::Hardware => a,
            crate::config::VisualStyle::Spatial => {
                if self.is_light_theme() {
                    Rgba(0x00, 0x00, 0x00, 0x16)
                } else {
                    Rgba(0xFF, 0xFF, 0xFF, 0x3A)
                }
            }
            crate::config::VisualStyle::Zen => Rgba(a.0, a.1, a.2, 0x24),
            crate::config::VisualStyle::Obsidian => Rgba(a.0, a.1, a.2, 0x28),
        }
    }

    /// Semantic foreground/ink colour paired with `active_fill()`.
    pub fn active_ink(&self) -> Rgba {
        if self.spec.solid_active {
            self.ink_on(self.theme.accent)
        } else {
            self.theme.text
        }
    }

    /// Semantic recessed card surface inside expanded Island panels & popovers.
    pub fn panel_card(&mut self, r: RectF) {
        let t = self.theme.text;
        let rad = self.spec.card_radius.clamp(4.0, 14.0);
        match self.spec.style {
            crate::config::VisualStyle::Hardware | crate::config::VisualStyle::Zen => {
                self.round_rect(r, rad, self.well_bg());
                self.round_rect_stroke(r, rad, 1.0, self.inner_border());
            }
            crate::config::VisualStyle::Spatial => {
                let fill = if self.is_light_theme() { Rgba(0x00, 0x00, 0x00, 0x0A) } else { Rgba(0xFF, 0xFF, 0xFF, 0x10) };
                let rim = if self.is_light_theme() { Rgba(0x00, 0x00, 0x00, 0x1A) } else { Rgba(0xFF, 0xFF, 0xFF, 0x20) };
                self.round_rect(r, rad, fill);
                self.round_rect_stroke(r, rad, 1.0, rim);
            }
            crate::config::VisualStyle::Obsidian => {
                let rim = if self.is_light_theme() { Rgba(0x00, 0x00, 0x00, 0x14) } else { Rgba(0xFF, 0xFF, 0xFF, 0x12) };
                self.round_rect(r, rad, t.with_alpha(0x12));
                self.round_rect_stroke(r, rad, 0.8, rim);
            }
        }
    }

    /// Semantic pill/key button inside expanded Island panels & popovers.
    pub fn panel_button(&mut self, r: RectF, active: bool) {
        let t = self.theme.text;
        let a = self.theme.accent;
        let light = self.is_light_theme();
        match self.spec.style {
            crate::config::VisualStyle::Hardware => {
                let rad = self.spec.control_radius.min(r.h * 0.5);
                if active {
                    self.round_rect(r, rad, a);
                } else {
                    self.round_rect(r, rad, self.well_bg());
                    self.round_rect_stroke(r, rad, 1.0, self.inner_border());
                }
            }
            crate::config::VisualStyle::Spatial => {
                let rad = r.h * 0.5;
                if active {
                    let fill = if light { Rgba(0x00, 0x00, 0x00, 0x1A) } else { Rgba(0xFF, 0xFF, 0xFF, 0x38) };
                    let rim = if light { Rgba(0x00, 0x00, 0x00, 0x34) } else { Rgba(0xFF, 0xFF, 0xFF, 0x58) };
                    self.round_rect(r, rad, fill);
                    self.round_rect_stroke(r, rad, 1.0, rim);
                } else {
                    let fill = if light { Rgba(0x00, 0x00, 0x00, 0x0C) } else { Rgba(0xFF, 0xFF, 0xFF, 0x14) };
                    let rim = if light { Rgba(0x00, 0x00, 0x00, 0x1E) } else { Rgba(0xFF, 0xFF, 0xFF, 0x28) };
                    self.round_rect(r, rad, fill);
                    self.round_rect_stroke(r, rad, 1.0, rim);
                }
            }
            crate::config::VisualStyle::Zen => {
                let rad = self.spec.control_radius.min(r.h * 0.5);
                if active {
                    self.round_rect(r, rad, a.with_alpha(0x24));
                    self.round_rect_stroke(r, rad, 1.0, a.with_alpha(0x58));
                } else {
                    self.round_rect(r, rad, self.well_bg());
                    self.round_rect_stroke(r, rad, 1.0, self.inner_border());
                }
            }
            crate::config::VisualStyle::Obsidian => {
                let rad = r.h * 0.5;
                if active {
                    self.round_rect(r, rad, a.with_alpha(0x2A));
                    self.round_rect_stroke(r, rad, 1.0, a.with_alpha(0x62));
                } else {
                    self.round_rect(r, rad, t.with_alpha(0x1C));
                }
            }
        }
    }

    /// Foreground ink colour paired with `panel_button(r, active)`.
    pub fn panel_button_ink(&self, active: bool) -> Rgba {
        if !active {
            return self.theme.text;
        }
        match self.spec.style {
            crate::config::VisualStyle::Hardware => self.ink_on(self.theme.accent),
            crate::config::VisualStyle::Zen => self.theme.accent,
            _ => self.theme.text,
        }
    }

    /// Rounded rectangle filled with a 2-stop linear gradient.
    pub fn round_rect_gradient(&mut self, r: RectF, radius: f32, start: Rgba, end: Rgba, horizontal: bool) {
        self.note(Shape { rect: r, radius, meant: false });
        let (p0, p1) = if horizontal {
            (Vector2 { x: r.x, y: r.y }, Vector2 { x: r.x + r.w, y: r.y })
        } else {
            (Vector2 { x: r.x, y: r.y }, Vector2 { x: r.x, y: r.y + r.h })
        };
        let rt: &ID2D1RenderTarget = &self.ctx;
        let stops_arr = [
            D2D1_GRADIENT_STOP { position: 0.0, color: d2d_color(start) },
            D2D1_GRADIENT_STOP { position: 1.0, color: d2d_color(end) },
        ];
        unsafe {
            let Ok(stops) = rt.CreateGradientStopCollection(&stops_arr, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else {
                return;
            };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: p0, endPoint: p1 };
            let Ok(brush) = self.ctx.CreateLinearGradientBrush(&props, None, &stops) else {
                return;
            };
            let rr = D2D1_ROUNDED_RECT { rect: d2d_rect(r), radiusX: radius, radiusY: radius };
            self.ctx.FillRoundedRectangle(&rr, &brush);
        }
    }

    /// Rounded rectangle outline painted with a vertical 3-stop rim-light gradient.
    pub fn round_rect_gradient_stroke(&mut self, r: RectF, radius: f32, width: f32, top: Rgba, mid: Rgba, bottom: Rgba) {
        let half = width / 2.0;
        let rr = D2D1_ROUNDED_RECT { rect: d2d_rect(r.inset(half)), radiusX: (radius - half).max(0.0), radiusY: (radius - half).max(0.0) };
        let rt: &ID2D1RenderTarget = &self.ctx;
        let stops_arr = [
            D2D1_GRADIENT_STOP { position: 0.0, color: d2d_color(top) },
            D2D1_GRADIENT_STOP { position: 0.55, color: d2d_color(mid) },
            D2D1_GRADIENT_STOP { position: 1.0, color: d2d_color(bottom) },
        ];
        unsafe {
            let Ok(stops) = rt.CreateGradientStopCollection(&stops_arr, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else {
                return;
            };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { x: r.x, y: r.y },
                endPoint: Vector2 { x: r.x, y: r.y + r.h },
            };
            let Ok(brush) = self.ctx.CreateLinearGradientBrush(&props, None, &stops) else {
                return;
            };
            self.ctx.DrawRoundedRectangle(&rr, &brush, width, None);
        }
    }

    /// Rounded rectangle outline drawn with crisp dashes (e.g. Hardware dashed buttons).
    pub fn round_rect_dashed(&mut self, r: RectF, radius: f32, width: f32, c: Rgba) {
        self.set(c);
        let half = width / 2.0;
        let rr = D2D1_ROUNDED_RECT { rect: d2d_rect(r.inset(half)), radiusX: (radius - half).max(0.0), radiusY: (radius - half).max(0.0) };
        let style = self.stroke_dashed();
        unsafe {
            self.ctx.DrawRoundedRectangle(&rr, &self.brush, width, style.as_ref());
        }
    }

    /// Paints the signature surface chrome (corner halos, top glass wash/sheen, and outer border)
    /// for the active `VisualStyle`.
    pub fn draw_surface_chrome(&mut self, r: RectF, radius: f32, accent: Rgba) {
        self.draw_surface_chrome_hanging(r, radius, accent, None, 0.0);
    }

    /// Same as `draw_surface_chrome`, mirrored with `shoulder::body_clip` when the surface hangs
    /// flush from a screen edge so borders follow the exact compositor clip without curving inward
    /// across square hanging corners or cutting through concave shoulders.
    pub fn draw_surface_chrome_hanging(
        &mut self,
        r: RectF,
        radius: f32,
        accent: Rgba,
        hang: Option<crate::render::shoulder::Edge>,
        shoulder: f32,
    ) {
        let spec = self.style();
        let (expanded, stroke_clip) = chrome_rects(r, radius, hang, shoulder);
        self.push_clip(r);
        if spec.corner_halos {
            let rad = (r.w.min(r.h) * 0.72).clamp(64.0, 180.0);
            self.glow(r.x + 8.0, r.y + 8.0, rad, Rgba(accent.0, accent.1, accent.2, 0x26));
            if let Some(sec) = spec.accent_secondary {
                self.glow(r.x + r.w - 8.0, r.y + 8.0, rad, Rgba(sec.0, sec.1, sec.2, 0x22));
            }
        }
        let sheen_r = if hang.is_some() { 0.0 } else { radius };
        if spec.sheen_alpha > 0 {
            if spec.style == crate::config::VisualStyle::Spatial {
                self.round_rect_gradient(
                    r,
                    sheen_r,
                    Rgba(0xFF, 0xFF, 0xFF, spec.sheen_alpha),
                    Rgba(0xFF, 0xFF, 0xFF, 0x0A),
                    false,
                );
            } else {
                self.sheen(RectF { h: (r.h * 0.45).min(64.0), ..r }, sheen_r, Rgba(0xFF, 0xFF, 0xFF, 0xFF), spec.sheen_alpha);
            }
        }
        self.pop_clip();
        self.push_clip(stroke_clip);
        match spec.border {
            crate::config::BorderStyle::Hairline(c) | crate::config::BorderStyle::Crisp(c) => {
                self.round_rect_stroke(expanded, radius, 1.0, c);
            }
            crate::config::BorderStyle::RimGradient { top, mid, bottom } => {
                self.round_rect_gradient_stroke(expanded, radius, 1.0, top, mid, bottom);
            }
        }
        self.pop_clip();
    }

    /// A horizontal bar filled to `value` (0..=1), styled per active `VisualStyle`.
    pub fn progress(&mut self, r: RectF, value: f32, c: Rgba) {
        let clamped = value.clamp(0.0, 1.0);
        let (rad, track) = match self.spec.style {
            crate::config::VisualStyle::Hardware => (2.0, self.well_bg()),
            _ => (r.h / 2.0, Rgba(c.0, c.1, c.2, c.3 / 4)),
        };
        self.round_rect(r, rad, track);
        if self.spec.style == crate::config::VisualStyle::Hardware {
            self.round_rect_stroke(r, rad, 1.0, self.inner_border());
        }
        if clamped > 0.0 {
            let w = (r.w * clamped).max(r.h.min(r.w));
            let fill_r = RectF { w, ..r };
            if self.spec.gradient_bars
                && let Some(sec) = self.spec.accent_secondary
            {
                self.round_rect_gradient(fill_r, rad, c, sec, true);
            } else {
                self.round_rect(fill_r, rad, c);
            }
        }
    }

    /// A slider: progress bar plus a round thumb.
    pub fn slider(&mut self, r: RectF, value: f32, c: Rgba) {
        let bar = RectF { y: r.y + r.h / 2.0 - 2.0, h: 4.0, ..r };
        self.progress(bar, value, c);
        let x = r.x + r.w * value.clamp(0.0, 1.0);
        self.circle(x, r.y + r.h / 2.0, (r.h / 2.0).min(8.0), self.theme.text);
    }
}

/// Returns `(expanded_chrome_rect, stroke_clip_rect)` for a surface that may hang
/// flush from a screen edge (`hang = Some(edge)`) with concave `shoulder` pieces.
fn chrome_rects(
    r: RectF,
    radius: f32,
    hang: Option<crate::render::shoulder::Edge>,
    shoulder: f32,
) -> (RectF, RectF) {
    use crate::render::shoulder::Edge;
    let expanded = match hang {
        None => r,
        Some(Edge::Top) => RectF { y: r.y - radius, h: r.h + radius, ..r },
        Some(Edge::Bottom) => RectF { h: r.h + radius, ..r },
        Some(Edge::Left) => RectF { x: r.x - radius, w: r.w + radius, ..r },
        Some(Edge::Right) => RectF { w: r.w + radius, ..r },
    };
    let stroke_clip = if shoulder > 0.0 {
        match hang {
            None => r,
            Some(Edge::Top) => RectF { y: r.y + shoulder, h: (r.h - shoulder).max(0.0), ..r },
            Some(Edge::Bottom) => RectF { h: (r.h - shoulder).max(0.0), ..r },
            Some(Edge::Left) => RectF { x: r.x + shoulder, w: (r.w - shoulder).max(0.0), ..r },
            Some(Edge::Right) => RectF { w: (r.w - shoulder).max(0.0), ..r },
        }
    } else {
        r
    };
    (expanded, stroke_clip)
}

/// Row-vector 3x2 matrix multiplication `a * b` (`local` applied first, then `base`).
pub fn mul_matrix(a: Matrix3x2, b: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        m11: a.m11 * b.m11 + a.m12 * b.m21,
        m12: a.m11 * b.m12 + a.m12 * b.m22,
        m21: a.m21 * b.m11 + a.m22 * b.m21,
        m22: a.m21 * b.m12 + a.m22 * b.m22,
        m31: a.m31 * b.m11 + a.m32 * b.m21 + b.m31,
        m32: a.m31 * b.m12 + a.m32 * b.m22 + b.m32,
    }
}

/// Whether `s` reads right to left: its first letter is Hebrew or Arabic, as
/// HTML's `dir="auto"` decides, so a song title in English stays left to
/// right. In Hebrew any Hebrew word does it, as in "182 GB פנויים".
fn right_to_left(s: &str) -> bool {
    reads_rtl(s, crate::i18n::current() == Lang::He)
}

fn reads_rtl(s: &str, hebrew: bool) -> bool {
    let rtl = |c: &char| matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}');
    s.chars().find(|c| c.is_alphabetic()).is_some_and(|c| rtl(&c)) || (hebrew && s.chars().any(|c| rtl(&c)))
}

/// Draws without a window, for tests; a picture of it is kept in the folder
/// NP_SHOTS names (as BGRA, "name-WxH.raw").
#[cfg(test)]
pub mod shot {
    use super::*;
    use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U};
    use windows::Win32::Graphics::Direct2D::{
        D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
        D2D1_MAP_OPTIONS_READ, D2D1CreateFactory, ID2D1Device, ID2D1Factory1,
    };
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    use windows::Win32::Graphics::Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice};
    use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    use windows::core::Interface;
    use crate::panels::PanelId;
    use crate::ui::hit::HitRegion;

    pub fn device() -> ID2D1Device {
        unsafe {
            let mut d3d = None;
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None).unwrap();
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
            factory.CreateDevice(&d3d.unwrap().cast::<IDXGIDevice>().unwrap()).unwrap()
        }
    }

    /// The `w` by `h` pixels `f` draws, when Windows puts the surface at `offset`.
    pub fn drawn(dev: &ID2D1Device, (w, h): (u32, u32), scale: f32, offset: (i32, i32), back: Rgba, f: impl FnOnce(&mut Painter)) -> Vec<u8> {
        unsafe {
            let ctx = dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE).unwrap();
            let size = D2D_SIZE_U { width: w + 64, height: h + 64 };
            let mut how = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                ..Default::default()
            };
            let target = ctx.CreateBitmap(size, None, 0, &how).unwrap();
            how.bitmapOptions = D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
            let read = ctx.CreateBitmap(size, None, 0, &how).unwrap();
            ctx.SetTarget(&target);
            ctx.BeginDraw();
            place(&ctx, scale, POINT { x: offset.0, y: offset.1 });
            ctx.Clear(Some(&d2d_color(back)));
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            let (theme, cache) = (Theme::default(), TextCache::default());
            let brush = ctx.CreateSolidColorBrush(&d2d_color(theme.text), None).unwrap();
            f(&mut Painter {
                ctx: ctx.clone(),
                theme: &theme,
                dwrite: &dwrite,
                cache: &cache,
                brush,
                tokens: crate::config::tokens::get(),
                spec: crate::config::style::current_spec(),
                shapes: None,
            });
            ctx.EndDraw(None, None).unwrap();
            read.CopyFromBitmap(None, &target, None).unwrap();
            let map = read.Map(D2D1_MAP_OPTIONS_READ).unwrap();
            let row = |y: u32| std::slice::from_raw_parts(map.bits.add(((y as i32 + offset.1) as u32 * map.pitch) as usize + offset.0 as usize * 4), w as usize * 4);
            let out = (0..h).flat_map(|y| row(y).iter().copied()).collect();
            read.Unmap().unwrap();
            out
        }
    }

    const SCALE: u32 = 2;

    /// Draws `w` by `h` DIP.
    pub fn take(name: &str, w: u32, h: u32, f: impl FnOnce(&mut Painter)) {
        keep(name, w, h, Rgba(0x26, 0x2A, 0x2E, 0xFF), f);
    }

    /// The same without a background: for the README's pictures, which
    /// scripts\\pictures.py puts on glass.
    pub fn clear(name: &str, w: u32, h: u32, f: impl FnOnce(&mut Painter)) {
        keep(name, w, h, Rgba(0, 0, 0, 0), f);
    }

    /// A tab as it is in the open island (NP_WIDTH: another width than usual).
    pub fn tab(id: PanelId, f: impl FnOnce(&mut Painter, RectF, &mut Vec<HitRegion>)) {
        tab_as(&format!("tab-{}", id.config_name()), id, f);
    }

    /// One of several of the same tab, for scripts/film.py.
    pub fn tab_as(name: &str, id: PanelId, f: impl FnOnce(&mut Painter, RectF, &mut Vec<HitRegion>)) {
        let order = crate::panels::panel_order(&crate::config::Config::default().panels);
        let island = crate::config::IslandCfg::default();
        let shoulders = 2.0 * crate::layout::shoulder_dip(&island, crate::layout::SizeClass::Expanded);
        let w = std::env::var("NP_WIDTH").ok().and_then(|w| w.parse().ok()).unwrap_or(island.expanded_w) - shoulders;
        clear(name, w as u32, 260, |p| {
            let mut hits = Vec::new();
            let full = RectF { x: 0.0, y: 0.0, w, h: 260.0 };
            let area = crate::ui::tabs::draw_tabs(p, full, &order, id, None, &mut hits);
            f(p, area, &mut hits);
        });
    }

    /// A made-up app's icon, `px` large: `glyph` on a colour.
    pub fn app_icon(p: &mut Painter, px: u32, glyph: char, c: Rgba) -> ID2D1Bitmap1 {
        unsafe {
            let how = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                ..Default::default()
            };
            let icon = p.ctx.CreateBitmap(D2D_SIZE_U { width: px, height: px }, None, 0, &how).unwrap();
            let (before, mut at) = (p.ctx.GetTarget().unwrap(), Matrix3x2::default());
            p.ctx.GetTransform(&mut at);
            p.ctx.SetTarget(&icon);
            p.ctx.SetTransform(&Matrix3x2 { m11: 1.0, m22: 1.0, ..Default::default() });
            p.ctx.Clear(None);
            let all = RectF { x: 0.0, y: 0.0, w: px as f32, h: px as f32 };
            p.round_rect(all, all.w * 0.24, c);
            p.icon(glyph, all, all.w * 0.56, Rgba(0xFF, 0xFF, 0xFF, 0xFF));
            p.ctx.SetTarget(&before);
            p.ctx.SetTransform(&at);
            icon
        }
    }

    /// A made-up landscape in the evening; every `kind` looks different.
    pub fn landscape(p: &mut Painter, w: u32, h: u32, kind: usize) -> ID2D1Bitmap1 {
        // Sky above, sky below, sun, hills.
        const LOOKS: [[[f32; 3]; 4]; 6] = [
            [[38.0, 30.0, 92.0], [250.0, 140.0, 120.0], [255.0, 226.0, 170.0], [30.0, 22.0, 60.0]],
            [[20.0, 70.0, 120.0], [160.0, 220.0, 220.0], [255.0, 255.0, 235.0], [16.0, 60.0, 70.0]],
            [[10.0, 12.0, 40.0], [70.0, 50.0, 130.0], [230.0, 230.0, 255.0], [8.0, 8.0, 26.0]],
            [[230.0, 120.0, 90.0], [255.0, 214.0, 150.0], [255.0, 250.0, 220.0], [110.0, 40.0, 50.0]],
            [[90.0, 160.0, 150.0], [226.0, 240.0, 210.0], [255.0, 255.0, 255.0], [30.0, 80.0, 60.0]],
            [[150.0, 90.0, 160.0], [250.0, 190.0, 210.0], [255.0, 240.0, 240.0], [60.0, 30.0, 80.0]],
        ];
        let [top, low, sun, hill] = LOOKS[kind % LOOKS.len()];
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0));
        let turn = kind as f32 * 1.7;
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let (u, v) = (x as f32 / h as f32, y as f32 / h as f32);
                let mut c = mix(top, low, v * 1.4);
                let d = ((u - 0.35 - 0.12 * turn.sin().abs()).powi(2) + (v - 0.42).powi(2)).sqrt();
                c = mix(c, sun, (0.13 - d) * h as f32 * 0.7);
                c = mix(c, sun, (0.5 - d).max(0.0) * 0.5);
                for row in 0..3 {
                    let r = row as f32;
                    let edge = 0.58 + 0.13 * r + 0.07 * (u * (3.0 + 1.3 * r) + turn + r * 2.0).sin() + 0.02 * (u * 11.0 + r).sin();
                    let tone = mix(low, hill, 0.45 + 0.27 * r);
                    c = mix(c, tone, (v - edge) * h as f32);
                }
                px.extend([c[2] as u8, c[1] as u8, c[0] as u8, 0xFF]);
            }
        }
        let how = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, ..Default::default() };
        unsafe { p.ctx.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr().cast()), w * 4, &how).unwrap() }
    }

    fn keep(name: &str, w: u32, h: u32, back: Rgba, f: impl FnOnce(&mut Painter)) {
        let px = drawn(&device(), (w * SCALE, h * SCALE), SCALE as f32, (0, 0), back, f);
        if let Some(dir) = std::env::var_os("NP_SHOTS") {
            std::fs::write(std::path::Path::new(&dir).join(format!("{name}-{}x{}.raw", w * SCALE, h * SCALE)), px).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct2D::ID2D1Device;

    const W: u32 = 700;
    const H: u32 = 40;

    fn drawn(dev: &ID2D1Device, scale: f32, offset: (i32, i32), f: &dyn Fn(&mut Painter)) -> Vec<u8> {
        shot::drawn(dev, (W, H), scale, offset, Rgba(0, 0, 0, 0), f)
    }

    #[test]
    fn text_looks_the_same_wherever_windows_puts_the_surface() {
        let dev = shot::device();
        let mut moved = Vec::new();
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for tenth in 0..10 {
                let line = RectF { x: 16.0, y: 4.0 + tenth as f32 / 10.0, w: 300.0, h: 18.0 };
                let f = |p: &mut Painter| {
                    let st = TextStyle { size: 12.5, weight: 600, mono: true, ..TextStyle::default() };
                    p.text("0:13", line, &st);
                    p.text("-1:15:48", line, &TextStyle { align: Align::Right, ..st });
                };
                let first = drawn(&dev, scale, (0, 0), &f);
                assert!(first.iter().any(|b| *b != 0));
                for o in [(1, 1), (2, 3), (3, 2), (7, 5), (13, 11), (31, 29), (58, 61)] {
                    if drawn(&dev, scale, o, &f) != first {
                        moved.push((scale, tenth, o));
                    }
                }
            }
        }
        for scale in [1.0, 1.25, 1.5] {
            let at = |tenth: i32| drawn(&dev, scale, (0, 0), &|p: &mut Painter| p.text("0:13", RectF { x: 16.0, y: 4.0 + tenth as f32 / 10.0, w: 300.0, h: 18.0 }, &TextStyle { size: 12.5, ..TextStyle::default() }));
            let mut all: Vec<Vec<u8>> = (0..10).map(at).collect();
            all.dedup();
            // Sharp: on whole pixels, not anywhere between them.
            assert!(all.len() <= 3, "{scale}");
        }
        assert!(moved.is_empty(), "{} of 350 differ: {:?}", moved.len(), &moved[..moved.len().min(12)]);
    }

    #[test]
    fn camera_transform_composes_with_atlas_and_draws_bezier() {
        let cam = crate::ui::camera::Camera2D { offset_x: 10.0, offset_y: 20.0, zoom: 2.0 };
        let base = Matrix3x2 { m11: 1.5, m12: 0.0, m21: 0.0, m22: 1.5, m31: 30.0, m32: 40.0 };
        let combined = mul_matrix(cam.matrix(), base);
        // World (5, 5) -> camera (20, 30) -> base (20*1.5 + 30, 30*1.5 + 40) = (60, 85)
        let sx = 5.0 * combined.m11 + 5.0 * combined.m21 + combined.m31;
        let sy = 5.0 * combined.m12 + 5.0 * combined.m22 + combined.m32;
        assert!((sx - 60.0).abs() < 1e-3 && (sy - 85.0).abs() < 1e-3);

        let dev = shot::device();
        let px = shot::drawn(&dev, (120, 80), 1.0, (4, 6), Rgba(0, 0, 0, 0), |p| {
            p.set_text_aa_grayscale(true);
            let prev = p.push_transform(cam.matrix());
            p.bezier((0.0, 0.0), (15.0, 0.0), (25.0, 20.0), (40.0, 20.0), 2.0, Rgba(0xD9, 0xB9, 0xAE, 0xFF));
            p.pop_transform(prev);
            p.set_text_aa_grayscale(false);
        });
        assert!(px.iter().any(|&b| b != 0));
    }

    #[test]
    fn chrome_rects_mirror_hanging_edge_and_shoulders() {
        use crate::render::shoulder::Edge;
        let r = RectF { x: 12.0, y: 0.0, w: 200.0, h: 40.0 };
        assert_eq!(chrome_rects(r, 14.0, None, 12.0), (r, r));
        let (exp_t, clip_t) = chrome_rects(r, 14.0, Some(Edge::Top), 12.0);
        assert_eq!(exp_t, RectF { x: 12.0, y: -14.0, w: 200.0, h: 54.0 });
        assert_eq!(clip_t, RectF { x: 12.0, y: 12.0, w: 200.0, h: 28.0 });
        let (exp_b, clip_b) = chrome_rects(r, 14.0, Some(Edge::Bottom), 0.0);
        assert_eq!(exp_b, RectF { x: 12.0, y: 0.0, w: 200.0, h: 54.0 });
        assert_eq!(clip_b, r);
        let (exp_bt, clip_bt) = chrome_rects(r, 14.0, Some(Edge::Bottom), 10.0);
        assert_eq!(exp_bt, RectF { x: 12.0, y: 0.0, w: 200.0, h: 54.0 });
        assert_eq!(clip_bt, RectF { x: 12.0, y: 0.0, w: 200.0, h: 30.0 });
    }

    #[test]
    fn hebrew_runs_right_to_left_and_the_rest_left_to_right() {
        assert!(right_to_left("מוזיקה"));
        assert!(right_to_left("+3 נוספים"));
        assert!(right_to_left("12:30 · היום"));
        assert!(!right_to_left("Spotify — שיר"));
        assert!(!right_to_left("Wi-Fi"));
        assert!(!right_to_left("42%"));
        assert!(!right_to_left(""));
        assert!(!reads_rtl("182 GB פנויים", false));
        assert!(reads_rtl("182 GB פנויים", true));
        assert!(!reads_rtl("Wi-Fi", true));
    }
}
