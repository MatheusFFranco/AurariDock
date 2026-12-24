//! Zero-dependency Obsidian-compatible Markdown scanner & block parser.
//!
//! Extracts `[[wikilinks]]`, `![[embeds]]`, `[markdown](links.md)`, `#tags`,
//! YAML frontmatter (`title` / `tags`), and structured blocks (`MdBlock`) for
//! DirectWrite Reading/Split preview without pulling regex or heavy crates.

/// A link extracted from a Markdown document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkRef {
    /// Target note or file path (without `#heading` or `|alias`).
    pub target: String,
    /// Optional `#heading` or `#^block` anchor.
    pub heading: Option<String>,
    /// Optional display alias (`[[Target|Alias]]` or `[Alias](target.md)`).
    pub alias: Option<String>,
    /// True for `![[embed]]` or `![alt](image.png)`.
    pub is_embed: bool,
}

/// Inline span inside a Markdown paragraph or list item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineSpan {
    Plain(String),
    Bold(String),
    Italic(String),
    Code(String),
    WikiLink { target: String, label: String },
    WebLink { label: String, url: String },
    Tag(String),
}

/// Structured block for clean DirectWrite Reading / Split preview rendering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdBlock {
    Heading { level: u8, text: String },
    Paragraph(Vec<InlineSpan>),
    Bullet { line_idx: usize, indent: u8, checked: Option<bool>, spans: Vec<InlineSpan> },
    Quote(String),
    CodeBlock { lang: String, code: String },
    Embed { target: String, alt: Option<String> },
    Divider,
}

/// Complete parse output for one `.md` file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedMd {
    pub title: Option<String>,
    pub links: Vec<LinkRef>,
    pub embeds: Vec<String>,
    pub tags: Vec<String>,
    pub excerpt: String,
    pub blocks: Vec<MdBlock>,
}

/// Parses an Obsidian Markdown document into metadata, graph links, tags, and preview blocks.
pub fn parse_markdown(input: &str) -> ParsedMd {
    let mut out = ParsedMd::default();
    let lines: Vec<&str> = input.lines().collect();
    let mut i = 0;

    // 1. Optional YAML frontmatter (`---` ... `---` at line 0).
    if lines.first().is_some_and(|l| l.trim() == "---") {
        let mut end = None;
        for (idx, line) in lines.iter().enumerate().skip(1) {
            let t = line.trim();
            if t == "---" || t == "..." {
                end = Some(idx);
                break;
            }
        }
        if let Some(end_idx) = end {
            parse_frontmatter(&lines[1..end_idx], &mut out);
            i = end_idx + 1;
        }
    }

    // 2. Line-oriented block pass (respects fenced code blocks).
    while i < lines.len() {
        let raw = lines[i];
        let trimmed = raw.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block (``` or ~~~)
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence = &trimmed[..3];
            let lang = trimmed[3..].trim().to_string();
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() {
                if lines[i].trim().starts_with(fence) {
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            out.blocks.push(MdBlock::CodeBlock { lang, code: code_lines.join("\n") });
            continue;
        }

        // Horizontal rule (`---`, `***`, `___`)
        if is_divider(trimmed) {
            out.blocks.push(MdBlock::Divider);
            i += 1;
            continue;
        }

        // ATX Heading (`#` .. `######`)
        if let Some((level, text)) = parse_heading(trimmed) {
            if out.title.is_none() && level == 1 {
                out.title = Some(text.to_string());
            }
            scan_line_meta(text, &mut out);
            out.blocks.push(MdBlock::Heading { level, text: text.to_string() });
            i += 1;
            continue;
        }

        // Standalone embed line: `![[image.png]]` or `![alt](image.png)`
        if let Some((target, alt)) = parse_standalone_embed(trimmed) {
            push_unique(&mut out.embeds, target.clone());
            out.links.push(LinkRef { target: target.clone(), heading: None, alias: alt.clone(), is_embed: true });
            out.blocks.push(MdBlock::Embed { target, alt });
            i += 1;
            continue;
        }

        // Blockquote (`> ...`)
        if let Some(rest) = trimmed.strip_prefix('>') {
            let mut q_lines = vec![rest.trim_start()];
            i += 1;
            while i < lines.len() {
                if let Some(more) = lines[i].trim().strip_prefix('>') {
                    q_lines.push(more.trim_start());
                    i += 1;
                } else {
                    break;
                }
            }
            let joined = q_lines.join("\n");
            scan_line_meta(&joined, &mut out);
            out.blocks.push(MdBlock::Quote(joined));
            continue;
        }

        // Bullet / task list item (`- `, `* `, `+ `, `1. `)
        if let Some((indent, checked, content)) = parse_list_item(raw) {
            scan_line_meta(content, &mut out);
            if out.excerpt.is_empty() {
                out.excerpt = plain_excerpt(content);
            }
            let segs = split_inline_embeds(content);
            let mut text_parts = Vec::new();
            let mut embeds = Vec::new();
            for seg in segs {
                match seg {
                    Segment::Text(t) => {
                        let trm = t.trim();
                        if !trm.is_empty() {
                            text_parts.push(trm.to_string());
                        }
                    }
                    Segment::Embed { target, alt } => embeds.push((target, alt)),
                }
            }
            if !text_parts.is_empty() {
                let joined = text_parts.join(" ");
                out.blocks.push(MdBlock::Bullet { line_idx: i, indent, checked, spans: parse_inlines(&joined) });
            } else if embeds.is_empty() {
                out.blocks.push(MdBlock::Bullet { line_idx: i, indent, checked, spans: parse_inlines(content) });
            }
            for (target, alt) in embeds {
                push_unique(&mut out.embeds, target.clone());
                out.blocks.push(MdBlock::Embed { target, alt });
            }
            i += 1;
            continue;
        }

        // Paragraph (group consecutive plain text lines)
        let mut p_lines = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let nxt = lines[i].trim();
            if nxt.is_empty()
                || nxt.starts_with("```")
                || nxt.starts_with("~~~")
                || nxt.starts_with('>')
                || is_divider(nxt)
                || parse_heading(nxt).is_some()
                || parse_standalone_embed(nxt).is_some()
                || parse_list_item(lines[i]).is_some()
            {
                break;
            }
            p_lines.push(nxt);
            i += 1;
        }
        let joined = p_lines.join(" ");
        scan_line_meta(&joined, &mut out);
        if out.excerpt.is_empty() {
            out.excerpt = plain_excerpt(&joined);
        }
        for seg in split_inline_embeds(&joined) {
            match seg {
                Segment::Text(t) => {
                    let trm = t.trim();
                    if !trm.is_empty() {
                        out.blocks.push(MdBlock::Paragraph(parse_inlines(trm)));
                    }
                }
                Segment::Embed { target, alt } => {
                    push_unique(&mut out.embeds, target.clone());
                    out.blocks.push(MdBlock::Embed { target, alt });
                }
            }
        }
    }

    out
}

fn parse_frontmatter(lines: &[&str], out: &mut ParsedMd) {
    let mut in_tags = false;
    for raw in lines {
        let t = raw.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if in_tags {
            if let Some(item) = t.strip_prefix("- ") {
                let tag = item.trim().trim_matches(|c| matches!(c, '"' | '\'' | '#'));
                if !tag.is_empty() {
                    push_unique(&mut out.tags, tag.to_string());
                }
                continue;
            }
            in_tags = false;
        }
        if let Some((key, val)) = t.split_once(':') {
            let k = key.trim().to_ascii_lowercase();
            let v = val.trim();
            match k.as_str() {
                "title" => {
                    let clean = v.trim_matches(|c| matches!(c, '"' | '\''));
                    if !clean.is_empty() {
                        out.title = Some(clean.to_string());
                    }
                }
                "tags" | "tag" => {
                    if v.is_empty() {
                        in_tags = true;
                    } else {
                        let inner = v.trim_start_matches('[').trim_end_matches(']');
                        for part in inner.split(',') {
                            let tag = part.trim().trim_matches(|c| matches!(c, '"' | '\'' | '#'));
                            if !tag.is_empty() {
                                push_unique(&mut out.tags, tag.to_string());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn is_divider(s: &str) -> bool {
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    clean.len() >= 3 && (clean.chars().all(|c| c == '-') || clean.chars().all(|c| c == '*') || clean.chars().all(|c| c == '_'))
}

fn parse_heading(s: &str) -> Option<(u8, &str)> {
    let hashes = s.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && s.as_bytes().get(hashes) == Some(&b' ') {
        Some((hashes as u8, s[hashes + 1..].trim()))
    } else {
        None
    }
}

fn parse_list_item(raw: &str) -> Option<(u8, Option<bool>, &str)> {
    let spaces = raw.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
    let indent = (spaces / 2).min(4) as u8;
    let rest = raw[spaces..].trim_end();
    let body = if let Some(b) = rest.strip_prefix("- ").or_else(|| rest.strip_prefix("* ")).or_else(|| rest.strip_prefix("+ ")) {
        b
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && rest.as_bytes().get(digits) == Some(&b'.') && rest.as_bytes().get(digits + 1) == Some(&b' ') {
            &rest[digits + 2..]
        } else {
            return None;
        }
    };
    if let Some(after) = body.strip_prefix("[ ] ") {
        Some((indent, Some(false), after))
    } else if let Some(after) = body.strip_prefix("[x] ").or_else(|| body.strip_prefix("[X] ")) {
        Some((indent, Some(true), after))
    } else {
        Some((indent, None, body))
    }
}

fn parse_standalone_embed(s: &str) -> Option<(String, Option<String>)> {
    if let Some(inner) = s.strip_prefix("![[").and_then(|r| r.strip_suffix("]]"))
        && !inner.contains("]]")
    {
        let (target, alias) = split_wikilink_inner(inner);
        if !target.is_empty() {
            return Some((target, alias));
        }
    }
    if let Some(rest) = s.strip_prefix("![")
        && let Some((alt, after)) = rest.split_once("](")
        && let Some(target) = after.strip_suffix(')')
        && !target.is_empty()
        && !target.contains(')')
    {
        let clean = decode_md_target(target);
        let alt = if alt.trim().is_empty() { None } else { Some(alt.trim().to_string()) };
        return Some((clean, alt));
    }
    None
}

fn split_wikilink_inner(inner: &str) -> (String, Option<String>) {
    let (raw_target, alias) = match inner.split_once('|') {
        Some((t, a)) => (t.trim(), Some(a.trim().to_string()).filter(|s| !s.is_empty())),
        None => (inner.trim(), None),
    };
    let target = raw_target.split('#').next().unwrap_or("").trim().to_string();
    (target, alias)
}

fn decode_md_target(raw: &str) -> String {
    raw.trim()
        .trim_matches(|c| matches!(c, '<' | '>'))
        .replace("%20", " ")
        .replace('\\', "/")
}

/// Scans a single non-code line for `[[wikilinks]]`, `![[embeds]]`, `[md](links)`, and `#tags`.
fn scan_line_meta(line: &str, out: &mut ParsedMd) {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut in_code = false;

    while i < bytes.len() {
        if bytes[i] == b'`' {
            in_code = !in_code;
            i += 1;
            continue;
        }
        if in_code {
            i += 1;
            continue;
        }

        // Wikilink or embed: `[[...]]` / `![[...]]`
        let is_embed = bytes[i] == b'!' && bytes.get(i + 1..i + 3) == Some(b"[[");
        let is_wiki = bytes.get(i..i + 2) == Some(b"[[");
        if is_embed || is_wiki {
            let start = if is_embed { i + 3 } else { i + 2 };
            if let Some(rel_end) = line[start..].find("]]") {
                let inner = &line[start..start + rel_end];
                let (raw_t, alias) = match inner.split_once('|') {
                    Some((t, a)) => (t.trim(), Some(a.trim().to_string()).filter(|s| !s.is_empty())),
                    None => (inner.trim(), None),
                };
                let (target, heading) = match raw_t.split_once('#') {
                    Some((t, h)) => (t.trim().to_string(), Some(h.trim().to_string()).filter(|s| !s.is_empty())),
                    None => (raw_t.to_string(), None),
                };
                if !target.is_empty() {
                    if is_embed {
                        push_unique(&mut out.embeds, target.clone());
                    }
                    out.links.push(LinkRef { target, heading, alias, is_embed });
                }
                i = start + rel_end + 2;
                continue;
            }
        }

        // Markdown link or embed: `[label](target)` / `![alt](target)`
        let md_embed = bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[');
        let md_link = bytes[i] == b'[';
        if md_embed || md_link {
            let label_start = if md_embed { i + 2 } else { i + 1 };
            if let Some(close_br) = line[label_start..].find("](") {
                let url_start = label_start + close_br + 2;
                if let Some(close_par) = line[url_start..].find(')') {
                    let label = line[label_start..label_start + close_br].trim();
                    let raw_url = line[url_start..url_start + close_par].trim();
                    let is_web = raw_url.starts_with("http://") || raw_url.starts_with("https://") || raw_url.starts_with("mailto:");
                    if !raw_url.is_empty() && !is_web {
                        let decoded = decode_md_target(raw_url);
                        let (target, heading) = match decoded.split_once('#') {
                            Some((t, h)) => (t.trim().to_string(), Some(h.trim().to_string()).filter(|s| !s.is_empty())),
                            None => (decoded, None),
                        };
                        if !target.is_empty() {
                            if md_embed {
                                push_unique(&mut out.embeds, target.clone());
                            }
                            out.links.push(LinkRef {
                                target,
                                heading,
                                alias: (!label.is_empty()).then(|| label.to_string()),
                                is_embed: md_embed,
                            });
                        }
                    }
                    i = url_start + close_par + 1;
                    continue;
                }
            }
        }

        // Hashtag `#tag` or `#design/ui` (must follow start or whitespace/punctuation, never hex `#12141C` or URL fragment)
        if bytes[i] == b'#' {
            let prev_ok = i == 0 || matches!(bytes[i - 1], b' ' | b'\t' | b'(' | b',' | b';');
            if prev_ok {
                let tag_start = i + 1;
                let mut end = tag_start;
                for (off, ch) in line[tag_start..].char_indices() {
                    if ch.is_alphanumeric() || matches!(ch, '_' | '-' | '/') {
                        end = tag_start + off + ch.len_utf8();
                    } else {
                        break;
                    }
                }
                let tag = &line[tag_start..end];
                if !tag.is_empty() && tag.chars().any(char::is_alphabetic) && !looks_like_hex_color(tag) {
                    push_unique(&mut out.tags, tag.to_string());
                    i = end;
                    continue;
                }
            }
        }

        i += line[i..].chars().next().map_or(1, char::len_utf8);
    }
}

fn looks_like_hex_color(tag: &str) -> bool {
    matches!(tag.len(), 3 | 6 | 8) && tag.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Parses inline spans (`**bold**`, `*italic*`, `` `code` ``, `[[wiki]]`, `[label](url)`, `#tag`).
pub fn parse_inlines(s: &str) -> Vec<InlineSpan> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let bytes = s.as_bytes();
    let mut i = 0;

    let flush = |buf: &mut String, out: &mut Vec<InlineSpan>| {
        if !buf.is_empty() {
            out.push(InlineSpan::Plain(std::mem::take(buf)));
        }
    };

    while i < bytes.len() {
        // Inline code: `...`
        if bytes[i] == b'`'
            && let Some(end) = s[i + 1..].find('`')
        {
            flush(&mut buf, &mut out);
            out.push(InlineSpan::Code(s[i + 1..i + 1 + end].to_string()));
            i += end + 2;
            continue;
        }
        // Bold: **...**
        if bytes.get(i..i + 2) == Some(b"**")
            && let Some(end) = s[i + 2..].find("**")
            && end > 0
        {
            flush(&mut buf, &mut out);
            out.push(InlineSpan::Bold(s[i + 2..i + 2 + end].to_string()));
            i += end + 4;
            continue;
        }
        // Italic: *...*
        if bytes[i] == b'*'
            && bytes.get(i + 1) != Some(&b' ')
            && let Some(end) = s[i + 1..].find('*')
            && end > 0
        {
            flush(&mut buf, &mut out);
            out.push(InlineSpan::Italic(s[i + 1..i + 1 + end].to_string()));
            i += end + 2;
            continue;
        }
        // Wikilink: [[target|label]]
        if bytes.get(i..i + 2) == Some(b"[[")
            && let Some(end) = s[i + 2..].find("]]")
        {
            let inner = &s[i + 2..i + 2 + end];
            let (target, alias) = split_wikilink_inner(inner);
            let label = alias.unwrap_or_else(|| target.rsplit('/').next().unwrap_or(&target).to_string());
            flush(&mut buf, &mut out);
            out.push(InlineSpan::WikiLink { target, label });
            i += end + 4;
            continue;
        }
        // Markdown link: [label](url)
        if bytes[i] == b'['
            && let Some(mid) = s[i + 1..].find("](")
            && let Some(end) = s[i + 1 + mid + 2..].find(')')
        {
            let label = s[i + 1..i + 1 + mid].to_string();
            let url = s[i + 1 + mid + 2..i + 1 + mid + 2 + end].trim().to_string();
            flush(&mut buf, &mut out);
            if url.starts_with("http://") || url.starts_with("https://") {
                out.push(InlineSpan::WebLink { label, url });
            } else {
                out.push(InlineSpan::WikiLink { target: decode_md_target(&url), label });
            }
            i += mid + end + 4;
            continue;
        }
        // Tag: #design/ui
        if bytes[i] == b'#' && (i == 0 || matches!(bytes[i - 1], b' ' | b'\t' | b'(')) {
            let start = i + 1;
            let mut end = start;
            for (off, ch) in s[start..].char_indices() {
                if ch.is_alphanumeric() || matches!(ch, '_' | '-' | '/') {
                    end = start + off + ch.len_utf8();
                } else {
                    break;
                }
            }
            let tag = &s[start..end];
            if !tag.is_empty() && tag.chars().any(char::is_alphabetic) && !looks_like_hex_color(tag) {
                flush(&mut buf, &mut out);
                out.push(InlineSpan::Tag(format!("#{tag}")));
                i = end;
                continue;
            }
        }

        let ch = s[i..].chars().next().unwrap();
        buf.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut buf, &mut out);
    out
}

enum Segment {
    Text(String),
    Embed { target: String, alt: Option<String> },
}

/// Splits a paragraph or list item into alternating text chunks and inline embeds
/// (`![[file.png]]` or `![alt](file.png)`), ignoring inline code spans.
fn split_inline_embeds(s: &str) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut in_code = false;

    let flush = |buf: &mut String, out: &mut Vec<Segment>| {
        if !buf.is_empty() {
            out.push(Segment::Text(std::mem::take(buf)));
        }
    };

    while i < bytes.len() {
        if bytes[i] == b'`' {
            in_code = !in_code;
            buf.push('`');
            i += 1;
            continue;
        }
        if !in_code && bytes[i] == b'!' && bytes.get(i + 1..i + 3) == Some(b"[[") {
            let start = i + 3;
            if let Some(rel_end) = s[start..].find("]]") {
                let inner = &s[start..start + rel_end];
                let (target, alt) = split_wikilink_inner(inner);
                if !target.is_empty() {
                    flush(&mut buf, &mut out);
                    out.push(Segment::Embed { target, alt });
                    i = start + rel_end + 2;
                    continue;
                }
            }
        }
        if !in_code && bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[') {
            let alt_start = i + 2;
            if let Some(close_br) = s[alt_start..].find("](") {
                let url_start = alt_start + close_br + 2;
                if let Some(close_par) = s[url_start..].find(')') {
                    let raw_alt = s[alt_start..alt_start + close_br].trim();
                    let raw_url = s[url_start..url_start + close_par].trim();
                    let is_web = raw_url.starts_with("http://") || raw_url.starts_with("https://");
                    if !raw_url.is_empty() && !is_web {
                        let target = decode_md_target(raw_url);
                        if !target.is_empty() {
                            flush(&mut buf, &mut out);
                            let alt = (!raw_alt.is_empty()).then(|| raw_alt.to_string());
                            out.push(Segment::Embed { target, alt });
                            i = url_start + close_par + 1;
                            continue;
                        }
                    }
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        buf.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut buf, &mut out);
    out
}

fn plain_excerpt(s: &str) -> String {
    let text_only: String = split_inline_embeds(s)
        .into_iter()
        .filter_map(|seg| match seg {
            Segment::Text(t) => Some(t),
            Segment::Embed { .. } => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    let cleaned = text_only.replace("[[", "").replace("]]", "").replace("**", "").replace('`', "");
    let trimmed = cleaned.trim();
    if trimmed.chars().count() <= 140 {
        trimmed.to_string()
    } else {
        let head: String = trimmed.chars().take(139).collect();
        format!("{head}…")
    }
}

fn push_unique(vec: &mut Vec<String>, item: String) {
    if !vec.iter().any(|x| x.eq_ignore_ascii_case(&item)) {
        vec.push(item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_frontmatter_wikilinks_embeds_tags_and_skips_code() {
        let md = r#"---
title: Typography Study
tags: [design/type, ui]
---
# Ignored Because Frontmatter Wins

Check [[Grid Systems]] and [[Color Theory#Contrast|Color Contrast]] plus [Layout](notes/layout%20guide.md).
![[moodboard/hero.png]]
Inline #visual-design and hex #12141C should not be a tag.

```rust
let fake = "[[NotALink]] #not_a_tag";
```

- [x] Compare serif pairings
- [ ] Export **final** `tokens`
"#;
        let p = parse_markdown(md);
        assert_eq!(p.title.as_deref(), Some("Typography Study"));
        assert!(p.tags.iter().any(|t| t == "design/type"));
        assert!(p.tags.iter().any(|t| t == "ui"));
        assert!(p.tags.iter().any(|t| t == "visual-design"));
        assert!(!p.tags.iter().any(|t| t == "not_a_tag"));
        assert!(!p.tags.iter().any(|t| t == "12141C"));

        let targets: Vec<&str> = p.links.iter().map(|l| l.target.as_str()).collect();
        assert!(targets.contains(&"Grid Systems"));
        assert!(targets.contains(&"Color Theory"));
        assert!(targets.contains(&"notes/layout guide.md"));
        assert!(targets.contains(&"moodboard/hero.png"));
        assert!(!targets.contains(&"NotALink"));
        assert_eq!(p.embeds, vec!["moodboard/hero.png"]);

        let color_link = p.links.iter().find(|l| l.target == "Color Theory").unwrap();
        assert_eq!(color_link.heading.as_deref(), Some("Contrast"));
        assert_eq!(color_link.alias.as_deref(), Some("Color Contrast"));

        assert!(p.blocks.iter().any(|b| matches!(b, MdBlock::Embed { target, .. } if target == "moodboard/hero.png")));
        assert!(p.blocks.iter().any(|b| matches!(b, MdBlock::CodeBlock { lang, .. } if lang == "rust")));
        assert!(p.blocks.iter().any(|b| matches!(b, MdBlock::Bullet { checked: Some(true), .. })));
    }

    #[test]
    fn splits_inline_embeds_inside_paragraphs_and_bullets() {
        let md = "![[img1.png]]Para ajudar\n\nImpacto inicial ex: ![[img2.png]]\n\nCaso de estudo :![[img3.png]] Os objetivos\n\n- Item ![[img4.png]]";
        let p = parse_markdown(md);
        let embeds: Vec<&str> = p
            .blocks
            .iter()
            .filter_map(|b| match b {
                MdBlock::Embed { target, .. } => Some(target.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(embeds, vec!["img1.png", "img2.png", "img3.png", "img4.png"]);
        assert!(p.blocks.iter().any(|b| matches!(b, MdBlock::Bullet { .. })));
        assert!(!p.excerpt.contains("img1.png"));
    }

    #[test]
    fn toggle_checkbox_line_flips_task_and_preserves_endings() {
        let lf = "# Tasks\n- [ ] First\n  - [X] Nested\n- Plain item\n";
        let t1 = toggle_checkbox_line(lf, 1).unwrap();
        assert_eq!(t1, "# Tasks\n- [x] First\n  - [X] Nested\n- Plain item\n");
        let t2 = toggle_checkbox_line(&t1, 1).unwrap();
        assert_eq!(t2, lf);
        let t3 = toggle_checkbox_line(lf, 2).unwrap();
        assert_eq!(t3, "# Tasks\n- [ ] First\n  - [ ] Nested\n- Plain item\n");
        assert!(toggle_checkbox_line(lf, 3).is_none());
        assert!(toggle_checkbox_line(lf, 99).is_none());

        let crlf = "1. [ ] Numbered\r\n* [x] Star";
        assert_eq!(toggle_checkbox_line(crlf, 0).unwrap(), "1. [x] Numbered\r\n* [x] Star");
        assert_eq!(toggle_checkbox_line(crlf, 1).unwrap(), "1. [ ] Numbered\r\n* [ ] Star");
    }
}

/// Toggles a Markdown task checkbox (`[ ]` <-> `[x]`) on 0-based `line_idx`, preserving line endings.
pub fn toggle_checkbox_line(input: &str, line_idx: usize) -> Option<String> {
    let mut parts: Vec<String> = input.split_inclusive('\n').map(String::from).collect();
    let seg = parts.get_mut(line_idx)?;
    let (body, ending) = if let Some(b) = seg.strip_suffix("\r\n") {
        (b, "\r\n")
    } else if let Some(b) = seg.strip_suffix('\n') {
        (b, "\n")
    } else {
        (seg.as_str(), "")
    };

    let bytes = body.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
        pos += 1;
    }
    if pos >= bytes.len() {
        return None;
    }
    // Bullet marker (`-`, `*`, `+`) or numbered list (`12.`)
    if matches!(bytes[pos], b'-' | b'*' | b'+') {
        pos += 1;
    } else if bytes[pos].is_ascii_digit() {
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        if bytes.get(pos) != Some(&b'.') {
            return None;
        }
        pos += 1;
    } else {
        return None;
    }
    // At least one space/tab after marker
    let sp = pos;
    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
        pos += 1;
    }
    if pos == sp || pos + 3 > bytes.len() {
        return None;
    }
    if bytes[pos] != b'[' || bytes[pos + 2] != b']' {
        return None;
    }
    let repl = match bytes[pos + 1] {
        b' ' => "x",
        b'x' | b'X' => " ",
        _ => return None,
    };
    let mut updated = String::with_capacity(seg.len());
    updated.push_str(&body[..pos + 1]);
    updated.push_str(repl);
    updated.push_str(&body[pos + 2..]);
    updated.push_str(ending);
    *seg = updated;
    Some(parts.concat())
}
