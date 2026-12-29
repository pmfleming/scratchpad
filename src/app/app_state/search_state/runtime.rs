use super::helpers::{
    build_search_target, collect_search_targets_in_tab, first_match_index, matches_buffer,
};
use super::visual;
use super::worker::{
    SearchFileIdentity, SearchRequest, SearchResult, SearchTargetSnapshot, process_search_request,
};
use super::{
    ScratchpadApp, SearchFocusTarget, SearchFreshness, SearchMatch, SearchScope, SearchStatus,
};
use crate::app::app_state::workspace;
use crate::app::domain::DocumentSnapshot;
use crate::app::services::search::SearchProgram;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

pub(crate) fn refresh_search_view_state(app: &mut ScratchpadApp) {
    if !search_is_active(app) {
        visual::clear_search_highlights(app);
        return;
    }
    visual::refresh_search_visual_state(app);
}

pub(crate) fn take_search_focus_target(app: &mut ScratchpadApp) -> Option<SearchFocusTarget> {
    app.state.search_state.panel.focus_target.take()
}

pub(crate) fn request_search_focus(app: &mut ScratchpadApp, target: SearchFocusTarget) {
    app.state.search_state.panel.focus_target = Some(target);
}

pub(crate) fn refresh_search_state(app: &mut ScratchpadApp) {
    super::replace::transaction::poll(app);
    super::replace::limited::poll(app);
    poll_search_results(app);
    super::closed::poll(app);
    if !search_is_active(app) {
        clear_inactive_search_state(app);
        return;
    }
    follow_tab_loading(app);
    if !app.state.search_state.runtime.dirty {
        return;
    }

    if app.state.search_state.query.scope == SearchScope::SelectionOnly
        && super::selection::resolve(app).is_none()
    {
        set_selection_only_search_error(app);
        return;
    }

    submit_search_request(app);
    app.state.search_state.runtime.dirty = false;
}

/// Has the tabs loaded that a search of all tabs is about. The search goes
/// through the loaded ones meanwhile, counts as out of date, and runs again
/// when all are there.
fn follow_tab_loading(app: &mut ScratchpadApp) {
    let loading =
        app.state.search_state.query.scope == SearchScope::AllOpenTabs && app.keep_loading_tabs();
    let runtime = &mut app.state.search_state.runtime;
    let was_loading = std::mem::replace(&mut runtime.tabs_loading, loading);
    runtime.dirty |= was_loading && !loading;
    if loading {
        runtime.freshness = SearchFreshness::Stale;
    }
}

/// The text or the tabs changed. A search of closed documents is about
/// neither: only a new query runs it again. While tabs are loading, one search
/// at the end serves them all.
pub(crate) fn mark_search_dirty(app: &mut ScratchpadApp) {
    if !super::closed::is_scope(app) && !app.state.search_state.runtime.tabs_loading {
        request_search(app);
    }
}

/// The query or its options changed.
pub(super) fn request_search(app: &mut ScratchpadApp) {
    if app.state.search_state.panel.open {
        app.state.search_state.runtime.dirty = true;
        if !matches!(app.state.search_state.runtime.status, SearchStatus::Idle) {
            app.state.search_state.runtime.freshness = SearchFreshness::Stale;
        }
    }
}

fn submit_search_request(app: &mut ScratchpadApp) {
    let generation = app
        .state
        .search_state
        .runtime
        .requested_generation
        .saturating_add(1);
    crate::app::app_state::search_visual::clear_search_highlights(app);
    app.state.search_state.replace.excluded.clear();
    app.state.search_state.clear_replace_all_confirmation();
    if super::closed::is_scope(app) {
        super::closed::submit(app, generation);
        return;
    }
    let search = &app.state.search_state;
    let request = SearchRequest {
        result_limit: app.state.app_settings.search.result_limit.max_matches(),
        generation,
        query: search.query.query.clone(),
        options: search.search_options(),
        include_file_names: super::name_hits::included(
            app.state.app_settings.search.searches_file_names(),
            search.query.scope,
        ),
        targets: collect_search_targets(app, search.query.scope),
    };
    app.state.search_state.begin_request(generation);

    if let Err(error) = app.state.search_state.runtime.request_tx.send(request) {
        let latest_generation = AtomicU64::new(generation);
        if let Some(result) = process_search_request(error.0, &latest_generation) {
            apply_search_result(app, result);
        }
    }
}

fn poll_search_results(app: &mut ScratchpadApp) {
    let mut latest_result = None;
    for index in 0..64 {
        let Ok(result) = app.state.search_state.runtime.result_rx.try_recv() else {
            break;
        };
        if result.generation == app.state.search_state.runtime.requested_generation {
            latest_result = Some(result);
        }
        if index == 63 {
            app.state.search_state.runtime.repaint.notify();
        }
    }
    if let Some(result) = latest_result {
        apply_search_result(app, result);
    }
}

fn apply_search_result(app: &mut ScratchpadApp, result: SearchResult) {
    let SearchResult {
        generation,
        matches,
        displayed_match_count,
        result_groups,
        name_hits,
        status,
    } = result;
    let is_partial = matches!(status, SearchStatus::Searching { .. });
    app.state.search_state.results.active_match_index = preferred_active_match_index(
        app,
        &matches,
        app.state
            .search_state
            .results
            .previous_active_match
            .as_ref(),
    );
    app.state.search_state.results.matches = matches;
    app.state.search_state.results.total_match_count = app.state.search_state.results.matches.len();
    app.state.search_state.results.displayed_match_count = displayed_match_count;
    app.state.search_state.results.result_groups = Arc::from(result_groups);
    app.state.search_state.results.names = name_hits;
    app.state.search_state.runtime.searching = is_partial;
    if !is_partial {
        app.state.search_state.replace.navigate_after = None;
        app.state.search_state.results.previous_active_match = None;
    }
    app.state.search_state.runtime.applied_generation = generation;
    app.state.search_state.runtime.status = status;
    app.state.search_state.runtime.freshness = SearchFreshness::Fresh;
    visual::refresh_search_visual_state(app);
}

#[doc(hidden)]
pub(crate) fn profile_build_search_request(
    app: &ScratchpadApp,
    scope: SearchScope,
    query: &str,
) -> usize {
    let generation = app
        .state
        .search_state
        .runtime
        .requested_generation
        .saturating_add(1);
    let targets = collect_search_targets(app, scope);
    let request = SearchRequest {
        result_limit: app.state.app_settings.search.result_limit.max_matches(),
        generation,
        query: query.to_owned(),
        options: app.state.search_state.search_options(),
        include_file_names: false,
        targets,
    };
    request
        .targets
        .iter()
        .map(|target| target.document_snapshot.document_length().chars)
        .sum::<usize>()
        + request.query.len()
}

pub(super) fn collect_search_targets(
    app: &ScratchpadApp,
    scope: SearchScope,
) -> Vec<SearchTargetSnapshot> {
    match scope {
        SearchScope::SelectionOnly => super::selection::resolve(app)
            .and_then(|(index, _, view, range)| {
                build_search_target(
                    index,
                    &app.tab_manager.tabs.as_slice()[index],
                    view,
                    &search_tab_label(app, index),
                    Some(range),
                )
            })
            .into_iter()
            .collect(),
        SearchScope::ClosedDocuments => Vec::new(),
        SearchScope::ActiveBuffer => active_search_target(app, None).into_iter().collect(),
        SearchScope::ActiveWorkspaceTab => collect_active_tab_search_targets(app),
        SearchScope::AllOpenTabs => {
            let active_tab_index = app.tab_manager.active_tab_index;
            let duplicate_names = app.state.chrome.duplicate_names.of(&app.tab_manager);
            let mut seen_files = HashSet::<SearchFileIdentity>::new();
            (0..app.tab_manager.tabs.as_slice().len())
                .map(|offset| {
                    (active_tab_index + offset) % app.tab_manager.tabs.as_slice().len().max(1)
                })
                .flat_map(|tab_index| {
                    let prioritized_buffer_id = (tab_index == active_tab_index)
                        .then(|| {
                            app.tab_manager
                                .active_tab()
                                .and_then(|tab| tab.layout.active_view())
                                .map(|view| view.buffer_id)
                        })
                        .flatten();
                    let label = workspace::display_tab_name_at_slot_with_counts(
                        app,
                        workspace::slot_for_workspace_index(app, tab_index),
                        &duplicate_names,
                    )
                    .unwrap_or_else(|| format!("Tab {}", tab_index + 1));
                    let tab = &app.tab_manager.tabs.as_slice()[tab_index];
                    collect_search_targets_in_tab(tab_index, tab, &label, prioritized_buffer_id)
                })
                .filter(|target| seen_files.insert(target.file_identity.clone()))
                .collect()
        }
    }
}

fn clear_inactive_search_state(app: &mut ScratchpadApp) {
    app.state.search_state.clear_inactive_results();
    app.state.search_state.runtime.status = SearchStatus::Idle;
    app.state.search_state.runtime.freshness = SearchFreshness::Fresh;
    crate::app::app_state::search_visual::clear_search_highlights(app);
}

fn set_selection_only_search_error(app: &mut ScratchpadApp) {
    app.state.search_state.runtime.searching = false;
    app.state.search_state.runtime.status =
        SearchStatus::Error("Selection-only search requires an active selection.".to_owned());
    app.state.search_state.runtime.freshness = SearchFreshness::Fresh;
    app.state.search_state.clear_match_results();
    app.state.search_state.runtime.dirty = false;
    crate::app::app_state::search_visual::clear_search_highlights(app);
}

fn collect_active_tab_search_targets(app: &ScratchpadApp) -> Vec<SearchTargetSnapshot> {
    let tab_index = app.tab_manager.active_tab_index;
    let Some(tab) = app.tab_manager.active_tab() else {
        return Vec::new();
    };
    collect_search_targets_in_tab(
        tab_index,
        tab,
        &search_tab_label(app, tab_index),
        tab.layout.active_view().map(|view| view.buffer_id),
    )
}

fn active_search_target(
    app: &ScratchpadApp,
    search_range: Option<Range<usize>>,
) -> Option<SearchTargetSnapshot> {
    let tab_index = app.tab_manager.active_tab_index;
    let tab_label = search_tab_label(app, tab_index);
    let tab = app.tab_manager.active_tab()?;
    build_search_target(
        tab_index,
        tab,
        tab.layout.active_view_id(),
        &tab_label,
        search_range,
    )
}

fn search_tab_label(app: &ScratchpadApp, tab_index: usize) -> String {
    workspace::display_tab_name_at_slot(app, workspace::slot_for_workspace_index(app, tab_index))
        .unwrap_or_else(|| format!("Tab {}", tab_index + 1))
}

fn preferred_active_match_index(
    app: &ScratchpadApp,
    matches: &[SearchMatch],
    previous_active: Option<&SearchMatch>,
) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    if let Some((buffer, offset)) = app.state.search_state.replace.navigate_after {
        return matches
            .iter()
            .position(|m| m.buffer_id == buffer && m.range.start >= offset)
            .or_else(|| matches.iter().position(|m| m.buffer_id == buffer))
            .or(Some(0));
    }
    if let Some(previous_active) = previous_active
        && let Some(index) =
            first_match_index(matches, |search_match| search_match == previous_active)
    {
        return Some(index);
    }

    if let Some((active_tab_index, active_buffer_id)) = visual::active_buffer_identity(app)
        && let Some(index) = first_match_index(matches, |search_match| {
            matches_buffer(search_match, active_tab_index, active_buffer_id)
        })
    {
        return Some(index);
    }

    first_match_index(matches, |search_match| {
        search_match.tab_index == app.tab_manager.active_tab_index
    })
    .or(Some(0))
}

/// The first match in `snapshot`; not looked for in a very large one, since
/// the caller waits.
pub(super) fn first_match_in(
    snapshot: &DocumentSnapshot,
    program: &SearchProgram,
) -> Option<Range<usize>> {
    const LARGEST: usize = 32 * 1024 * 1024;
    if snapshot.len_bytes() > LARGEST {
        return None;
    }
    let current = AtomicU64::new(0);
    let first = super::fragments::search_target_prefix(snapshot, None, program, 0, &current, 1);
    first.ok()?.pop()
}

pub(super) fn search_is_active(app: &ScratchpadApp) -> bool {
    app.state.search_state.panel.open && !app.state.search_state.query.query.is_empty()
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;
