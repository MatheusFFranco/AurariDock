//! 2D infinite canvas & graph camera math (DIP screen <-> world coordinates,
//! cursor-anchored zoom, viewport culling, fit-to-bounds, and Direct2D Matrix3x2).

use windows::Foundation::Numerics::Matrix3x2;

use crate::layout::RectF;

const MIN_ZOOM: f32 = 0.05;
const MAX_ZOOM: f32 = 4.0;

/// Level of Detail threshold for smooth high-node-count zooming.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lod {
    /// Normal / zoomed in (`zoom >= 0.35`): full cards, markdown preview, embeds, labels.
    Full,
    /// Medium (`0.15 <= zoom < 0.35`): titles, image previews, and structural outlines.
    TitlesOnly,
    /// Overview (`zoom < 0.15`): colored card silhouettes and graph dots.
    BlocksOnly,
}

/// Shared 2D camera for Canvas and Graph View (`screen = world * zoom + offset`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera2D {
    pub offset_x: f32,
    pub offset_y: f32,
    pub zoom: f32,
}

impl Default for Camera2D {
    fn default() -> Self {
        Self { offset_x: 0.0, offset_y: 0.0, zoom: 1.0 }
    }
}

impl Camera2D {
    pub fn world_to_screen(&self, wx: f32, wy: f32) -> (f32, f32) {
        (wx * self.zoom + self.offset_x, wy * self.zoom + self.offset_y)
    }

    pub fn screen_to_world(&self, sx: f32, sy: f32) -> (f32, f32) {
        let z = self.zoom.max(MIN_ZOOM);
        ((sx - self.offset_x) / z, (sy - self.offset_y) / z)
    }

    pub fn pan_by(&mut self, dx_screen: f32, dy_screen: f32) {
        self.offset_x += dx_screen;
        self.offset_y += dy_screen;
    }

    /// Zooms by `factor` while keeping screen point `(sx, sy)` anchored to the same world point.
    pub fn zoom_at(&mut self, sx: f32, sy: f32, factor: f32) {
        let (wx, wy) = self.screen_to_world(sx, sy);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.offset_x = sx - wx * self.zoom;
        self.offset_y = sy - wy * self.zoom;
    }

    /// Returns the world-space rectangle currently visible inside `viewport` (screen DIPs).
    pub fn visible_world_rect(&self, viewport: RectF) -> RectF {
        let (x0, y0) = self.screen_to_world(viewport.x, viewport.y);
        let (x1, y1) = self.screen_to_world(viewport.x + viewport.w, viewport.y + viewport.h);
        RectF { x: x0, y: y0, w: (x1 - x0).max(0.0), h: (y1 - y0).max(0.0) }
    }

    /// True when `world_rect` intersects the visible viewport (for fast culling).
    pub fn is_visible(&self, world_rect: RectF, viewport: RectF) -> bool {
        let vis = self.visible_world_rect(viewport);
        world_rect.x < vis.x + vis.w
            && world_rect.x + world_rect.w > vis.x
            && world_rect.y < vis.y + vis.h
            && world_rect.y + world_rect.h > vis.y
    }

    /// Centers and scales the camera so `bounds` fits inside `viewport` with `padding` DIPs.
    pub fn fit_bounds(&mut self, bounds: RectF, viewport: RectF, padding: f32) {
        let avail_w = (viewport.w - 2.0 * padding).max(32.0);
        let avail_h = (viewport.h - 2.0 * padding).max(32.0);
        if bounds.w <= 0.0 || bounds.h <= 0.0 {
            self.zoom = 1.0;
            self.offset_x = viewport.x + viewport.w / 2.0;
            self.offset_y = viewport.y + viewport.h / 2.0;
            return;
        }
        self.zoom = (avail_w / bounds.w).min(avail_h / bounds.h).clamp(MIN_ZOOM, 1.5);
        let cx = bounds.x + bounds.w / 2.0;
        let cy = bounds.y + bounds.h / 2.0;
        self.offset_x = viewport.x + viewport.w / 2.0 - cx * self.zoom;
        self.offset_y = viewport.y + viewport.h / 2.0 - cy * self.zoom;
    }

    pub fn lod(&self) -> Lod {
        if self.zoom >= 0.35 {
            Lod::Full
        } else if self.zoom >= 0.15 {
            Lod::TitlesOnly
        } else {
            Lod::BlocksOnly
        }
    }

    /// Direct2D 2D affine matrix matching `screen = world * zoom + offset`.
    /// Must be composed with `Painter::push_transform` (never overwrite the DPI/atlas transform!).
    pub fn matrix(&self) -> Matrix3x2 {
        Matrix3x2 {
            m11: self.zoom,
            m12: 0.0,
            m21: 0.0,
            m22: self.zoom,
            m31: self.offset_x,
            m32: self.offset_y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_round_trips_and_zooms_around_cursor() {
        let mut cam = Camera2D { offset_x: 120.0, offset_y: -40.0, zoom: 1.25 };
        let (sx, sy) = (320.0, 210.0);
        let (wx_before, wy_before) = cam.screen_to_world(sx, sy);
        let (sx2, sy2) = cam.world_to_screen(wx_before, wy_before);
        assert!((sx - sx2).abs() < 1e-3 && (sy - sy2).abs() < 1e-3);

        cam.zoom_at(sx, sy, 1.4);
        let (wx_after, wy_after) = cam.screen_to_world(sx, sy);
        assert!((wx_before - wx_after).abs() < 1e-3);
        assert!((wy_before - wy_after).abs() < 1e-3);
    }

    #[test]
    fn camera_culling_fit_and_lod() {
        let mut cam = Camera2D::default();
        let vp = RectF { x: 0.0, y: 0.0, w: 800.0, h: 600.0 };
        assert!(cam.is_visible(RectF { x: 100.0, y: 100.0, w: 120.0, h: 80.0 }, vp));
        assert!(!cam.is_visible(RectF { x: 900.0, y: 100.0, w: 120.0, h: 80.0 }, vp));

        cam.fit_bounds(RectF { x: 1000.0, y: 1000.0, w: 400.0, h: 300.0 }, vp, 40.0);
        assert!(cam.is_visible(RectF { x: 1050.0, y: 1050.0, w: 100.0, h: 100.0 }, vp));
        assert_eq!(cam.lod(), Lod::Full);

        cam.zoom = 0.40;
        assert_eq!(cam.lod(), Lod::Full);
        cam.zoom = 0.20;
        assert_eq!(cam.lod(), Lod::TitlesOnly);
        cam.zoom = 0.10;
        assert_eq!(cam.lod(), Lod::BlocksOnly);

        cam.zoom_at(0.0, 0.0, 0.01);
        assert!((cam.zoom - 0.05).abs() < 1e-4);
    }
}
