//! Logos of the services the island points to (see res/brands/LICENSE.txt).

use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::ID2D1SvgDocument;

use crate::config::Rgba;
use crate::layout::RectF;
use crate::ui::painter::Painter;

macro_rules! brands {
    ($($name:ident $file:literal),* $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum Brand { $($name),* }

        impl Brand {
            #[cfg(test)]
            const ALL: &[Brand] = &[$(Brand::$name),*];

            fn svg(self) -> &'static str {
                match self { $(Brand::$name => include_str!(concat!("../../res/brands/", $file, ".svg"))),* }
            }
        }
    };
}

brands! {
    ChatGpt "chatgpt", Claude "claude", Gemini "gemini", Perplexity "perplexity", Copilot "copilot", Grok "grok", DeepSeek "deepseek",
    MetaAi "metaai", Mistral "mistral", Qwen "qwen", Kimi "kimi", NotebookLm "notebooklm", Poe "poe", HuggingFace "huggingface",
    YouTube "youtube", YouTubeMusic "youtubemusic",
}

/// The logos drawn so far, ready to be drawn again. One-coloured ones take
/// the text's colour.
#[derive(Default)]
pub struct Brands(HashMap<(Brand, Rgba), Option<ID2D1SvgDocument>>);

impl Brands {
    pub fn draw(&mut self, p: &mut Painter, brand: Brand, r: RectF) {
        let c = p.theme.text;
        let ready = self.0.entry((brand, c)).or_insert_with(|| {
            let svg = brand.svg().replace("currentColor", &format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2));
            p.load_svg(&svg).inspect_err(|e| crate::log::debug(&format!("logo {brand:?}: {e}"))).ok()
        });
        if let Some(doc) = ready {
            p.svg(doc, r);
        }
    }
}

/// Aurari Dock brand vector assets (monogram + full serif wordmark).
const AURARI_MARK_SVG: &str = include_str!("../../res/logo-mark.svg");
const AURARI_FULL_SVG: &str = include_str!("../../res/logo-full.svg");
const AURARI_MARK_VIEW: (f32, f32) = (570.12, 570.12);
const AURARI_FULL_VIEW: (f32, f32) = (960.0, 256.0);

/// Draws the full Aurari wordmark + four-point star inside `r` at vector sharpness.
pub fn draw_aurari_full(p: &mut Painter, r: RectF, left_align: bool) {
    let (vw, vh) = AURARI_FULL_VIEW;
    match p.load_svg_sized(AURARI_FULL_SVG, vw, vh) {
        Ok(doc) => p.svg_fit(&doc, vw, vh, r, left_align),
        Err(e) => crate::log::debug(&format!("aurari full logo svg: {e}")),
    }
}

/// Draws the compact Aurari "A" monogram centred inside `r`.
#[allow(dead_code)]
pub fn draw_aurari_mark(p: &mut Painter, r: RectF) {
    let (vw, vh) = AURARI_MARK_VIEW;
    match p.load_svg_sized(AURARI_MARK_SVG, vw, vh) {
        Ok(doc) => p.svg_fit(&doc, vw, vh, r, false),
        Err(e) => crate::log::debug(&format!("aurari mark logo svg: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::painter::shot;

    #[test]
    fn aurari_brand_logos_render_crisply() {
        let dev = shot::device();
        let full_px = shot::drawn(&dev, (240, 64), 1.0, (0, 0), Rgba(0, 0, 0, 0), |p| {
            draw_aurari_full(p, RectF { x: 0.0, y: 0.0, w: 240.0, h: 64.0 }, true);
        });
        let full_covered = full_px.chunks_exact(4).filter(|px| px[3] > 128).count();
        assert!(full_covered > 1500, "full logo rendered too few pixels: {full_covered}");

        let mark_px = shot::drawn(&dev, (96, 96), 1.0, (0, 0), Rgba(0, 0, 0, 0), |p| {
            draw_aurari_mark(p, RectF { x: 0.0, y: 0.0, w: 96.0, h: 96.0 });
        });
        let mark_covered = mark_px.chunks_exact(4).filter(|px| px[3] > 128).count();
        assert!(mark_covered > 800, "mark logo rendered too few pixels: {mark_covered}");
    }

    #[test]
    fn windows_can_draw_every_logo() {
        const SIZE: u32 = 48;
        let dev = shot::device();
        for b in Brand::ALL {
            let px = shot::drawn(&dev, (SIZE, SIZE), 1.0, (0, 0), Rgba(0, 0, 0, 0), |p| {
                assert!(p.load_svg(b.svg()).is_ok(), "{b:?}");
                Brands::default().draw(p, *b, RectF { x: 0.0, y: 0.0, w: SIZE as f32, h: SIZE as f32 });
            });
            let covered = px.chunks_exact(4).filter(|p| p[3] > 128).count();
            assert!(covered > (SIZE * SIZE / 10) as usize, "{b:?}: {covered}");
        }
    }
}
