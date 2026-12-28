//! The curved "shoulders" where a hanging notch meets the top edge: two
//! small corner pieces with a concave edge, filled with the same backdrop
//! and tint as the island. They sit in the island's outer `s` px columns
//! (the body is inset by `s`) and follow it while it animates.

use std::f32::consts::FRAC_PI_2;

use windows::Foundation::Numerics::Vector2;
use windows::Graphics::{IGeometrySource2D, IGeometrySource2D_Impl};
use windows::UI::Composition::{CompositionBrush, CompositionPath, Compositor, ContainerVisual, SpriteVisual};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED};
use windows::Win32::Graphics::Direct2D::{ID2D1Factory, ID2D1Factory1, ID2D1Geometry};
use windows::Win32::System::WinRT::Graphics::Direct2D::{IGeometrySource2DInterop, IGeometrySource2DInterop_Impl};
use windows::core::{HSTRING, Interface, Ref, Result, implement};

/// Hands a closed polygon to the compositor as a D2D geometry
/// (CompositionPath needs this); rebuilt on whichever factory it asks for.
#[implement(IGeometrySource2D, IGeometrySource2DInterop)]
struct GeometrySource {
    geo: ID2D1Geometry,
    pts: Vec<Vector2>,
}

impl IGeometrySource2D_Impl for GeometrySource_Impl {}

impl IGeometrySource2DInterop_Impl for GeometrySource_Impl {
    fn GetGeometry(&self) -> Result<ID2D1Geometry> {
        Ok(self.geo.clone())
    }

    fn TryGetGeometryUsingFactory(&self, factory: Ref<ID2D1Factory>) -> Result<ID2D1Geometry> {
        let f = factory.ok()?;
        polygon(f, &self.pts)
    }
}

fn polygon(factory: &ID2D1Factory, pts: &[Vector2]) -> Result<ID2D1Geometry> {
    unsafe {
        let geo = factory.CreatePathGeometry()?;
        let sink = geo.Open()?;
        sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLines(&pts[1..]);
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        geo.cast()
    }
}

/// Points of a shoulder `s` px square: filled along the top and the side
/// that touches the island, with a quarter-circle hollow facing outward.
pub fn shoulder_points(s: f32, left: bool) -> Vec<Vector2> {
    const ARC_STEPS: usize = 24;
    let mirror = |x: f32| if left { x } else { s - x };
    let mut pts = vec![Vector2 { x: mirror(0.0), y: 0.0 }, Vector2 { x: mirror(s), y: 0.0 }, Vector2 { x: mirror(s), y: s }];
    // Arc centred on the outer bottom corner, from the inner bottom corner up to the outer top.
    for i in 1..ARC_STEPS {
        let t = -FRAC_PI_2 * i as f32 / ARC_STEPS as f32;
        pts.push(Vector2 { x: mirror(s * t.cos()), y: s + s * t.sin() });
    }
    pts
}

/// The screen edge a notch hangs from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

/// A shoulder piece `s` px square for a notch on `edge`: filled along the
/// screen edge and the side touching the body, hollowed away from both.
/// `first` is the piece at the start of the body (left, or top).
pub fn shoulder_piece(edge: Edge, s: f32, first: bool) -> Vec<Vector2> {
    let pts = shoulder_points(s, first);
    let map = |p: Vector2| match edge {
        Edge::Top => p,
        Edge::Bottom => Vector2 { x: p.x, y: s - p.y },
        Edge::Left => Vector2 { x: p.y, y: p.x },
        Edge::Right => Vector2 { x: s - p.y, y: p.x },
    };
    pts.into_iter().map(map).collect()
}

/// Where a piece sits on the island: (x, y) as fractions (0 or 1) of the
/// island's size less the piece's.
pub fn shoulder_corner(edge: Edge, first: bool) -> (f32, f32) {
    let end = if first { 0.0 } else { 1.0 };
    match edge {
        Edge::Top => (end, 0.0),
        Edge::Bottom => (end, 1.0),
        Edge::Left => (0.0, end),
        Edge::Right => (1.0, end),
    }
}

/// The body's clip (offset, size) inside an island of `size`: between the
/// shoulders, and, when hanging, pushed one `radius` past its edge so only
/// the corners away from the edge round.
pub fn body_clip(hang: Option<Edge>, size: Vector2, radius: f32, shoulder: f32) -> (Vector2, Vector2) {
    let (r, sh) = (radius, shoulder);
    let across = |len: f32| (len - 2.0 * sh).max(1.0);
    let v = |x: f32, y: f32| Vector2 { x, y };
    match hang {
        None => (v(sh, 0.0), v(across(size.x), size.y)),
        Some(Edge::Top) => (v(sh, -r), v(across(size.x), size.y + r)),
        Some(Edge::Bottom) => (v(sh, 0.0), v(across(size.x), size.y + r)),
        Some(Edge::Left) => (v(-r, sh), v(size.x + r, across(size.y))),
        Some(Edge::Right) => (v(0.0, sh), v(size.x + r, across(size.y))),
    }
}

/// Closed `t`-px-thick curved stroke band tracing the concave edge of a shoulder
/// from radius `s` out to `s + t` (clipped at the screen edge `y = 0`), meeting
/// the body's `t`-px border cleanly at `(s, s)..=(s + t, s)` for `Edge::Top, first = true`.
pub fn shoulder_stroke_piece(edge: Edge, s: f32, t: f32, first: bool) -> Vec<Vector2> {
    const ARC_STEPS: usize = 24;
    let w = s + t;
    let mirror = |x: f32| if first { x } else { w - x };
    let mut pts = Vec::with_capacity(ARC_STEPS * 2 + 2);
    // Outer concave arc: from body junction (s, s) up to screen edge (0, 0).
    for i in 0..=ARC_STEPS {
        let ang = -FRAC_PI_2 * i as f32 / ARC_STEPS as f32;
        pts.push(Vector2 { x: mirror(s * ang.cos()), y: s + s * ang.sin() });
    }
    // Inner arc: from screen edge (y = 0) back down to body junction (s + t, s).
    let ang_top = -(s / w).clamp(0.0, 1.0).asin();
    for i in 0..=ARC_STEPS {
        let ang = ang_top * (1.0 - i as f32 / ARC_STEPS as f32);
        pts.push(Vector2 { x: mirror(w * ang.cos()), y: s + w * ang.sin() });
    }
    let map = |p: Vector2| match edge {
        Edge::Top => p,
        Edge::Bottom => Vector2 { x: p.x, y: s - p.y },
        Edge::Left => Vector2 { x: p.y, y: p.x },
        Edge::Right => Vector2 { x: s - p.y, y: p.x },
    };
    pts.into_iter().map(map).collect()
}

/// Builds a closed `CompositionPath` from polygon vertices for compositor geometric clips.
pub fn composition_path(factory: &ID2D1Factory1, pts: &[Vector2]) -> Result<CompositionPath> {
    let geo = polygon(&factory.cast()?, pts)?;
    let source: IGeometrySource2D = GeometrySource { geo, pts: pts.to_vec() }.into();
    CompositionPath::Create(&source)
}

/// Unit-radius organic blob polygon (symbiote/ink lobes) centered at `(0, 0)`
/// for GPU-accelerated `CompositionGeometricClip` reveal transitions.
pub fn venom_blob_points(steps: usize) -> Vec<Vector2> {
    let n = steps.max(24);
    let mut pts = Vec::with_capacity(n);
    for i in 0..n {
        let theta = std::f32::consts::TAU * (i as f32) / (n as f32);
        let r = 1.0
            + 0.24 * (5.0 * theta).sin()
            + 0.14 * (7.0 * theta - 0.5).cos()
            + 0.09 * (11.0 * theta + 1.2).sin()
            + 0.05 * (17.0 * theta).cos();
        let (s, c) = theta.sin_cos();
        pts.push(Vector2 { x: r * c, y: r * s });
    }
    pts
}

struct Piece {
    root: ContainerVisual,
    backdrop: SpriteVisual,
    tint: SpriteVisual,
    halo: SpriteVisual,
    wash: SpriteVisual,
    stroke: SpriteVisual,
}

pub struct Shoulders {
    c: Compositor,
    factory: ID2D1Factory1,
    island: ContainerVisual,
    pieces: [Piece; 2],
    size_px: f32,
    edge: Edge,
    last_accent: crate::config::Rgba,
}

impl Shoulders {
    pub fn new(c: &Compositor, factory: &ID2D1Factory1, parent: &ContainerVisual, island: &ContainerVisual) -> Result<Self> {
        let piece = || -> Result<Piece> {
            let root = c.CreateContainerVisual()?;
            root.SetIsVisible(false)?;
            let backdrop = c.CreateSpriteVisual()?;
            let tint = c.CreateSpriteVisual()?;
            let halo = c.CreateSpriteVisual()?;
            let wash = c.CreateSpriteVisual()?;
            for v in [&backdrop, &tint, &halo, &wash] {
                v.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
                root.Children()?.InsertAtTop(v)?;
            }
            parent.Children()?.InsertAtBottom(&root)?;
            let stroke = c.CreateSpriteVisual()?;
            stroke.SetIsVisible(false)?;
            parent.Children()?.InsertAtTop(&stroke)?;
            Ok(Piece { root, backdrop, tint, halo, wash, stroke })
        };
        Ok(Self {
            c: c.clone(),
            factory: factory.clone(),
            island: island.clone(),
            pieces: [piece()?, piece()?],
            size_px: 0.0,
            edge: Edge::Top,
            last_accent: crate::config::Rgba(0xD9, 0xB9, 0xAE, 0xFF),
        })
    }

    pub fn set_brushes(&self, backdrop: &CompositionBrush, tint: Option<&CompositionBrush>) -> Result<()> {
        for p in &self.pieces {
            p.backdrop.SetBrush(backdrop)?;
            p.tint.SetBrush(tint)?;
        }
        Ok(())
    }

    /// Updates the curved shoulder stroke colour and matching sheen/halo wash layers
    /// so shoulders blend seamlessly into the Island body for every `VisualStyle`.
    pub fn refresh_overlay(&mut self, accent: crate::config::Rgba) -> Result<()> {
        self.last_accent = accent;
        self.refresh_stroke()?;
        let spec = crate::config::style::current_spec();
        let tokens = crate::config::tokens::get();

        let sheen_a = ((spec.sheen_alpha as f32) * tokens.effective_sheen_scale()).round().clamp(0.0, 255.0) as u8;
        let glow_scale = tokens.effective_glow_intensity();
        let halo_alpha = |base: u8| ((base as f32) * glow_scale).round().clamp(0.0, 255.0) as u8;

        for (i, p) in self.pieces.iter().enumerate() {
            // 1. Corner halo layer (matches draw_surface_chrome_hanging left/right glows).
            if spec.corner_halos {
                let (rgb, a) = if i == 0 {
                    (accent, halo_alpha(0x26))
                } else if let Some(sec) = spec.accent_secondary {
                    (sec, halo_alpha(0x22))
                } else {
                    (accent, halo_alpha(0x22))
                };
                if a > 0 {
                    let col = windows::UI::Color { A: a, R: rgb.0, G: rgb.1, B: rgb.2 };
                    let b: CompositionBrush = self.c.CreateColorBrushWithColor(col)?.cast()?;
                    p.halo.SetBrush(&b)?;
                } else {
                    p.halo.SetBrush(None::<&CompositionBrush>)?;
                }
            } else {
                p.halo.SetBrush(None::<&CompositionBrush>)?;
            }

            // 2. Top glass wash / sheen gradient (matches Painter::sheen / Spatial wash).
            if sheen_a > 0 && self.edge == Edge::Top {
                let grad = self.c.CreateLinearGradientBrush()?;
                grad.SetStartPoint(Vector2 { x: 0.0, y: 0.0 })?;
                grad.SetEndPoint(Vector2 { x: 0.0, y: 1.0 })?;
                let top_col = windows::UI::Color { A: sheen_a, R: 0xFF, G: 0xFF, B: 0xFF };
                let bot_a = if spec.style == crate::config::VisualStyle::Spatial {
                    ((0x16u8 as f32) * tokens.effective_sheen_scale()).round().clamp(0.0, 255.0) as u8
                } else {
                    ((sheen_a as f32) * 0.35).round().clamp(0.0, 255.0) as u8
                };
                let bot_col = windows::UI::Color { A: bot_a, R: 0xFF, G: 0xFF, B: 0xFF };
                let s0 = self.c.CreateColorGradientStopWithOffsetAndColor(0.0, top_col)?;
                let s1 = self.c.CreateColorGradientStopWithOffsetAndColor(1.0, bot_col)?;
                let stops = grad.ColorStops()?;
                stops.Append(&s0)?;
                stops.Append(&s1)?;
                let brush: CompositionBrush = grad.cast()?;
                p.wash.SetBrush(&brush)?;
            } else if sheen_a > 0 {
                let col = windows::UI::Color { A: sheen_a, R: 0xFF, G: 0xFF, B: 0xFF };
                let b: CompositionBrush = self.c.CreateColorBrushWithColor(col)?.cast()?;
                p.wash.SetBrush(&b)?;
            } else {
                p.wash.SetBrush(None::<&CompositionBrush>)?;
            }
        }
        Ok(())
    }

    /// Updates the curved shoulder stroke colour to match the active `VisualStyle` border.
    pub fn refresh_stroke(&self) -> Result<()> {
        use crate::config::BorderStyle;
        let rgba = match crate::config::style::current_spec().border {
            BorderStyle::Hairline(c) | BorderStyle::Crisp(c) => c,
            BorderStyle::RimGradient { top, bottom, .. } => {
                if self.edge == Edge::Bottom { bottom } else { top }
            }
        };
        let col = windows::UI::Color { A: rgba.3, R: rgba.0, G: rgba.1, B: rgba.2 };
        let brush: CompositionBrush = self.c.CreateColorBrushWithColor(col)?.cast()?;
        for p in &self.pieces {
            p.stroke.SetBrush(&brush)?;
        }
        Ok(())
    }

    /// Shows shoulders `s` px wide for a notch on `edge` (0 hides them).
    /// They track the island's animated offset and size through expression
    /// animations.
    pub fn set_size(&mut self, edge: Edge, s: f32) -> Result<()> {
        if s <= 0.0 {
            for p in &self.pieces {
                p.root.SetIsVisible(false)?;
                p.stroke.SetIsVisible(false)?;
            }
            self.size_px = 0.0;
            return Ok(());
        }
        if (s - self.size_px).abs() > 0.01 || edge != self.edge {
            const EXPR: &str = "Vector3(island.Offset.X + ax * (island.Size.X - s), island.Offset.Y + ay * (island.Size.Y - s), 0)";
            const STROKE_EXPR: &str = "Vector3(island.Offset.X + ax * (island.Size.X - w), island.Offset.Y + ay * (island.Size.Y - h), 0)";
            let t = (s / 12.0).clamp(1.0, 3.0);
            let (sw, sh) = match edge {
                Edge::Top | Edge::Bottom => (s + t, s),
                Edge::Left | Edge::Right => (s, s + t),
            };
            for (i, p) in self.pieces.iter().enumerate() {
                let first = i == 0;
                p.root.SetSize(Vector2 { x: s, y: s })?;
                let geo = self.c.CreatePathGeometryWithPath(&composition_path(&self.factory, &shoulder_piece(edge, s, first))?)?;
                p.root.SetClip(&self.c.CreateGeometricClipWithGeometry(&geo)?)?;
                let (ax, ay) = shoulder_corner(edge, first);
                let a = self.c.CreateExpressionAnimationWithExpression(&HSTRING::from(EXPR))?;
                a.SetReferenceParameter(&HSTRING::from("island"), &self.island)?;
                a.SetScalarParameter(&HSTRING::from("s"), s)?;
                a.SetScalarParameter(&HSTRING::from("ax"), ax)?;
                a.SetScalarParameter(&HSTRING::from("ay"), ay)?;
                p.root.StartAnimation(&HSTRING::from("Offset"), &a)?;

                p.stroke.SetSize(Vector2 { x: sw, y: sh })?;
                let sgeo = self.c.CreatePathGeometryWithPath(&composition_path(&self.factory, &shoulder_stroke_piece(edge, s, t, first))?)?;
                p.stroke.SetClip(&self.c.CreateGeometricClipWithGeometry(&sgeo)?)?;
                let sa = self.c.CreateExpressionAnimationWithExpression(&HSTRING::from(STROKE_EXPR))?;
                sa.SetReferenceParameter(&HSTRING::from("island"), &self.island)?;
                sa.SetScalarParameter(&HSTRING::from("w"), sw)?;
                sa.SetScalarParameter(&HSTRING::from("h"), sh)?;
                sa.SetScalarParameter(&HSTRING::from("ax"), ax)?;
                sa.SetScalarParameter(&HSTRING::from("ay"), ay)?;
                p.stroke.StartAnimation(&HSTRING::from("Offset"), &sa)?;
            }
            self.size_px = s;
            self.edge = edge;
        }
        let _ = self.refresh_overlay(self.last_accent);
        for p in &self.pieces {
            p.root.SetIsVisible(true)?;
            p.stroke.SetIsVisible(true)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_shoulder_hugs_the_top_and_its_inner_side() {
        let p = shoulder_points(10.0, true);
        assert_eq!((p[0].x, p[0].y), (0.0, 0.0));
        assert_eq!((p[2].x, p[2].y), (10.0, 10.0));
        // The hollow bows toward the outer bottom corner: its midpoint lies
        // on the circle around (0, 10).
        let mid = p[2 + 12];
        let d = (mid.x * mid.x + (mid.y - 10.0) * (mid.y - 10.0)).sqrt();
        assert!((d - 10.0).abs() < 0.01, "{d}");
        assert!(p.iter().all(|v| (0.0..=10.0).contains(&v.x) && (0.0..=10.0).contains(&v.y)));
    }

    fn on_circle(p: Vector2, cx: f32, cy: f32, r: f32) -> bool {
        (((p.x - cx).powi(2) + (p.y - cy).powi(2)).sqrt() - r).abs() < 0.01
    }

    #[test]
    fn top_pieces_are_the_original_shoulders() {
        assert_eq!(shoulder_piece(Edge::Top, 10.0, true), shoulder_points(10.0, true));
        assert_eq!(shoulder_piece(Edge::Top, 10.0, false), shoulder_points(10.0, false));
    }

    #[test]
    fn each_edge_fills_along_the_screen_edge_and_hollows_away_from_it() {
        // (edge, first piece?, the screen-edge side's two corners, the hollow's centre)
        let cases = [
            (Edge::Bottom, true, [(0.0, 10.0), (10.0, 10.0)], (0.0, 0.0)),
            (Edge::Left, true, [(0.0, 0.0), (0.0, 10.0)], (10.0, 0.0)),
            (Edge::Left, false, [(0.0, 10.0), (0.0, 0.0)], (10.0, 10.0)),
            (Edge::Right, true, [(10.0, 0.0), (10.0, 10.0)], (0.0, 0.0)),
            (Edge::Right, false, [(10.0, 10.0), (10.0, 0.0)], (0.0, 10.0)),
        ];
        for (edge, first, along, (cx, cy)) in cases {
            let p = shoulder_piece(edge, 10.0, first);
            assert_eq!([(p[0].x, p[0].y), (p[1].x, p[1].y)], along, "{edge:?} {first}");
            assert!(on_circle(p[2 + 12], cx, cy, 10.0), "{edge:?} {first}: {:?}", p[14]);
            assert!(p.iter().all(|v| (0.0..=10.0).contains(&v.x) && (0.0..=10.0).contains(&v.y)));
        }
    }

    #[test]
    fn pieces_sit_at_the_two_ends_of_the_body_on_its_edge() {
        // (x, y) as fractions of the island's free room (size - s).
        assert_eq!((shoulder_corner(Edge::Top, true), shoulder_corner(Edge::Top, false)), ((0.0, 0.0), (1.0, 0.0)));
        assert_eq!((shoulder_corner(Edge::Bottom, true), shoulder_corner(Edge::Bottom, false)), ((0.0, 1.0), (1.0, 1.0)));
        assert_eq!((shoulder_corner(Edge::Left, true), shoulder_corner(Edge::Left, false)), ((0.0, 0.0), (0.0, 1.0)));
        assert_eq!((shoulder_corner(Edge::Right, true), shoulder_corner(Edge::Right, false)), ((1.0, 0.0), (1.0, 1.0)));
    }

    #[test]
    fn the_body_runs_past_its_edge_and_between_its_shoulders() {
        let size = Vector2 { x: 100.0, y: 40.0 };
        let v = |x: f32, y: f32| Vector2 { x, y };
        // Top: inset 8 at both ends of x; lifted 12 above y = 0.
        assert_eq!(body_clip(Some(Edge::Top), size, 12.0, 8.0), (v(8.0, -12.0), v(84.0, 52.0)));
        assert_eq!(body_clip(Some(Edge::Bottom), size, 12.0, 8.0), (v(8.0, 0.0), v(84.0, 52.0)));
        let tall = Vector2 { x: 40.0, y: 100.0 };
        assert_eq!(body_clip(Some(Edge::Left), tall, 12.0, 8.0), (v(-12.0, 8.0), v(52.0, 84.0)));
        assert_eq!(body_clip(Some(Edge::Right), tall, 12.0, 8.0), (v(0.0, 8.0), v(52.0, 84.0)));
        // Floating: the whole island, all corners round.
        assert_eq!(body_clip(None, size, 12.0, 0.0), (v(0.0, 0.0), size));
    }

    #[test]
    fn right_shoulder_mirrors_the_left() {
        let l = shoulder_points(10.0, true);
        let r = shoulder_points(10.0, false);
        for (a, b) in l.iter().zip(&r) {
            assert!((a.x - (10.0 - b.x)).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4);
        }
    }

    #[test]
    fn shoulder_stroke_band_meets_body_border_and_mirrors() {
        let (s, t) = (12.0, 1.0);
        let l = shoulder_stroke_piece(Edge::Top, s, t, true);
        let r = shoulder_stroke_piece(Edge::Top, s, t, false);
        let first_l = l.first().copied().unwrap();
        let last_l = l.last().copied().unwrap();
        assert!((first_l.x - s).abs() < 1e-4 && (first_l.y - s).abs() < 1e-4);
        assert!((last_l.x - (s + t)).abs() < 1e-4 && (last_l.y - s).abs() < 1e-4);
        assert!(l.iter().all(|p| p.x >= -1e-4 && p.x <= s + t + 1e-4 && p.y >= -1e-4 && p.y <= s + 1e-4));
        for (a, b) in l.iter().zip(&r) {
            assert!((a.x - ((s + t) - b.x)).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4);
        }
    }

    #[test]
    fn venom_blob_is_bounded_and_organic() {
        let pts = venom_blob_points(72);
        assert_eq!(pts.len(), 72);
        let mut min_r = f32::MAX;
        let mut max_r = 0.0f32;
        for p in pts {
            let r = (p.x * p.x + p.y * p.y).sqrt();
            assert!((0.45..=1.55).contains(&r), "radius out of range: {r}");
            min_r = min_r.min(r);
            max_r = max_r.max(r);
        }
        assert!(max_r - min_r > 0.55, "blob should have dramatic organic tendrils: {min_r}..{max_r}");
    }
}
