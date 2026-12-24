//! Pure-Rust vector 5×7 dot-matrix digit renderer for `VisualStyle::Hardware`.
//!
//! Zero external font bloat (no multi-MB CJK font required for `DotGothic16`),
//! crisp at every monitor DPI, rendered directly via `Painter::circle`.

use crate::config::Rgba;
use crate::layout::RectF;
use crate::ui::painter::{Align, Painter};

const ROWS: usize = 7;

/// Returns `(width_in_cols, row_bitmasks)` where bit `(w - 1 - col)` is 1 when lit.
fn glyph(ch: char) -> (usize, [u8; ROWS]) {
    match ch {
        '0' => (5, [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110]),
        '1' => (5, [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110]),
        '2' => (5, [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111]),
        '3' => (5, [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110]),
        '4' => (5, [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010]),
        '5' => (5, [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110]),
        '6' => (5, [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110]),
        '7' => (5, [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000]),
        '8' => (5, [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110]),
        '9' => (5, [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100]),
        ':' => (3, [0b000, 0b010, 0b010, 0b000, 0b010, 0b010, 0b000]),
        '.' => (3, [0b000, 0b000, 0b000, 0b000, 0b000, 0b010, 0b010]),
        '-' | '−' => (4, [0b0000, 0b0000, 0b0000, 0b1111, 0b0000, 0b0000, 0b0000]),
        '+' => (5, [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000]),
        '°' => (3, [0b010, 0b101, 0b010, 0b000, 0b000, 0b000, 0b000]),
        'C' | 'c' => (5, [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110]),
        'F' | 'f' => (5, [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000]),
        '%' => (5, [0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011]),
        ' ' => (3, [0; ROWS]),
        _ => (4, [0b0000, 0b0110, 0b1001, 0b0010, 0b0100, 0b0000, 0b0100]),
    }
}

/// Computes the exact rendered width in DIPs for `text` at pixel/DIP `height`.
pub fn measure(text: &str, height: f32) -> f32 {
    if text.is_empty() || height <= 0.0 {
        return 0.0;
    }
    let pitch = height / ROWS as f32;
    let mut cols = 0usize;
    let mut count = 0usize;
    for ch in text.chars() {
        let (w, _) = glyph(ch);
        cols += w;
        count += 1;
    }
    cols += count.saturating_sub(1);
    cols as f32 * pitch
}

/// Draws `text` in crisp 5×7 dot-matrix circles vertically centered inside `r`.
pub fn draw(p: &mut Painter, text: &str, r: RectF, height: f32, color: Rgba, align: Align) {
    if text.is_empty() || height <= 0.0 {
        return;
    }
    let pitch = height / ROWS as f32;
    let rad = (pitch * 0.38).max(0.55);
    let total_w = measure(text, height);
    let mut x = match align {
        Align::Left => r.x,
        Align::Center => r.x + (r.w - total_w) * 0.5,
        Align::Right => r.x + r.w - total_w,
    };
    let y0 = r.y + (r.h - height) * 0.5;
    for ch in text.chars() {
        let (gw, rows) = glyph(ch);
        for (row_idx, &mask) in rows.iter().enumerate() {
            let cy = y0 + (row_idx as f32 + 0.5) * pitch;
            for col in 0..gw {
                if (mask >> (gw - 1 - col)) & 1 == 1 {
                    let cx = x + (col as f32 + 0.5) * pitch;
                    p.circle(cx, cy, rad, color);
                }
            }
        }
        x += (gw + 1) as f32 * pitch;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::painter::shot;

    #[test]
    fn measures_digits_and_symbols() {
        let w_time = measure("20:33", 16.0);
        assert!(w_time > 0.0);
        assert!(measure("24°C", 26.0) > measure("24", 26.0));
        assert_eq!(measure("", 16.0), 0.0);
    }

    #[test]
    fn renders_non_empty_pixels() {
        let dev = shot::device();
        let px = shot::drawn(&dev, (120, 40), 1.0, (0, 0), Rgba(0, 0, 0, 0), |p| {
            draw(
                p,
                "20:33",
                RectF { x: 8.0, y: 4.0, w: 104.0, h: 32.0 },
                21.0,
                Rgba(0xF2, 0xF1, 0xEC, 0xFF),
                Align::Center,
            );
        });
        assert!(px.iter().any(|&b| b != 0), "dotmatrix produced blank buffer");
    }
}
