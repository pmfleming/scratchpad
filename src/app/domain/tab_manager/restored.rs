//! Installing the tabs of a saved session: shells as they stream in, their
//! content as it is loaded, and the saved order and one owner per file at the
//! end. Each install is work for one tab, whatever the size of the session.
use super::{MovedTab, OpenFileAliases, TabManager, WorkspaceTab, unindex_tab};
use crate::app::domain::{BufferId, EditorViewState};
use crate::app::path_identity::alias_index::AliasIndex;
use crate::app::services::session_store::ColdSessionTab;
use std::collections::HashMap;

/// What a restore that streams in needs to know of the tabs it has added.
#[derive(Default)]
pub(crate) struct StreamedTabs {
    /// Where each document was in the saved session.
    saved_positions: HashMap<BufferId, usize>,
    /// The open files, as the tabs were checked against them.
    open_files: OpenFileAliases,
    /// The active tab was in use before the first tab came through, and stays
    /// the active one.
    active_was_used: bool,
}

impl StreamedTabs {
    /// No tab has come through.
    pub(crate) fn is_empty(&self) -> bool {
        self.saved_positions.is_empty()
    }

    /// Whether the window goes on with a tab that was in use before the
    /// restore, not with the one that was saved as active.
    pub(crate) fn keeps_active_tab(&self) -> bool {
        self.active_was_used
    }
}

impl TabManager {
    /// Installs the next streamed tab, saved at `position`. The first one takes
    /// the place of the empty tabs the strip held. The index of the tab, or none when
    /// it was not added: see `append_restored_tab`.
    pub(crate) fn install_streamed_tab(
        &mut self,
        streamed: &mut StreamedTabs,
        position: usize,
        (tab, unloaded): MovedTab,
    ) -> Option<usize> {
        if streamed.is_empty() {
            streamed.active_was_used = self.keep_used_tabs();
        }
        if !self.append_restored_tab(&mut streamed.open_files, tab, unloaded) {
            return None;
        }
        let index = self.tabs.len() - 1;
        let buffers = self.tabs[index].buffers();
        streamed
            .saved_positions
            .extend(buffers.map(|buffer| (buffer.id, position)));
        Some(index)
    }

    /// Leaves only the tabs that were used while the saved session was still
    /// being read, and says whether the active one is among them. They get new
    /// ids: theirs were given before those of the saved tabs were known.
    fn keep_used_tabs(&mut self) -> bool {
        let active_was_used = self.active_tab().is_some_and(is_used);
        let unused: Vec<_> = (0..self.tabs.len())
            .filter(|&index| !is_used(&self.tabs[index]))
            .collect();
        let used_before = (0..self.active_tab_index).len()
            - unused.partition_point(|&index| index < self.active_tab_index);
        self.remove_tabs(&unused);
        self.active_tab_index = if active_was_used { used_before } else { 0 };
        for tab in &mut self.tabs {
            tab.take_new_ids();
        }
        self.rebuild_buffer_tab_index();
        active_was_used
    }

    /// Adds a streamed tab after the others, with its unloaded content. A file
    /// that is open under the same name leaves it, and one that is open under
    /// another name stays as a recovered copy. False when that leaves nothing,
    /// so the tab was not added.
    pub(super) fn append_restored_tab(
        &mut self,
        open_files: &mut OpenFileAliases,
        mut tab: WorkspaceTab,
        mut unloaded: Option<ColdSessionTab>,
    ) -> bool {
        let files = has_files(&tab);
        if files {
            let seen = open_files.follow(self);
            if !leave_open_files(&mut tab, unloaded.as_mut(), seen) {
                return false;
            }
        }
        let cleaned = self.inactive_tabs_are_clean();
        let index = self.tabs.len();
        self.tabs.push(tab);
        if let Some(unloaded) = unloaded {
            self.cold_session_tabs.insert(index, unloaded);
        }
        self.index_tab_buffers(index);
        if files {
            open_files.adopt(self);
        }
        self.keep_inactive_tabs_clean(cleaned, &[index]);
        true
    }

    /// Puts each loaded tab in the place of its unloaded shell. False when a
    /// tab turned out to be open already and left the strip.
    ///
    /// The shell's files were checked when it was installed. A tab with the
    /// same files takes its place without another look at the disk, so a
    /// second name that one of them was given since is not noticed here, as it
    /// is not for a tab that was open all along.
    pub(crate) fn replace_restored_tabs(&mut self, loaded: Vec<(usize, WorkspaceTab)>) -> bool {
        let count = self.tabs.len();
        let cleaned = self.inactive_tabs_are_clean();
        let mut same_files = true;
        let mut replaced = Vec::with_capacity(loaded.len());
        for (index, mut tab) in loaded {
            let Some(shell) = self.tabs.get_mut(index) else {
                continue;
            };
            // A background load may have started before the user adjusted zoom.
            for view in tab.layout.views_mut() {
                if let Some(current) = shell.layout.view(view.id) {
                    view.set_zoom_factor(current.zoom_factor());
                }
            }
            same_files &= has_same_files(shell, &tab);
            unindex_tab(&mut self.buffer_tab_index, &mut self.path_tab_index, shell);
            *shell = tab;
            self.cold_session_tabs.remove(&index);
            replaced.push(index);
        }
        if !same_files {
            self.give_each_file_one_owner();
            return self.tabs.len() == count;
        }
        for &index in &replaced {
            // The view an owner is entered with can be another one now.
            self.index_tab(index);
        }
        self.keep_inactive_tabs_clean(cleaned, &replaced);
        true
    }

    /// Ends a streamed restore: puts the tabs in their saved order, those
    /// opened meanwhile after them, looks at every file once more, and makes
    /// the tab saved at `focus` active, or keeps the active tab without one
    /// and if that one was in use before.
    pub(crate) fn settle_restored_tabs(&mut self, streamed: &StreamedTabs, focus: Option<usize>) {
        let saved = &streamed.saved_positions;
        let focused: Vec<BufferId> = match focus.filter(|_| !streamed.active_was_used) {
            Some(focus) => saved
                .iter()
                .filter(|&(_, &position)| position == focus)
                .map(|(&buffer, _)| buffer)
                .collect(),
            None => self
                .active_tab()
                .map_or_default(|tab| tab.buffers().map(|buffer| buffer.id).collect()),
        };
        self.sort_by_saved_position(saved);
        self.give_each_file_one_owner();
        let found = focused
            .into_iter()
            .find_map(|buffer| self.buffer_location(buffer));
        let active = found.map_or(self.active_tab_index, |(index, _)| index);
        self.set_active_tab_index_clamped(active);
    }

    fn sort_by_saved_position(&mut self, saved: &HashMap<BufferId, usize>) {
        let position = |tab: &WorkspaceTab| {
            let known = tab.buffers().filter_map(|buffer| saved.get(&buffer.id));
            known.min().copied().unwrap_or(usize::MAX)
        };
        if self.tabs.is_sorted_by_key(position) {
            return;
        }
        let mut unloaded = std::mem::take(&mut self.cold_session_tabs);
        let mut tabs: Vec<_> = std::mem::take(&mut self.tabs)
            .into_iter()
            .enumerate()
            .map(|(index, tab)| (position(&tab), unloaded.remove(&index), tab))
            .collect();
        tabs.sort_by_key(|(position, ..)| *position);
        for (index, (_, unloaded, tab)) in tabs.into_iter().enumerate() {
            if let Some(unloaded) = unloaded {
                self.cold_session_tabs.insert(index, unloaded);
            }
            self.tabs.push(tab);
        }
    }

    /// Looks at the file of every tab, and lets the first tab that has it keep
    /// it: see `append_restored_tab`. Then indexes all tabs again.
    pub(super) fn give_each_file_one_owner(&mut self) {
        let mut seen = AliasIndex::default();
        let mut emptied = Vec::new();
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            let unloaded = self.cold_session_tabs.get_mut(&index);
            if has_files(tab) && !leave_open_files(tab, unloaded, &mut seen) {
                emptied.push(index);
            }
        }
        self.remove_tabs(&emptied);
        let active = self.active_tab_index;
        self.active_tab_index = active - emptied.partition_point(|&index| index < active);
        if self.tabs.is_empty() {
            self.tabs.push(WorkspaceTab::untitled());
        }
        self.active_tab_index = self.active_tab_index.min(self.tabs.len() - 1);
        self.rebuild_buffer_tab_index();
    }

    /// Whether `evict_inactive_tab_state` has nothing to do for these tabs.
    fn inactive_tabs_are_clean(&self) -> bool {
        self.inactive_cleanup_key == Some((self.path_index_generation, self.active_tab_index))
    }

    /// Cleans the tabs just installed, if all others were `clean` before, so
    /// that the next frame need not walk every tab for them.
    fn keep_inactive_tabs_clean(&mut self, clean: bool, installed: &[usize]) {
        if !clean {
            return;
        }
        for &index in installed {
            if index != self.active_tab_index {
                self.tabs[index].clear_transient_view_state();
            }
        }
        self.inactive_cleanup_key = Some((self.path_index_generation, self.active_tab_index));
    }
}

/// Whether the tab is more than the empty one a window starts with.
fn is_used(tab: &WorkspaceTab) -> bool {
    let has_input = |view: &EditorViewState| !view.deferred_editor_events.is_empty();
    tab.buffers().any(|buffer| {
        buffer.path.is_some() || buffer.is_dirty || buffer.document().piece_tree().len_chars() > 0
    }) || tab.layout.views().iter().any(has_input)
}

/// Whether any document of the tab has a file, there or missing.
pub(super) fn has_files(tab: &WorkspaceTab) -> bool {
    tab.buffers().any(|buffer| buffer.path_key.is_some())
}

/// Whether the two hold the same buffers, each asking for the same path.
fn has_same_files(shell: &WorkspaceTab, loaded: &WorkspaceTab) -> bool {
    shell.buffers().count() == loaded.buffers().count()
        && loaded.buffers().all(|buffer| {
            let shell = shell.buffer_by_id(buffer.id);
            shell.is_some_and(|shell| shell.path_key == buffer.path_key)
        })
}

/// Takes the files in `seen` from a tab and from its unloaded content, which
/// would bring them back when it is loaded or saved. Adds the tab's other
/// files to `seen`. False when nothing would be left to show.
fn leave_open_files(
    tab: &mut WorkspaceTab,
    unloaded: Option<&mut ColdSessionTab>,
    seen: &mut AliasIndex<BufferId>,
) -> bool {
    let buffers = tab.buffers().count();
    if !tab.remove_duplicate_path_buffers(seen) {
        return false;
    }
    if let Some(unloaded) = unloaded {
        if tab.buffers().count() != buffers {
            unloaded.retain_workspace_layout(tab);
        }
        for buffer in tab.buffers().filter(|buffer| buffer.path.is_none()) {
            unloaded.detach_file(buffer);
        }
    }
    true
}

#[cfg(test)]
mod tests;
