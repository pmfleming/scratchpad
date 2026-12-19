//! Matches in file names. A name hit belongs to a result group and is never a
//! `SearchMatch`: it is not counted as a match, stepped to by next and
//! previous, highlighted in the text or replaced.
use super::worker::SearchTargetSnapshot;
use super::{ScratchpadApp, SearchResultGroup, SearchScope};
use crate::app::services::search::{SearchProgram, first_match};
use std::ops::Range;
use std::sync::Arc;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NameHit {
    /// The result group whose file name matched.
    pub(crate) group: usize,
    /// The matched characters of that group's `buffer_label`.
    pub(crate) range: Range<usize>,
}

/// A search's name hits, in group order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NameHits {
    pub(crate) hits: Arc<[NameHit]>,
    /// Groups listed only for their name, with no text match.
    pub(crate) name_only: usize,
    /// The hit chosen in the results list, while no text match is active.
    pub(crate) active: Option<usize>,
}

impl NameHits {
    pub(super) fn new(hits: Vec<NameHit>, groups: &[SearchResultGroup]) -> Self {
        if hits.is_empty() {
            // Shares std's static empty slice: nothing is allocated.
            return Self::default();
        }
        let name_only = hits
            .iter()
            .filter(|hit| groups[hit.group].total_match_count == 0)
            .count();
        Self {
            hits: hits.into(),
            name_only,
            active: None,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.hits.len()
    }
}

/// Whether a search in `scope` also matches file names: in Tab and All
/// tabs, when the setting is on.
pub(super) fn included(setting: bool, scope: SearchScope) -> bool {
    setting
        && matches!(
            scope,
            SearchScope::ActiveWorkspaceTab | SearchScope::AllOpenTabs
        )
}

/// The first match in the name `target` is shown under (a file's name, or
/// an untitled buffer's), when the request searches names.
pub(super) fn name_match(
    target: &SearchTargetSnapshot,
    program: &SearchProgram,
    include: bool,
) -> Option<Range<usize>> {
    if !include {
        return None;
    }
    first_match(&target.buffer_label, program)
}

/// Shows the file of name hit `index` without moving its caret or selection.
pub(crate) fn activate_search_name_hit(app: &mut ScratchpadApp, index: usize) -> bool {
    let results = &app.state.search_state.results;
    let Some(buffer_id) = results
        .names
        .hits
        .get(index)
        .and_then(|hit| results.result_groups.get(hit.group))
        .map(|group| group.buffer_id)
    else {
        return false;
    };
    if !super::api::focus_buffer(app, buffer_id, None) {
        return false;
    }
    super::visual::set_active_search_index(app, None);
    app.state.search_state.results.names.active = Some(index);
    true
}
