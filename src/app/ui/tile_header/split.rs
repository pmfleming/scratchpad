mod drag;
mod geometry;
mod preview;
#[cfg(test)]
mod tests;

use crate::app::domain::{SplitAxis, SplitPath, ViewId};
use eframe::egui;

pub(crate) const TILE_GAP: f32 = 6.0;
pub(crate) const SPLIT_DRAG_THRESHOLD: f32 = 12.0;

#[derive(Clone, Copy)]
pub(crate) struct SplitHandleDragState {
    pub(crate) start_pos: egui::Pos2,
    pub(crate) current_pos: egui::Pos2,
}

pub(crate) struct SplitPreviewOverlay {
    pub(crate) axis: Option<SplitAxis>,
    pub(crate) new_view_first: bool,
    pub(crate) ratio: f32,
    pub(crate) pointer_pos: egui::Pos2,
    pub(crate) tile_rect: egui::Rect,
    pub(crate) handle_anchor: egui::Pos2,
    pub(crate) title: String,
    pub(crate) preview_lines: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) enum TileAction {
    Activate(ViewId),
    Close(ViewId),
    /// Closes the tab at this index, asking about unsaved text.
    CloseTab(usize),
    Promote(ViewId),
    ResizeSplit {
        path: crate::app::domain::SplitPath,
        ratio: f32,
    },
    Split {
        axis: SplitAxis,
        new_view_first: bool,
        ratio: f32,
    },
}

pub(crate) struct TileSplitHandler {
    id: egui::Id,
    view_id: ViewId,
    tile_rect: egui::Rect,
}

impl TileSplitHandler {
    #[must_use]
    pub(crate) fn new(pane_path: &SplitPath, view_id: ViewId, tile_rect: egui::Rect) -> Self {
        Self {
            id: drag::split_drag_state_id(pane_path),
            view_id,
            tile_rect,
        }
    }

    #[must_use]
    pub(crate) fn is_dragging(&self, ui: &egui::Ui) -> bool {
        drag::split_drag_active(ui, self.id)
    }

    pub(crate) fn handle_interaction(
        &self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        actions: &mut Vec<TileAction>,
    ) -> Option<SplitHandleDragState> {
        drag::handle_split_interaction(ui, response, self.id, self.tile_rect, self.view_id, actions)
    }

    #[must_use]
    pub(crate) fn make_preview(
        &self,
        state: SplitHandleDragState,
        title: String,
        preview_lines: Vec<String>,
        handle_rect: egui::Rect,
    ) -> SplitPreviewOverlay {
        let spec = geometry::split_preview_spec(self.tile_rect, state.start_pos, state.current_pos);
        SplitPreviewOverlay {
            axis: spec.map(|(axis, _, _)| axis),
            new_view_first: spec.is_some_and(|(_, new_view_first, _)| new_view_first),
            ratio: spec.map_or(0.5, |(_, _, ratio)| ratio),
            pointer_pos: state.current_pos,
            tile_rect: self.tile_rect,
            handle_anchor: handle_rect.right_top(),
            title,
            preview_lines,
        }
    }
}

pub(crate) fn paint_split_preview(ui: &egui::Ui, overlay: &SplitPreviewOverlay) {
    preview::paint_split_preview(ui, overlay);
}

pub(crate) fn split_drag_active_for_context(ctx: &egui::Context) -> bool {
    drag::split_drag_active_for_context(ctx)
}

pub(crate) use geometry::split_rect;
pub(crate) use preview::build_preview_lines;
