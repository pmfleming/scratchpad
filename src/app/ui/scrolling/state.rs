use eframe::egui::{Id, Pos2, Ui, Vec2};

use super::acceleration::ScrollAccelerationState;

/// Persistent scroll state stored in `egui::Memory` keyed by a stable `Id`.
///
/// Coordinates are in pixels at this layer. The row-aware layer (Phase 2's
/// `ScrollManager`) translates between display rows / piece-tree anchors and
/// the pixel offset stored here.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ScrollState {
    /// Current scroll offset, in pixels. `(0,0)` is content origin.
    pub(crate) offset: Vec2,
    /// Last observed content size (pixels).
    pub(crate) content_size: Vec2,
    /// Last observed inner viewport size (pixels, excluding scrollbars).
    pub(crate) viewport_size: Vec2,
    /// Scrollbar drag state (per axis): origin pointer position when drag began,
    /// and the offset value at that moment. `None` when not dragging.
    pub(crate) scrollbar_drag: [Option<ScrollbarDragState>; 2],
    pub(super) wheel_acceleration: [ScrollAccelerationState; 2],
    /// Wheel movement too small to change the offset yet: far down a file, a
    /// step through a line of very many rows can be.
    pub(super) wheel_left: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ScrollbarDragState {
    pub(crate) origin_pointer: Pos2,
    pub(crate) origin_offset: f32,
    /// The largest offset seen during the drag. The content's height changes
    /// as other rows are laid out; were the drag scaled by the current one,
    /// a pointer held still could move the view back and forth.
    pub(crate) max_offset: f32,
}

impl ScrollState {
    #[must_use]
    pub(crate) fn load(ui: &Ui, id: Id) -> Self {
        ui.ctx()
            .data(|d| d.get_temp::<Self>(id))
            .unwrap_or_default()
    }

    pub(crate) fn store(self, ui: &Ui, id: Id) {
        ui.ctx().data_mut(|d| d.insert_temp::<Self>(id, self));
    }

    pub(crate) fn sanitize(&mut self) {
        self.offset = finite_vec2(self.offset);
        self.content_size = finite_vec2(self.content_size);
        self.viewport_size = finite_vec2(self.viewport_size);
    }

    /// Maximum permissible offset for the given content/viewport, including
    /// one viewport-height of vertical overscroll past EOF.
    #[must_use]
    pub(crate) fn max_offset(content: Vec2, viewport: Vec2, eof_overscroll: bool) -> Vec2 {
        let content = finite_vec2(content);
        let viewport = finite_vec2(viewport);
        let extra_y = if eof_overscroll { viewport.y } else { 0.0 };
        Vec2::new(
            (content.x - viewport.x).max(0.0),
            (content.y + extra_y - viewport.y).max(0.0),
        )
    }

    pub(crate) fn clamp_offset(&mut self, eof_overscroll: bool) {
        self.sanitize();
        let max = Self::max_offset(self.content_size, self.viewport_size, eof_overscroll);
        self.offset.x = self.offset.x.clamp(0.0, max.x);
        self.offset.y = self.offset.y.clamp(0.0, max.y);
    }
}

fn finite_axis(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

pub(super) fn finite_vec2(value: Vec2) -> Vec2 {
    Vec2::new(finite_axis(value.x), finite_axis(value.y))
}
