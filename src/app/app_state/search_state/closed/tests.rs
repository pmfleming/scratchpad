use super::{LISTED_IN_ALL, open_hit, worker};
use crate::app::app_state::test_support::{
    buffer, close_tab, disk_buffer, note, test_app, wait_for_background_io, write_file,
};
use crate::app::app_state::{ScratchpadApp, SearchScope, SearchStatus};
use crate::app::domain::{BufferState, WorkspaceTab};
use crate::app::services::search::SearchOptions;
use crate::app::services::session_manager::persist_session_now;
use crate::app::services::session_store::closed_documents::OpenDocuments;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// An app whose tabs held `closed`, closed them in that order, and has one
/// open document that says "needle" too.
fn app_after_closing(closed: Vec<BufferState>) -> (tempfile::TempDir, ScratchpadApp) {
    let root = tempfile::tempdir().unwrap();
    let app = close_all(test_app(root.path()), closed);
    (root, app)
}

fn close_all(mut app: ScratchpadApp, closed: Vec<BufferState>) -> ScratchpadApp {
    let count = closed.len();
    let mut tabs: Vec<_> = closed.into_iter().map(WorkspaceTab::new).collect();
    tabs.push(WorkspaceTab::new(note("open.txt", "an open needle")));
    app.tab_manager.set_tabs(tabs, 0);
    persist_session_now(&mut app).unwrap();
    for _ in 0..count {
        close_tab(&mut app, 0);
    }
    assert_eq!(app.tab_manager.tabs.len(), 1);
    app
}

/// Searches the closed documents for `query` and waits for the end.
fn search(app: &mut ScratchpadApp, query: &str) {
    if !app.state.search_state.open() {
        app.open_search();
    }
    app.set_search_scope(SearchScope::ClosedDocuments);
    app.set_search_query(query);
    let started = Instant::now();
    while app.state.search_state.runtime.searching {
        app.poll_search();
        assert!(started.elapsed() < Duration::from_secs(20), "{query}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Each listed match as "name:line:matched text in the preview".
fn listed(app: &ScratchpadApp) -> Vec<String> {
    let hits = app.state.search_state.closed.hits.iter();
    hits.map(|hit| {
        let shown = &hit.preview[hit.shown.clone()];
        format!("{}:{}:{shown}", hit.document.name, hit.line_number)
    })
    .collect()
}

fn selected_text(app: &ScratchpadApp) -> Option<String> {
    let tab = app.tab_manager.active_tab()?;
    let view = tab.layout.active_view()?;
    let cursor = view.pending_cursor_range.or(view.cursor_range)?;
    let (start, end) = cursor.sorted_indices();
    let text = tab.buffer_for_view(view.id)?.text();
    Some(text.chars().skip(start).take(end - start).collect())
}

#[test]
fn closed_notes_are_found_latest_first_and_open_documents_are_not() {
    let first = note("Untitled", "# Shopping\n\tone needle, two needles");
    let second = note("log.txt", "nothing here\nÅ long line before the Needle\n");
    let (_root, mut app) = app_after_closing(vec![first, second, note("empty", "")]);
    search(&mut app, "needle");
    let mut found = listed(&app);
    // Closed within one second: the order between them is not told apart.
    found.sort();
    assert_eq!(
        found,
        ["Shopping:2:needle", "Shopping:2:needle", "log.txt:2:Needle"]
    );
    let closed = &app.state.search_state.closed;
    assert_eq!((closed.documents, closed.with_matches), (2, 2));
    assert_eq!(closed.hits.iter().filter(|hit| hit.more_follow).count(), 0);
    assert_eq!(app.state.search_state.runtime.status, SearchStatus::Ready);
    assert_eq!(app.search_match_count(), 0, "nothing to step to or replace");
    assert!(
        !app.state
            .search_state
            .replace_availability()
            .allows_actions()
    );
    search(&mut app, "absent words");
    assert_eq!(
        app.state.search_state.runtime.status,
        SearchStatus::NoMatches
    );
    assert!(listed(&app).is_empty());
}

#[test]
fn choosing_a_match_opens_its_document_and_selects_it() {
    let text = "zero\nfirst needle\nsecond needle\n";
    let (_root, mut app) = app_after_closing(vec![note("draft", text)]);
    search(&mut app, "needle");
    open_hit(&mut app, 1);
    wait_for_background_io(&mut app);
    assert_eq!(app.tab_manager.tabs.len(), 2);
    assert_eq!(buffer(&app).name, "draft");
    let tab = app.tab_manager.active_tab().unwrap();
    let view = tab.layout.active_view().unwrap();
    let cursor = view.pending_cursor_range.unwrap().sorted_indices();
    assert_eq!(cursor, (25, 31), "the second one");
    // The list stays, and now shows the open document.
    assert_eq!(listed(&app).len(), 2);
    app.tab_manager.set_active_tab_index_clamped(0);
    if buffer(&app).name == "draft" {
        app.tab_manager.set_active_tab_index_clamped(1);
    }
    open_hit(&mut app, 0);
    assert_eq!(app.tab_manager.tabs.len(), 2, "not opened twice");
    assert_eq!(buffer(&app).name, "draft");
    assert_eq!(selected_text(&app).as_deref(), Some("needle"));
}

#[test]
fn a_file_that_changed_meanwhile_opens_at_the_match_it_has_now() {
    for (now, selected) in [("moved: a needle", Some("needle")), ("all gone", None)] {
        let root = tempfile::tempdir().unwrap();
        let path = write_file(root.path(), "file.txt", "the needle");
        let app = test_app(root.path());
        let mut app = close_all(app, vec![disk_buffer(&path, "the needle")]);
        search(&mut app, "needle");
        assert_eq!(listed(&app), ["file.txt:1:needle"]);
        std::fs::write(&path, now).unwrap();
        open_hit(&mut app, 0);
        wait_for_background_io(&mut app);
        assert_eq!(buffer(&app).text(), now);
        let text = selected_text(&app).filter(|text| !text.is_empty());
        assert_eq!(text.as_deref(), selected, "{now}");
        let status = app.state.status.current.as_ref();
        let told = status.is_some_and(|status| status.text.contains("no longer has this match"));
        assert_eq!(told, selected.is_none(), "{now}");
    }
}

#[test]
fn a_document_with_very_many_matches_leaves_room_for_the_others() {
    let many = note("many", &"needle ".repeat(500));
    let (_root, mut app) = app_after_closing(vec![note("few", "a needle"), many]);
    search(&mut app, "needle");
    let closed = &app.state.search_state.closed;
    let of = |name: &str| {
        let hits = closed.hits.iter();
        hits.filter(|hit| hit.document.name == name).count()
    };
    assert_eq!((of("many"), of("few")), (worker::LISTED_PER_DOCUMENT, 1));
    let more: Vec<_> = closed.hits.iter().filter(|hit| hit.more_follow).collect();
    assert_eq!(more.len(), 1);
    assert_eq!(more[0].range.start, 49 * 7, "on the last one listed");
    // A match far into a long line is shown with what is around it.
    assert!(more[0].preview.starts_with('…') && more[0].preview.len() < 300);
}

#[test]
fn short_and_faulty_queries_do_not_search() {
    let (_root, mut app) = app_after_closing(vec![note("note", "n(eedle")]);
    search(&mut app, "n");
    assert_eq!(app.state.search_state.runtime.status, SearchStatus::Idle);
    assert!(
        app.state.search_state.closed.worker.is_none(),
        "not even started"
    );
    crate::app::app_state::search_state::api::set_search_mode(
        &mut app,
        crate::app::services::search::SearchMode::Regex,
    );
    search(&mut app, "n(e");
    let status = &app.state.search_state.runtime.status;
    assert!(
        matches!(status, SearchStatus::InvalidQuery(_)),
        "{status:?}"
    );
}

#[test]
fn edits_and_other_scopes_leave_a_closed_search_alone() {
    let (_root, mut app) = app_after_closing(vec![note("note", "a needle")]);
    search(&mut app, "needle");
    let generation = app.state.search_state.runtime.requested_generation;
    crate::app::app_state::search_runtime::mark_search_dirty(&mut app);
    app.poll_search();
    let runtime = &app.state.search_state.runtime;
    assert_eq!(runtime.requested_generation, generation, "not run again");
    assert_eq!(listed(&app).len(), 1);
    app.set_search_scope(SearchScope::AllOpenTabs);
    assert!(listed(&app).is_empty(), "another scope has its own results");
}

#[test]
fn a_damaged_document_is_counted_and_the_others_are_searched() {
    let (_root, mut app) = app_after_closing(vec![
        note("damaged", "a needle in a broken document"),
        note("fine", "a needle"),
    ]);
    let store = app.state.persistence.session_store.clone();
    store.exec_for_test(
        "UPDATE document_pieces SET body=x'00' WHERE id=(SELECT id FROM documents WHERE name='damaged')",
    );
    search(&mut app, "needle");
    assert_eq!(listed(&app), ["fine:1:needle"]);
    assert_eq!(app.state.search_state.closed.unreadable, 1);
    assert!(!store.writes_blocked(), "saving goes on");
}

#[test]
fn a_newer_query_ends_the_search_and_reports_nothing_more() {
    let notes = (0..40).map(|n| note(&format!("note {n}"), "a needle"));
    let (_root, app) = app_after_closing(notes.collect());
    let latest = AtomicU64::new(1);
    let request = worker::ClosedRequest {
        generation: 1,
        query: "needle".into(),
        options: app.state.search_state.search_options(),
        store: app.state.persistence.session_store.clone(),
        open: OpenDocuments::default(),
    };
    let mut reports = 0;
    let listening = worker::run(&request, &latest, &mut |report| {
        reports += 1;
        assert!(report.end.is_none(), "cancelled before its end");
        assert_eq!(report.hits.len(), 1, "the first match is told at once");
        latest.store(2, Ordering::Relaxed);
        true
    });
    assert!(listening);
    assert_eq!(reports, 1);
}

#[test]
fn the_list_ends_at_its_limit() {
    let text = "needle ".repeat(worker::LISTED_PER_DOCUMENT);
    let documents = LISTED_IN_ALL / worker::LISTED_PER_DOCUMENT + 3;
    let notes = (0..documents).map(|n| note(&format!("note {n}"), &text));
    let (_root, mut app) = app_after_closing(notes.collect());
    search(&mut app, "needle");
    let closed = &app.state.search_state.closed;
    assert_eq!(closed.hits.len(), LISTED_IN_ALL);
    assert!(closed.limit_reached);
}

#[test]
fn a_new_session_takes_the_old_matches_away() {
    let (_root, mut app) = app_after_closing(vec![note("note", "a needle")]);
    search(&mut app, "needle");
    assert_eq!(listed(&app).len(), 1);
    app.state.persistence.session_store.invalidate_history();
    let generation = app.state.search_state.runtime.requested_generation;
    app.poll_search();
    assert!(listed(&app).is_empty());
    let runtime = &app.state.search_state.runtime;
    assert_eq!(runtime.requested_generation, generation + 1, "asked again");
}

#[test]
fn a_search_reads_each_document_once_and_keeps_none_of_them() {
    const NOTES: usize = 20;
    let notes = (0..NOTES).map(|n| {
        let text = format!("{n} {}", "a needle\n".repeat(20_000));
        note(&format!("note {n}"), &text)
    });
    let (_root, app) = app_after_closing(notes.collect());
    let session = app.state.persistence.session_store.clone();
    let store = session.chunk_store_handle().unwrap();
    session.flush_text_chunks().unwrap();
    store.set_limits(0, 0);
    // Drops what the documents left there while they were open.
    store.set_scan_limits(0, 0);
    store.set_scan_limits(64 << 20, 64 << 20);
    let search = |query: &str, cancel: bool| {
        let latest = AtomicU64::new(1);
        let request = worker::ClosedRequest {
            generation: 1,
            query: query.into(),
            options: SearchOptions::default(),
            store: session.clone(),
            open: super::open_documents(&app),
        };
        let mut found = 0;
        let before = store.epoch().read_count();
        worker::run(&request, &latest, &mut |report| {
            found += report.hits.len();
            latest.fetch_add(u64::from(cancel), Ordering::Relaxed);
            true
        });
        assert_eq!(store.scan_observation().0, 0, "{query}, cancel={cancel}");
        (found, store.epoch().read_count() - before)
    };
    let (found, reads) = search("absent", false);
    assert_eq!(found, 0);
    assert!(reads >= NOTES as u64, "the text comes from the store");
    let (found, listing) = search("needle", false);
    assert_eq!(found, NOTES * worker::LISTED_PER_DOCUMENT);
    assert!(
        listing <= reads,
        "{listing} reads to list, {reads} to search"
    );
    assert!(search("needle", true).1 < reads);
}
