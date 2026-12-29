use super::ScratchpadApp;
use crate::app::domain::{BufferId, ViewId};
use crate::app::services::repaint::RepaintSignal;
use crate::app::services::search::{SearchMode, SearchOptions, SearchProgram};
use std::ops::Range;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

pub(crate) mod api;
#[cfg(test)]
mod api_tests;
pub(crate) mod closed;
mod fragments;
mod helpers;
pub(crate) mod name_hits;
pub(crate) mod recent;
pub(crate) mod replace;
pub(crate) mod runtime;
pub(crate) mod selection;
mod stop;
pub(crate) mod visual;
mod worker;

use worker::{SearchRequest, SearchResult, spawn_search_worker};

/// The same matcher and worker policy used by a single production search target.
pub(crate) fn profile_snapshot_search(
    snapshot: &crate::app::domain::DocumentSnapshot,
    program: &crate::app::services::search::SearchProgram,
) -> Option<Vec<std::ops::Range<usize>>> {
    profile_snapshot_search_controlled(snapshot, program, &AtomicU64::new(1))
}

pub(crate) fn profile_snapshot_search_controlled(
    snapshot: &crate::app::domain::DocumentSnapshot,
    program: &crate::app::services::search::SearchProgram,
    generation: &AtomicU64,
) -> Option<Vec<std::ops::Range<usize>>> {
    fragments::search_target_ranges(
        snapshot,
        None,
        program,
        1,
        generation,
        fragments::intra_buffer_parallelism(),
    )
    .ok()
}

#[cfg(test)]
pub(super) const MAX_SEARCH_RESULTS: usize =
    crate::app::services::settings_store::SearchResultLimit::RECOMMENDED_MATCHES;
pub(crate) const SEARCH_RESULT_LIMIT_MESSAGE: &str =
    "Search result limit reached. Narrow the query or change the limit in Settings → Search.";

const SEARCH_PREVIEW_CACHE_LIMIT: usize = 1024;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct SearchPreviewCacheKey {
    generation: u64,
    match_index: usize,
}

#[derive(Default)]
pub(crate) struct SearchState {
    pub(crate) panel: SearchPanelState,
    pub(crate) query: SearchQueryState,
    pub(crate) results: SearchResultsState,
    pub(crate) closed: closed::ClosedSearch,
    pub(crate) runtime: SearchRuntimeState,
    pub(crate) replace: SearchReplaceState,
    preview: SearchPreviewCacheState,
    replacement_previews: visual::ReplacementPreviewCache,
    highlighted_tab: Option<(u64, usize)>,
    pub(crate) recent: Vec<recent::RecentSearch>,
}

#[derive(Default)]
pub(crate) struct SearchPanelState {
    pub(crate) open: bool,
    pub(crate) replace_open: bool,
    pub(crate) focus_target: Option<SearchFocusTarget>,
}

pub(crate) struct SearchQueryState {
    pub(crate) query: String,
    pub(crate) replacement: String,
    pub(crate) scope: SearchScope,
    last_non_selection_scope: SearchScope,
    pub(crate) scope_origin: SearchScopeOrigin,
    pub(crate) mode: SearchMode,
    pub(crate) match_case: bool,
    pub(crate) whole_word: bool,
    pub(crate) ignore_accents: bool,
    pub(crate) preserve_case: bool,
    pub(crate) selection: Option<selection::LockedSelection>,
}

impl Default for SearchQueryState {
    fn default() -> Self {
        Self {
            query: String::new(),
            replacement: String::new(),
            scope: SearchScope::ActiveBuffer,
            last_non_selection_scope: SearchScope::ActiveBuffer,
            scope_origin: SearchScopeOrigin::ActiveContextDefault,
            mode: SearchMode::PlainText,
            match_case: false,
            whole_word: false,
            ignore_accents: false,
            preserve_case: false,
            selection: None,
        }
    }
}

pub(crate) struct SearchResultsState {
    pub(crate) active_match_index: Option<usize>,
    pub(crate) matches: Vec<SearchMatch>,
    pub(crate) total_match_count: usize,
    pub(crate) displayed_match_count: usize,
    pub(crate) result_groups: Arc<[SearchResultGroup]>,
    pub(crate) names: name_hits::NameHits,
    pub(crate) previous_active_match: Option<SearchMatch>,
}

impl Default for SearchResultsState {
    fn default() -> Self {
        Self {
            active_match_index: None,
            matches: Vec::new(),
            total_match_count: 0,
            displayed_match_count: 0,
            result_groups: Arc::from(Vec::<SearchResultGroup>::new()),
            names: name_hits::NameHits::default(),
            previous_active_match: None,
        }
    }
}

pub(crate) struct SearchRuntimeState {
    pub(crate) repaint: RepaintSignal,
    pub(crate) dirty: bool,
    /// Tabs that the search is about are being loaded.
    pub(crate) tabs_loading: bool,
    pub(crate) requested_generation: u64,
    pub(crate) applied_generation: u64,
    pub(crate) searching: bool,
    pub(crate) status: SearchStatus,
    pub(crate) freshness: SearchFreshness,
    latest_generation: Arc<AtomicU64>,
    request_tx: Sender<SearchRequest>,
    result_rx: Receiver<SearchResult>,
}

impl Default for SearchRuntimeState {
    fn default() -> Self {
        let latest_generation = Arc::new(AtomicU64::new(0));
        let repaint = RepaintSignal::default();
        let (request_tx, result_rx) =
            spawn_search_worker(latest_generation.clone(), repaint.clone());
        Self {
            dirty: false,
            tabs_loading: false,
            requested_generation: 0,
            applied_generation: 0,
            searching: false,
            status: SearchStatus::Idle,
            freshness: SearchFreshness::Fresh,
            latest_generation,
            repaint,
            request_tx,
            result_rx,
        }
    }
}

#[derive(Default)]
pub(crate) struct SearchReplaceState {
    pub(crate) pending_replace_all_confirmation: Option<ReplaceAllConfirmation>,
    pub(crate) excluded: std::collections::HashSet<usize>,
    pub(crate) pending: Option<replace::transaction::PendingReplace>,
    pub(crate) planning: Option<replace::limited::PendingPlan>,
    pub(crate) outcome: Option<String>,
    pub(crate) navigate_after: Option<(u64, usize)>,
    pub(crate) last_operation: Option<(u64, usize)>,
}

#[derive(Default)]
struct SearchPreviewCacheState {
    entries: std::collections::HashMap<SearchPreviewCacheKey, SearchResultEntry>,
    order: std::collections::VecDeque<SearchPreviewCacheKey>,
}

impl SearchState {
    fn show_with_focus(
        &mut self,
        focus_target: SearchFocusTarget,
        default_scope: SearchScope,
        scope_origin: SearchScopeOrigin,
    ) {
        self.panel.open = true;
        self.panel.replace_open = matches!(focus_target, SearchFocusTarget::ReplaceInput);
        self.panel.focus_target = Some(focus_target);
        if self.query.query.is_empty() {
            self.query.scope = default_scope;
            self.query.scope_origin = scope_origin;
        }
    }

    pub(crate) fn open(&self) -> bool {
        self.panel.open
    }

    pub(crate) fn query(&self) -> &str {
        &self.query.query
    }

    pub(crate) fn replacement(&self) -> &str {
        &self.query.replacement
    }

    pub(crate) fn replace_open(&self) -> bool {
        self.panel.replace_open
    }

    fn set_replace_open(&mut self, open: bool) {
        self.panel.replace_open = open;
        self.panel.focus_target = Some(if open {
            SearchFocusTarget::ReplaceInput
        } else {
            SearchFocusTarget::FindInput
        });
        self.clear_replace_all_confirmation();
    }

    fn set_query(&mut self, query: impl Into<String>) -> bool {
        let query = query.into();
        if self.query.query == query {
            return false;
        }
        self.query.query = query;
        self.clear_replace_all_confirmation();
        true
    }

    fn set_replacement(&mut self, replacement: impl Into<String>) -> bool {
        let replacement = replacement.into();
        if self.query.replacement == replacement {
            return false;
        }
        self.query.replacement = replacement;
        self.clear_replace_all_confirmation();
        true
    }

    pub(crate) fn scope(&self) -> SearchScope {
        self.query.scope
    }

    pub(crate) fn scope_origin(&self) -> SearchScopeOrigin {
        self.query.scope_origin
    }

    pub(crate) fn mode(&self) -> SearchMode {
        self.query.mode
    }

    pub(crate) fn match_case(&self) -> bool {
        self.query.match_case
    }

    pub(crate) fn whole_word(&self) -> bool {
        self.query.whole_word
    }

    pub(crate) fn ignore_accents(&self) -> bool {
        self.query.ignore_accents
    }

    pub(crate) fn match_count(&self) -> usize {
        self.results.total_match_count
    }

    pub(crate) fn active_match_index(&self) -> Option<usize> {
        self.results.active_match_index
    }

    pub(crate) fn result_groups_snapshot(&self) -> Arc<[SearchResultGroup]> {
        self.results.result_groups.clone()
    }

    pub(crate) fn replace_availability(&self) -> SearchReplaceAvailability {
        if !self.panel.open || self.query.query.is_empty() {
            return SearchReplaceAvailability::Disabled;
        }
        if self.replace.pending.is_some()
            || self.replace.planning.is_some()
            || self.runtime.searching
            || self.runtime.freshness == SearchFreshness::Stale
        {
            return SearchReplaceAvailability::Disabled;
        }
        match &self.runtime.status {
            SearchStatus::InvalidQuery(message) | SearchStatus::Error(message) => {
                SearchReplaceAvailability::Blocked(message.clone())
            }
            SearchStatus::Ready if self.results.total_match_count > 0 => {
                SearchReplaceAvailability::Allowed
            }
            _ => SearchReplaceAvailability::Disabled,
        }
    }

    pub(crate) fn progress(&self) -> SearchProgress {
        SearchProgress {
            scanned_targets: match self.runtime.status {
                SearchStatus::Searching {
                    scanned_targets, ..
                } => scanned_targets,
                _ => 0,
            },
            target_count: match self.runtime.status {
                SearchStatus::Searching { total_targets, .. } => total_targets,
                _ => 0,
            },
            displayed_match_count: self.results.displayed_match_count,
            total_match_count: self.results.total_match_count,
            status: self.runtime.status.clone(),
            freshness: self.runtime.freshness,
        }
    }

    fn set_scope_with_origin(&mut self, scope: SearchScope, origin: SearchScopeOrigin) -> bool {
        if self.query.scope == scope && self.query.scope_origin == origin {
            return false;
        }
        self.query.scope = scope;
        if scope != SearchScope::SelectionOnly {
            self.query.last_non_selection_scope = scope;
        }
        self.query.scope_origin = origin;
        self.clear_replace_all_confirmation();
        true
    }

    fn set_mode(&mut self, mode: SearchMode) -> bool {
        if self.query.mode == mode {
            return false;
        }
        self.query.mode = mode;
        self.clear_replace_all_confirmation();
        true
    }

    fn set_match_case(&mut self, enabled: bool) -> bool {
        if self.query.match_case == enabled {
            return false;
        }
        self.query.match_case = enabled;
        self.clear_replace_all_confirmation();
        true
    }

    fn set_whole_word(&mut self, enabled: bool) -> bool {
        if self.query.whole_word == enabled {
            return false;
        }
        self.query.whole_word = enabled;
        self.clear_replace_all_confirmation();
        true
    }

    fn set_ignore_accents(&mut self, enabled: bool) -> bool {
        if self.query.ignore_accents == enabled {
            return false;
        }
        self.query.ignore_accents = enabled;
        self.clear_replace_all_confirmation();
        true
    }

    fn close(&mut self) {
        if self.query.scope == SearchScope::SelectionOnly {
            self.query.scope = self.query.last_non_selection_scope;
        }
        self.panel.open = false;
        self.panel.replace_open = false;
        self.panel.focus_target = None;
        self.clear_inactive_results();
        self.runtime.status = SearchStatus::Idle;
        self.runtime.freshness = SearchFreshness::Fresh;
    }

    fn clear_match_results(&mut self) {
        self.results.active_match_index = None;
        self.results.matches.clear();
        self.results.total_match_count = 0;
        self.results.displayed_match_count = 0;
        self.results.result_groups = Arc::from(Vec::<SearchResultGroup>::new());
        self.results.names = name_hits::NameHits::default();
        self.closed.clear();
        self.preview.entries.clear();
        self.preview.order.clear();
    }

    fn clear_replace_all_confirmation(&mut self) {
        self.replace.planning = None;
        self.replace.pending_replace_all_confirmation = None;
    }

    fn clear_inactive_results(&mut self) {
        self.clear_match_results();
        self.runtime.dirty = false;
        self.runtime.searching = false;
        self.results.previous_active_match = None;
        self.runtime.applied_generation = 0;
    }

    fn begin_request(&mut self, generation: u64) {
        self.runtime.requested_generation = generation;
        self.runtime
            .latest_generation
            .store(generation, Ordering::Relaxed);
        self.runtime.searching = true;
        self.runtime.status = SearchStatus::Searching {
            scanned_targets: 0,
            total_targets: 0,
        };
        self.runtime.freshness = SearchFreshness::Stale;
        self.results.previous_active_match = self
            .results
            .active_match_index
            .and_then(|index| self.results.matches.get(index).cloned());
        self.clear_match_results();
        self.clear_replace_all_confirmation();
    }

    fn query_program(&self) -> Option<SearchProgram> {
        SearchProgram::compile(&self.query.query, self.search_options()).ok()
    }

    fn search_options(&self) -> SearchOptions {
        SearchOptions {
            mode: self.query.mode,
            match_case: self.query.match_case,
            whole_word: self.query.whole_word,
            ignore_accents: self.query.ignore_accents,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SearchScope {
    SelectionOnly,
    #[default]
    ActiveBuffer,
    ActiveWorkspaceTab,
    AllOpenTabs,
    /// The documents no tab holds (see `closed`).
    ClosedDocuments,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SearchScopeOrigin {
    Manual,
    SelectionDefault,
    #[default]
    ActiveContextDefault,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SearchFocusTarget {
    FindInput,
    ReplaceInput,
    Results,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SearchStatus {
    Idle,
    Searching {
        scanned_targets: usize,
        total_targets: usize,
    },
    Ready,
    NoMatches,
    InvalidQuery(String),
    Error(String),
}

impl SearchStatus {
    pub(crate) fn message(&self) -> Option<&str> {
        match self {
            Self::InvalidQuery(message) | Self::Error(message) => Some(message.as_str()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SearchFreshness {
    #[default]
    Fresh,
    Stale,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SearchReplaceAvailability {
    Allowed,
    Disabled,
    Blocked(String),
}

impl SearchReplaceAvailability {
    pub(crate) fn allows_actions(&self) -> bool {
        matches!(self, Self::Allowed)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SearchMatch {
    pub(crate) tab_index: usize,
    pub(crate) view_id: ViewId,
    pub(crate) buffer_id: BufferId,
    pub(crate) buffer_label: std::sync::Arc<str>,
    pub(crate) target_revision: u64,
    pub(crate) target_identity: crate::app::domain::buffer::SnapshotRevision,
    pub(crate) range: Range<usize>,
    pub(crate) matched_text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SearchResultEntry {
    pub(crate) match_index: usize,
    pub(crate) buffer_id: BufferId,
    pub(crate) buffer_label: String,
    /// `None` when the text of the file cannot be read.
    pub(crate) line_number: Option<usize>,
    pub(crate) column_number: usize,
    pub(crate) preview: String,
    pub(crate) active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SearchResultGroup {
    pub(crate) tab_index: usize,
    pub(crate) buffer_id: BufferId,
    pub(crate) buffer_label: String,
    pub(crate) tab_label: String,
    pub(crate) first_match_index: usize,
    pub(crate) total_match_count: usize,
}

#[derive(Clone)]
pub(crate) struct SearchProgress {
    pub(crate) scanned_targets: usize,
    pub(crate) target_count: usize,
    pub(crate) displayed_match_count: usize,
    pub(crate) total_match_count: usize,
    pub(crate) status: SearchStatus,
    pub(crate) freshness: SearchFreshness,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReplacementTargetPlan {
    pub(crate) tab_index: usize,
    pub(crate) view_id: ViewId,
    pub(crate) buffer_id: BufferId,
    pub(crate) buffer_label: String,
    pub(crate) target_revision: u64,
    pub(crate) target_identity: crate::app::domain::buffer::SnapshotRevision,
    pub(crate) replacements: Vec<(Range<usize>, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReplacementPlan {
    pub(crate) scope: SearchScope,
    pub(crate) targets: Vec<ReplacementTargetPlan>,
    pub(crate) total_match_count: usize,
}

impl ReplacementPlan {
    pub(crate) fn affected_buffer_count(&self) -> usize {
        self.targets.len()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReplaceAllConfirmation {
    pub(crate) scope: SearchScope,
    pub(crate) affected_buffer_count: usize,
    pub(crate) total_match_count: usize,
    pub(crate) replacement: String,
    requested_generation: u64,
    pub(crate) plan: ReplacementPlan,
}

impl ReplaceAllConfirmation {
    fn from_plan(plan: &ReplacementPlan, replacement: &str, requested_generation: u64) -> Self {
        Self {
            plan: plan.clone(),
            scope: plan.scope,
            affected_buffer_count: plan.affected_buffer_count(),
            total_match_count: plan.total_match_count,
            replacement: replacement.to_owned(),
            requested_generation,
        }
    }

    fn matches_plan(
        &self,
        plan: &ReplacementPlan,
        replacement: &str,
        requested_generation: u64,
    ) -> bool {
        self.plan == *plan
            && self.scope == plan.scope
            && self.affected_buffer_count == plan.affected_buffer_count()
            && self.total_match_count == plan.total_match_count
            && self.replacement == replacement
            && self.requested_generation == requested_generation
    }
}
