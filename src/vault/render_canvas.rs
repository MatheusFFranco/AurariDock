//! GPU-accelerated Direct2D renderers for Obsidian `.canvas` boards and
//! Local/Global Force-Directed Graph Views using `Camera2D` + `Painter::push_transform`.

use std::path::Path;

use windows::Foundation::Numerics::Vector2;

use crate::config::{Rgba, Theme};
use crate::layout::RectF;
use crate::ui::camera::Camera2D;
use crate::ui::painter::{Align, Painter, RichSpan, TextStyle};
use crate::vault::canvas::{CanvasDoc, CanvasNode, best_sides, canvas_color_rgba, edge_bezier, node_anchor};
use crate::vault::graph::ForceGraph;
use crate::vault::render_md::BitmapCache;
use crate::vault::{FileKind, VaultIndex};


fn blend_opaque(base: Rgba, tint: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| ((a as f32) * (1.0 - t) + (b as f32) * t).round().clamp(0.0, 255.0) as u8;
    Rgba(mix(base.0, tint.0), mix(base.1, tint.1), mix(base.2, tint.2), 0xFF)
}

/// Solid (non-glass) board background derived from the active app theme.
pub fn opaque_board_bg(theme: &Theme) -> Rgba {
    Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xFF)
}

/// Solid (non-glass) card surface derived from the active app theme.
pub fn opaque_card_bg(theme: &Theme) -> Rgba {
    if theme.tint.is_light() {
        Rgba(0xFF, 0xFF, 0xFF, 0xFF)
    } else {
        Rgba(
            theme.tint.0.saturating_add(18),
            theme.tint.1.saturating_add(20),
            theme.tint.2.saturating_add(26),
            0xFF,
        )
    }
}

/// Solid (non-glass) chrome background for toolbar, sidebar, badges, and menus.
pub fn opaque_surface_bg(theme: &Theme) -> Rgba {
    if theme.tint.is_light() {
        Rgba(
            theme.tint.0.saturating_sub(10),
            theme.tint.1.saturating_sub(10),
            theme.tint.2.saturating_sub(8),
            0xFF,
        )
    } else {
        Rgba(
            theme.tint.0.saturating_add(8),
            theme.tint.1.saturating_add(9),
            theme.tint.2.saturating_add(13),
            0xFF,
        )
    }
}

fn draw_arrowhead(p: &mut Painter, tip: (f32, f32), from_ctrl: (f32, f32), size: f32, col: Rgba) {
    let dx = tip.0 - from_ctrl.0;
    let dy = tip.1 - from_ctrl.1;
    let len = dx.hypot(dy);
    if len < 0.001 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let px = -uy;
    let py = ux;
    let back_x = tip.0 - ux * size;
    let back_y = tip.1 - uy * size;
    let wing = size * 0.48;
    p.fill_polygon(
        &[
            Vector2 { x: tip.0, y: tip.1 },
            Vector2 { x: back_x + px * wing, y: back_y + py * wing },
            Vector2 { x: back_x - px * wing, y: back_y - py * wing },
        ],
        col,
    );
}

fn push_u16(plain: &mut String, utf16_pos: &mut u32, s: &str) {
    plain.push_str(s);
    *utf16_pos += s.encode_utf16().count() as u32;
}

/// Converts simple card Markdown (`#`, `##`, `###`, `**bold**`, `*italic*`, `- list`)
/// into plain display text + DirectWrite UTF-16 `RichSpan`s.
pub fn parse_card_markdown(raw: &str) -> (String, Vec<RichSpan>) {
    let mut plain = String::with_capacity(raw.len());
    let mut spans = Vec::new();
    let mut utf16_pos: u32 = 0;

    for (line_idx, raw_line) in raw.split('\n').enumerate() {
        if line_idx > 0 {
            push_u16(&mut plain, &mut utf16_pos, "\n");
        }
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim_start();
        let (heading_size, mut rest) = if let Some(h) = trimmed.strip_prefix("### ") {
            (Some(13.5), h)
        } else if let Some(h) = trimmed.strip_prefix("## ") {
            (Some(14.5), h)
        } else if let Some(h) = trimmed.strip_prefix("# ") {
            (Some(16.0), h)
        } else {
            (None, line)
        };

        if heading_size.is_none()
            && let Some(item) = trimmed.strip_prefix("- ")
        {
            let indent = &line[..line.len() - trimmed.len()];
            push_u16(&mut plain, &mut utf16_pos, indent);
            push_u16(&mut plain, &mut utf16_pos, "• ");
            rest = item;
        }

        let line_start = utf16_pos;
        let mut i = 0;
        while i < rest.len() {
            let s = &rest[i..];
            if let Some(after) = s.strip_prefix("***")
                && let Some(end) = after.find("***")
                && end > 0
            {
                let inner = &after[..end];
                let start = utf16_pos;
                push_u16(&mut plain, &mut utf16_pos, inner);
                spans.push(RichSpan {
                    start_utf16: start,
                    len_utf16: utf16_pos - start,
                    bold: true,
                    italic: true,
                    size: None,
                });
                i += 3 + end + 3;
                continue;
            }
            if let Some(after) = s.strip_prefix("**")
                && let Some(end) = after.find("**")
                && end > 0
            {
                let inner = &after[..end];
                let start = utf16_pos;
                push_u16(&mut plain, &mut utf16_pos, inner);
                spans.push(RichSpan {
                    start_utf16: start,
                    len_utf16: utf16_pos - start,
                    bold: true,
                    italic: false,
                    size: None,
                });
                i += 2 + end + 2;
                continue;
            }
            if let Some(after) = s.strip_prefix('*')
                && !after.starts_with('*')
                && let Some(end) = after.find('*')
                && end > 0
            {
                let inner = &after[..end];
                let start = utf16_pos;
                push_u16(&mut plain, &mut utf16_pos, inner);
                spans.push(RichSpan {
                    start_utf16: start,
                    len_utf16: utf16_pos - start,
                    bold: false,
                    italic: true,
                    size: None,
                });
                i += 1 + end + 1;
                continue;
            }
            let ch = s.chars().next().unwrap();
            let next = i + ch.len_utf8();
            push_u16(&mut plain, &mut utf16_pos, &rest[i..next]);
            i = next;
        }

        if let Some(sz) = heading_size
            && utf16_pos > line_start
        {
            spans.push(RichSpan {
                start_utf16: line_start,
                len_utf16: utf16_pos - line_start,
                bold: true,
                italic: false,
                size: Some(sz),
            });
        }
    }

    (plain, spans)
}

/// Infinite world-space dot grid clipped to `viewport`.
pub fn draw_dot_grid(p: &mut Painter, viewport: RectF, cam: &Camera2D, theme: &Theme) {
    let vis = cam.visible_world_rect(viewport);
    let step = if cam.zoom < 0.25 {
        160.0
    } else if cam.zoom < 0.55 {
        80.0
    } else {
        28.0
    };
    let r = (1.3 / cam.zoom.sqrt()).clamp(0.8, 3.6);
    let dot_c = theme.text.with_alpha(if theme.tint.is_light() { 0x30 } else { 0x26 });
    p.dot_grid(vis, step, r, dot_c);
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
    hovered: Option<usize>,
    root: &Path,
    index: &VaultIndex,
    bitmaps: &mut BitmapCache,
    theme: &Theme,
) {
    let light = theme.tint.is_light();
    let board_bg = opaque_board_bg(theme);
    let card_bg = opaque_card_bg(theme);
    let surface_bg = opaque_surface_bg(theme);

    p.push_clip(viewport);
    p.round_rect(viewport, 0.0, board_bg);
    p.set_text_aa_grayscale(true);
    let prev = p.push_transform(cam.matrix());

    draw_dot_grid(p, viewport, cam, theme);

    // Layer 1: Groups
    for (idx, n) in doc.nodes.iter().enumerate() {
        if n.node_type != "group" {
            continue;
        }
        let r = RectF { x: n.x, y: n.y, w: n.width, h: n.height };
        if !cam.is_visible(r, viewport) {
            continue;
        }
        let screen_w = r.w * cam.zoom;
        let screen_h = r.h * cam.zoom;
        let accent = n.color.as_deref().and_then(canvas_color_rgba).unwrap_or(theme.subtext);
        let is_sel = selected == Some(idx);
        let group_fill = blend_opaque(board_bg, accent, if is_sel { 0.18 } else { 0.11 });
        let group_stroke = ((if is_sel { 2.2 } else { 1.3 }) / cam.zoom).clamp(1.1, 7.0);
        p.round_rect(r, 16.0, group_fill);
        p.round_rect_stroke(r, 16.0, group_stroke, accent.with_alpha(if is_sel { 0xDD } else { 0x77 }));
        if screen_w >= 24.0
            && screen_h >= 16.0
            && let Some(lbl) = &n.label
        {
            p.text(
                lbl,
                RectF { x: r.x + 12.0, y: r.y + 6.0, w: (r.w - 24.0).max(20.0), h: 20.0 },
                &TextStyle { size: 12.5, weight: 700, color: accent, ..TextStyle::default() },
            );
        }
    }

    // Layer 2: Bézier edges & arrowheads (O(N + E) via lookup map)
    let node_map: std::collections::HashMap<&str, &CanvasNode> = doc.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let arrow_size = (10.0 / cam.zoom.sqrt()).clamp(7.0, 20.0);
    let edge_w = (2.0 / cam.zoom.sqrt()).clamp(1.4, 5.0);
    for edge in &doc.edges {
        let Some(&from) = node_map.get(edge.from_node.as_str()) else { continue };
        let Some(&to) = node_map.get(edge.to_node.as_str()) else { continue };
        let [p0, p1, p2, p3] = edge_bezier(from, to, edge);
        let min_x = p0.0.min(p1.0).min(p2.0).min(p3.0) - 24.0;
        let max_x = p0.0.max(p1.0).max(p2.0).max(p3.0) + 24.0;
        let min_y = p0.1.min(p1.1).min(p2.1).min(p3.1) - 24.0;
        let max_y = p0.1.max(p1.1).max(p2.1).max(p3.1) + 24.0;
        if !cam.is_visible(RectF { x: min_x, y: min_y, w: max_x - min_x, h: max_y - min_y }, viewport) {
            continue;
        }
        let col = edge.color.as_deref().and_then(canvas_color_rgba).unwrap_or_else(|| theme.accent.with_alpha(0xE0));
        p.bezier(p0, p1, p2, p3, edge_w, col);
        if edge.to_end.as_deref() != Some("none") {
            let ctrl = if (p3.0 - p2.0).hypot(p3.1 - p2.1) > 0.5 { p2 } else { p0 };
            draw_arrowhead(p, p3, ctrl, arrow_size, col);
        }
        if edge.from_end.as_deref() == Some("arrow") {
            let ctrl = if (p0.0 - p1.0).hypot(p0.1 - p1.1) > 0.5 { p1 } else { p3 };
            draw_arrowhead(p, p0, ctrl, arrow_size, col);
        }
        if cam.zoom >= 0.15
            && let Some(lbl) = edge.label.as_deref().filter(|s| !s.trim().is_empty())
        {
            let mx = 0.125 * p0.0 + 0.375 * p1.0 + 0.375 * p2.0 + 0.125 * p3.0;
            let my = 0.125 * p0.1 + 0.375 * p1.1 + 0.375 * p2.1 + 0.125 * p3.1;
            let lr = RectF { x: mx - 54.0, y: my - 10.0, w: 108.0, h: 20.0 };
            let is_hw = p.style().style == crate::config::VisualStyle::Hardware;
            let lbl_r = if is_hw { 4.0 } else { 10.0 };
            let lbl_border = if is_hw { Rgba(0xA2, 0xA5, 0xAD, 0xA8) } else { theme.text.with_alpha(0x26) };
            p.round_rect(lr, lbl_r, surface_bg);
            p.round_rect_stroke(lr, lbl_r, 1.0, lbl_border);
            p.text(lbl, lr, &TextStyle { size: 11.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() });
        }
    }

    // Layer 3: Regular opaque cards (`text`, `file`, `link`)
    let style_kind = p.style().style;
    let card_r = match style_kind {
        crate::config::VisualStyle::Hardware => 4.0,
        crate::config::VisualStyle::Zen => 8.0,
        crate::config::VisualStyle::Spatial => 14.0,
        crate::config::VisualStyle::Obsidian => 12.0,
    };
    for (idx, n) in doc.nodes.iter().enumerate() {
        if n.node_type == "group" {
            continue;
        }
        let r = RectF { x: n.x, y: n.y, w: n.width, h: n.height };
        if !cam.is_visible(r, viewport) {
            continue;
        }
        let screen_w = r.w * cam.zoom;
        let screen_h = r.h * cam.zoom;
        let card_col = n.color.as_deref().and_then(canvas_color_rgba);
        let is_sel = selected == Some(idx);
        let is_hov = hovered == Some(idx) && !is_sel;
        let fill = card_col.map_or(card_bg, |c| blend_opaque(card_bg, c, if light { 0.16 } else { 0.24 }));
        let border = if is_sel {
            theme.accent
        } else if is_hov {
            theme.accent.with_alpha(0xA8)
        } else {
            card_col.map_or_else(
                || {
                    if style_kind == crate::config::VisualStyle::Hardware {
                        Rgba(0xA2, 0xA5, 0xAD, 0xA8)
                    } else {
                        theme.text.with_alpha(if light { 0x38 } else { 0x42 })
                    }
                },
                |c| c.with_alpha(0xCC),
            )
        };
        let border_w = if is_sel {
            (2.4 / cam.zoom).clamp(2.0, 8.0)
        } else if is_hov {
            (1.8 / cam.zoom).clamp(1.4, 7.0)
        } else {
            (1.3 / cam.zoom).clamp(1.1, 6.0)
        };

        // 2-layer soft dark offset elevation shadow behind cards
        if screen_w >= 14.0 && screen_h >= 12.0 {
            let s1 = (2.5 / cam.zoom).clamp(2.0, 10.0);
            let s2 = (6.0 / cam.zoom).clamp(4.0, 22.0);
            let a1 = if light { 0x12 } else { 0x2A };
            let a2 = if light { 0x0C } else { 0x1A };
            p.round_rect(RectF { x: r.x + s2 * 0.35, y: r.y + s2, w: r.w, h: r.h }, card_r, Rgba(0, 0, 0, a2));
            p.round_rect(RectF { x: r.x + s1 * 0.25, y: r.y + s1, w: r.w, h: r.h }, card_r, Rgba(0, 0, 0, a1));
        }

        p.round_rect(r, card_r, fill);
        if let Some(c) = card_col {
            let bar_h = (3.5 / cam.zoom.sqrt()).clamp(2.5, 9.0);
            if r.w > 24.0 && r.h > bar_h + 10.0 {
                p.round_rect(RectF { x: r.x + 12.0, y: r.y + 4.0, w: r.w - 24.0, h: bar_h }, bar_h / 2.0, c.with_alpha(0xE6));
            }
        }
        p.round_rect_stroke(r, card_r, border_w, border);

        let top_pad = if card_col.is_some() { 13.0 } else { 11.0 };
        let inner = RectF {
            x: r.x + 11.0,
            y: r.y + top_pad,
            w: (r.w - 22.0).max(8.0),
            h: (r.h - top_pad - 10.0).max(8.0),
        };
        match n.node_type.as_str() {
            "text" => {
                if screen_w >= 12.0 && screen_h >= 10.0 {
                    let raw = n.text.as_deref().unwrap_or("");
                    let st = TextStyle { size: 12.5, color: theme.text, ..TextStyle::default() };
                    let (plain, spans) = parse_card_markdown(raw);
                    if let Some(layout) = p.rich_lines(&plain, inner.w.max(20.0), &st, &spans) {
                        p.push_clip(inner);
                        p.draw_lines(&layout, inner.x, inner.y, theme.text);
                        p.pop_clip();
                    }
                }
            }
            "file" => {
                let rel = n.file.as_deref().unwrap_or("");
                let kind = FileKind::from_path(Path::new(rel));
                if kind == FileKind::Image
                    && screen_w >= 8.0
                    && screen_h >= 8.0
                    && let Some(bmp) = bitmaps.get_or_load(&p.ctx, root, index, rel, 640)
                {
                    p.image(bmp, r.inset(4.0), (card_r - 3.0).max(2.0));
                } else if screen_w >= 16.0 && screen_h >= 12.0 {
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
                if screen_w >= 16.0 && screen_h >= 12.0 {
                    let url = n.url.as_deref().unwrap_or("");
                    p.icon('\u{E71B}', RectF { x: inner.x, y: inner.y, w: 18.0, h: 20.0 }, 14.0, theme.accent);
                    p.text(url, RectF { x: inner.x + 24.0, y: inner.y, w: (inner.w - 24.0).max(20.0), h: 20.0 }, &TextStyle { size: 12.0, color: theme.accent, ..TextStyle::default() });
                }
            }
            _ => {}
        }
    }

    p.pop_transform(prev);
    p.set_text_aa_grayscale(false);
    p.pop_clip();
}

/// Draws a live Bézier + arrowhead preview while linking one card to another.
pub fn draw_connecting_preview(
    p: &mut Painter,
    viewport: RectF,
    cam: &Camera2D,
    from: &CanvasNode,
    to_world: (f32, f32),
    snap_to: Option<&CanvasNode>,
    theme: &Theme,
) {
    p.push_clip(viewport);
    let prev = p.push_transform(cam.matrix());
    let (p0, p1, p2, p3) = if let Some(target) = snap_to {
        let (fs, ts) = best_sides(from, target);
        let a = node_anchor(from, fs);
        let b = node_anchor(target, ts);
        let span = ((b.0 - a.0).hypot(b.1 - a.1) * 0.45).clamp(36.0, 200.0);
        let off = |s| match s {
            crate::vault::canvas::CanvasSide::Top => (0.0, -span),
            crate::vault::canvas::CanvasSide::Right => (span, 0.0),
            crate::vault::canvas::CanvasSide::Bottom => (0.0, span),
            crate::vault::canvas::CanvasSide::Left => (-span, 0.0),
        };
        let (ox1, oy1) = off(fs);
        let (ox2, oy2) = off(ts);
        (a, (a.0 + ox1, a.1 + oy1), (b.0 + ox2, b.1 + oy2), b)
    } else {
        let cx = from.x + from.width / 2.0;
        let cy = from.y + from.height / 2.0;
        let fs = if (to_world.0 - cx).abs() >= (to_world.1 - cy).abs() {
            if to_world.0 >= cx { crate::vault::canvas::CanvasSide::Right } else { crate::vault::canvas::CanvasSide::Left }
        } else if to_world.1 >= cy {
            crate::vault::canvas::CanvasSide::Bottom
        } else {
            crate::vault::canvas::CanvasSide::Top
        };
        let a = node_anchor(from, fs);
        let span = ((to_world.0 - a.0).hypot(to_world.1 - a.1) * 0.4).clamp(30.0, 180.0);
        let (ox, oy) = match fs {
            crate::vault::canvas::CanvasSide::Top => (0.0, -span),
            crate::vault::canvas::CanvasSide::Right => (span, 0.0),
            crate::vault::canvas::CanvasSide::Bottom => (0.0, span),
            crate::vault::canvas::CanvasSide::Left => (-span, 0.0),
        };
        (a, (a.0 + ox, a.1 + oy), to_world, to_world)
    };

    let edge_w = (2.4 / cam.zoom.sqrt()).clamp(1.6, 5.5);
    let arrow_size = (11.0 / cam.zoom.sqrt()).clamp(8.0, 22.0);
    p.bezier(p0, p1, p2, p3, edge_w, theme.accent);
    let ctrl = if (p3.0 - p2.0).hypot(p3.1 - p2.1) > 0.5 { p2 } else { p0 };
    draw_arrowhead(p, p3, ctrl, arrow_size, theme.accent);

    p.pop_transform(prev);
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
    p.round_rect(viewport, 0.0, opaque_board_bg(theme));
    p.set_text_aa_grayscale(true);
    let prev = p.push_transform(cam.matrix());

    draw_dot_grid(p, viewport, cam, theme);

    let focus = hovered.or(selected);
    let edge_w = (1.3 / cam.zoom.sqrt()).clamp(0.8, 2.5);
    for e in &graph.edges {
        let (Some(a), Some(b)) = (graph.nodes.get(e.from), graph.nodes.get(e.to)) else { continue };
        let lit = focus.is_some_and(|f| f == e.from || f == e.to);
        let col = if lit { theme.accent.with_alpha(0xCC) } else { theme.text.with_alpha(0x26) };
        p.line((a.x, a.y), (b.x, b.y), if lit { edge_w * 1.4 } else { edge_w }, col);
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
                    theme.text.with_alpha(0xCC)
                }
            }
            FileKind::Canvas => Rgba(0xFF, 0xC4, 0x5A, 0xFF),
            FileKind::Image | FileKind::Pdf => Rgba(0x63, 0xD2, 0xFF, 0xFF),
            FileKind::Other => theme.subtext,
        };

        if is_active || is_focus {
            p.circle(n.x, n.y, r + 5.0, base_col.with_alpha(0x3A));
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
            draw_canvas_board(p, vp, &cam, &doc, Some(0), None, &root, &index, &mut cache, &theme);
        });
        assert!(px1.iter().any(|&v| v != 0));

        let px2 = shot::drawn(&dev, (640, 420), 1.0, (0, 0), Rgba(0x12, 0x14, 0x1C, 0xFF), |p| {
            draw_force_graph(p, vp, &Camera2D { offset_x: 320.0, offset_y: 210.0, zoom: 1.0 }, &g, Some("a.md"), Some(0), None, &theme);
        });
        assert!(px2.iter().any(|&v| v != 0));
    }

    #[test]
    fn parse_card_markdown_extracts_headings_bold_italic_and_lists() {
        let (plain, spans) = parse_card_markdown("# Title\n- **Bold** and *Italic*");
        assert_eq!(plain, "Title\n• Bold and Italic");
        assert!(spans.iter().any(|s| s.bold && s.size == Some(16.0)));
        assert!(spans.iter().any(|s| s.bold && !s.italic && s.size.is_none()));
        assert!(spans.iter().any(|s| s.italic && !s.bold && s.size.is_none()));
    }
}
