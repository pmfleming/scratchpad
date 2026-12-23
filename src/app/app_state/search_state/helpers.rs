use super::worker::{SearchFileIdentity, SearchTargetSnapshot};
use super::{ReplacementTargetPlan, SearchMatch};
use crate::app::domain::{BufferId, BufferState, SearchHighlightState, ViewId, WorkspaceTab};
use crate::app::services::search::SearchError;
use crate::app::ui::editor_content::native_editor::CursorRange;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

pub(super) fn cursor_range_from_char_range(range: Range<usize>) -> CursorRange {
    CursorRange::two(range.start, range.end)
}

pub(super) fn selection_char_range(cursor_range: CursorRange) -> Option<std::ops::Range<usize>> {
    let (start, end) = cursor_range.sorted_indices();
    (start < end).then_some(start..end)
}

pub(super) fn search_highlight_state_for_view(
    tab_index: usize,
    buffer_id: BufferId,
    matches: &[SearchMatch],
    active_match_index: Option<usize>,
) -> SearchHighlightState {
    let mut ranges = Vec::new();
    let mut active_range_index = None;

    for (match_index, search_match) in matches.iter().enumerate() {
        if search_match.tab_index != tab_index || search_match.buffer_id != buffer_id {
            continue;
        }
        if Some(match_index) == active_match_index {
            active_range_index = Some(ranges.len());
        }
        ranges.push(search_match.range.clone());
    }

    SearchHighlightState {
        ranges,
        active_range_index,
    }
}

pub(super) fn build_replacement_targets(
    matches: &[SearchMatch],
    mut replacement_for_match: impl FnMut(&SearchMatch) -> Result<String, SearchError>,
) -> Result<Vec<ReplacementTargetPlan>, SearchError> {
    let mut targets = Vec::new();
    for group in matches.chunk_by(same_replacement_target) {
        // slice::chunk_by yields only nonempty groups.
        let current = &group[0];
        let mut replacements = Vec::with_capacity(group.len());
        for matched in group.iter().rev() {
            let replacement = replacement_for_match(matched)?;
            replacements.push((matched.range.clone(), replacement));
        }
        targets.push(ReplacementTargetPlan {
            tab_index: current.tab_index,
            view_id: current.view_id,
            buffer_id: current.buffer_id,
            buffer_label: current.buffer_label.to_string(),
            target_revision: current.target_revision,
            target_identity: current.target_identity.clone(),
            replacements,
        });
    }
    Ok(targets)
}

/// One target per file shown in `tab`, in the order of its views, the file of
/// `prioritized_buffer_id` first and the others round after it. A target
/// names the first view of its file in layout order. It costs one snapshot
/// per file, however many views show it.
pub(super) fn collect_search_targets_in_tab(
    tab_index: usize,
    tab: &WorkspaceTab,
    tab_label: &str,
    prioritized_buffer_id: Option<BufferId>,
) -> Vec<SearchTargetSnapshot> {
    let mut files = shown_files(tab);
    let prioritized = prioritized_buffer_id
        .and_then(|buffer_id| tab.buffer_by_id(buffer_id))
        .map(file_identity_for_buffer)
        .and_then(|file| files.iter().position(|shown| shown.identity == file));
    files.rotate_left(prioritized.unwrap_or(0));
    files
        .into_iter()
        .map(|file| file.into_target(tab_index, tab_label, None))
        .collect()
}

/// A file of a tab, with the buffer and the view that stand for it.
struct ShownFile<'a> {
    identity: SearchFileIdentity,
    buffer: &'a BufferState,
    view_id: ViewId,
}

impl<'a> ShownFile<'a> {
    fn new(buffer: &'a BufferState, view_id: ViewId) -> Self {
        Self {
            identity: file_identity_for_buffer(buffer),
            buffer,
            view_id,
        }
    }

    fn into_target(
        self,
        tab_index: usize,
        tab_label: &str,
        search_range: Option<Range<usize>>,
    ) -> SearchTargetSnapshot {
        count_target_snapshot();
        let document_snapshot = self.buffer.document_snapshot();
        let search_range = search_range.map(|range| document_snapshot.normalize_char_range(range));
        SearchTargetSnapshot {
            file_identity: self.identity,
            tab_index,
            view_id: self.view_id,
            buffer_id: self.buffer.id,
            tab_label: tab_label.to_owned(),
            buffer_label: self.buffer.display_name(),
            document_snapshot,
            search_range,
        }
    }
}

/// The files of `tab` in the order of its views.
fn shown_files(tab: &WorkspaceTab) -> Vec<ShownFile<'_>> {
    // Most tabs have one view: nothing to look up or to compare.
    if let [view] = tab.layout.views() {
        let buffer = tab.buffer_by_id(view.buffer_id);
        return buffer
            .map(|buffer| ShownFile::new(buffer, view.id))
            .into_iter()
            .collect();
    }
    let buffers: HashMap<_, _> = tab.buffers().map(|buffer| (buffer.id, buffer)).collect();
    let mut first_views = first_view_of_each_file(tab, &buffers);
    let mut listed = HashSet::with_capacity(buffers.len());
    tab.layout
        .views()
        .iter()
        .filter(|view| listed.insert(view.buffer_id))
        .filter_map(|view| buffers.get(&view.buffer_id))
        .filter_map(|buffer| first_views.remove(&file_identity_for_buffer(buffer)))
        .collect()
}

/// Each file under the first of its views in layout order, which can show
/// another buffer of the file than the first view in the list does.
fn first_view_of_each_file<'a>(
    tab: &'a WorkspaceTab,
    buffers: &HashMap<BufferId, &'a BufferState>,
) -> HashMap<SearchFileIdentity, ShownFile<'a>> {
    let views: HashMap<_, _> = tab
        .layout
        .views()
        .iter()
        .map(|view| (view.id, view.buffer_id))
        .collect();
    let in_layout = tab.ordered_view_ids_in_layout_order();
    let in_list = tab.layout.views().iter().map(|view| view.id);
    let mut files = HashMap::with_capacity(buffers.len());
    let mut seen = HashSet::with_capacity(buffers.len());
    for view_id in in_layout.into_iter().chain(in_list) {
        if seen.len() == buffers.len() {
            break;
        }
        let shown = views.get(&view_id).and_then(|id| buffers.get(id));
        if let Some(buffer) = shown.filter(|buffer| seen.insert(buffer.id)) {
            let file = ShownFile::new(buffer, view_id);
            files.entry(file.identity.clone()).or_insert(file);
        }
    }
    files
}

pub(super) fn fallback_selection_for_target(target: &ReplacementTargetPlan) -> CursorRange {
    cursor_range_from_char_range(first_document_order_replacement(target).0.clone())
}

pub(super) fn next_selection_for_target(target: &ReplacementTargetPlan) -> CursorRange {
    let (range, replacement) = first_document_order_replacement(target);
    let replacement_len = replacement.chars().count();
    cursor_range_from_char_range(range.start..range.start + replacement_len)
}

pub(super) fn first_document_order_replacement(
    target: &ReplacementTargetPlan,
) -> &(Range<usize>, String) {
    target
        .replacements
        .last()
        .expect("replacement target requires at least one replacement")
}

pub(super) fn build_search_target(
    tab_index: usize,
    tab: &WorkspaceTab,
    view_id: ViewId,
    tab_label: &str,
    search_range: Option<Range<usize>>,
) -> Option<SearchTargetSnapshot> {
    let view = tab.layout.view(view_id)?;
    let buffer = tab.buffer_by_id(view.buffer_id)?;
    Some(ShownFile::new(buffer, view.id).into_target(tab_index, tab_label, search_range))
}

pub(super) fn first_match_index(
    matches: &[SearchMatch],
    mut predicate: impl FnMut(&SearchMatch) -> bool,
) -> Option<usize> {
    matches.iter().position(&mut predicate)
}

pub(super) fn matches_buffer(
    search_match: &SearchMatch,
    tab_index: usize,
    buffer_id: BufferId,
) -> bool {
    search_match.tab_index == tab_index && search_match.buffer_id == buffer_id
}

fn same_replacement_target(left: &SearchMatch, right: &SearchMatch) -> bool {
    left.tab_index == right.tab_index && left.buffer_id == right.buffer_id
}

fn file_identity_for_buffer(buffer: &BufferState) -> SearchFileIdentity {
    buffer
        .path
        .clone()
        .map(SearchFileIdentity::Path)
        .unwrap_or(SearchFileIdentity::Untitled(buffer.id))
}

#[cfg(test)]
thread_local! {
    static TARGET_SNAPSHOTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts one document taken for a search target, for tests; nothing outside
/// them.
fn count_target_snapshot() {
    #[cfg(test)]
    TARGET_SNAPSHOTS.with(|taken| taken.set(taken.get() + 1));
}

/// Search targets built on this thread since the last call.
#[cfg(test)]
pub(super) fn take_target_snapshots() -> usize {
    TARGET_SNAPSHOTS.with(|taken| taken.replace(0))
}

#[cfg(test)]
#[path = "target_tests.rs"]
mod target_tests;
