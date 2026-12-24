//! Text that cannot be read ends a search with one error that names the file,
//! wherever the text is and whichever thread finds it.
use super::{
    AtomicU64, Ordering, SearchProgram, SearchRequest, SearchResult, SearchStatus, SearchStop,
    SearchTargetSnapshot, longest_for_one_thread, overflow_preview,
    process_search_request_with_partials, searched_chars,
};
use crate::app::app_state::search_state::worker::SearchFileIdentity;
use crate::app::domain::DocumentSnapshot;
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::services::chunk_store::ImportContext;
use crate::app::services::search::{SearchMode, SearchOptions};
use std::sync::Arc;

/// Long enough for several stored chunks and search windows: ASCII lines of
/// 16 bytes, so characters are bytes.
const LINE: &str = "needle in a hay\n";
const LINES: usize = 128 * 1024;
const BYTES: usize = LINE.len() * LINES;

/// The imported text, without the chunk that holds byte `lost`.
fn snapshot(path: &std::path::Path, lost: Option<usize>) -> DocumentSnapshot {
    let context = ImportContext::default();
    let (mut tree, _) = PieceTreeLite::import_utf8_file(path, 0, &context).unwrap();
    assert!(tree.metrics().pieces > 4);
    if let Some(byte) = lost {
        tree.lose_original_chunk_for_test(byte);
    }
    DocumentSnapshot::from_shared(Arc::new(tree))
}

fn target(index: usize, document_snapshot: DocumentSnapshot) -> SearchTargetSnapshot {
    SearchTargetSnapshot {
        file_identity: SearchFileIdentity::Untitled(index as u64),
        tab_index: index,
        view_id: index as u64,
        buffer_id: index as u64,
        tab_label: format!("tab-{index}"),
        buffer_label: format!("file-{index}"),
        document_snapshot,
        search_range: None,
    }
}

fn request(targets: Vec<SearchTargetSnapshot>, mode: SearchMode, limit: usize) -> SearchRequest {
    SearchRequest {
        result_limit: limit,
        generation: 1,
        query: "needle".into(),
        options: SearchOptions {
            mode,
            ..SearchOptions::default()
        },
        include_file_names: true,
        targets,
    }
}

fn assert_failed(result: &SearchResult, file: &str, label: &str) {
    let SearchStatus::Error(message) = &result.status else {
        panic!("{label}: ended as {:?}", result.status);
    };
    assert!(message.contains(file), "{label}: {message}");
    assert!(
        message.contains("released"),
        "the cause: {label}: {message}"
    );
    assert!(result.matches.is_empty(), "{label}");
    assert!(result.result_groups.is_empty(), "{label}");
    assert_eq!(result.name_hits.len(), 0, "{label}");
    assert_eq!(result.displayed_match_count, 0, "{label}");
}

#[test]
fn unreadable_text_ends_the_search_with_one_error_that_names_the_file() {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), LINE.repeat(LINES)).unwrap();
    let whole = snapshot(file.path(), None);
    // Every chunk but the first is met while a window is planned, before the
    // window is searched.
    for (place, byte) in [("first", 0), ("middle", BYTES / 2), ("last", BYTES - 1)] {
        // One target uses several threads in the file, 3 are searched in turn
        // and 12 side by side.
        for (count, broken) in [(1, 0), (3, 1), (12, 0), (12, 7), (12, 11)] {
            for mode in [SearchMode::PlainText, SearchMode::Regex] {
                let label = format!("{place} chunk of file {broken} of {count}, {mode:?}");
                let targets = (0..count).map(|index| {
                    let lost = (index == broken).then(|| snapshot(file.path(), Some(byte)));
                    target(index, lost.unwrap_or_else(|| whole.clone()))
                });
                let request = request(targets.collect(), mode, usize::MAX);
                let current = AtomicU64::new(1);
                let mut partials = Vec::new();
                let mut emit = |partial: SearchResult| partials.push(partial.status);
                let ended =
                    process_search_request_with_partials(request, &current, Some(&mut emit));
                assert_failed(&ended.expect(&label), &format!("file-{broken}"), &label);
                let searching = |status: &_| matches!(status, SearchStatus::Searching { .. });
                assert!(partials.iter().all(searching), "one error: {label}");
            }
        }
    }
    // The next query over readable text is not affected.
    let next = request(vec![target(0, whole)], SearchMode::PlainText, usize::MAX);
    let found = process_search_request_with_partials(next, &AtomicU64::new(1), None).unwrap();
    assert_eq!(found.status, SearchStatus::Ready);
    assert_eq!(found.matches.len(), LINES);
}

/// A long file among short ones is searched by several threads of its own.
/// What is found, and how the search ends, is as with one.
#[test]
fn a_long_file_among_short_ones_is_searched_whole_or_fails_the_search() {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), LINE.repeat(LINES)).unwrap();
    let whole = snapshot(file.path(), None);
    let short = DocumentSnapshot::from_shared(Arc::new(PieceTreeLite::from_string(LINE.into())));
    let search = |long: &DocumentSnapshot, place: usize, limit: usize| {
        let targets: Vec<_> = (0..12)
            .map(|index| target(index, if index == place { long } else { &short }.clone()))
            .collect();
        let bound = longest_for_one_thread(&targets, 8);
        assert!(searched_chars(&targets[place]) > bound && LINE.len() < bound);
        let request = request(targets, SearchMode::PlainText, limit);
        process_search_request_with_partials(request, &AtomicU64::new(1), None).unwrap()
    };
    for place in [0, 11] {
        let found = search(&whole, place, LINES + 11);
        assert_eq!(found.status, SearchStatus::Ready);
        let expected = (0..12).flat_map(|index| {
            let lines = if index == place { LINES } else { 1 };
            (0..lines).map(move |line| (index, line * LINE.len()))
        });
        let matches = found.matches.iter();
        assert!(matches.map(|m| (m.tab_index, m.range.start)).eq(expected));
        let limited = search(&whole, place, LINES);
        assert_eq!(limited.matches.len(), LINES);
        for byte in [0, BYTES / 2, BYTES - 1] {
            let broken = search(&snapshot(file.path(), Some(byte)), place, usize::MAX);
            assert_failed(&broken, &format!("file-{place}"), "a long file");
        }
    }
}

#[test]
fn a_replaced_search_says_nothing_about_unreadable_text() {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), LINE.repeat(LINES)).unwrap();
    let whole = snapshot(file.path(), None);
    for count in [3, 12] {
        let targets = (0..count).map(|index| {
            // After the first file, whose partial result replaces the search.
            let document = (index != 1).then(|| whole.clone());
            target(
                index,
                document.unwrap_or_else(|| snapshot(file.path(), Some(0))),
            )
        });
        let request = request(targets.collect(), SearchMode::PlainText, usize::MAX);
        let current = AtomicU64::new(1);
        let mut replace = |_| current.store(2, Ordering::Relaxed);
        let ended = process_search_request_with_partials(request, &current, Some(&mut replace));
        assert!(ended.is_none(), "{count} files");
    }
}

/// Over the result limit the first matches are found again for display, which
/// can be the first read of a file no thread had reached.
#[test]
fn unreadable_text_in_the_preview_over_the_limit_is_an_error_too() {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), LINE.repeat(LINES)).unwrap();
    let whole = snapshot(file.path(), None);
    let broken = snapshot(file.path(), Some(BYTES / 2));
    let program = SearchProgram::compile("needle", SearchOptions::default()).unwrap();
    let current = AtomicU64::new(1);
    let targets = vec![target(0, broken.clone()), target(1, whole.clone())];
    let Err(SearchStop::Failed(message)) = overflow_preview(&program, &targets, LINES, 1, &current)
    else {
        panic!("the preview read an unreadable chunk");
    };
    assert!(message.contains("file-0"), "{message}");

    // The same through a whole request, whichever of the limit and the
    // unreadable text is met first.
    for count in [2, 12] {
        let targets = (0..count).map(|index| {
            let document = if index == 0 { &broken } else { &whole };
            target(index, document.clone())
        });
        let request = request(targets.collect(), SearchMode::PlainText, LINES / 2 + 1_000);
        let ended = process_search_request_with_partials(request, &current, None);
        assert_failed(&ended.unwrap(), "file-0", "over the limit");
    }
}
