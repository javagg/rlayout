use gpui::Pixels;

use rlayout_core::geom::{PointI64, RectI64};

/// Camera/viewport transform: maps layout coordinates (i64) to screen pixels.
///
/// The transform is:
///   screen_x = (layout_x - offset_x) * zoom
///   screen_y = (layout_y - offset_y) * zoom  (y is flipped for screen coords)
///
/// We store `offset` as the layout coordinate at the top-left corner of the viewport,
/// and `zoom` as pixels-per-layout-unit.
#[derive(Debug, Clone)]
pub struct Viewport {
    pub offset_x: f64,
    pub offset_y: f64,
    pub zoom: f64,
    pub width: f64,
    pub height: f64,
}

impl Viewport {
    pub fn new() -> Self {
        Self {
            offset_x: 0.0,
            offset_y: 0.0,
            zoom: 1.0,
            width: 800.0,
            height: 600.0,
        }
    }

    pub fn set_size(&mut self, width: f64, height: f64) {
        self.width = width;
        self.height = height;
    }

    pub fn layout_to_screen_x(&self, lx: f64) -> Pixels {
        gpui::px(((lx - self.offset_x) * self.zoom) as f32)
    }

    pub fn layout_to_screen_y(&self, ly: f64) -> Pixels {
        // Flip y: layout y increases upward, screen y increases downward
        gpui::px((self.height - (ly - self.offset_y) * self.zoom) as f32)
    }

    pub fn screen_to_layout_x(&self, sx: f32) -> f64 {
        sx as f64 / self.zoom + self.offset_x
    }

    pub fn screen_to_layout_y(&self, sy: f32) -> f64 {
        (self.height - sy as f64) / self.zoom + self.offset_y
    }

    pub fn screen_to_layout(&self, sx: f32, sy: f32) -> (f64, f64) {
        (self.screen_to_layout_x(sx), self.screen_to_layout_y(sy))
    }

    pub fn layout_length_to_screen(&self, len: f64) -> Pixels {
        gpui::px((len * self.zoom) as f32)
    }

    /// Pan by screen pixel delta.
    pub fn pan(&mut self, dx_screen: f32, dy_screen: f32) {
        self.offset_x -= dx_screen as f64 / self.zoom;
        self.offset_y += dy_screen as f64 / self.zoom;
    }

    /// Zoom centered on a screen point.
    pub fn zoom_at(&mut self, screen_x: f32, screen_y: f32, factor: f64) {
        let (lx, ly) = self.screen_to_layout(screen_x, screen_y);
        self.zoom *= factor;
        self.zoom = self.zoom.clamp(1e-6, 1e6);
        // After zoom change, adjust offset so (lx, ly) stays at (screen_x, screen_y)
        self.offset_x = lx - screen_x as f64 / self.zoom;
        self.offset_y = ly - (self.height - screen_y as f64) / self.zoom;
    }

    /// Fit a layout bounding box into the viewport with some margin.
    pub fn fit_rect(&mut self, rect: &RectI64) {
        if rect.is_empty() {
            return;
        }
        let margin = 0.05;
        let layout_w = rect.width() as f64;
        let layout_h = rect.height() as f64;
        if layout_w == 0.0 || layout_h == 0.0 {
            return;
        }

        let zoom_x = self.width * (1.0 - 2.0 * margin) / layout_w;
        let zoom_y = self.height * (1.0 - 2.0 * margin) / layout_h;
        self.zoom = zoom_x.min(zoom_y);
        self.zoom = self.zoom.clamp(1e-6, 1e6);

        let center_x = (rect.x1 as f64 + rect.x2 as f64) / 2.0;
        let center_y = (rect.y1 as f64 + rect.y2 as f64) / 2.0;
        self.offset_x = center_x - self.width / (2.0 * self.zoom);
        self.offset_y = center_y - self.height / (2.0 * self.zoom);
    }

    /// The layout-coordinate bounding box visible in the viewport.
    pub fn visible_rect(&self) -> RectI64 {
        let (lx1, ly1) = self.screen_to_layout(0.0, self.height as f32);
        let (lx2, ly2) = self.screen_to_layout(self.width as f32, 0.0);
        RectI64::new(lx1 as i64, ly1 as i64, lx2 as i64, ly2 as i64)
    }

    pub fn point_to_layout(&self, screen_point: gpui::Point<Pixels>) -> PointI64 {
        let (lx, ly) = self.screen_to_layout(f32::from(screen_point.x), f32::from(screen_point.y));
        PointI64::new(lx as i64, ly as i64)
    }
}
