use crate::app::CanonicalPathKey;
use crate::app::domain::{BufferId, BufferState, EditorViewState, PaneNode, ViewId, tab_support};
use std::collections::HashSet;

mod buffers;
mod layout;
mod layout_state;
mod promotion;
mod repair;
pub(crate) mod summary;

pub use buffers::WorkspaceTabBuffers;
pub use layout_state::WorkspaceTabLayout;
#[cfg(test)]
pub(crate) use layout_state::take_view_lookups;

#[derive(Clone)]
pub struct WorkspaceTab {
    pub layout_id: u64,
    pub buffers: WorkspaceTabBuffers,
    pub layout: WorkspaceTabLayout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabAttentionState {
    AutoEdit,
    Dirty,
    DiskProblem,
    StorageProblem,
}

static NEXT_LAYOUT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(crate) fn next_layout_id() -> u64 {
    NEXT_LAYOUT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn register_existing_layout_id(id: u64) {
    NEXT_LAYOUT_ID.fetch_max(id.saturating_add(1), std::sync::atomic::Ordering::Relaxed);
}

impl WorkspaceTab {
    #[must_use]
    pub fn new(buffer: BufferState) -> Self {
        let layout = WorkspaceTabLayout::new(buffer.id);
        Self {
            layout_id: next_layout_id(),
            buffers: WorkspaceTabBuffers::new(buffer),
            layout,
        }
    }

    #[must_use]
    pub fn restored(
        buffer: BufferState,
        views: Vec<EditorViewState>,
        root_pane: PaneNode,
        active_view_id: ViewId,
    ) -> Self {
        Self::restored_with_buffers(buffer, Vec::new(), views, root_pane, active_view_id)
    }

    #[must_use]
    pub fn restored_with_buffers(
        buffer: BufferState,
        extra_buffers: Vec<BufferState>,
        views: Vec<EditorViewState>,
        root_pane: PaneNode,
        active_view_id: ViewId,
    ) -> Self {
        let mut tab = Self {
            layout_id: next_layout_id(),
            buffers: WorkspaceTabBuffers::restored(buffer, extra_buffers),
            layout: WorkspaceTabLayout::restored(views, root_pane, active_view_id),
        };
        tab.repair_restored_state();
        tab
    }

    #[must_use]
    pub fn untitled() -> Self {
        Self::new(BufferState::new("Untitled".to_owned(), String::new(), None))
    }

    #[must_use]
    pub fn display_name(&self) -> String {
        summary::display_name(self)
    }

    #[must_use]
    pub fn file_group_count(&self) -> usize {
        self.distinct_buffer_count()
    }

    pub fn activate_view(&mut self, view_id: ViewId) -> bool {
        if !self.layout.contains_view(view_id) {
            return false;
        }

        self.layout.set_active_view_id(view_id);
        self.sync_active_buffer_to_active_view()
    }

    /// Makes a view of `buffer_id` active unless that buffer already is;
    /// `false` when no view in this tab shows it.
    pub fn activate_buffer(&mut self, buffer_id: BufferId) -> bool {
        if self.active_buffer().id != buffer_id {
            let Some(view_id) = self.first_view_for_buffer(buffer_id) else {
                return false;
            };
            self.activate_view(view_id);
        }
        self.active_buffer().id == buffer_id
    }

    #[must_use]
    pub fn first_view_for_buffer(&self, buffer_id: BufferId) -> Option<ViewId> {
        self.layout
            .views()
            .iter()
            .find(|view| view.buffer_id == buffer_id)
            .map(|view| view.id)
    }

    fn push_buffer_if_missing(&mut self, buffer: BufferState) {
        self.buffers.push_if_missing(buffer);
    }

    pub(super) fn distinct_buffer_count(&self) -> usize {
        self.layout
            .views()
            .iter()
            .map(|view| view.buffer_id)
            .collect::<HashSet<_>>()
            .len()
    }

    pub(super) fn distinct_buffer_names_in_view_order(&self) -> Vec<String> {
        let ordered_view_ids = self.ordered_view_ids_in_layout_order();
        let mut names =
            tab_support::ordered_buffer_ids_with_fallback(self.layout.views(), &ordered_view_ids)
                .into_iter()
                .filter_map(|buffer_id| {
                    self.buffer_by_id(buffer_id)
                        .map(|buffer| buffer.name.clone())
                })
                .collect::<Vec<_>>();

        if names.is_empty() {
            names.push(self.buffers.active().name.clone());
        }

        names
    }

    fn sync_active_buffer_to_active_view(&mut self) -> bool {
        let Some(active_buffer_id) = self.layout.active_view().map(|view| view.buffer_id) else {
            return false;
        };

        self.buffers.sync_active_buffer_to(active_buffer_id)
    }

    fn prune_unused_buffers(&mut self) {
        let referenced_buffer_ids = self
            .layout
            .views()
            .iter()
            .map(|view| view.buffer_id)
            .collect::<HashSet<_>>();

        if !referenced_buffer_ids.contains(&self.buffers.active().id) {
            self.sync_active_buffer_to_active_view();
        }

        self.buffers.prune_to_buffer_ids(&referenced_buffer_ids);
    }

    pub(crate) fn remove_duplicate_path_buffers(
        &mut self,
        seen: &mut HashSet<CanonicalPathKey>,
    ) -> bool {
        // An old session may already contain two hard-link or symlink aliases
        // with independently edited text. Detach the later alias as a recovered
        // copy instead of discarding it or leaving two writable file owners.
        let mut exact_seen = seen.clone();
        for buffer in self.buffers_mut() {
            let Some(key) = buffer.path_key.clone() else {
                continue;
            };
            if !exact_seen.contains(&key) && exact_seen.iter().any(|other| other.matches(&key)) {
                buffer.recover_as_untitled("recovered");
            } else {
                exact_seen.insert(key);
            }
        }
        let duplicate_buffer_ids = self
            .buffers()
            .filter_map(|buffer| {
                let key = buffer.path_key.as_ref()?;
                (!seen.insert(key.clone())).then_some(buffer.id)
            })
            .collect::<HashSet<_>>();

        if duplicate_buffer_ids.is_empty() {
            return true;
        }

        if self
            .layout
            .views()
            .iter()
            .all(|view| duplicate_buffer_ids.contains(&view.buffer_id))
        {
            return false;
        }

        let duplicate_view_ids = self
            .layout
            .views()
            .iter()
            .filter(|view| duplicate_buffer_ids.contains(&view.buffer_id))
            .map(|view| view.id)
            .collect::<Vec<_>>();

        for view_id in duplicate_view_ids {
            let _ = self.close_view(view_id);
        }

        true
    }

    fn active_buffer_id_for_view(
        views: &[EditorViewState],
        active_view_id: ViewId,
    ) -> Option<BufferId> {
        views
            .iter()
            .find(|view| view.id == active_view_id)
            .map(|view| view.buffer_id)
    }
}
