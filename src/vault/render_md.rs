//! DirectWrite Markdown Reading / Split Preview renderer for `Aurari Studio`.
//!
//! Renders Obsidian-flavored Markdown (`ParsedMd`) with clean typography, inline
//! `[[wikilinks]]`, `#tags`, task checkboxes, callout quotes, code blocks,
//! embedded design images (`BitmapCache`), PDFs, and clickable Backlinks.

use std::collections::HashMap;
use std::path::Path;

use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, ID2D1Bitmap1, ID2D1DeviceContext,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

#[cfg(test)]
use crate::config::Rgba;
use crate::i18n::trf;
use crate::layout::RectF;
use crate::render::image::decode_pixels;
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::vault::markdown::{InlineSpan, MdBlock, ParsedMd};
use crate::vault::{FileKind, VaultEntry, VaultIndex, safe_join};

const MAX_CACHED_BITMAPS: usize = 64;
const MAX_IMG_BYTES: u64 = 16 * 1024 * 1024;

/// Interactive target clicked inside the Markdown Reading / Split preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdPreviewHit {
    WikiLink(String),
    WebLink(String),
    Tag(String),
    OpenAttachment(String),
    ToggleTask(usize),
}

/// Device-context-backed bitmap cache for Vault images (evicted on Studio close).
#[derive(Default)]
pub struct BitmapCache {
    items: HashMap<String, Option<ID2D1Bitmap1>>,
}

impl BitmapCache {
    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn get_or_load(
        &mut self,
        ctx: &ID2D1DeviceContext,
        root: &Path,
        index: &VaultIndex,
        target: &str,
        max_px: u32,
    ) -> Option<&ID2D1Bitmap1> {
        let resolved_rel = index
            .resolve_wikilink(target)
            .map(|e| e.rel_path.clone())
            .unwrap_or_else(|| target.trim().replace('\\', "/"));
        let key = resolved_rel.to_ascii_lowercase();
        if !self.items.contains_key(&key) {
            if self.items.len() >= MAX_CACHED_BITMAPS {
                self.items.clear();
            }
            let bmp = safe_join(root, &resolved_rel).and_then(|full| load_bitmap(ctx, &full, max_px));
            self.items.insert(key.clone(), bmp);
        }
        self.items.get(&key).and_then(Option::as_ref)
    }
}

fn load_bitmap(ctx: &ID2D1DeviceContext, path: &Path, max_px: u32) -> Option<ID2D1Bitmap1> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_IMG_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let (w, h, px) = decode_pixels(&bytes, max_px).ok()?;
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        colorContext: std::mem::ManuallyDrop::new(None),
    };
    unsafe { ctx.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr().cast()), w * 4, &props).ok() }
}


fn spans_plain_text(spans: &[InlineSpan]) -> String {
    let mut out = String::new();
    for s in spans {
        match s {
            InlineSpan::Plain(t) | InlineSpan::Bold(t) | InlineSpan::Italic(t) | InlineSpan::Code(t) => out.push_str(t),
            InlineSpan::WikiLink { label, .. } | InlineSpan::WebLink { label, .. } => out.push_str(label),
            InlineSpan::Tag(t) => out.push_str(t),
        }
    }
    out
}

fn measure_layout_h(p: &Painter, text: &str, w: f32, st: &TextStyle) -> Option<(windows::Win32::Graphics::DirectWrite::IDWriteTextLayout, f32)> {
    let layout = p.lines(text, w.max(40.0), st)?;
    let mut m = DWRITE_TEXT_METRICS::default();
    unsafe { layout.GetMetrics(&mut m).ok()? };
    Some((layout, m.height.max(st.size * 1.25)))
}

fn draw_inline_pills(
    p: &mut Painter,
    x0: f32,
    mut y: f32,
    max_w: f32,
    spans: &[InlineSpan],
    hits: &mut Vec<(RectF, MdPreviewHit)>,
) -> f32 {
    let theme = p.theme.clone();
    let mut pills: Vec<(String, MdPreviewHit, bool)> = Vec::new();
    for s in spans {
        match s {
            InlineSpan::WikiLink { target, label } => {
                if !pills.iter().any(|(_, h, _)| matches!(h, MdPreviewHit::WikiLink(t) if t == target)) {
                    pills.push((format!("[[{label}]]"), MdPreviewHit::WikiLink(target.clone()), true));
                }
            }
            InlineSpan::WebLink { label, url } => {
                pills.push((format!("↗ {label}"), MdPreviewHit::WebLink(url.clone()), true));
            }
            InlineSpan::Tag(tag) => {
                if !pills.iter().any(|(_, h, _)| matches!(h, MdPreviewHit::Tag(t) if t == tag)) {
                    pills.push((tag.clone(), MdPreviewHit::Tag(tag.clone()), false));
                }
            }
            _ => {}
        }
    }
    if pills.is_empty() {
        return y;
    }

    let st = TextStyle { size: 11.2, weight: 600, color: theme.accent, align: Align::Center, ..TextStyle::default() };
    let mut x = x0;
    let h = 21.0;
    for (label, action, is_link) in pills {
        let pw = (p.text_width(&label, &st).ceil() + 14.0).clamp(36.0, max_w);
        if x + pw > x0 + max_w && x > x0 {
            x = x0;
            y += h + 5.0;
        }
        let r = RectF { x, y, w: pw, h };
        let bg = if is_link { theme.accent.with_alpha(0x24) } else { theme.text.with_alpha(0x14) };
        let col = if is_link { theme.accent } else { theme.subtext };
        p.round_rect(r, h / 2.0, bg);
        p.text(&label, r, &TextStyle { color: col, ..st });
        hits.push((r, action));
        x += pw + 6.0;
    }
    y + h + 6.0
}

/// Renders `parsed` inside `area` (applying `scroll` and returning total content height + clickable hits).
#[allow(clippy::too_many_arguments)]
pub fn draw_markdown_preview(
    p: &mut Painter,
    area: RectF,
    scroll: f32,
    parsed: &ParsedMd,
    backlinks: &[&VaultEntry],
    root: &Path,
    index: &VaultIndex,
    bitmaps: &mut BitmapCache,
) -> (f32, Vec<(RectF, MdPreviewHit)>) {
    let theme = p.theme.clone();
    let pad_x = 18.0;
    let pad_y = 14.0;
    let w = (area.w - 2.0 * pad_x).max(80.0);
    let x0 = area.x + pad_x;
    let mut y = area.y + pad_y - scroll;
    let mut hits = Vec::new();

    p.push_clip(area);

    // Optional tag strip at top if frontmatter/doc had tags
    if !parsed.tags.is_empty() {
        let tag_spans: Vec<InlineSpan> = parsed.tags.iter().map(|t| InlineSpan::Tag(format!("#{t}"))).collect();
        y = draw_inline_pills(p, x0, y, w, &tag_spans, &mut hits) + 4.0;
    }

    for block in &parsed.blocks {
        match block {
            MdBlock::Heading { level, text } => {
                let size = match level {
                    1 => 21.0,
                    2 => 17.5,
                    3 => 15.2,
                    _ => 13.8,
                };
                let st = TextStyle { size, weight: 700, color: theme.text, ..TextStyle::default() };
                if let Some((layout, h)) = measure_layout_h(p, text, w, &st) {
                    if y + h >= area.y - 20.0 && y <= area.y + area.h + 20.0 {
                        p.draw_lines(&layout, x0, y, theme.text);
                        if *level <= 2 {
                            p.round_rect(
                                RectF { x: x0, y: y + h + 4.0, w: w.min(340.0), h: 1.5 },
                                0.75,
                                theme.accent.with_alpha(if *level == 1 { 0x66 } else { 0x33 }),
                            );
                        }
                    }
                    y += h + if *level <= 2 { 13.0 } else { 8.0 };
                }
            }
            MdBlock::Paragraph(spans) => {
                let txt = spans_plain_text(spans);
                let st = TextStyle { size: 13.2, color: theme.text, ..TextStyle::default() };
                if let Some((layout, h)) = measure_layout_h(p, &txt, w, &st) {
                    if y + h >= area.y - 20.0 && y <= area.y + area.h + 20.0 {
                        p.draw_lines(&layout, x0, y, theme.text);
                    }
                    y += h + 6.0;
                    y = draw_inline_pills(p, x0, y, w, spans, &mut hits);
                    y += 4.0;
                }
            }
            MdBlock::Bullet { line_idx, indent, checked, spans } => {
                let ind = f32::from(*indent) * 16.0;
                let bx = x0 + ind;
                let txt = spans_plain_text(spans);
                let text_x = bx + 20.0;
                let text_w = (w - ind - 20.0).max(40.0);
                let st = TextStyle { size: 13.0, color: theme.text, ..TextStyle::default() };
                if let Some((layout, h)) = measure_layout_h(p, &txt, text_w, &st) {
                    if y + h >= area.y - 20.0 && y <= area.y + area.h + 20.0 {
                        match checked {
                            Some(done) => {
                                let cb_r = if p.style().style == crate::config::VisualStyle::Hardware { 2.0 } else { 3.5 };
                                let box_r = RectF { x: bx, y: y + 2.5, w: 13.0, h: 13.0 };
                                p.round_rect(box_r, cb_r, if *done { theme.accent } else { theme.text.with_alpha(0x18) });
                                p.round_rect_stroke(box_r, cb_r, 1.0, theme.accent.with_alpha(0x88));
                                if *done {
                                    p.icon('\u{E73E}', box_r, 9.5, p.ink_on(theme.accent));
                                }
                                hits.push((box_r.inset(-4.0), MdPreviewHit::ToggleTask(*line_idx)));
                            }
                            None => {
                                p.circle(bx + 6.0, y + 9.0, 2.5, theme.accent);
                            }
                        }
                        let col = if *checked == Some(true) { theme.subtext } else { theme.text };
                        p.draw_lines(&layout, text_x, y, col);
                    }
                    y += h + 5.0;
                    y = draw_inline_pills(p, text_x, y, text_w, spans, &mut hits);
                }
            }
            MdBlock::Quote(text) => {
                let st = TextStyle { size: 12.8, color: theme.subtext, ..TextStyle::default() };
                if let Some((layout, h)) = measure_layout_h(p, text, (w - 22.0).max(40.0), &st) {
                    let box_h = h + 14.0;
                    if y + box_h >= area.y - 20.0 && y <= area.y + area.h + 20.0 {
                        let card = RectF { x: x0, y, w, h: box_h };
                        let qr = p.style().card_radius.clamp(4.0, 8.0);
                        p.round_rect(card, qr, theme.text.with_alpha(0x0C));
                        p.round_rect(RectF { x: x0, y: y + 4.0, w: 3.0, h: box_h - 8.0 }, 1.5, theme.accent);
                        p.draw_lines(&layout, x0 + 14.0, y + 7.0, theme.subtext);
                    }
                    y += box_h + 10.0;
                }
            }
            MdBlock::CodeBlock { lang, code } => {
                let st = TextStyle { size: 12.0, mono: true, color: theme.text, ..TextStyle::default() };
                let shown = if code.is_empty() { " " } else { code };
                if let Some((layout, h)) = measure_layout_h(p, shown, (w - 24.0).max(40.0), &st) {
                    let top_pad = if lang.is_empty() { 10.0 } else { 24.0 };
                    let box_h = h + top_pad + 10.0;
                    if y + box_h >= area.y - 20.0 && y <= area.y + area.h + 20.0 {
                        let card = RectF { x: x0, y, w, h: box_h };
                        let cr = p.style().card_radius.clamp(4.0, 10.0);
                        p.round_rect(card, cr, p.well_bg());
                        p.round_rect_stroke(card, cr, 0.85, p.inner_border());
                        if !lang.is_empty() {
                            let l_st = TextStyle { size: 10.5, weight: 600, mono: true, color: theme.accent, ..TextStyle::default() };
                            p.text(lang, RectF { x: x0 + 12.0, y: y + 4.0, w: w - 24.0, h: 16.0 }, &l_st);
                        }
                        p.draw_lines(&layout, x0 + 12.0, y + top_pad, theme.text);
                    }
                    y += box_h + 10.0;
                }
            }
            MdBlock::Embed { target, alt } => {
                let kind = index.resolve_wikilink(target).map(|e| e.kind).unwrap_or_else(|| FileKind::from_path(Path::new(target)));
                if kind == FileKind::Image
                    && let Some(bmp) = bitmaps.get_or_load(&p.ctx, root, index, target, 960)
                {
                    let px = unsafe { bmp.GetPixelSize() };
                    let iw = px.width.max(1) as f32;
                    let ih = px.height.max(1) as f32;
                    let scale = (w / iw).min(280.0 / ih).min(1.0);
                    let dw = (iw * scale).max(40.0);
                    let dh = (ih * scale).max(40.0);
                    let img_r = RectF { x: x0, y, w: dw, h: dh };
                    if y + dh >= area.y - 20.0 && y <= area.y + area.h + 20.0 {
                        p.scaled_image(bmp, img_r);
                        p.round_rect_stroke(img_r, 8.0, 0.75, theme.text.with_alpha(0x22));
                        hits.push((img_r, MdPreviewHit::OpenAttachment(target.clone())));
                    }
                    y += dh + 10.0;
                } else {
                    let card_h = 36.0;
                    let card = RectF { x: x0, y, w: w.min(360.0), h: card_h };
                    if y + card_h >= area.y - 20.0 && y <= area.y + area.h + 20.0 {
                        let glyph = match kind {
                            FileKind::Pdf => '\u{EA90}',
                            FileKind::Image => '\u{E91B}',
                            FileKind::Canvas => '\u{E8A9}',
                            _ => '\u{E7C3}',
                        };
                        p.round_rect(card, 10.0, theme.text.with_alpha(0x14));
                        p.round_rect_stroke(card, 10.0, 0.75, theme.accent.with_alpha(0x3A));
                        p.icon(glyph, RectF { x: card.x + 8.0, w: 20.0, ..card }, 14.0, theme.accent);
                        let label = alt.as_deref().unwrap_or(target);
                        p.text(label, RectF { x: card.x + 34.0, w: card.w - 44.0, ..card }, &TextStyle { size: 12.2, weight: 600, color: theme.text, ..TextStyle::default() });
                        hits.push((card, MdPreviewHit::OpenAttachment(target.clone())));
                    }
                    y += card_h + 10.0;
                }
            }
            MdBlock::Divider => {
                if y + 8.0 >= area.y && y <= area.y + area.h {
                    p.round_rect(RectF { x: x0, y: y + 4.0, w, h: 1.0 }, 0.5, theme.text.with_alpha(0x22));
                }
                y += 14.0;
            }
        }
    }

    // Backlinks footer card
    if !backlinks.is_empty() {
        y += 8.0;
        p.round_rect(RectF { x: x0, y, w, h: 1.0 }, 0.5, theme.text.with_alpha(0x22));
        y += 12.0;
        let head = trf("Backlinks ({})", &[&backlinks.len()]);
        p.text(&head, RectF { x: x0, y, w, h: 18.0 }, &TextStyle { size: 12.0, weight: 700, color: theme.subtext, ..TextStyle::default() });
        y += 24.0;
        let spans: Vec<InlineSpan> = backlinks
            .iter()
            .map(|e| InlineSpan::WikiLink { target: e.rel_path.clone(), label: e.title.clone() })
            .collect();
        y = draw_inline_pills(p, x0, y, w, &spans, &mut hits);
    }

    p.pop_clip();
    // Clip interactive hits to visible scroll viewport
    hits.retain(|(r, _)| r.y + r.h > area.y && r.y < area.y + area.h);
    let total_h = (y + scroll - area.y + 18.0).max(0.0);
    (total_h, hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::painter::shot;
    use crate::vault::markdown::parse_markdown;

    #[test]
    fn renders_design_markdown_preview_with_clickable_links_and_tags() {
        let md = r##"# Design Tokens

Check [[Typography Study]] and #design/system.

> Keep contrast above 4.5:1 for glass cards.

```toml
accent = "#D9B9AEFF"
```

- [x] Verify Mica dark mode
"##;
        let parsed = parse_markdown(md);
        let root = std::env::temp_dir();
        let index = VaultIndex::default();
        let mut cache = BitmapCache::default();
        let dev = shot::device();
        let mut total_h = 0.0;
        let mut hit_count = 0usize;

        let px = shot::drawn(&dev, (620, 480), 1.0, (0, 0), Rgba(0x12, 0x14, 0x1C, 0xFF), |p| {
            let (h, hits) = draw_markdown_preview(
                p,
                RectF { x: 0.0, y: 0.0, w: 620.0, h: 480.0 },
                0.0,
                &parsed,
                &[],
                &root,
                &index,
                &mut cache,
            );
            total_h = h;
            hit_count = hits.len();
        });
        assert!(px.iter().any(|&b| b != 0));
        assert!(total_h > 180.0);
        assert!(hit_count >= 2);
    }
}
