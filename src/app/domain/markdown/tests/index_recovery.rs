//! A scan that stopped on a read failure or the memory budget is tried
//! again when the text it stopped on changes (a reset, such as a replaced
//! document, or an edit at the frontier line), and only then: an edit past
//! the frontier, or nothing at all, never restarts it.
use super::support::{metrics_guard, scan, store_document};
use crate::app::domain::TextDocument;
use crate::app::domain::markdown::{
    DocumentFences, EditedSpan, FenceEdit, FenceIndex, FenceIndexStatus, FenceScanStatus,
    FenceState,
};

/// `document`'s index, its scan stopped by a read failure at line 0.
fn failed_at_the_top(document: &mut TextDocument) -> DocumentFences {
    let mut fences = DocumentFences::start(document);
    document.piece_tree().inject_read_failure_for_test();
    let batches = scan(fences.index_mut(), document, 4096);
    assert!(matches!(
        batches.last().map(|batch| &batch.status),
        Some(FenceScanStatus::ReadFailed(_))
    ));
    assert_eq!(fences.index().status(), FenceIndexStatus::ReadFailed);
    assert_eq!(fences.index().frontier(), 0);
    fences
}

#[test]
fn a_replaced_document_clears_a_read_failure_at_the_top() {
    let _metrics = metrics_guard();
    let mut stored = store_document("# One\n\n| a |\n|---|\n");
    let document = &mut stored.document;
    let mut fences = failed_at_the_top(document);
    document.replace_text("```\n# Clean\n```\n# Heading\n".to_owned());
    fences.catch_up(document);
    assert!(fences.index().needs_scan(), "{:?}", fences.index().status());
    scan(fences.index_mut(), document, 4096);
    assert_eq!(fences.index().status(), FenceIndexStatus::Complete);
    assert_eq!(fences.index().state_at(3), FenceState::Outside);
}

/// A change that skipped the log resets the index the same way.
#[test]
fn a_reset_clears_a_read_failure_at_the_top() {
    let _metrics = metrics_guard();
    let mut stored = store_document("# One\n\n| a |\n|---|\n");
    let document = &mut stored.document;
    let mut fences = failed_at_the_top(document);
    document.stop_fence_edit_log();
    document.replace_text("# Clean\n".to_owned());
    fences.catch_up(document);
    assert!(fences.index().needs_scan(), "{:?}", fences.index().status());
}

/// `text`'s index, stopped by an entry cap of one at the second fence line
/// (line 2).
fn over_budget(text: &str) -> (FenceIndex, TextDocument) {
    let document = TextDocument::new(text.to_owned());
    let mut index = FenceIndex::with_entry_cap(1);
    scan(&mut index, &document, 1 << 20);
    assert_eq!(index.status(), FenceIndexStatus::OverBudget);
    assert_eq!(index.frontier(), 2);
    (index, document)
}

/// Replaces chars `start..end` of `document` with `inserted` and returns the
/// edit for the index.
fn edit(document: &mut TextDocument, start: usize, end: usize, inserted: &str) -> FenceEdit {
    let removed = document.piece_tree().extract_range(start..end);
    document.delete_char_range_direct(start..end);
    document.insert_direct(start, inserted);
    FenceEdit::after_edit(
        document.piece_tree(),
        EditedSpan {
            start_char: start,
            removed_text: Some(&removed),
            inserted_text: inserted,
        },
    )
}

const FENCES: &str = "```\na\n```\nb\n```\nc\n";

#[test]
fn an_edit_at_the_stopped_frontier_retries_the_scan() {
    let _metrics = metrics_guard();
    // A rescan from the frontier line.
    let (mut index, _) = over_budget(FENCES);
    index.apply_edit(&FenceEdit::rescan_from(2));
    assert!(index.needs_scan(), "{:?}", index.status());

    // An edit of the frontier line itself.
    let (mut index, mut document) = over_budget(FENCES);
    let at = document.piece_tree().line_info(2).start_char;
    let change = edit(&mut document, at + 3, at + 3, "x");
    index.apply_edit(&change);
    assert!(index.needs_scan(), "{:?}", index.status());
}

#[test]
fn an_edit_past_the_stopped_frontier_does_not_retry() {
    let _metrics = metrics_guard();
    let (mut index, mut document) = over_budget(FENCES);
    let at = document.piece_tree().line_info(3).start_char;
    let change = edit(&mut document, at, at, "x");
    index.apply_edit(&change);
    assert_eq!(index.status(), FenceIndexStatus::OverBudget);
    assert!(!index.needs_scan());
    index.apply_edit(&FenceEdit::rescan_from(4));
    assert!(!index.needs_scan());
}

/// A failure that persists is met again by the one retry the change
/// allowed, and the index then waits for the next change: no retry loop.
#[test]
fn a_persistent_failure_is_retried_once_per_change() {
    let _metrics = metrics_guard();
    let mut stored = store_document("# One\n\n| a |\n|---|\n");
    let document = &mut stored.document;
    let mut fences = failed_at_the_top(document);
    fences.index_mut().apply_edit(&FenceEdit::rescan_from(0));
    assert!(fences.index().needs_scan());
    scan(fences.index_mut(), document, 4096);
    assert_eq!(fences.index().status(), FenceIndexStatus::ReadFailed);
    assert!(!fences.index().needs_scan());
    assert_eq!(
        fences.catch_up(document),
        crate::app::domain::markdown::FenceCatchUp::Current
    );
    assert!(!fences.index().needs_scan());
}
