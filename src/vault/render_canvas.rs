//! GPU-accelerated Direct2D renderers for Obsidian `.canvas` boards and
//! Local/Global Force-Directed Graph Views using `Camera2D` + `Painter::push_transform`.

use std::path::Path;

use crate::config::{Rgba, Theme};
use crate::layout::RectF;
use crate::ui::camera::{Camera2D, Lod};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::vault::canvas::{CanvasDoc, canvas_color_rgba, edge_bezier};
use crate::vault::graph::ForceGraph;
use crate::vault::render_md::BitmapCache;
use crate::vault::{FileKind, VaultIndex};

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

/// Infinite world-space dot grid clipped to `viewport`.
pub fn draw_dot_grid(p: &mut Painter, viewport: RectF, cam: &Camera2D, theme: &Theme) {
    let vis = cam.visible_world_rect(viewport);
    let step = if cam.zoom < 0.35 {
        112.0
    } else if cam.zoom < 0.70 {
        56.0
    } else {
        28.0
    };
    let start_x = (vis.x / step).floor() * step;
    let start_y = (vis.y / step).floor() * step;
    let end_x = vis.x + vis.w + step;
    let end_y = vis.y + vis.h + step;
    let cols = ((end_x - start_x) / step).ceil().clamp(0.0, 120.0) as i32;
    let rows = ((end_y - start_y) / step).ceil().clamp(0.0, 120.0) as i32;
    let r = (1.3 / cam.zoom.sqrt()).clamp(0.8, 3.2);
    let dot_c = faint(theme.text, 0x22);

    for iy in 0..=rows {
        let wy = start_y + iy as f32 * step;
        for ix in 0..=cols {
            let wx = start_x + ix as f32 * step;
            p.circle(wx, wy, r, dot_c);
        }
    }
}

/// Computes the bounding world rectangle enclosing all nodes in a `.canvas` document.
pub fn canvas_bounds(doc: &CanvasDoc) -> RectF {
    let Some(first) = doc.nodes.first() else {
        return RectF { x: -200.0, y: -150.0, w: 400.0, h: 300.0 };
    };
    let mut min_x = first.x;
    let mut min_y = first.y;
    let mut max_x = first.x + first.width;
    let mut max_y = first.y + first.height;
    for n in &doc.nodes[1..] {
        min_x = min_x.min(n.x);
        min_y = min_y.min(n.y);
        max_x = max_x.max(n.x + n.width);
        max_y = max_y.max(n.y + n.height);
    }
    RectF { x: min_x, y: min_y, w: (max_x - min_x).max(120.0), h: (max_y - min_y).max(120.0) }
}

/// Draws an Obsidian `.canvas` board in GPU world coordinates with viewport culling & LOD.
#[allow(clippy::too_many_arguments)]
pub fn draw_canvas_board(
    p: &mut Painter,
    viewport: RectF,
    cam: &Camera2D,
    doc: &CanvasDoc,
    selected: Option<usize>,
    root: &Path,
    index: &VaultIndex,
    bitmaps: &mut BitmapCache,
    theme: &Theme,
) {
    p.push_clip(viewport);
    p.set_text_aa_grayscale(true);
    let prev = p.push_transform(cam.matrix());

    draw_dot_grid(p, viewport, cam, theme);
    let lod = cam.lod();

    // Layer 1: Groups
    for (idx, n) in doc.nodes.iter().enumerate() {
        if n.node_type != "group" {
            continue;
        }
        let r = RectF { x: n.x, y: n.y, w: n.width, h: n.height };
        if !cam.is_visible(r, viewport) {
            continue;
        }
        let accent = n.color.as_deref().and_then(canvas_color_rgba).unwrap_or(theme.subtext);
        let is_sel = selected == Some(idx);
        p.round_rect(r, 16.0, faint(accent, if is_sel { 0x1F } else { 0x12 }));
        p.round_rect_stroke(r, 16.0, if is_sel { 2.0 } else { 1.2 }, faint(accent, if is_sel { 0xCC } else { 0x55 }));
        if lod != Lod::BlocksOnly
            && let Some(lbl) = &n.label
        {
            p.text(
                lbl,
                RectF { x: r.x + 12.0, y: r.y + 6.0, w: (r.w - 24.0).max(20.0), h: 20.0 },
                &TextStyle { size: 12.5, weight: 700, color: accent, ..TextStyle::default() },
            );
        }
    }

    // Layer 2: Bézier edges
    for edge in &doc.edges {
        let Some(from) = doc.nodes.iter().find(|n| n.id == edge.from_node) else { continue };
        let Some(to) = doc.nodes.iter().find(|n| n.id == edge.to_node) else { continue };
        let [p0, p1, p2, p3] = edge_bezier(from, to, edge);
        let min_x = p0.0.min(p1.0).min(p2.0).min(p3.0) - 16.0;
        let max_x = p0.0.max(p1.0).max(p2.0).max(p3.0) + 16.0;
        let min_y = p0.1.min(p1.1).min(p2.1).min(p3.1) - 16.0;
        let max_y = p0.1.max(p1.1).max(p2.1).max(p3.1) + 16.0;
        if !cam.is_visible(RectF { x: min_x, y: min_y, w: max_x - min_x, h: max_y - min_y }, viewport) {
            continue;
        }
        let col = edge.color.as_deref().and_then(canvas_color_rgba).unwrap_or_else(|| faint(theme.accent, 0xCC));
        p.bezier(p0, p1, p2, p3, (2.2 / cam.zoom.sqrt()).clamp(1.2, 4.0), col);
        p.circle(p3.0, p3.1, 4.0, col);
        if lod == Lod::Full
            && let Some(lbl) = edge.label.as_deref().filter(|s| !s.trim().is_empty())
        {
            let mx = 0.125 * p0.0 + 0.375 * p1.0 + 0.375 * p2.0 + 0.125 * p3.0;
            let my = 0.125 * p0.1 + 0.375 * p1.1 + 0.375 * p2.1 + 0.125 * p3.1;
            let lr = RectF { x: mx - 54.0, y: my - 10.0, w: 108.0, h: 20.0 };
            p.round_rect(lr, 10.0, Rgba(0x12, 0x14, 0x1C, 0xDD));
            p.text(lbl, lr, &TextStyle { size: 11.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() });
        }
    }

    // Layer 3: Regular cards (`text`, `file`, `link`)
    for (idx, n) in doc.nodes.iter().enumerate() {
        if n.node_type == "group" {
            continue;
        }
        let r = RectF { x: n.x, y: n.y, w: n.width, h: n.height };
        if !cam.is_visible(r, viewport) {
            continue;
        }
        let card_col = n.color.as_deref().and_then(canvas_color_rgba);
        let is_sel = selected == Some(idx);
        let fill = match card_col {
            Some(c) => Rgba((c.0 / 5).saturating_add(16), (c.1 / 5).saturating_add(18), (c.2 / 5).saturating_add(24), 0xEE),
            None => Rgba(0x18, 0x1B, 0x26, 0xEE),
        };
        let border = if is_sel {
            theme.accent
        } else {
            card_col.map_or_else(|| faint(theme.text, 0x2A), |c| faint(c, 0x88))
        };

        p.round_rect(r, 12.0, fill);
        if lod != Lod::BlocksOnly {
            p.sheen(RectF { h: r.h.min(28.0), ..r }, 12.0, Rgba(0xFF, 0xFF, 0xFF, 0xFF), 0x10);
        }
        p.round_rect_stroke(r, 12.0, if is_sel { 2.2 } else { 1.1 }, border);

        if lod == Lod::BlocksOnly {
            continue;
        }

        let inner = r.inset(11.0);
        match n.node_type.as_str() {
            "text" => {
                let raw = n.text.as_deref().unwrap_or("");
                if lod == Lod::TitlesOnly {
                    let first = raw.lines().find(|l| !l.trim().is_empty()).unwrap_or("Card");
                    p.text(first.trim_start_matches('#').trim(), inner, &TextStyle { size: 13.0, weight: 600, color: theme.text, ..TextStyle::default() });
                } else {
                    let st = TextStyle { size: 12.5, color: theme.text, ..TextStyle::default() };
                    if let Some(layout) = p.lines(raw, inner.w.max(20.0), &st) {
                        p.push_clip(inner);
                        p.draw_lines(&layout, inner.x, inner.y, theme.text);
                        p.pop_clip();
                    }
                }
            }
            "file" => {
                let rel = n.file.as_deref().unwrap_or("");
                let kind = FileKind::from_path(Path::new(rel));
                if lod == Lod::Full
                    && kind == FileKind::Image
                    && let Some(bmp) = bitmaps.get_or_load(&p.ctx, root, index, rel, 640)
                {
                    p.image(bmp, r.inset(4.0), 9.0);
                } else {
                    let glyph = match kind {
                        FileKind::Markdown => '\u{E70B}',
                        FileKind::Pdf => '\u{EA90}',
                        FileKind::Image => '\u{E91B}',
                        FileKind::Canvas => '\u{E8A9}',
                        FileKind::Other => '\u{E7C3}',
                    };
                    p.icon(glyph, RectF { x: inner.x, y: inner.y, w: 18.0, h: 20.0 }, 14.0, theme.accent);
                    let name = rel.rsplit('/').next().unwrap_or(rel);
                    p.text(name, RectF { x: inner.x + 24.0, y: inner.y, w: (inner.w - 24.0).max(20.0), h: 20.0 }, &TextStyle { size: 12.5, weight: 600, color: theme.text, ..TextStyle::default() });
                }
            }
            "link" => {
                let url = n.url.as_deref().unwrap_or("");
                p.icon('\u{E71B}', RectF { x: inner.x, y: inner.y, w: 18.0, h: 20.0 }, 14.0, theme.accent);
                p.text(url, RectF { x: inner.x + 24.0, y: inner.y, w: (inner.w - 24.0).max(20.0), h: 20.0 }, &TextStyle { size: 12.0, color: theme.accent, ..TextStyle::default() });
            }
            _ => {}
        }
    }

    p.pop_transform(prev);
    p.set_text_aa_grayscale(false);
    p.pop_clip();
}

/// Computes the world bounding rectangle of all nodes in `graph`.
pub fn graph_bounds(graph: &ForceGraph) -> RectF {
    let Some(first) = graph.nodes.first() else {
        return RectF { x: -160.0, y: -120.0, w: 320.0, h: 240.0 };
    };
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (first.x, first.y, first.x, first.y);
    for n in &graph.nodes[1..] {
        min_x = min_x.min(n.x);
        min_y = min_y.min(n.y);
        max_x = max_x.max(n.x);
        max_y = max_y.max(n.y);
    }
    RectF {
        x: min_x - 40.0,
        y: min_y - 40.0,
        w: (max_x - min_x + 80.0).max(200.0),
        h: (max_y - min_y + 80.0).max(160.0),
    }
}

/// Hit-tests a graph node at world point `(wx, wy)`.
pub fn hit_test_graph_node(graph: &ForceGraph, wx: f32, wy: f32, zoom: f32) -> Option<usize> {
    let extra = (8.0 / zoom.max(0.2)).min(24.0);
    for (i, n) in graph.nodes.iter().enumerate().rev() {
        let r = (6.0 + (n.degree as f32).sqrt() * 2.2).clamp(6.0, 15.0) + extra;
        if (n.x - wx).hypot(n.y - wy) <= r {
            return Some(i);
        }
    }
    None
}

/// Draws a Local or Global Force-Directed Vault Graph inside `viewport`.
pub fn draw_force_graph(
    p: &mut Painter,
    viewport: RectF,
    cam: &Camera2D,
    graph: &ForceGraph,
    active_id: Option<&str>,
    hovered: Option<usize>,
    selected: Option<usize>,
    theme: &Theme,
) {
    p.push_clip(viewport);
    p.set_text_aa_grayscale(true);
    let prev = p.push_transform(cam.matrix());

    draw_dot_grid(p, viewport, cam, theme);

    let focus = hovered.or(selected);
    let edge_w = (1.3 / cam.zoom.sqrt()).clamp(0.8, 2.5);
    for e in &graph.edges {
        let (Some(a), Some(b)) = (graph.nodes.get(e.from), graph.nodes.get(e.to)) else { continue };
        let lit = focus.is_some_and(|f| f == e.from || f == e.to);
        let col = if lit { faint(theme.accent, 0xCC) } else { faint(theme.text, 0x26) };
        p.stroke(
            &[
                windows::Foundation::Numerics::Vector2 { x: a.x, y: a.y },
                windows::Foundation::Numerics::Vector2 { x: b.x, y: b.y },
            ],
            if lit { edge_w * 1.4 } else { edge_w },
            col,
        );
    }

    for (i, n) in graph.nodes.iter().enumerate() {
        let r = (6.0 + (n.degree as f32).sqrt() * 2.2).clamp(6.0, 15.0);
        if !cam.is_visible(RectF { x: n.x - 90.0, y: n.y - 40.0, w: 180.0, h: 80.0 }, viewport) {
            continue;
        }
        let is_active = active_id.is_some_and(|id| id.eq_ignore_ascii_case(&n.id));
        let is_focus = focus == Some(i);
        let base_col = match n.kind {
            FileKind::Markdown => {
                if is_active {
                    theme.accent
                } else {
                    Rgba(0xD9, 0xB9, 0xAE, 0xFF)
                }
            }
            FileKind::Canvas => Rgba(0xFF, 0xC4, 0x5A, 0xFF),
            FileKind::Image | FileKind::Pdf => Rgba(0x63, 0xD2, 0xFF, 0xFF),
            FileKind::Other => theme.subtext,
        };

        if is_active || is_focus {
            p.circle(n.x, n.y, r + 5.0, faint(base_col, 0x3A));
        }
        p.circle(n.x, n.y, r, base_col);

        if cam.zoom >= 0.45 || is_focus || is_active {
            let lbl_r = RectF { x: n.x - 76.0, y: n.y + r + 3.0, w: 152.0, h: 16.0 };
            let st = TextStyle {
                size: 11.2,
                weight: if is_focus || is_active { 700 } else { 500 },
                color: if is_focus || is_active { theme.text } else { theme.subtext },
                align: Align::Center,
                ..TextStyle::default()
            };
            p.text(&n.label, lbl_r, &st);
        }
    }

    p.pop_transform(prev);
    p.set_text_aa_grayscale(false);
    p.pop_clip();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::painter::shot;
    use crate::vault::canvas::{CanvasDoc, new_edge, new_text_node};
    use crate::vault::graph::{GraphEdge, GraphNode};

    #[test]
    fn renders_canvas_and_force_graph_and_hit_tests_nodes() {
        let mut doc = CanvasDoc::default();
        let n1 = new_text_node(0.0, 0.0, 220.0, 120.0, "# Palette\nWarm cream + slate");
        let n2 = new_text_node(300.0, 40.0, 220.0, 120.0, "# Layout\n8px spacing grid");
        let edge = new_edge(n1.id.clone(), n2.id.clone());
        doc.nodes.push(n1);
        doc.nodes.push(n2);
        doc.edges.push(edge);

        let b = canvas_bounds(&doc);
        assert!(b.w >= 520.0 && b.h >= 160.0);

        let g = ForceGraph::new(
            vec![
                GraphNode { id: "a.md".into(), label: "A".into(), kind: FileKind::Markdown, x: 0.0, y: 0.0, vx: 0.0, vy: 0.0, degree: 1, pinned: false },
                GraphNode { id: "b.md".into(), label: "B".into(), kind: FileKind::Markdown, x: 0.0, y: 0.0, vx: 0.0, vy: 0.0, degree: 1, pinned: false },
            ],
            vec![GraphEdge { from: 0, to: 1 }],
        );
        assert!(hit_test_graph_node(&g, g.nodes[0].x, g.nodes[0].y, 1.0).is_some());
        assert!(graph_bounds(&g).w >= 200.0);

        let dev = shot::device();
        let theme = Theme::default();
        let mut cam = Camera2D::default();
        let vp = RectF { x: 0.0, y: 0.0, w: 640.0, h: 420.0 };
        cam.fit_bounds(b, vp, 40.0);
        let root = std::env::temp_dir();
        let index = VaultIndex::default();
        let mut cache = BitmapCache::default();

        let px1 = shot::drawn(&dev, (640, 420), 1.0, (0, 0), Rgba(0x12, 0x14, 0x1C, 0xFF), |p| {
            draw_canvas_board(p, vp, &cam, &doc, Some(0), &root, &index, &mut cache, &theme);
        });
        assert!(px1.iter().any(|&v| v != 0));

        let px2 = shot::drawn(&dev, (640, 420), 1.0, (0, 0), Rgba(0x12, 0x14, 0x1C, 0xFF), |p| {
            draw_force_graph(p, vp, &Camera2D { offset_x: 320.0, offset_y: 210.0, zoom: 1.0 }, &g, Some("a.md"), Some(0), None, &theme);
        });
        assert!(px2.iter().any(|&v| v != 0));
    }
}
