//! Frames beside an open search panel. Every row of its list compares the
//! searched document with the one that is open now, so the cost shows when the
//! document has many pieces.
use super::{EditorFrameHarness, prose_buffer};
use crate::ScratchpadApp;
use crate::app::app_state::SearchScope;
use crate::app::domain::WorkspaceTab;

/// Pieces of the edited document whose results are listed.
const FRAGMENTS: usize = 20_000;
const SEARCH_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);

/// The prose document, broken into at least [`FRAGMENTS`] pieces.
pub(super) fn install_fragmented(app: &mut ScratchpadApp, bytes: usize) {
    let mut buffer = prose_buffer(bytes);
    for index in 0..FRAGMENTS {
        let length = buffer.document().piece_tree().len_chars();
        buffer
            .document_mut()
            .insert_direct((index * 131) % length, "piece ");
    }
    buffer.refresh_text_metadata();
    super::super::support::install_profile_tab(app, WorkspaceTab::new(buffer), |_| ());
}

/// Opens the search panel over the active document and waits, untimed, until
/// its results are listed.
pub(super) fn list_results(harness: &mut EditorFrameHarness) {
    let app = harness.app_mut();
    app.open_search();
    app.set_search_scope(SearchScope::ActiveBuffer);
    app.set_search_query("note");
    let started = std::time::Instant::now();
    loop {
        harness.warm_up(1);
        let search = &harness.app().state.search_state;
        if !search.runtime.searching && !search.runtime.dirty {
            break;
        }
        assert!(started.elapsed() < SEARCH_LIMIT, "the search ends");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(harness.app().search_match_count() > 10, "a full list");
}
