//! Lightweight clipboard text transforms (pure Rust, zero new crates):
//! JSON pretty-printing, HTML -> Markdown conversion, and Canvas card capture.

use std::path::Path;

use crate::vault::canvas::{CanvasDoc, load_canvas, new_text_node, save_canvas};

pub const CAPTURE_CANVAS: &str = "Capturas.canvas";

/// Returns true when `s` is valid JSON object/array text.
pub fn is_likely_json(s: &str) -> bool {
    let t = s.trim();
    if !(t.starts_with('{') || t.starts_with('[')) {
        return false;
    }
    serde_json::from_str::<serde_json::Value>(t).is_ok()
}

/// Pretty-prints JSON text with 2-space indentation.
pub fn format_json(s: &str) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_str(s.trim()).map_err(|e| format!("JSON inválido: {e}"))?;
    serde_json::to_string_pretty(&v).map_err(|e| format!("Erro ao formatar JSON: {e}"))
}

/// Returns true when `s` looks like HTML markup with common tags.
pub fn is_likely_html(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    if !lower.contains('<') || !lower.contains('>') {
        return false;
    }
    const TAGS: &[&str] = &[
        "<p>", "<p ", "<div", "<a ", "<h1>", "<h2>", "<h3>", "<h4>", "<h5>", "<h6>",
        "<h1 ", "<h2 ", "<h3 ", "<h4 ", "<h5 ", "<h6 ",
        "<ul", "<ol", "<li", "<span", "<strong", "<em", "<b>", "<i>", "<br",
        "<table", "<code", "<pre",
    ];
    TAGS.iter().any(|tag| lower.contains(tag))
}

fn decode_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Removes `<tag ...>...</tag>` blocks case-insensitively.
fn strip_block(input: &str, tag: &str) -> String {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = String::with_capacity(input.len());
    let mut lower = input.to_ascii_lowercase();
    let mut cur = input;
    while let Some(start) = lower.find(&open) {
        out.push_str(&cur[..start]);
        let after_start = &lower[start..];
        let Some(end_rel) = after_start.find(&close) else {
            return out;
        };
        let next_idx = start + end_rel + close.len();
        cur = &cur[next_idx..];
        lower = cur.to_ascii_lowercase();
    }
    out.push_str(cur);
    out
}

/// Converts anchor tags `<a ... href="url">label</a>` into `[label](url)`.
fn convert_links(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.to_ascii_lowercase().find("<a ") {
        out.push_str(&rest[..pos]);
        let after_a = &rest[pos..];
        let Some(open_end) = after_a.find('>') else {
            out.push_str(after_a);
            return out;
        };
        let tag_head = &after_a[..open_end + 1];
        let after_head = &after_a[open_end + 1..];
        let Some(close_pos) = after_head.to_ascii_lowercase().find("</a>") else {
            out.push_str(after_a);
            return out;
        };
        let label_raw = &after_head[..close_pos];
        let href = extract_href(tag_head);
        if let Some(url) = href {
            let clean_label = strip_tags(label_raw).trim().to_string();
            let text = if clean_label.is_empty() { url.clone() } else { clean_label };
            out.push_str(&format!("[{text}]({url})"));
        } else {
            out.push_str(label_raw);
        }
        rest = &after_head[close_pos + 4..];
    }
    out.push_str(rest);
    out
}

fn extract_href(tag_head: &str) -> Option<String> {
    let lower = tag_head.to_ascii_lowercase();
    let idx = lower.find("href=")?;
    let val = tag_head[idx + 5..].trim_start();
    if let Some(q) = val.chars().next().filter(|&c| c == '"' || c == '\'') {
        let inner = &val[1..];
        let end = inner.find(q)?;
        Some(inner[..end].trim().to_string())
    } else {
        let end = val.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(val.len());
        let url = val[..end].trim();
        (!url.is_empty()).then(|| url.to_string())
    }
}

fn strip_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

fn replace_ci(input: &str, needle: &str, replacement: &str) -> String {
    let n_lower = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.to_ascii_lowercase().find(&n_lower) {
        out.push_str(&rest[..pos]);
        out.push_str(replacement);
        rest = &rest[pos + needle.len()..];
    }
    out.push_str(rest);
    out
}

/// Converts simple HTML markup into clean readable Markdown.
pub fn html_to_markdown(html: &str) -> String {
    let mut s = strip_block(html, "script");
    s = strip_block(&s, "style");
    s = convert_links(&s);

    for level in 1..=6 {
        let prefix = format!("\n{} ", "#".repeat(level));
        s = replace_ci(&s, &format!("<h{level}>"), &prefix);
        s = replace_ci(&s, &format!("</h{level}>"), "\n\n");
    }
    for (open, close, md) in [
        ("<strong>", "</strong>", "**"),
        ("<b>", "</b>", "**"),
        ("<em>", "</em>", "*"),
        ("<i>", "</i>", "*"),
        ("<code>", "</code>", "`"),
    ] {
        s = replace_ci(&s, open, md);
        s = replace_ci(&s, close, md);
    }
    s = replace_ci(&s, "<li>", "\n- ");
    s = replace_ci(&s, "</li>", "");
    s = replace_ci(&s, "<br>", "\n");
    s = replace_ci(&s, "<br/>", "\n");
    s = replace_ci(&s, "<br />", "\n");
    s = replace_ci(&s, "</p>", "\n\n");
    s = replace_ci(&s, "</div>", "\n");
    s = replace_ci(&s, "</tr>", "\n");

    let stripped = decode_entities(&strip_tags(&s));

    // Collapse runs of >2 newlines cleanly.
    let mut out = String::with_capacity(stripped.len());
    let mut nl_run = 0usize;
    for line in stripped.replace("\r\n", "\n").split('\n') {
        let t = line.trim_end();
        if t.trim().is_empty() {
            nl_run += 1;
            if nl_run <= 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            nl_run = 0;
            out.push_str(t);
            out.push('\n');
        }
    }
    out.trim().to_string()
}

/// Appends a new `300×180` text card to `<vault>\Capturas.canvas` in a clean 3-column grid.
pub fn append_card_to_canvas(root: &Path, text: &str) -> Result<String, String> {
    let body = text.trim();
    if body.is_empty() {
        return Err("Texto vazio para criar card.".into());
    }
    crate::vault::ensure_default_vault(root);
    let path = root.join(CAPTURE_CANVAS);
    let mut doc = if path.exists() {
        load_canvas(&path).unwrap_or_default()
    } else {
        CanvasDoc::default()
    };

    let idx = doc.nodes.len();
    let col = (idx % 3) as f32;
    let row = (idx / 3) as f32;
    let (x, mut y) = (col * 330.0, row * 210.0);
    if !doc.nodes.is_empty() && doc.nodes.iter().any(|n| n.x == x && n.y == y) {
        let max_y = doc.nodes.iter().map(|n| n.y + n.height).fold(0.0_f32, f32::max);
        y = max_y + 30.0;
    }

    doc.nodes.push(new_text_node(x, y, 300.0, 180.0, body));
    save_canvas(&path, &doc)?;
    Ok(CAPTURE_CANVAS.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_and_formats_json() {
        let raw = r#"{"a":1,"b":[true,"ok"]}"#;
        assert!(is_likely_json(raw));
        assert!(!is_likely_json("hello world"));
        assert!(!is_likely_json("{broken"));
        let pretty = format_json(raw).unwrap();
        assert!(pretty.contains("\n  \"a\": 1"));
    }

    #[test]
    fn detects_and_converts_html_to_markdown() {
        let html = r#"<style>.x{color:red}</style><h2>Título</h2><p>Veja <strong>isso</strong> e <a href="https://aurari.dev">Aurari</a> &amp; <code>Rust</code>.</p><ul><li>Um</li><li>Dois</li></ul><script>alert(1)</script>"#;
        assert!(is_likely_html(html));
        assert!(!is_likely_html("apenas texto < normal"));
        let md = html_to_markdown(html);
        assert!(!md.contains("alert(1)") && !md.contains("color:red"));
        assert!(md.contains("## Título"));
        assert!(md.contains("**isso**"));
        assert!(md.contains("[Aurari](https://aurari.dev)"));
        assert!(md.contains("`Rust`"));
        assert!(md.contains("&"));
        assert!(md.contains("- Um") && md.contains("- Dois"));
    }

    #[test]
    fn append_card_creates_and_grows_capturas_canvas() {
        let dir = std::env::temp_dir().join(format!("aurari-clips-canvas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let rel1 = append_card_to_canvas(&dir, "Ideia 1").unwrap();
        assert_eq!(rel1, CAPTURE_CANVAS);
        let rel2 = append_card_to_canvas(&dir, "Ideia 2").unwrap();
        assert_eq!(rel2, CAPTURE_CANVAS);

        let doc = load_canvas(&dir.join(CAPTURE_CANVAS)).unwrap();
        assert_eq!(doc.nodes.len(), 2);
        assert_eq!(doc.nodes[0].x, 0.0);
        assert_eq!(doc.nodes[1].x, 330.0);
        assert_eq!(doc.nodes[0].text.as_deref(), Some("Ideia 1"));
        assert_eq!(doc.nodes[1].text.as_deref(), Some("Ideia 2"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
