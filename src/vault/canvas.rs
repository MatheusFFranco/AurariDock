//! Open JSON Canvas 1.0 (`.canvas`) parser, writer, and spatial geometry helpers.
//!
//! Compatible with Obsidian `.canvas` files (`https://jsoncanvas.org/spec/1.0/`).
//! Preserves unknown fields via `serde(flatten)` so existing Obsidian boards round-trip cleanly.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::Rgba;

/// Anchor side on a canvas node (`top`, `right`, `bottom`, `left`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CanvasSide {
    Top,
    Right,
    Bottom,
    Left,
}

/// One node in a JSON Canvas document (`text`, `file`, `link`, or `group`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasNode {
    pub id: String,
    #[serde(rename = "type")]
    pub node_type: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_style: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One directed/styled connection between two nodes in a JSON Canvas document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasEdge {
    pub id: String,
    pub from_node: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_side: Option<CanvasSide>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_end: Option<String>,
    pub to_node: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_side: Option<CanvasSide>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_end: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Full `.canvas` document.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CanvasDoc {
    pub nodes: Vec<CanvasNode>,
    pub edges: Vec<CanvasEdge>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Maps JSON Canvas color presets (`"1"`..`"6"`) or `#RRGGBB`/`#RRGGBBAA` hex to `Rgba`.
pub fn canvas_color_rgba(spec: &str) -> Option<Rgba> {
    let s = spec.trim();
    match s {
        "1" => return Some(Rgba(0xFB, 0x46, 0x4C, 0xFF)), // Red
        "2" => return Some(Rgba(0xE9, 0x97, 0x3F, 0xFF)), // Orange
        "3" => return Some(Rgba(0xE0, 0xDE, 0x71, 0xFF)), // Yellow
        "4" => return Some(Rgba(0x44, 0xCF, 0x6E, 0xFF)), // Green
        "5" => return Some(Rgba(0x53, 0xDF, 0xDD, 0xFF)), // Cyan
        "6" => return Some(Rgba(0xA8, 0x82, 0xFF, 0xFF)), // Purple
        _ => {}
    }
    let hex = s.strip_prefix('#').unwrap_or(s);
    if hex.len() == 6 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        return Some(Rgba(r, g, b, 0xFF));
    }
    if hex.len() == 8 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
        return Some(Rgba(r, g, b, a));
    }
    None
}

/// Exact world anchor point on one side of `node`.
pub fn node_anchor(node: &CanvasNode, side: CanvasSide) -> (f32, f32) {
    match side {
        CanvasSide::Top => (node.x + node.width / 2.0, node.y),
        CanvasSide::Right => (node.x + node.width, node.y + node.height / 2.0),
        CanvasSide::Bottom => (node.x + node.width / 2.0, node.y + node.height),
        CanvasSide::Left => (node.x, node.y + node.height / 2.0),
    }
}

/// Picks natural exit/entry sides based on relative centers of two nodes.
pub fn best_sides(from: &CanvasNode, to: &CanvasNode) -> (CanvasSide, CanvasSide) {
    let dx = (to.x + to.width / 2.0) - (from.x + from.width / 2.0);
    let dy = (to.y + to.height / 2.0) - (from.y + from.height / 2.0);
    if dx.abs() >= dy.abs() {
        if dx >= 0.0 {
            (CanvasSide::Right, CanvasSide::Left)
        } else {
            (CanvasSide::Left, CanvasSide::Right)
        }
    } else if dy >= 0.0 {
        (CanvasSide::Bottom, CanvasSide::Top)
    } else {
        (CanvasSide::Top, CanvasSide::Bottom)
    }
}

fn side_tangent(side: CanvasSide, dist: f32) -> (f32, f32) {
    match side {
        CanvasSide::Top => (0.0, -dist),
        CanvasSide::Right => (dist, 0.0),
        CanvasSide::Bottom => (0.0, dist),
        CanvasSide::Left => (-dist, 0.0),
    }
}

/// Computes cubic Bézier points `[start, cp1, cp2, end]` in world coordinates for an edge.
pub fn edge_bezier(from: &CanvasNode, to: &CanvasNode, edge: &CanvasEdge) -> [(f32, f32); 4] {
    let (def_from, def_to) = best_sides(from, to);
    let fs = edge.from_side.unwrap_or(def_from);
    let ts = edge.to_side.unwrap_or(def_to);
    let p0 = node_anchor(from, fs);
    let p3 = node_anchor(to, ts);
    let span = ((p3.0 - p0.0).hypot(p3.1 - p0.1) * 0.45).clamp(36.0, 200.0);
    let (ox1, oy1) = side_tangent(fs, span);
    let (ox2, oy2) = side_tangent(ts, span);
    [p0, (p0.0 + ox1, p0.1 + oy1), (p3.0 + ox2, p3.1 + oy2), p3]
}

/// Hit-tests canvas nodes at world point `(wx, wy)`: regular cards first (topmost last), then groups.
pub fn hit_test_node(nodes: &[CanvasNode], wx: f32, wy: f32) -> Option<usize> {
    let contains = |n: &CanvasNode| wx >= n.x && wx <= n.x + n.width && wy >= n.y && wy <= n.y + n.height;
    for (i, n) in nodes.iter().enumerate().rev() {
        if n.node_type != "group" && contains(n) {
            return Some(i);
        }
    }
    for (i, n) in nodes.iter().enumerate().rev() {
        if n.node_type == "group" && contains(n) {
            return Some(i);
        }
    }
    None
}

/// Generates a unique 16-hex-char Obsidian Canvas node/edge ID.
pub fn new_node_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{:016x}", nanos ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15))
}

pub fn new_text_node(x: f32, y: f32, width: f32, height: f32, text: impl Into<String>) -> CanvasNode {
    CanvasNode {
        id: new_node_id(),
        node_type: "text".into(),
        x,
        y,
        width,
        height,
        color: None,
        text: Some(text.into()),
        file: None,
        subpath: None,
        url: None,
        label: None,
        background: None,
        background_style: None,
        extra: Map::new(),
    }
}

pub fn new_file_node(x: f32, y: f32, width: f32, height: f32, file: impl Into<String>) -> CanvasNode {
    CanvasNode {
        id: new_node_id(),
        node_type: "file".into(),
        x,
        y,
        width,
        height,
        color: None,
        text: None,
        file: Some(file.into()),
        subpath: None,
        url: None,
        label: None,
        background: None,
        background_style: None,
        extra: Map::new(),
    }
}

pub fn new_edge(from_node: impl Into<String>, to_node: impl Into<String>) -> CanvasEdge {
    CanvasEdge {
        id: new_node_id(),
        from_node: from_node.into(),
        from_side: None,
        from_end: None,
        to_node: to_node.into(),
        to_side: None,
        to_end: None,
        color: None,
        label: None,
        extra: Map::new(),
    }
}

pub fn new_arrow_edge(from: &CanvasNode, to: &CanvasNode) -> CanvasEdge {
    let (fs, ts) = best_sides(from, to);
    CanvasEdge {
        id: new_node_id(),
        from_node: from.id.clone(),
        from_side: Some(fs),
        from_end: None,
        to_node: to.id.clone(),
        to_side: Some(ts),
        to_end: Some("arrow".into()),
        color: None,
        label: None,
        extra: Map::new(),
    }
}

/// Toggles `# Heading` -> `## Heading` -> plain text on the first non-empty line.
pub fn toggle_card_heading(text: &str) -> String {
    if text.trim().is_empty() {
        return "# Title".to_string();
    }
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    if let Some(line) = lines.iter_mut().find(|l| !l.trim().is_empty()) {
        let trimmed = line.trim_start();
        let indent = &line[..line.len() - trimmed.len()];
        *line = if let Some(rest) = trimmed.strip_prefix("## ") {
            format!("{indent}{rest}")
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            format!("{indent}## {rest}")
        } else if let Some(rest) = trimmed.strip_prefix("### ") {
            format!("{indent}{rest}")
        } else {
            format!("{indent}# {trimmed}")
        };
    }
    lines.join("\n")
}

fn transform_card_lines(text: &str, default_text: &str, f: impl FnOnce(&mut [&mut String])) -> String {
    if text.trim().is_empty() {
        return default_text.to_string();
    }
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let has_body = lines.iter().any(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'));
    let mut targets: Vec<&mut String> = lines
        .iter_mut()
        .filter(|l| !l.trim().is_empty() && (!has_body || !l.trim_start().starts_with('#')))
        .collect();
    if !targets.is_empty() {
        f(&mut targets);
    }
    lines.join("\n")
}

fn is_wrapped_bold(s: &str) -> bool {
    let t = s.trim();
    t.len() >= 4
        && t.starts_with("**")
        && t.ends_with("**")
        && (!t.starts_with("***") || t.len() >= 6)
}

fn is_wrapped_italic(s: &str) -> bool {
    let t = s.trim();
    if t.len() < 2 || !t.starts_with('*') || !t.ends_with('*') {
        return false;
    }
    if t.starts_with("***") && t.ends_with("***") && t.len() >= 6 {
        return true;
    }
    !t.starts_with("**") && !t.ends_with("**")
}

/// Toggles `**bold**` on card content lines (preserving `#` headings if body lines exist).
pub fn toggle_card_bold(text: &str) -> String {
    transform_card_lines(text, "**Bold text**", |targets| {
        let all_bold = targets.iter().all(|l| {
            let t = l.trim();
            let core = t.strip_prefix("# ").or_else(|| t.strip_prefix("## ")).or_else(|| t.strip_prefix("- ")).unwrap_or(t);
            is_wrapped_bold(core)
        });
        for l in targets {
            let trimmed = l.trim().to_string();
            let lead_ws = &l[..l.len() - l.trim_start().len()];
            let (prefix, core) = if let Some(rest) = trimmed.strip_prefix("## ") {
                ("## ", rest)
            } else if let Some(rest) = trimmed.strip_prefix("# ") {
                ("# ", rest)
            } else if let Some(rest) = trimmed.strip_prefix("- ") {
                ("- ", rest)
            } else {
                ("", trimmed.as_str())
            };
            let next_core = if all_bold {
                core.strip_prefix("**").and_then(|s| s.strip_suffix("**")).unwrap_or(core).to_string()
            } else if is_wrapped_bold(core) {
                core.to_string()
            } else {
                format!("**{core}**")
            };
            **l = format!("{lead_ws}{prefix}{next_core}");
        }
    })
}

/// Toggles `*italic*` on card content lines (preserving `#` headings if body lines exist).
pub fn toggle_card_italic(text: &str) -> String {
    transform_card_lines(text, "*Italic text*", |targets| {
        let all_italic = targets.iter().all(|l| {
            let t = l.trim();
            let core = t.strip_prefix("# ").or_else(|| t.strip_prefix("## ")).or_else(|| t.strip_prefix("- ")).unwrap_or(t);
            is_wrapped_italic(core)
        });
        for l in targets {
            let trimmed = l.trim().to_string();
            let lead_ws = &l[..l.len() - l.trim_start().len()];
            let (prefix, core) = if let Some(rest) = trimmed.strip_prefix("## ") {
                ("## ", rest)
            } else if let Some(rest) = trimmed.strip_prefix("# ") {
                ("# ", rest)
            } else if let Some(rest) = trimmed.strip_prefix("- ") {
                ("- ", rest)
            } else {
                ("", trimmed.as_str())
            };
            let next_core = if all_italic {
                core.strip_prefix('*').and_then(|s| s.strip_suffix('*')).unwrap_or(core).to_string()
            } else if is_wrapped_italic(core) {
                core.to_string()
            } else {
                format!("*{core}*")
            };
            **l = format!("{lead_ws}{prefix}{next_core}");
        }
    })
}

/// Toggles `- ` list prefixes on card content lines.
pub fn toggle_card_list(text: &str) -> String {
    transform_card_lines(text, "- Item", |targets| {
        let all_list = targets.iter().all(|l| l.trim_start().starts_with("- "));
        for l in targets {
            let trimmed = l.trim_start().to_string();
            let indent = &l[..l.len() - trimmed.len()];
            **l = if all_list {
                let rest = trimmed.strip_prefix("- ").unwrap_or(&trimmed);
                format!("{indent}{rest}")
            } else if trimmed.starts_with("- ") {
                format!("{indent}{trimmed}")
            } else {
                format!("{indent}- {trimmed}")
            };
        }
    })
}

pub fn load_canvas(path: &Path) -> Result<CanvasDoc, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    if raw.trim().is_empty() {
        return Ok(CanvasDoc::default());
    }
    serde_json::from_str(&raw).map_err(|e| format!("Invalid .canvas JSON: {e}"))
}

pub fn save_canvas(path: &Path, doc: &CanvasDoc) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(doc).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_json_canvas_preserving_unknown_fields() {
        let raw = r##"{
            "nodes": [
                {"id": "grp1", "type": "group", "x": -40, "y": -40, "width": 500, "height": 300, "label": "UI Study", "customPlugin": 42},
                {"id": "n1", "type": "text", "x": 0, "y": 0, "width": 200, "height": 120, "text": "# Palette", "color": "6"},
                {"id": "n2", "type": "file", "x": 300, "y": 20, "width": 220, "height": 160, "file": "attachments/mood.png", "color": "#D9B9AE"}
            ],
            "edges": [
                {"id": "e1", "fromNode": "n1", "fromSide": "right", "toNode": "n2", "toSide": "left", "label": "inspires"}
            ],
            "boardMeta": "keep-me"
        }"##;
        let doc: CanvasDoc = serde_json::from_str(raw).unwrap();
        assert_eq!(doc.nodes.len(), 3);
        assert_eq!(doc.edges.len(), 1);
        assert_eq!(canvas_color_rgba(doc.nodes[1].color.as_deref().unwrap()), Some(Rgba(0xA8, 0x82, 0xFF, 0xFF)));
        assert_eq!(canvas_color_rgba(doc.nodes[2].color.as_deref().unwrap()), Some(Rgba(0xD9, 0xB9, 0xAE, 0xFF)));

        // Non-group node wins over enclosing group
        assert_eq!(hit_test_node(&doc.nodes, 50.0, 50.0), Some(1));
        assert_eq!(hit_test_node(&doc.nodes, -10.0, -10.0), Some(0));
        assert_eq!(hit_test_node(&doc.nodes, 999.0, 999.0), None);

        let bez = edge_bezier(&doc.nodes[1], &doc.nodes[2], &doc.edges[0]);
        assert_eq!(bez[0], (200.0, 60.0));
        assert_eq!(bez[3], (300.0, 100.0));
        assert!(bez[1].0 > bez[0].0 && bez[2].0 < bez[3].0);

        let saved = serde_json::to_string(&doc).unwrap();
        let doc2: CanvasDoc = serde_json::from_str(&saved).unwrap();
        assert_eq!(doc, doc2);
    }

    #[test]
    fn card_formatting_and_arrow_helpers() {
        assert_eq!(toggle_card_heading(""), "# Title");
        assert_eq!(toggle_card_heading("Hello\nBody"), "# Hello\nBody");
        assert_eq!(toggle_card_heading("# Hello\nBody"), "## Hello\nBody");
        assert_eq!(toggle_card_heading("## Hello\nBody"), "Hello\nBody");

        assert_eq!(toggle_card_bold("Notes"), "**Notes**");
        assert_eq!(toggle_card_bold("**Notes**"), "Notes");
        assert_eq!(toggle_card_bold("# Title\nBody"), "# Title\n**Body**");

        assert_eq!(toggle_card_italic("Notes"), "*Notes*");
        assert_eq!(toggle_card_italic("*Notes*"), "Notes");
        assert_eq!(toggle_card_italic("**Notes**"), "***Notes***");
        assert_eq!(toggle_card_italic("***Notes***"), "**Notes**");

        assert_eq!(toggle_card_list("# Title\nOne\nTwo"), "# Title\n- One\n- Two");
        assert_eq!(toggle_card_list("# Title\n- One\n- Two"), "# Title\nOne\nTwo");

        let a = new_text_node(0.0, 0.0, 200.0, 100.0, "A");
        let b = new_text_node(320.0, 0.0, 200.0, 100.0, "B");
        let arrow = new_arrow_edge(&a, &b);
        assert_eq!(arrow.to_end.as_deref(), Some("arrow"));
        assert_eq!(arrow.from_side, Some(CanvasSide::Right));
        assert_eq!(arrow.to_side, Some(CanvasSide::Left));
    }
}
