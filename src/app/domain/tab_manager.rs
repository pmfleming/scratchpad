use crate::app::CanonicalPathKey;
use crate::app::domain::{BufferId, BufferState, ViewId, WorkspaceTab};
use crate::app::services::session_store::ColdSessionTab;
use std::collections::{HashMap, HashSet};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DisplayTabSlot {
    Workspace(usize),
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PendingAction {
    CloseTab(usize),
    CloseView { tab_index: usize, view_id: ViewId },
    SaveConflict { tab_index: usize, view_id: ViewId },
}

/// A tab on its way out of or into the strip, with the content still only in
/// the store when it has not been loaded.
pub(crate) type MovedTab = (WorkspaceTab, Option<ColdSessionTab>);

#[derive(Clone)]
pub struct TabManager {
    pub tabs: Vec<WorkspaceTab>,
    pub(crate) active_tab_index: usize,
    pub(crate) pending_action: Option<PendingAction>,
    pub(crate) session_dirty: bool,
    pub(crate) pending_scroll_to_active: bool,
    pub(crate) path_index_generation: u64,
    inactive_cleanup_key: Option<(u64, usize)>,
    pub(crate) buffer_tab_index: HashMap<BufferId, usize>,
    pub(crate) path_tab_index: HashMap<CanonicalPathKey, (BufferId, usize, ViewId)>,
    pub(crate) cold_session_tabs: HashMap<usize, ColdSessionTab>,
}

impl Default for TabManager {
    fn default() -> Self {
        Self::with_tabs(vec![WorkspaceTab::untitled()], true)
    }
}

impl TabManager {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub(crate) fn for_test_tabs(tabs: Vec<WorkspaceTab>) -> Self {
        Self::with_tabs(tabs, false)
    }

    fn with_tabs(tabs: Vec<WorkspaceTab>, pending_scroll_to_active: bool) -> Self {
        let mut manager = Self {
            tabs,
            active_tab_index: 0,
            pending_action: None,
            session_dirty: false,
            pending_scroll_to_active,
            path_index_generation: 0,
            inactive_cleanup_key: None,
            buffer_tab_index: HashMap::new(),
            path_tab_index: HashMap::new(),
            cold_session_tabs: HashMap::new(),
        };
        manager.rebuild_buffer_tab_index();
        manager
    }

    #[must_use]
    pub(crate) fn active_tab(&self) -> Option<&WorkspaceTab> {
        self.tabs.get(self.active_tab_index)
    }

    pub(crate) fn active_tab_mut(&mut self) -> Option<&mut WorkspaceTab> {
        self.tabs.get_mut(self.active_tab_index)
    }

    pub(crate) fn set_active_tab_index_clamped(&mut self, index: usize) {
        let index = index.min(self.tabs.len().saturating_sub(1));
        if self.active_tab_index != index {
            self.inactive_cleanup_key = None;
        }
        self.active_tab_index = index;
    }

    pub(crate) fn mark_session_dirty(&mut self) {
        self.session_dirty = true;
    }

    pub(crate) fn clear_session_dirty(&mut self) {
        self.session_dirty = false;
    }

    pub(crate) fn evict_inactive_tab_state(&mut self) {
        // Restores, imports, transfers and buffer/path changes rebuild this index.
        // Only the active tab acquires render state between these events.
        let key = (self.path_index_generation, self.active_tab_index);
        if self.inactive_cleanup_key == Some(key) {
            return;
        }
        self.inactive_cleanup_key = Some(key);
        let active_index = self.active_tab_index;
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            if index != active_index {
                tab.clear_transient_view_state();
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn append_tab(&mut self, tab: WorkspaceTab) {
        self.tabs.push(tab);
        self.active_tab_index = self.tabs.len() - 1;
        self.index_tab_buffers(self.active_tab_index);
        self.pending_scroll_to_active = true;
        self.mark_session_dirty();
    }

    pub(crate) fn append_restored_tab(&mut self, tab: WorkspaceTab) -> bool {
        let previous_len = self.tabs.len();
        self.tabs.push(tab);
        self.dedupe_duplicate_path_owners();
        self.rebuild_buffer_tab_index();
        self.tabs.len() > previous_len
    }

    pub(crate) fn insert_tab(&mut self, index: usize, tab: WorkspaceTab) {
        let index = index.min(self.tabs.len());
        // Not through `insert_tabs`: with its temporary lists allocated between
        // the tabs, a workspace opened one tab at a time drew its tab list 60 %
        // slower (10,000 tabs, `tab_strip_frame_rendering`).
        self.remap_tab_indices(|tab| if tab < index { tab } else { tab + 1 });
        self.tabs.insert(index, tab);
        self.index_tab_buffers(index);
        self.active_tab_index = index;
        self.pending_scroll_to_active = true;
        self.mark_session_dirty();
    }

    #[cfg(test)]
    pub(crate) fn create_untitled_tab(&mut self) {
        self.append_tab(WorkspaceTab::untitled());
    }

    pub(crate) fn close_tab_internal(&mut self, index: usize) {
        self.remove_tabs(&[index]);

        if self.active_tab_index > index {
            self.active_tab_index -= 1;
        }

        self.active_tab_index = self.active_tab_index.min(self.tabs.len().saturating_sub(1));
        self.pending_scroll_to_active = true;
        self.mark_session_dirty();
    }

    /// Takes out the tabs at `indices` (ascending, each once), each with its
    /// unloaded content, and moves the others up in every index. One pass
    /// however many leave; the active index is the caller's to set.
    pub(crate) fn remove_tabs(&mut self, indices: &[usize]) -> Vec<MovedTab> {
        let Some(&first) = indices.first() else {
            return Vec::new();
        };
        self.path_index_generation = next_path_index_generation();
        let mut position = first;
        let leaving = self.tabs.extract_if(first.., |_| {
            position += 1;
            indices.binary_search(&(position - 1)).is_ok()
        });
        let mut removed = Vec::with_capacity(indices.len());
        for (index, tab) in indices.iter().zip(leaving) {
            unindex_tab(&mut self.buffer_tab_index, &mut self.path_tab_index, &tab);
            removed.push((tab, self.cold_session_tabs.remove(index)));
        }
        self.remap_tab_indices(|index| index - indices.partition_point(|&left| left < index));
        removed
    }

    /// Puts `tabs` in at `index` in order, with their unloaded content, and
    /// moves the tabs after them down in every index.
    pub(crate) fn insert_tabs(&mut self, index: usize, tabs: Vec<MovedTab>) {
        let count = tabs.len();
        if count == 0 {
            return;
        }
        self.remap_tab_indices(|tab| if tab < index { tab } else { tab + count });
        let (tabs, unloaded): (Vec<_>, Vec<_>) = tabs.into_iter().unzip();
        self.tabs.splice(index..index, tabs);
        for (tab_index, unloaded) in (index..).zip(unloaded) {
            if let Some(unloaded) = unloaded {
                self.cold_session_tabs.insert(tab_index, unloaded);
            }
            self.index_tab_buffers(tab_index);
        }
    }

    /// Indexes the tab at `index` again after files or views joined it.
    pub(crate) fn reindex_tab(&mut self, index: usize) {
        if let Some(tab) = self.tabs.get(index) {
            unindex_tab(&mut self.buffer_tab_index, &mut self.path_tab_index, tab);
        }
        self.index_tab_buffers(index);
    }

    /// Moves every indexed tab position, unloaded content included.
    fn remap_tab_indices(&mut self, moved: impl Fn(usize) -> usize) {
        for tab_index in self.buffer_tab_index.values_mut() {
            *tab_index = moved(*tab_index);
        }
        for (_, tab_index, _) in self.path_tab_index.values_mut() {
            *tab_index = moved(*tab_index);
        }
        self.cold_session_tabs = std::mem::take(&mut self.cold_session_tabs)
            .into_iter()
            .map(|(tab_index, tab)| (moved(tab_index), tab))
            .collect();
    }

    pub fn reorder_tab(&mut self, from_index: usize, to_index: usize) -> bool {
        let tabs_len = self.tabs.len();
        if from_index >= tabs_len || to_index >= tabs_len || from_index == to_index {
            return false;
        }

        let moved_tab = self.tabs.remove(from_index);
        self.tabs.insert(to_index, moved_tab);
        let moved_cold_tab = self.cold_session_tabs.remove(&from_index);
        if from_index < to_index {
            self.shift_cold_tab_range((from_index + 1)..=to_index, -1);
        } else {
            self.shift_cold_tab_range(to_index..=(from_index - 1), 1);
        }
        if let Some(cold_tab) = moved_cold_tab {
            self.cold_session_tabs.insert(to_index, cold_tab);
        }
        if self.active_tab_index == from_index {
            self.active_tab_index = to_index;
        } else if from_index < self.active_tab_index && to_index >= self.active_tab_index {
            self.active_tab_index -= 1;
        } else if from_index > self.active_tab_index && to_index <= self.active_tab_index {
            self.active_tab_index += 1;
        }

        self.remap_tab_indices_after_reorder(from_index, to_index);
        self.pending_scroll_to_active = true;
        self.mark_session_dirty();
        true
    }

    pub fn set_tabs(&mut self, tabs: Vec<WorkspaceTab>, active_tab_index: usize) {
        self.tabs = tabs;
        self.cold_session_tabs.clear();
        self.dedupe_duplicate_path_owners();
        self.active_tab_index = active_tab_index.min(self.tabs.len().saturating_sub(1));
        self.rebuild_buffer_tab_index();
    }

    pub(crate) fn reorder_tabs_by_original_indices(&mut self, original_indices: &[usize]) {
        if self.tabs.len() != original_indices.len() {
            return;
        }

        let old_cold_tabs = std::mem::take(&mut self.cold_session_tabs);
        let mut indexed_tabs = std::mem::take(&mut self.tabs)
            .into_iter()
            .enumerate()
            .map(|(position, tab)| {
                let original_index = original_indices[position];
                (original_index, position, tab)
            })
            .collect::<Vec<_>>();
        indexed_tabs.sort_by_key(|(original_index, _, _)| *original_index);
        self.tabs = indexed_tabs
            .into_iter()
            .enumerate()
            .map(|(new_index, (_, old_position, tab))| {
                if let Some(cold_tab) = old_cold_tabs.get(&old_position).cloned() {
                    self.cold_session_tabs.insert(new_index, cold_tab);
                }
                tab
            })
            .collect();
        self.dedupe_duplicate_path_owners();
        self.rebuild_buffer_tab_index();
    }

    #[must_use]
    pub(crate) fn find_tab_by_path(&self, candidate: &std::path::Path) -> Option<(usize, ViewId)> {
        let key = CanonicalPathKey::from_path(candidate);
        self.find_tab_by_path_key(&key)
    }

    #[must_use]
    pub(crate) fn find_tab_by_path_key(&self, key: &CanonicalPathKey) -> Option<(usize, ViewId)> {
        self.path_owner(key).map(|(_, tab, view)| (tab, view))
    }

    /// The position of the tab that holds `buffer_id`: through the index, or by
    /// a search when the index is behind (`tabs` can change without it). No two
    /// tabs hold the same id: new ids are counted on from the highest one
    /// stored, and a document that is open is not opened again.
    fn tab_of_buffer(&self, buffer_id: BufferId) -> Option<usize> {
        let holds = |tab: &WorkspaceTab| {
            #[cfg(test)]
            TABS_LOOKED_AT.set(TABS_LOOKED_AT.get() + 1);
            tab.buffer_by_id(buffer_id).is_some()
        };
        self.tab_index_for_buffer(buffer_id)
            .filter(|&index| self.tabs.get(index).is_some_and(holds))
            .or_else(|| self.tabs.iter().position(holds))
    }

    /// The buffer with `buffer_id` and the position of the tab that holds it.
    #[must_use]
    pub(crate) fn buffer_location(&self, buffer_id: BufferId) -> Option<(usize, &BufferState)> {
        let index = self.tab_of_buffer(buffer_id)?;
        Some((index, self.tabs.get(index)?.buffer_by_id(buffer_id)?))
    }

    /// The buffer with `buffer_id` in any open tab.
    #[must_use]
    pub(crate) fn buffer_by_id(&self, buffer_id: BufferId) -> Option<&BufferState> {
        self.buffer_location(buffer_id).map(|(_, buffer)| buffer)
    }

    pub(crate) fn buffer_by_id_mut(&mut self, buffer_id: BufferId) -> Option<&mut BufferState> {
        let index = self.tab_of_buffer(buffer_id)?;
        self.tabs.get_mut(index)?.buffer_by_id_mut(buffer_id)
    }
}

#[cfg(test)]
thread_local! {
    /// Tabs looked at on this thread to find buffers by id.
    pub(crate) static TABS_LOOKED_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn next_path_index_generation() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl TabManager {
    pub(crate) fn set_cold_session_tab(&mut self, index: usize, tab: ColdSessionTab) {
        if index < self.tabs.len() {
            self.cold_session_tabs.insert(index, tab);
        }
    }

    pub(crate) fn append_cold_file_tabs(&mut self, tabs: Vec<(WorkspaceTab, ColdSessionTab)>) {
        for (tab, cold_tab) in tabs {
            self.tabs.push(tab);
            let index = self.tabs.len() - 1;
            self.cold_session_tabs.insert(index, cold_tab);
            self.index_tab_buffers(index);
        }
        self.pending_scroll_to_active = true;
        self.mark_session_dirty();
    }

    pub(crate) fn take_cold_session_tab(&mut self, index: usize) -> Option<ColdSessionTab> {
        self.cold_session_tabs.remove(&index)
    }

    pub(crate) fn cold_session_tabs(&self) -> &HashMap<usize, ColdSessionTab> {
        &self.cold_session_tabs
    }

    /// Puts each loaded tab in the place of its unloaded shell. False when a
    /// tab turned out to be open already and left the strip.
    pub(crate) fn replace_restored_tabs(&mut self, loaded: Vec<(usize, WorkspaceTab)>) -> bool {
        let count = self.tabs.len();
        for (index, mut tab) in loaded {
            let Some(slot) = self.tabs.get_mut(index) else {
                continue;
            };
            // A background load may have started before the user adjusted zoom.
            for view in tab.layout.views_mut() {
                if let Some(current) = slot.layout.view(view.id) {
                    view.set_zoom_factor(current.zoom_factor());
                }
            }
            *slot = tab;
            self.cold_session_tabs.remove(&index);
        }
        self.dedupe_duplicate_path_owners();
        self.rebuild_buffer_tab_index();
        self.tabs.len() == count
    }

    pub(crate) fn rebuild_buffer_tab_index(&mut self) {
        self.path_index_generation = next_path_index_generation();
        self.buffer_tab_index.clear();
        self.path_tab_index.clear();
        for (tab_index, tab) in self.tabs.iter().enumerate() {
            index_tab(
                &mut self.buffer_tab_index,
                &mut self.path_tab_index,
                tab_index,
                tab,
            );
        }
    }

    fn index_tab_buffers(&mut self, tab_index: usize) {
        self.path_index_generation = next_path_index_generation();
        if let Some(tab) = self.tabs.get(tab_index) {
            index_tab(
                &mut self.buffer_tab_index,
                &mut self.path_tab_index,
                tab_index,
                tab,
            );
        }
    }

    fn remap_tab_indices_after_reorder(&mut self, from_index: usize, to_index: usize) {
        for tab_index in self.buffer_tab_index.values_mut() {
            *tab_index = reordered_tab_index(*tab_index, from_index, to_index);
        }
        for (_, tab_index, _) in self.path_tab_index.values_mut() {
            *tab_index = reordered_tab_index(*tab_index, from_index, to_index);
        }
    }

    fn shift_cold_tab_range(&mut self, range: std::ops::RangeInclusive<usize>, delta: isize) {
        let old = std::mem::take(&mut self.cold_session_tabs);
        for (tab_index, cold_tab) in old {
            let next_index = shifted_tab_index(tab_index, range.clone(), delta);
            self.cold_session_tabs.insert(next_index, cold_tab);
        }
    }

    #[must_use]
    pub(crate) fn tab_index_for_buffer(&self, buffer_id: BufferId) -> Option<usize> {
        self.buffer_tab_index.get(&buffer_id).copied()
    }

    #[must_use]
    pub(crate) fn path_owner(&self, key: &CanonicalPathKey) -> Option<(BufferId, usize, ViewId)> {
        let confirms = |owner: &(BufferId, usize, ViewId)| {
            self.tabs
                .get(owner.1)
                .and_then(|tab| tab.buffer_by_id(owner.0))
                .and_then(|buffer| buffer.path_key.as_ref())
                .is_some_and(|stored| stored.matches(key))
        };
        self.path_tab_index
            .get(key)
            .filter(|owner| confirms(owner))
            .copied()
            .or_else(|| {
                self.path_tab_index
                    .values()
                    .find(|owner| confirms(owner))
                    .copied()
            })
    }

    pub(crate) fn dedupe_duplicate_path_owners(&mut self) {
        let mut seen = HashSet::<CanonicalPathKey>::new();
        let mut deduped_tabs = Vec::with_capacity(self.tabs.len());
        let old_tabs = std::mem::take(&mut self.tabs);

        for mut tab in old_tabs {
            if tab.remove_duplicate_path_buffers(&mut seen) {
                deduped_tabs.push(tab);
            }
        }

        if deduped_tabs.is_empty() {
            deduped_tabs.push(WorkspaceTab::untitled());
        }

        self.tabs = deduped_tabs;
        self.active_tab_index = self.active_tab_index.min(self.tabs.len().saturating_sub(1));
    }
}

/// Forgets the buffers and file paths `tab` owns.
fn unindex_tab(
    buffer_tab_index: &mut HashMap<BufferId, usize>,
    path_tab_index: &mut HashMap<CanonicalPathKey, (BufferId, usize, ViewId)>,
    tab: &WorkspaceTab,
) {
    for buffer in tab.buffers() {
        buffer_tab_index.remove(&buffer.id);
        if let Some(key) = buffer.path_key.as_ref() {
            path_tab_index.remove(key);
        }
    }
}

/// Records the buffers and file paths `tab` owns at `tab_index`.
fn index_tab(
    buffer_tab_index: &mut HashMap<BufferId, usize>,
    path_tab_index: &mut HashMap<CanonicalPathKey, (BufferId, usize, ViewId)>,
    tab_index: usize,
    tab: &WorkspaceTab,
) {
    for buffer in tab.buffers() {
        buffer_tab_index.insert(buffer.id, tab_index);
    }
    for (key, owner) in tab_path_entries(tab_index, tab) {
        let previous = path_tab_index.insert(key.clone(), owner);
        debug_assert!(
            previous.is_none() || previous == Some(owner),
            "duplicate CanonicalPathKey indexed for {}",
            key.as_path().display()
        );
    }
}

fn tab_path_entries(
    tab_index: usize,
    tab: &WorkspaceTab,
) -> Vec<(CanonicalPathKey, (BufferId, usize, ViewId))> {
    tab.buffers()
        .filter_map(|buffer| {
            let key = buffer.path_key.clone()?;
            let view_id = tab.first_view_for_buffer(buffer.id)?;
            Some((key, (buffer.id, tab_index, view_id)))
        })
        .collect()
}

fn reordered_tab_index(tab_index: usize, from_index: usize, to_index: usize) -> usize {
    if tab_index == from_index {
        to_index
    } else if from_index < to_index && (from_index + 1..=to_index).contains(&tab_index) {
        tab_index - 1
    } else if to_index < from_index && (to_index..from_index).contains(&tab_index) {
        tab_index + 1
    } else {
        tab_index
    }
}

fn shifted_tab_index(
    tab_index: usize,
    shifted_range: impl std::ops::RangeBounds<usize>,
    delta: isize,
) -> usize {
    if shifted_range.contains(&tab_index) {
        if delta.is_positive() {
            tab_index + delta as usize
        } else {
            tab_index.saturating_sub(delta.unsigned_abs())
        }
    } else {
        tab_index
    }
}

impl TabManager {
    pub(crate) fn total_tab_slots(&self, settings_open: bool) -> usize {
        self.tabs.len() + usize::from(settings_open)
    }

    pub(crate) fn settings_slot_index(
        &self,
        settings_open: bool,
        settings_tab_index: usize,
    ) -> Option<usize> {
        settings_open.then_some(settings_tab_index.min(self.tabs.len()))
    }

    pub(crate) fn tab_slot_is_settings(
        &self,
        slot_index: usize,
        settings_open: bool,
        settings_tab_index: usize,
    ) -> bool {
        self.display_tab_slot(slot_index, settings_open, settings_tab_index)
            == Some(DisplayTabSlot::Settings)
    }

    pub(crate) fn workspace_index_for_slot(
        &self,
        slot_index: usize,
        settings_open: bool,
        settings_tab_index: usize,
    ) -> Option<usize> {
        match self.display_tab_slot(slot_index, settings_open, settings_tab_index)? {
            DisplayTabSlot::Workspace(index) => Some(index),
            DisplayTabSlot::Settings => None,
        }
    }

    pub(crate) fn slot_for_workspace_index(
        &self,
        workspace_index: usize,
        settings_open: bool,
        settings_tab_index: usize,
    ) -> usize {
        match self.settings_slot_index(settings_open, settings_tab_index) {
            Some(settings_index) if workspace_index >= settings_index => workspace_index + 1,
            _ => workspace_index,
        }
    }

    pub(crate) fn active_tab_slot_index(
        &self,
        showing_settings: bool,
        settings_open: bool,
        settings_tab_index: usize,
    ) -> usize {
        if showing_settings {
            self.settings_slot_index(settings_open, settings_tab_index)
                .unwrap_or(self.tabs.len())
        } else {
            self.slot_for_workspace_index(self.active_tab_index, settings_open, settings_tab_index)
        }
    }

    pub(crate) fn display_tab_slot(
        &self,
        slot_index: usize,
        settings_open: bool,
        settings_tab_index: usize,
    ) -> Option<DisplayTabSlot> {
        if slot_index >= self.total_tab_slots(settings_open) {
            return None;
        }

        match self.settings_slot_index(settings_open, settings_tab_index) {
            Some(settings_index) if slot_index == settings_index => Some(DisplayTabSlot::Settings),
            Some(settings_index) if slot_index > settings_index => {
                Some(DisplayTabSlot::Workspace(slot_index - 1))
            }
            _ => Some(DisplayTabSlot::Workspace(slot_index)),
        }
    }

    pub(crate) fn display_tab_slots(
        &self,
        settings_open: bool,
        settings_tab_index: usize,
    ) -> Vec<DisplayTabSlot> {
        (0..self.total_tab_slots(settings_open))
            .filter_map(|slot_index| {
                self.display_tab_slot(slot_index, settings_open, settings_tab_index)
            })
            .collect()
    }
}

#[cfg(test)]
mod inactive_cleanup_tests {
    use super::{TabManager, WorkspaceTab};
    #[test]
    fn activation_and_background_installation_evict_inactive_views() {
        let mut manager =
            TabManager::for_test_tabs(vec![WorkspaceTab::untitled(), WorkspaceTab::untitled()]);
        manager.tabs[0]
            .layout
            .views_mut()
            .first_mut()
            .unwrap()
            .search_highlights
            .ranges = std::iter::once(0..1).collect::<Vec<_>>();
        manager.evict_inactive_tab_state();
        assert!(
            !manager.tabs[0]
                .layout
                .active_view()
                .unwrap()
                .search_highlights
                .ranges
                .is_empty()
        );
        manager.active_tab_index = 1;
        manager.evict_inactive_tab_state();
        assert!(
            manager.tabs[0]
                .layout
                .active_view()
                .unwrap()
                .search_highlights
                .ranges
                .is_empty()
        );
        let mut restored = WorkspaceTab::untitled();
        restored
            .layout
            .views_mut()
            .first_mut()
            .unwrap()
            .search_highlights
            .ranges = std::iter::once(0..1).collect::<Vec<_>>();
        assert!(manager.replace_restored_tabs(vec![(0, restored)]));
        manager.evict_inactive_tab_state();
        assert!(
            manager.tabs[0]
                .layout
                .active_view()
                .unwrap()
                .search_highlights
                .ranges
                .is_empty()
        );
    }
}
