use eframe::egui::{Rect, Vec2};

/// Per-frame layout measurements that the scroll manager needs to resolve
/// intents. Populated by the renderer after layout, before input arbitration.
#[derive(Clone, Copy, Debug)]
pub struct ViewportMetrics {
    /// Viewport rect on screen (pixels), excluding gutter and scrollbar.
    pub viewport_rect: Rect,
    /// Pixel height of one display row at current font.
    pub row_height: f32,
}

impl Default for ViewportMetrics {
    fn default() -> Self {
        Self {
            viewport_rect: Rect::from_min_size(eframe::egui::Pos2::ZERO, Vec2::ZERO),
            row_height: 0.0,
        }
    }
}

/// Total content extent. Derived from the display-row pipeline (Phase 3), not
/// from logical line count.
#[derive(Clone, Copy, Debug, Default)]
pub struct ContentExtent {
    /// Total content height in pixels.
    pub height: f32,
    /// Maximum line width across all display rows (pixels).
    pub max_line_width: f32,
}
