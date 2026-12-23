//! Search of the documents that are no longer open. Its matches are rows of
//! their own: a `SearchMatch` belongs to an open tab, is stepped to in the
//! editor and can be replaced, none of which is possible here. Choosing a row
//! opens its document and selects the match.
use super::{ScratchpadApp, SearchFreshness, SearchScope, SearchStatus, api, runtime};
use crate::app::app_state::workspace;
use crate::app::domain::{BufferId, CursorRange, CursorRevealMode, ViewId};
use crate::app::path_identity::encoding;
use crate::app::services::session_store::RetainedTarget;
use crate::app::services::session_store::closed_documents::OpenDocuments;
use std::ops::Range;

mod worker;
use worker::{ClosedEnd, ClosedReport, ClosedRequest, ClosedWorker};
pub(crate) use worker::{ClosedHit, LISTED_IN_ALL};

/// Shorter queries match nearly every document.
const SHORTEST_QUERY: usize = 2;

#[derive(Default)]
pub(crate) struct ClosedSearch {
    pub(crate) hits: Vec<ClosedHit>,
    /// The chosen row.
    pub(crate) active: Option<usize>,
    pub(crate) documents: usize,
    pub(crate) with_matches: usize,
    pub(crate) unreadable: usize,
    pub(crate) limit_reached: bool,
    /// The history the matches were found in: forgetting a document's history
    /// takes them out of the list.
    epoch: u64,
    /// Started by the first search here.
    worker: Option<ClosedWorker>,
}

/// A match to select once its document is open.
#[derive(Clone, Debug)]
pub(crate) struct ClosedSelection {
    range: Range<usize>,
    matched: String,
}

impl ClosedSearch {
    pub(super) fn clear(&mut self) {
        self.hits.clear();
        self.active = None;
        self.documents = 0;
        self.with_matches = 0;
        self.unreadable = 0;
        self.limit_reached = false;
    }
}

pub(super) fn is_scope(app: &ScratchpadApp) -> bool {
    app.state.search_state.query.scope == SearchScope::ClosedDocuments
}

/// Why nothing is searched for, for a query that is too short.
pub(crate) fn waits_for_longer_query(query: &str) -> bool {
    query.chars().count() < SHORTEST_QUERY
}

/// Starts a search for the query under `generation`.
pub(super) fn submit(app: &mut ScratchpadApp, generation: u64) {
    let store = app.state.persistence.session_store.clone();
    let open = open_documents(app);
    let search = &mut app.state.search_state;
    search.begin_request(generation);
    search.closed.epoch = store.history_epoch();
    if waits_for_longer_query(&search.query.query) {
        search.runtime.searching = false;
        search.runtime.status = SearchStatus::Idle;
        search.runtime.freshness = SearchFreshness::Fresh;
        return;
    }
    let request = ClosedRequest {
        generation,
        query: search.query.query.clone(),
        options: search.search_options(),
        store,
        open,
    };
    let runtime = &search.runtime;
    let worker = search.closed.worker.get_or_insert_with(|| {
        ClosedWorker::spawn(runtime.latest_generation.clone(), runtime.repaint.clone())
    });
    if worker.requests.send(request).is_err() {
        search.closed.worker = None;
        finish(
            app,
            &ClosedEnd::Failed("The search has stopped.".to_owned()),
        );
    }
}

fn open_documents(app: &ScratchpadApp) -> OpenDocuments {
    let tabs = app.tab_manager.tabs.as_slice();
    let buffers = || tabs.iter().flat_map(|tab| tab.buffers());
    OpenDocuments {
        ids: buffers().map(|buffer| buffer.temp_id.clone()).collect(),
        path_keys: buffers()
            .filter_map(|buffer| Some(encoding::encode(buffer.path_key.as_ref()?.as_path())))
            .collect(),
    }
}

/// Takes in what the worker found since the last frame.
pub(super) fn poll(app: &mut ScratchpadApp) {
    let forgotten = app.state.persistence.session_store.history_epoch();
    if is_scope(app) && app.state.search_state.closed.epoch != forgotten {
        app.state.search_state.closed.clear();
        app.state.search_state.runtime.dirty = true;
    }
    while let Some(report) = next_report(app) {
        if report.generation == app.state.search_state.runtime.requested_generation {
            apply(app, report);
        }
    }
}

fn next_report(app: &ScratchpadApp) -> Option<ClosedReport> {
    let worker = app.state.search_state.closed.worker.as_ref()?;
    worker.reports.try_recv().ok()
}

fn apply(app: &mut ScratchpadApp, report: ClosedReport) {
    let search = &mut app.state.search_state;
    let closed = &mut search.closed;
    closed.hits.extend(report.hits);
    closed.documents = report.documents;
    closed.with_matches = report.with_matches;
    closed.unreadable = report.unreadable;
    search.runtime.status = SearchStatus::Searching {
        scanned_targets: report.searched,
        total_targets: report.documents,
    };
    search.runtime.applied_generation = report.generation;
    search.runtime.freshness = SearchFreshness::Fresh;
    if let Some(end) = report.end {
        finish(app, &end);
    }
}

fn finish(app: &mut ScratchpadApp, end: &ClosedEnd) {
    let search = &mut app.state.search_state;
    search.runtime.searching = false;
    search.runtime.freshness = SearchFreshness::Fresh;
    search.closed.limit_reached = *end == ClosedEnd::LimitReached;
    search.runtime.status = match end {
        ClosedEnd::InvalidQuery(cause) => SearchStatus::InvalidQuery(cause.clone()),
        ClosedEnd::Failed(cause) => SearchStatus::Error(cause.clone()),
        ClosedEnd::Complete if search.closed.hits.is_empty() => SearchStatus::NoMatches,
        ClosedEnd::Complete | ClosedEnd::LimitReached => SearchStatus::Ready,
    };
}

/// Opens the document of row `index` and selects its match there.
pub(crate) fn open_hit(app: &mut ScratchpadApp, index: usize) {
    let Some(hit) = app.state.search_state.closed.hits.get(index) else {
        return;
    };
    let id = hit.document.id.clone();
    let selection = ClosedSelection {
        range: hit.range.clone(),
        matched: hit.matched.clone(),
    };
    app.state.search_state.closed.active = Some(index);
    super::recent::commit(app);
    if let Some((buffer, view)) = opened_document(app, &id) {
        api::focus_buffer(app, buffer, Some(view));
        select(app, view, &selection);
    } else {
        app.queue_retained_open_at(RetainedTarget::Document(id.clone()), Some(id), selection);
    }
}

/// The buffer and first view of a document that was opened since the search,
/// unless its text is still to be loaded.
fn opened_document(app: &ScratchpadApp, id: &str) -> Option<(BufferId, ViewId)> {
    let tabs = app.tab_manager.tabs.as_slice();
    tabs.iter().enumerate().find_map(|(index, tab)| {
        if app.tab_manager.cold_session_tabs().contains_key(&index) {
            return None;
        }
        let buffer = tab.buffers().find(|buffer| buffer.temp_id == id)?;
        let mut views = tab.layout.views().iter();
        let view = views.find(|view| view.buffer_id == buffer.id)?;
        Some((buffer.id, view.id))
    })
}

/// Selects the match in `view`, a view of the active tab. The text can differ
/// from the one searched, when the file changed on disk meanwhile: the match
/// is then looked for again, and nothing is selected if it is gone.
pub(crate) fn select(app: &mut ScratchpadApp, view: ViewId, selection: &ClosedSelection) {
    let program = app.state.search_state.query_program();
    let Some(tab) = app.tab_manager.active_tab_mut() else {
        return;
    };
    let Some((buffer, view_state)) = tab.buffer_and_view_mut(view) else {
        return;
    };
    let snapshot = buffer.document_snapshot();
    let found = if selection.is_in(&snapshot) {
        Some(selection.range.clone())
    } else {
        program.and_then(|program| runtime::first_match_in(&snapshot, &program))
    };
    if let Some(range) = found {
        view_state
            .set_pending_cursor_range_anchored(buffer, CursorRange::two(range.start, range.end));
        view_state.request_cursor_reveal(CursorRevealMode::Center);
    } else {
        app.state.status.set_info_status_in_domain(
            crate::app::app_state::StatusDomain::Search,
            "The file changed since it was closed and no longer has this match.",
        );
    }
    workspace::request_focus_for_view(app, view);
}

impl ClosedSelection {
    fn is_in(&self, snapshot: &crate::app::domain::DocumentSnapshot) -> bool {
        let end = self.range.start + self.matched.chars().count();
        self.range.end <= snapshot.len_chars()
            && worker::read(snapshot.piece_tree(), self.range.start..end)
                .is_ok_and(|text| text == self.matched)
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod timing_tests;
