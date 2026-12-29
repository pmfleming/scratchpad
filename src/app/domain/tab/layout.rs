use super::WorkspaceTab;
use crate::app::domain::{
    BufferId, BufferState, EditorViewState, PaneNode, SplitAxis, TileDirection, ViewId,
};
use std::collections::HashSet;

impl WorkspaceTab {
    pub(crate) fn clear_transient_view_state(&mut self) {
        let mut anchors_to_release = std::collections::HashMap::<_, Vec<_>>::new();
        for view in self.layout.views_mut() {
            view.editor_has_focus = false;
            drop(view.layout_cache.take_awaited_text());
            view.latest_display_snapshot = None;
            view.latest_display_snapshot_revision = None;
            for anchor in view.take_runtime_anchors_for_release() {
                anchors_to_release
                    .entry(view.buffer_id)
                    .or_default()
                    .push(anchor);
            }
        }

        for (buffer_id, anchors) in anchors_to_release {
            if let Some(buffer) = self.buffer_by_id_mut(buffer_id) {
                buffer
                    .document_mut()
                    .piece_tree_mut()
                    .release_anchors(&anchors);
            }
        }
    }

    /// Whether the tab is shown while its text is still being loaded.
    pub(crate) fn text_is_coming(&self) -> bool {
        self.active_buffer().text_is_coming
    }

    pub(crate) fn set_text_is_coming(&mut self, coming: bool) {
        for buffer in self.buffers_mut() {
            buffer.text_is_coming = coming;
        }
    }

    pub(crate) fn forget_queued_input(&mut self) {
        for view in self.layout.views_mut() {
            view.deferred_editor_events.clear();
        }
    }

    /// Takes over what the user did to `shell`, the tab as it was shown before
    /// its text was there: the zoom, the view in use and the queued input.
    pub(crate) fn take_over_from_shell(&mut self, shell: &mut Self) {
        for view in self.layout.views_mut() {
            if let Some(shown) = shell.layout.view_mut(view.id) {
                view.set_zoom_factor(shown.zoom_factor());
                view.deferred_editor_events = std::mem::take(&mut shown.deferred_editor_events);
            }
        }
        let shown = shell.layout.active_view_id();
        if shown != self.layout.active_view_id() {
            self.activate_view(shown);
        }
    }

    /// Invalidate every view before replacing the document, preserving its buffer id.
    pub(crate) fn replace_buffer_from_loaded(
        &mut self,
        buffer_id: BufferId,
        loaded: BufferState,
    ) -> Option<&mut BufferState> {
        self.replace_buffer_from_loaded_source(buffer_id, loaded, None)
    }

    pub(crate) fn replace_buffer_from_loaded_source(
        &mut self,
        buffer_id: BufferId,
        loaded: BufferState,
        source: Option<crate::app::domain::buffer::PieceSource>,
    ) -> Option<&mut BufferState> {
        let buffer = self.buffers.by_id_mut(buffer_id)?;
        for view in self
            .layout
            .views_mut()
            .iter_mut()
            .filter(|view| view.buffer_id == buffer_id)
        {
            view.latest_display_snapshot = None;
            view.latest_display_snapshot_revision = None;
            for anchor in view.take_runtime_anchors_for_release() {
                buffer
                    .document_mut()
                    .piece_tree_mut()
                    .release_anchor(anchor);
            }
        }
        let replaced = if let Some(source) = source {
            buffer.replace_from_loaded_buffer_source(loaded, source)
        } else {
            buffer.replace_from_loaded_buffer(loaded)
        };
        replaced.then_some(buffer)
    }

    pub fn close_view(&mut self, view_id: ViewId) -> bool {
        if self.layout.leaf_count() <= 1 {
            return false;
        }

        if !self.layout.contains_view(view_id) {
            return false;
        }

        if let Some((buffer, view)) = self.buffer_and_view_mut(view_id) {
            for anchor in view.take_runtime_anchors_for_release() {
                buffer
                    .document_mut()
                    .piece_tree_mut()
                    .release_anchor(anchor);
            }
        }

        if !self.layout.remove_view(view_id) {
            return false;
        }

        self.sync_active_buffer_to_active_view();
        self.prune_unused_buffers();
        true
    }

    pub(crate) fn ordered_view_ids_in_layout_order(&self) -> Vec<ViewId> {
        self.layout.ordered_view_ids()
    }

    pub(super) fn ordered_view_ids(root_pane: &PaneNode) -> Vec<ViewId> {
        let mut ordered = Vec::new();
        root_pane.collect_view_ids_in_order(&mut ordered);
        ordered
    }

    pub fn split_active_view(&mut self, axis: SplitAxis) -> Option<ViewId> {
        self.split_active_view_with_placement(axis, false, 0.5)
    }

    pub(crate) fn split_active_view_with_placement(
        &mut self,
        axis: SplitAxis,
        new_view_first: bool,
        ratio: f32,
    ) -> Option<ViewId> {
        let active_buffer_id = self.active_buffer().id;
        self.split_view_for_buffer(
            self.layout.active_view_id(),
            active_buffer_id,
            axis,
            new_view_first,
            ratio,
        )
    }

    pub fn open_buffer_as_split(
        &mut self,
        buffer: BufferState,
        axis: SplitAxis,
        place_after: bool,
        ratio: f32,
    ) -> Option<ViewId> {
        self.open_buffer_in_view(
            self.layout.active_view_id(),
            buffer,
            axis,
            place_after,
            ratio,
        )
    }

    pub fn open_buffer_with_balanced_layout(&mut self, buffer: BufferState) -> Option<ViewId> {
        let (target_view_id, target_depth) = self.layout.root_pane.shallowest_leaf();
        let axis = if target_depth % 2 == 0 {
            SplitAxis::Vertical
        } else {
            SplitAxis::Horizontal
        };

        self.open_buffer_in_view(target_view_id, buffer, axis, false, 0.5)
    }

    fn open_buffer_in_view(
        &mut self,
        target_view_id: ViewId,
        buffer: BufferState,
        axis: SplitAxis,
        new_view_first: bool,
        ratio: f32,
    ) -> Option<ViewId> {
        let new_view_id =
            self.split_view_for_buffer(target_view_id, buffer.id, axis, new_view_first, ratio)?;
        self.buffers.push_extra(buffer);
        self.sync_active_buffer_to_active_view();
        Some(new_view_id)
    }

    /// Whether the active view is in the layout, which is where a tab combined
    /// with this one is placed.
    pub(crate) fn has_place_beside_active_view(&self) -> bool {
        self.layout
            .root_pane
            .contains_view(self.layout.active_view_id())
    }

    /// Moves the files and views of `source` beside the active view and
    /// returns the view that is active then. With no place for them in the
    /// layout nothing changes and `source` is handed back.
    pub fn combine_with_tab(
        &mut self,
        source: WorkspaceTab,
        axis: SplitAxis,
        new_view_first: bool,
        ratio: f32,
    ) -> Result<ViewId, Box<WorkspaceTab>> {
        if !self.has_place_beside_active_view() {
            return Err(Box::new(source));
        }
        let target_view_id = self.layout.active_view_id();
        let WorkspaceTab {
            buffers, layout, ..
        } = source;
        let (buffer, extra_buffers) = buffers.into_parts();
        let (views, root_pane, active_view_id) = layout.into_parts();

        let placed = self.layout.root_pane.split_view_with_node(
            target_view_id,
            axis,
            root_pane,
            new_view_first,
            ratio,
        );
        debug_assert!(placed, "the active view is in the layout");

        self.push_buffer_if_missing(buffer);
        for extra_buffer in extra_buffers {
            self.push_buffer_if_missing(extra_buffer);
        }
        self.layout.views.extend(views);
        self.layout.active_view_id = active_view_id;
        self.sync_active_buffer_to_active_view();
        Ok(active_view_id)
    }

    pub fn rebalance_views_equally(&mut self) -> bool {
        self.rebalance_views_equally_for_axis(SplitAxis::Vertical)
    }

    pub fn resize_active_view_in_direction(
        &mut self,
        direction: TileDirection,
        delta: f32,
    ) -> bool {
        self.layout
            .root_pane
            .resize_view_in_direction(self.layout.active_view_id, direction, delta)
    }

    pub fn move_active_view_in_direction(&mut self, direction: TileDirection) -> bool {
        self.layout
            .root_pane
            .move_view_in_direction(self.layout.active_view_id, direction)
    }

    pub fn rebalance_views_equally_for_axis(&mut self, root_axis: SplitAxis) -> bool {
        if self.layout.views.is_empty() {
            return false;
        }

        let ordered_view_ids = self.rebalanced_view_order();
        let Some(root_pane) = Self::balanced_root_from_view_ids(&ordered_view_ids, root_axis)
        else {
            return false;
        };

        self.layout.root_pane = root_pane;
        self.sync_active_buffer_to_active_view()
    }

    fn build_split_view(buffer_id: BufferId, source_view: &EditorViewState) -> EditorViewState {
        let mut new_view = EditorViewState::new(buffer_id);
        new_view.look = source_view.look;
        new_view.set_zoom_factor(source_view.zoom_factor());
        new_view.cursor_range = source_view.cursor_range;
        new_view.set_cursor_horizontal_goal(source_view.cursor_horizontal_goal());
        new_view.pending_cursor_range = source_view.pending_cursor_range;
        new_view.scroll = source_view.scroll.clone();
        new_view
            .latest_display_snapshot
            .clone_from(&source_view.latest_display_snapshot);
        new_view.latest_display_snapshot_revision = source_view.latest_display_snapshot_revision;
        // A view not drawn yet has no galleys to share.
        if !source_view.layout_cache.is_empty() {
            new_view.layout_cache = source_view.layout_cache.clone();
        }
        new_view.search_highlights = source_view.search_highlights.clone();
        new_view
            .search_replacement_preview
            .clone_from(&source_view.search_replacement_preview);
        new_view
    }

    fn split_view_for_buffer(
        &mut self,
        target_view_id: ViewId,
        buffer_id: BufferId,
        axis: SplitAxis,
        new_view_first: bool,
        ratio: f32,
    ) -> Option<ViewId> {
        let source_view = self.layout.view(target_view_id)?;
        let new_view = Self::build_split_view(buffer_id, source_view);
        self.layout
            .insert_split_view(target_view_id, axis, new_view, new_view_first, ratio)
    }

    fn rebalanced_view_order(&self) -> Vec<ViewId> {
        let mut ordered_view_ids = self.ordered_view_ids_from_layout();
        self.append_missing_view_ids(&mut ordered_view_ids);
        ordered_view_ids
    }

    fn ordered_view_ids_from_layout(&self) -> Vec<ViewId> {
        let mut ordered_view_ids = Vec::with_capacity(self.layout.views.len());
        self.layout
            .root_pane
            .collect_view_ids_in_order(&mut ordered_view_ids);
        ordered_view_ids
    }

    fn append_missing_view_ids(&self, ordered_view_ids: &mut Vec<ViewId>) {
        if ordered_view_ids.len() >= self.layout.views.len() {
            return;
        }

        let mut seen_view_ids = ordered_view_ids.iter().copied().collect::<HashSet<_>>();
        for view in &self.layout.views {
            if seen_view_ids.insert(view.id) {
                ordered_view_ids.push(view.id);
            }
        }
    }

    fn balanced_root_from_view_ids(
        ordered_view_ids: &[ViewId],
        root_axis: SplitAxis,
    ) -> Option<PaneNode> {
        PaneNode::balanced_from_view_ids(ordered_view_ids, root_axis)
    }
}
