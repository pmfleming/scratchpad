use crate::app::domain::buffer::{name_changes, title::UNTITLED};
use crate::app::domain::{BufferId, BufferState, EditorViewState, PaneNode, ViewId, tab_support};
use crate::app::path_identity::{ObservedPath, alias_index::AliasIndex};
use std::collections::HashSet;

mod layout;
mod promotion;
pub(crate) mod summary;

#[derive(Clone)]
pub struct WorkspaceTab {
    pub layout_id: u64,
    pub buffers: WorkspaceTabBuffers,
    pub layout: WorkspaceTabLayout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabAttentionState {
    AutoEdit,
    Dirty,
    DiskProblem,
    StorageProblem,
}

/// What closing a pane takes away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaneClosing {
    /// The pane: its file is open in another one.
    Pane,
    /// The pane and its file, which no other pane shows.
    PaneAndFile,
    /// The only pane of the tab, and so the tab.
    File,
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
    pub(crate) fn restored(
        buffer: BufferState,
        views: Vec<EditorViewState>,
        root_pane: PaneNode,
        active_view_id: ViewId,
    ) -> Self {
        Self::restored_with_buffers(buffer, Vec::new(), views, root_pane, active_view_id)
    }

    #[must_use]
    pub(crate) fn restored_with_buffers(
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

    /// Gives the tab, its documents and its views ids that no other has.
    pub(crate) fn take_new_ids(&mut self) {
        self.layout_id = next_layout_id();
        let mut documents = std::collections::HashMap::new();
        for buffer in self.buffers.all_mut() {
            documents.insert(buffer.id, buffer.take_new_id());
        }
        let mut views = std::collections::HashMap::new();
        for view in &mut self.layout.views {
            views.insert(view.id, view.take_new_id());
            view.buffer_id = documents
                .get(&view.buffer_id)
                .copied()
                .unwrap_or(view.buffer_id);
        }
        self.layout.root_pane.rename_views(&views);
        let active = self.layout.active_view_id;
        self.layout.active_view_id = views.get(&active).copied().unwrap_or(active);
    }

    #[must_use]
    pub(crate) fn untitled() -> Self {
        Self::new(BufferState::new(UNTITLED.to_owned(), String::new(), None))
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
    pub(crate) fn activate_buffer(&mut self, buffer_id: BufferId) -> bool {
        if self.active_buffer().id != buffer_id {
            let Some(view_id) = self.first_view_for_buffer(buffer_id) else {
                return false;
            };
            self.activate_view(view_id);
        }
        self.active_buffer().id == buffer_id
    }

    #[must_use]
    pub(crate) fn first_view_for_buffer(&self, buffer_id: BufferId) -> Option<ViewId> {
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

    /// Removes the buffers whose exact path is in `seen`, and adds the paths
    /// of the others. False when nothing would be left to show.
    pub(crate) fn remove_duplicate_path_buffers(
        &mut self,
        seen: &mut AliasIndex<BufferId>,
    ) -> bool {
        let mut duplicate_buffer_ids = HashSet::new();
        for buffer in self.buffers_mut() {
            let Some(key) = &buffer.path_key else {
                continue;
            };
            if seen.get(key).is_some() {
                duplicate_buffer_ids.insert(buffer.id);
                continue;
            }
            let path = ObservedPath::again(key);
            if seen.find(&path).is_some() {
                // An old session may already contain two hard-link or symlink aliases
                // with independently edited text. Detach the later alias as a recovered
                // copy instead of discarding it or leaving two writable file owners.
                buffer.recover_as_untitled("recovered");
            } else {
                seen.insert(path, buffer.id);
            }
        }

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

impl WorkspaceTab {
    #[must_use]
    pub fn active_buffer(&self) -> &BufferState {
        self.buffers.active()
    }

    pub fn active_buffer_mut(&mut self) -> &mut BufferState {
        self.buffers.active_mut()
    }

    pub fn buffers(&self) -> impl Iterator<Item = &BufferState> {
        self.buffers.all()
    }

    pub(crate) fn buffers_mut(&mut self) -> impl Iterator<Item = &mut BufferState> {
        self.buffers.all_mut()
    }

    #[must_use]
    pub(crate) fn buffer_by_id(&self, buffer_id: BufferId) -> Option<&BufferState> {
        self.buffers.by_id(buffer_id)
    }

    pub(crate) fn buffer_by_id_mut(&mut self, buffer_id: BufferId) -> Option<&mut BufferState> {
        self.buffers.by_id_mut(buffer_id)
    }

    #[must_use]
    pub(crate) fn buffer_for_view(&self, view_id: ViewId) -> Option<&BufferState> {
        let view = self.layout.view(view_id)?;
        self.buffer_by_id(view.buffer_id)
    }

    #[must_use]
    pub(crate) fn is_last_view_for_buffer(&self, view_id: ViewId) -> Option<bool> {
        let buffer_id = self.layout.view(view_id)?.buffer_id;
        Some(self.layout.view_count_for_buffer(buffer_id) <= 1)
    }

    /// What closing the pane `view_id` takes away; `None` if it is not here.
    #[must_use]
    pub(crate) fn pane_closing(&self, view_id: ViewId) -> Option<PaneClosing> {
        let last_view = self.is_last_view_for_buffer(view_id)?;
        Some(if self.layout.leaf_count() <= 1 {
            PaneClosing::File
        } else if last_view {
            PaneClosing::PaneAndFile
        } else {
            PaneClosing::Pane
        })
    }

    pub(crate) fn buffer_and_view_mut(
        &mut self,
        view_id: ViewId,
    ) -> Option<(&mut BufferState, &mut EditorViewState)> {
        let Self {
            layout, buffers, ..
        } = self;
        let view_index = layout.views.iter().position(|view| view.id == view_id)?;
        let buffer_id = layout.views[view_index].buffer_id;
        let view = &mut layout.views[view_index];

        if buffers.buffer.id == buffer_id {
            Some((&mut buffers.buffer, view))
        } else {
            let buffer_index =
                WorkspaceTabBuffers::extra_buffer_index(&buffers.extra_buffers, buffer_id)?;
            Some((&mut buffers.extra_buffers[buffer_index], view))
        }
    }

    fn repair_restored_state(&mut self) {
        if !self.retain_views_for_known_buffers() {
            self.reset_to_single_view();
            return;
        }

        if !self.repair_root_pane() {
            self.reset_to_single_view();
            return;
        }

        self.ensure_active_view_is_present();
        self.sync_active_buffer_to_active_view();
        self.prune_unused_buffers();
        self.layout
            .set_line_numbers_visible(self.layout.line_numbers_visible());
        self.layout.set_reading_width(self.layout.reading_width());
    }

    fn reset_to_single_view(&mut self) {
        self.buffers.extra_buffers.clear();
        self.layout.reset_to_single_view(self.buffers.active().id);
    }

    fn retain_views_for_known_buffers(&mut self) -> bool {
        let valid_buffer_ids = self
            .buffers()
            .map(|buffer| buffer.id)
            .collect::<HashSet<_>>();
        self.layout.retain_views_for_buffer_ids(&valid_buffer_ids)
    }

    fn repair_root_pane(&mut self) -> bool {
        self.layout.repair_root_pane_for_current_views()
    }

    fn ensure_active_view_is_present(&mut self) {
        self.layout.ensure_active_view_is_present();
    }
}

#[derive(Clone)]
pub struct WorkspaceTabBuffers {
    pub buffer: BufferState,
    pub(crate) extra_buffers: Vec<BufferState>,
}

impl WorkspaceTabBuffers {
    #[must_use]
    pub(crate) fn new(buffer: BufferState) -> Self {
        Self {
            buffer,
            extra_buffers: Vec::new(),
        }
    }

    #[must_use]
    pub(crate) fn restored(buffer: BufferState, extra_buffers: Vec<BufferState>) -> Self {
        Self {
            buffer,
            extra_buffers,
        }
    }

    #[must_use]
    pub(crate) fn active(&self) -> &BufferState {
        &self.buffer
    }

    pub(crate) fn active_mut(&mut self) -> &mut BufferState {
        &mut self.buffer
    }

    pub(crate) fn all(&self) -> impl Iterator<Item = &BufferState> {
        std::iter::once(&self.buffer).chain(self.extra_buffers.iter())
    }

    pub(crate) fn all_mut(&mut self) -> impl Iterator<Item = &mut BufferState> {
        std::iter::once(&mut self.buffer).chain(self.extra_buffers.iter_mut())
    }

    #[must_use]
    pub(crate) fn by_id(&self, buffer_id: BufferId) -> Option<&BufferState> {
        self.active_matches_id(buffer_id)
            .then_some(&self.buffer)
            .or_else(|| {
                self.extra_buffers
                    .iter()
                    .find(|buffer| buffer.id == buffer_id)
            })
    }

    pub(crate) fn by_id_mut(&mut self, buffer_id: BufferId) -> Option<&mut BufferState> {
        if self.active_matches_id(buffer_id) {
            Some(&mut self.buffer)
        } else {
            self.extra_buffers
                .iter_mut()
                .find(|buffer| buffer.id == buffer_id)
        }
    }

    pub(crate) fn push_if_missing(&mut self, buffer: BufferState) {
        if self.by_id(buffer.id).is_none() {
            self.extra_buffers.push(buffer);
        }
    }

    pub(crate) fn push_extra(&mut self, buffer: BufferState) {
        self.extra_buffers.push(buffer);
    }

    pub(crate) fn sync_active_buffer_to(&mut self, active_buffer_id: BufferId) -> bool {
        if self.buffer.id == active_buffer_id {
            return true;
        }

        let Some(buffer_index) = Self::extra_buffer_index(&self.extra_buffers, active_buffer_id)
        else {
            return false;
        };

        std::mem::swap(&mut self.buffer, &mut self.extra_buffers[buffer_index]);
        name_changes::raise();
        true
    }

    pub(crate) fn prune_to_buffer_ids(&mut self, referenced_buffer_ids: &HashSet<BufferId>) {
        self.extra_buffers
            .retain(|buffer| referenced_buffer_ids.contains(&buffer.id));
    }

    pub(crate) fn take_by_id(
        &mut self,
        buffer_id: BufferId,
        replacement_buffer_id: BufferId,
    ) -> Option<BufferState> {
        if self.buffer.id == buffer_id {
            let replacement_index = self
                .extra_buffers
                .iter()
                .position(|buffer| buffer.id == replacement_buffer_id)?;
            let replacement = self.extra_buffers.swap_remove(replacement_index);
            name_changes::raise();
            Some(std::mem::replace(&mut self.buffer, replacement))
        } else {
            let buffer_index = self
                .extra_buffers
                .iter()
                .position(|buffer| buffer.id == buffer_id)?;
            Some(self.extra_buffers.swap_remove(buffer_index))
        }
    }

    #[must_use]
    pub(crate) fn into_parts(self) -> (BufferState, Vec<BufferState>) {
        (self.buffer, self.extra_buffers)
    }

    fn active_matches_id(&self, buffer_id: BufferId) -> bool {
        self.buffer.id == buffer_id
    }

    fn extra_buffer_index(extra_buffers: &[BufferState], buffer_id: BufferId) -> Option<usize> {
        extra_buffers
            .iter()
            .position(|buffer| buffer.id == buffer_id)
    }
}

#[derive(Clone)]
pub struct WorkspaceTabLayout {
    pub views: Vec<EditorViewState>,
    pub root_pane: PaneNode,
    pub active_view_id: ViewId,
}

impl WorkspaceTabLayout {
    #[must_use]
    pub(crate) fn new(buffer_id: BufferId) -> Self {
        let initial_view = EditorViewState::new(buffer_id);
        let active_view_id = initial_view.id;
        Self {
            views: vec![initial_view],
            root_pane: PaneNode::leaf(active_view_id),
            active_view_id,
        }
    }

    #[must_use]
    pub(crate) fn restored(
        views: Vec<EditorViewState>,
        root_pane: PaneNode,
        active_view_id: ViewId,
    ) -> Self {
        Self {
            views,
            root_pane,
            active_view_id,
        }
    }

    #[must_use]
    pub(crate) fn active_view_id(&self) -> ViewId {
        self.active_view_id
    }

    pub(crate) fn set_active_view_id(&mut self, view_id: ViewId) {
        self.active_view_id = view_id;
    }

    #[must_use]
    pub(crate) fn views(&self) -> &[EditorViewState] {
        &self.views
    }

    pub(crate) fn views_mut(&mut self) -> &mut [EditorViewState] {
        &mut self.views
    }

    #[must_use]
    pub(crate) fn root_pane(&self) -> &PaneNode {
        &self.root_pane
    }

    #[must_use]
    pub(crate) fn contains_view(&self, view_id: ViewId) -> bool {
        self.root_pane.contains_view(view_id)
    }

    #[must_use]
    pub(crate) fn leaf_count(&self) -> usize {
        self.root_pane.leaf_count()
    }

    #[must_use]
    pub(crate) fn line_numbers_visible(&self) -> bool {
        self.active_view()
            .is_some_and(|view| view.look.line_numbers())
    }

    pub(crate) fn set_line_numbers_visible(&mut self, visible: bool) {
        for view in &mut self.views {
            view.look = view.look.with_line_numbers(visible);
        }
    }

    #[must_use]
    pub(crate) fn reading_width(&self) -> bool {
        self.active_view()
            .is_some_and(|view| view.look.reading_width())
    }

    /// Shows the tab's text at reading width, or as wide as its panes. The
    /// text in view stays there.
    pub(crate) fn set_reading_width(&mut self, reading_width: bool) {
        for view in &mut self.views {
            if view.look.reading_width() != reading_width {
                view.look = view.look.with_reading_width(reading_width);
                // Its rows are those of the other width.
                view.latest_display_snapshot = None;
                view.latest_display_snapshot_revision = None;
            }
        }
    }

    #[must_use]
    pub(crate) fn view_count_for_buffer(&self, buffer_id: BufferId) -> usize {
        self.views
            .iter()
            .filter(|view| view.buffer_id == buffer_id)
            .count()
    }

    #[must_use]
    pub(crate) fn active_view(&self) -> Option<&EditorViewState> {
        self.view(self.active_view_id)
    }

    #[must_use]
    pub fn view(&self, view_id: ViewId) -> Option<&EditorViewState> {
        count_view_lookup();
        self.views.iter().find(|view| view.id == view_id)
    }

    pub(crate) fn view_mut(&mut self, view_id: ViewId) -> Option<&mut EditorViewState> {
        count_view_lookup();
        self.views.iter_mut().find(|view| view.id == view_id)
    }

    #[must_use]
    pub(crate) fn ordered_view_ids(&self) -> Vec<ViewId> {
        let mut ordered = Vec::new();
        self.root_pane.collect_view_ids_in_order(&mut ordered);
        ordered
    }

    pub(crate) fn reset_to_single_view(&mut self, buffer_id: BufferId) {
        let initial_view = EditorViewState::new(buffer_id);
        self.active_view_id = initial_view.id;
        self.root_pane = PaneNode::leaf(initial_view.id);
        self.views = vec![initial_view];
    }

    pub(crate) fn retain_views_for_buffer_ids(
        &mut self,
        valid_buffer_ids: &HashSet<BufferId>,
    ) -> bool {
        self.views
            .retain(|view| valid_buffer_ids.contains(&view.buffer_id));
        !self.views.is_empty()
    }

    pub(crate) fn repair_root_pane_for_current_views(&mut self) -> bool {
        let valid_view_ids = self
            .views
            .iter()
            .map(|view| view.id)
            .collect::<HashSet<_>>();
        if !self.root_pane.retain_views(&valid_view_ids) {
            return false;
        }

        let pane_view_ids = self.pane_view_ids();
        self.views.retain(|view| pane_view_ids.contains(&view.id));
        !self.views.is_empty()
    }

    pub(crate) fn ensure_active_view_is_present(&mut self) {
        if !self.root_pane.contains_view(self.active_view_id) {
            self.active_view_id = self.root_pane.first_view_id();
        }
    }

    pub(crate) fn remove_view(&mut self, view_id: ViewId) -> bool {
        if !self.root_pane.remove_view(view_id) {
            return false;
        }

        self.views.retain(|view| view.id != view_id);
        if self.active_view_id == view_id {
            self.active_view_id = self.root_pane.first_view_id();
        }
        true
    }

    pub(crate) fn insert_split_view(
        &mut self,
        target_view_id: ViewId,
        axis: crate::app::domain::SplitAxis,
        new_view: EditorViewState,
        new_view_first: bool,
        ratio: f32,
    ) -> Option<ViewId> {
        let new_view_id = new_view.id;
        if !self
            .root_pane
            .split_view(target_view_id, axis, new_view_id, new_view_first, ratio)
        {
            return None;
        }

        self.views.push(new_view);
        self.active_view_id = new_view_id;
        Some(new_view_id)
    }

    fn pane_view_ids(&self) -> HashSet<ViewId> {
        let mut pane_view_ids = HashSet::new();
        self.root_pane.collect_view_ids(&mut pane_view_ids);
        pane_view_ids
    }

    #[must_use]
    pub(crate) fn into_parts(self) -> (Vec<EditorViewState>, PaneNode, ViewId) {
        (self.views, self.root_pane, self.active_view_id)
    }
}

#[cfg(test)]
thread_local! {
    static VIEW_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts one search of a tab's views by id, for tests of how many a frame
/// makes; nothing outside tests.
fn count_view_lookup() {
    #[cfg(test)]
    VIEW_LOOKUPS.with(|lookups| lookups.set(lookups.get() + 1));
}

/// View lookups on this thread since the last call.
#[cfg(test)]
pub(crate) fn take_view_lookups() -> usize {
    VIEW_LOOKUPS.with(|lookups| lookups.replace(0))
}
