use super::WorkspaceTab;
use crate::app::domain::tab::summary;
use crate::app::domain::{BufferId, EditorViewState, PaneNode, ViewId, tab_support};
use std::collections::{HashMap, HashSet};

impl WorkspaceTab {
    pub(crate) fn promote_view_to_new_tab(&mut self, view_id: ViewId) -> Option<WorkspaceTab> {
        if !summary::can_promote_view(self, view_id) {
            return None;
        }

        let plan = self.build_view_promotion_plan(view_id)?;
        let (remaining_views, promoted_views) =
            self.take_partitioned_views(&plan.promoted_view_ids);
        let promoted_buffer =
            self.take_buffer_by_id(plan.promoted_buffer_id, plan.replacement_buffer_id)?;

        self.layout.views = remaining_views;
        self.layout.active_view_id = plan.remaining_active_view_id;
        self.sync_active_buffer_to_active_view();
        self.prune_unused_buffers();

        Some(WorkspaceTab::restored(
            promoted_buffer,
            promoted_views,
            plan.promoted_root,
            plan.promoted_active_view_id,
        ))
    }

    #[must_use]
    pub(crate) fn into_tabs_per_file(self) -> Vec<WorkspaceTab> {
        let WorkspaceTab {
            buffers, layout, ..
        } = self;
        let (buffer, extra_buffers) = buffers.into_parts();
        let (views, root_pane, active_view_id) = layout.into_parts();

        let ordered_view_ids = Self::ordered_view_ids(&root_pane);
        let active_buffer_id = Self::active_buffer_id_for_view(&views, active_view_id);
        let ordered_buffer_ids =
            tab_support::ordered_buffer_ids_with_fallback(&views, &ordered_view_ids);

        let mut buffers = std::iter::once(buffer)
            .chain(extra_buffers)
            .map(|buffer| (buffer.id, buffer))
            .collect::<HashMap<_, _>>();

        let mut views_by_buffer = tab_support::group_views_by_buffer(views);
        let view_order = tab_support::view_order_lookup(&ordered_view_ids);

        ordered_buffer_ids
            .into_iter()
            .filter_map(|buffer_id| {
                tab_support::take_file_tab_parts(
                    buffer_id,
                    &root_pane,
                    active_view_id,
                    active_buffer_id,
                    &mut buffers,
                    &mut views_by_buffer,
                    &view_order,
                )
            })
            .map(|parts| {
                WorkspaceTab::restored(
                    parts.buffer,
                    parts.views,
                    parts.root_pane,
                    parts.active_view_id,
                )
            })
            .collect()
    }

    fn build_view_promotion_plan(
        &mut self,
        view_id: ViewId,
    ) -> Option<tab_support::ViewPromotionPlan> {
        let promoted_buffer_id = self.layout.view(view_id)?.buffer_id;
        let tab_support::ViewIdPartition {
            selected_view_ids: promoted_view_ids,
            remaining_view_ids,
        } = tab_support::partition_view_ids_by_buffer(&self.layout.views, promoted_buffer_id);

        let promoted_root = self.prepare_view_partition(&promoted_view_ids, &remaining_view_ids)?;
        let promoted_active_view_id =
            tab_support::resolve_active_view_id(&promoted_view_ids, view_id, &promoted_root);
        let remaining_active_view_id = tab_support::resolve_active_view_id(
            &remaining_view_ids,
            self.layout.active_view_id,
            &self.layout.root_pane,
        );
        let replacement_buffer_id = self.layout.view(remaining_active_view_id)?.buffer_id;

        Some(tab_support::ViewPromotionPlan {
            promoted_buffer_id,
            promoted_view_ids,
            promoted_root,
            promoted_active_view_id,
            remaining_active_view_id,
            replacement_buffer_id,
        })
    }

    fn prepare_view_partition(
        &mut self,
        promoted_view_ids: &HashSet<ViewId>,
        remaining_view_ids: &HashSet<ViewId>,
    ) -> Option<PaneNode> {
        if promoted_view_ids.is_empty() || remaining_view_ids.is_empty() {
            return None;
        }

        let promoted_root =
            tab_support::retained_root_for_views(&self.layout.root_pane, promoted_view_ids)?;
        self.layout
            .root_pane
            .retain_views(remaining_view_ids)
            .then_some(promoted_root)
    }

    fn take_partitioned_views(
        &mut self,
        promoted_view_ids: &HashSet<ViewId>,
    ) -> (Vec<EditorViewState>, Vec<EditorViewState>) {
        let mut remaining_views =
            Vec::with_capacity(self.layout.views.len() - promoted_view_ids.len());
        let mut promoted_views = Vec::with_capacity(promoted_view_ids.len());
        for view in std::mem::take(&mut self.layout.views) {
            if promoted_view_ids.contains(&view.id) {
                promoted_views.push(view);
            } else {
                remaining_views.push(view);
            }
        }
        (remaining_views, promoted_views)
    }

    fn take_buffer_by_id(
        &mut self,
        buffer_id: BufferId,
        replacement_buffer_id: BufferId,
    ) -> Option<crate::app::domain::BufferState> {
        self.buffers.take_by_id(buffer_id, replacement_buffer_id)
    }
}

#[cfg(test)]
mod tests {
    use crate::app::domain::{BufferState, SplitAxis, WorkspaceTab};

    #[test]
    fn into_tabs_per_file_keeps_each_buffer_with_its_own_views_in_layout_order() {
        let first = BufferState::new("first.txt".into(), "one".into(), None);
        let first_id = first.id;
        let mut tab = WorkspaceTab::new(first);
        let first_view = tab.layout.active_view_id();
        let second = BufferState::new("second.txt".into(), "two".into(), None);
        let second_id = second.id;
        tab.open_buffer_as_split(second, SplitAxis::Vertical, true, 0.5)
            .unwrap();
        let second_split = tab.split_active_view(SplitAxis::Horizontal).unwrap();
        let mut layout_order = Vec::new();
        for view_id in tab.ordered_view_ids_in_layout_order() {
            let buffer_id = tab.layout.view(view_id).unwrap().buffer_id;
            if !layout_order.contains(&buffer_id) {
                layout_order.push(buffer_id);
            }
        }

        let tabs = tab.into_tabs_per_file();

        let tab_buffers = tabs
            .iter()
            .map(|tab| tab.buffers().map(|buffer| buffer.id).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        assert_eq!(
            tab_buffers,
            layout_order.iter().map(|id| vec![*id]).collect::<Vec<_>>()
        );
        let tab_for = |id| {
            tabs.iter()
                .find(|tab| tab.active_buffer().id == id)
                .unwrap()
        };
        // The file without the active view falls back to its first view; the
        // active file keeps its active view and both of its split views.
        assert_eq!(tab_for(first_id).layout.active_view_id(), first_view);
        assert_eq!(tab_for(first_id).layout.views().len(), 1);
        assert_eq!(tab_for(second_id).layout.active_view_id(), second_split);
        assert_eq!(tab_for(second_id).layout.views().len(), 2);
    }
}
