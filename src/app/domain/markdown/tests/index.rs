//! Check 6 (index part): the fence index never answers on a guess.
use super::support::{
    metrics_guard, reference_states, sample_markdown, scan, scanned, states, store_document,
};
use crate::app::domain::TextDocument;
use crate::app::domain::markdown::{
    EditedSpan, FenceChar, FenceEdit, FenceIndex, FenceIndexStatus, FenceScanStatus, FenceState,
};
use rand::{RngExt, SeedableRng, rngs::StdRng};

const INSIDE_3: FenceState = FenceState::Inside {
    marker: FenceChar::Backtick,
    length: 3,
};

#[test]
fn a_fence_opened_thousands_of_lines_earlier_is_inside() {
    let _metrics = metrics_guard();
    let mut text = String::from("# Title\n```\n");
    for line in 0..5_000 {
        text.push_str("| row ");
        text.push_str(&line.to_string());
        text.push_str(" | cell |\n");
    }
    text.push_str("```\n| after | fence |\n");
    let (index, _) = scanned(&text);
    assert_eq!(index.state_at(0), FenceState::Outside);
    assert_eq!(index.state_at(1), INSIDE_3);
    assert_eq!(index.state_at(4_000), INSIDE_3);
    assert_eq!(index.state_at(5_002), INSIDE_3, "the closing line");
    assert_eq!(index.state_at(5_003), FenceState::Outside);
    assert_eq!(index.entry_count(), 2);
}

#[test]
fn nested_and_mismatched_markers() {
    let _metrics = metrics_guard();
    let text = "````\n```\ninside\n```\n````\nout\n~~~\n```\n~~~\nout\n```\n~~~\n````\nout";
    let (index, _) = scanned(text);
    let four = FenceState::Inside {
        marker: FenceChar::Backtick,
        length: 4,
    };
    let tilde = FenceState::Inside {
        marker: FenceChar::Tilde,
        length: 3,
    };
    let expected = [
        four,
        four,
        four,
        four,
        four,
        FenceState::Outside,
        tilde,
        tilde,
        tilde,
        FenceState::Outside,
        INSIDE_3,
        INSIDE_3,
        INSIDE_3,
        FenceState::Outside,
    ];
    assert_eq!(states(&index, expected.len()), expected);
    assert_eq!(states(&index, expected.len()), reference_states(text));
}

#[test]
fn crlf_non_ascii_and_an_unterminated_fence_at_the_end() {
    let _metrics = metrics_guard();
    let text = "é\r\n```rust\r\nfn 東京() {}\r\n```\r\n# ü\r\n~~~\r\nnever closed\r\n```";
    let (index, _) = scanned(text);
    let expected = reference_states(text);
    assert_eq!(states(&index, expected.len()), expected);
    let tilde = FenceState::Inside {
        marker: FenceChar::Tilde,
        length: 3,
    };
    assert_eq!(index.state_at(3), INSIDE_3);
    assert_eq!(index.state_at(4), FenceState::Outside);
    assert_eq!(
        index.state_at(7),
        tilde,
        "a backtick line does not close tildes"
    );
    assert_eq!(index.frontier(), 8);
    assert_eq!(index.state_at(8), FenceState::Unknown, "past the end");
    assert_eq!(index.status(), FenceIndexStatus::Complete);
}

#[test]
fn empty_documents_and_trailing_newlines() {
    let _metrics = metrics_guard();
    let (index, _) = scanned("");
    assert_eq!(index.frontier(), 1);
    assert_eq!(index.state_at(0), FenceState::Outside);
    let (index, _) = scanned("```\n");
    assert_eq!(index.frontier(), 2);
    assert_eq!(index.state_at(1), INSIDE_3, "the empty last line is inside");
}

#[test]
fn lines_below_the_frontier_are_unknown_while_the_scan_runs() {
    let _metrics = metrics_guard();
    let text = sample_markdown(100_000, "\n");
    let document = TextDocument::new(text.clone());
    let mut index = FenceIndex::new();
    assert_eq!(index.state_at(0), FenceState::Unknown);
    assert!(index.needs_scan());
    let mut job = index.begin_scan(1, document.snapshot());
    assert_eq!(index.status(), FenceIndexStatus::Scanning);
    assert!(!index.needs_scan());
    let first = job.step(4096);
    assert!(!first.finished);
    let generation = index.generation();
    assert!(index.apply_batch(first.batch.unwrap()));
    assert_ne!(index.generation(), generation);
    let frontier = index.frontier();
    assert!(frontier > 0 && frontier < 100_000, "{frontier}");
    let expected = reference_states(&text);
    assert_eq!(index.state_at(frontier - 1), expected[frontier - 1]);
    assert_eq!(index.state_at(frontier), FenceState::Unknown);
    assert_eq!(index.state_at(99_999), FenceState::Unknown);
    assert_eq!(index.status(), FenceIndexStatus::Scanning);
}

#[test]
fn cancelling_stops_the_job_and_ignores_its_batches() {
    let _metrics = metrics_guard();
    let document = TextDocument::new(sample_markdown(100_000, "\n"));
    let mut index = FenceIndex::new();
    let mut job = index.begin_scan(1, document.snapshot());
    let first = job.step(4096).batch.unwrap();
    index.reset();
    assert_eq!(index.frontier(), 0);
    assert!(
        !index.apply_batch(first),
        "a cancelled scan's batch is ignored"
    );
    let step = job.step(4096);
    assert!(step.finished);
    assert_eq!(step.batch.unwrap().status, FenceScanStatus::Cancelled);

    // Dropping the index cancels too, and a new scan supersedes an old one.
    let mut index = FenceIndex::new();
    let mut old = index.begin_scan(1, document.snapshot());
    let mut newer = index.begin_scan(2, document.snapshot());
    assert!(old.step(4096).finished);
    drop(index);
    assert!(newer.step(4096).finished);
}

pub(super) fn edit(
    document: &mut TextDocument,
    start: usize,
    end: usize,
    inserted: &str,
) -> FenceEdit {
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

pub(super) fn char_offset_of_line(document: &TextDocument, line: usize) -> usize {
    document.piece_tree().line_info(line).start_char
}

pub(super) fn assert_matches_reference(index: &FenceIndex, document: &TextDocument, context: &str) {
    assert_matches_states(index, &reference_states(&document.extract_text()), context);
}

/// [`assert_matches_reference`] against the reference states of the
/// document's current text, classified once by the caller.
pub(super) fn assert_matches_states(index: &FenceIndex, expected: &[FenceState], context: &str) {
    let found = states(index, expected.len());
    for (line, (found, expected)) in found.iter().zip(expected).enumerate() {
        if *found != FenceState::Unknown {
            assert_eq!(found, expected, "{context}: line {line}");
        }
    }
}

#[test]
fn an_edit_that_touches_no_fence_line_only_shifts() {
    let _metrics = metrics_guard();
    let (mut index, mut document) = scanned("# a\ntext\n```\ncode\n```\nend\n");
    let entries = index.entries().collect::<Vec<_>>();
    let at = char_offset_of_line(&document, 1);
    let fence_edit = edit(&mut document, at, at + 4, "two\nlines\nhere");
    assert!(matches!(
        fence_edit,
        FenceEdit::Lines {
            removed_breaks: 0,
            ..
        }
    ));
    let generation = index.generation();
    index.apply_edit(&fence_edit);
    assert_ne!(index.generation(), generation);
    assert_eq!(index.status(), FenceIndexStatus::Complete);
    assert!(!index.needs_scan());
    let shifted: Vec<_> = entries.iter().map(|entry| entry.line + 2).collect();
    let lines: Vec<_> = index.entries().map(|entry| entry.line).collect();
    assert_eq!(lines, shifted);
    assert_eq!(
        index.frontier(),
        document.piece_tree().metrics().newlines + 1
    );
    assert_matches_reference(&index, &document, "shift");

    // Typing inside the code block is also only a shift (by zero lines).
    let at = char_offset_of_line(&document, 5);
    let fence_edit = edit(&mut document, at, at, "x");
    index.apply_edit(&fence_edit);
    assert_eq!(index.status(), FenceIndexStatus::Complete);
    assert_matches_reference(&index, &document, "type in code");
}

#[test]
fn editing_a_fence_info_string_keeps_the_index_complete() {
    let _metrics = metrics_guard();
    let (mut index, mut document) = scanned("```rus\ncode\n```\n# h\n");
    let at = char_offset_of_line(&document, 0) + 6;
    index.apply_edit(&edit(&mut document, at, at, "t"));
    assert_eq!(index.status(), FenceIndexStatus::Complete);
    assert_matches_reference(&index, &document, "info string");
}

#[test]
fn an_edit_that_adds_a_fence_moves_the_frontier_back_to_after_it() {
    let _metrics = metrics_guard();
    let (mut index, mut document) = scanned("a\n# h\nb\n# h2\n```\nc\n```\nd\n");
    let at = char_offset_of_line(&document, 2);
    index.apply_edit(&edit(&mut document, at, at + 1, "```"));
    assert_eq!(index.status(), FenceIndexStatus::Pending);
    assert!(index.needs_scan());
    assert_eq!(index.frontier(), 3, "the edited line itself is known");
    assert_eq!(index.state_at(2), INSIDE_3);
    assert_eq!(index.state_at(3), FenceState::Unknown);
    scan(&mut index, &document, 64);
    assert_eq!(index.status(), FenceIndexStatus::Complete);
    assert_matches_reference(&index, &document, "after rescan");
    assert_eq!(index.state_at(3), INSIDE_3, "the heading is now code");
}

#[test]
fn an_edit_that_removes_a_fence_moves_the_frontier_back() {
    let _metrics = metrics_guard();
    let (mut index, mut document) = scanned("```\ncode\n```\n# h\n```\nx\n```\n");
    let at = char_offset_of_line(&document, 0);
    let end = char_offset_of_line(&document, 1);
    let fence_edit = edit(&mut document, at, end, "");
    assert!(matches!(
        fence_edit,
        FenceEdit::Lines {
            removed_breaks: 1,
            ..
        }
    ));
    index.apply_edit(&fence_edit);
    assert!(index.needs_scan());
    assert_eq!(index.frontier(), 1);
    assert_eq!(index.state_at(1), FenceState::Unknown);
    scan(&mut index, &document, 64);
    assert_matches_reference(&index, &document, "after rescan");
    assert_eq!(index.state_at(1), INSIDE_3, "the old closer now opens");
}

#[test]
fn edits_below_the_frontier_stop_the_running_scan_there() {
    let _metrics = metrics_guard();
    let text = sample_markdown(100_000, "\n");
    let mut document = TextDocument::new(text);
    let mut index = FenceIndex::new();
    let mut job = index.begin_scan(1, document.snapshot());
    assert!(index.apply_batch(job.step(4096).batch.unwrap()));
    let frontier = index.frontier();
    let edited_line = frontier + 500;
    let at = char_offset_of_line(&document, edited_line);
    index.apply_edit(&edit(&mut document, at, at, "```\n"));
    assert_eq!(index.frontier(), frontier, "nothing known changed");
    // The old job runs on, stops at the edited line, and the index then
    // asks for a scan of the new text from there.
    let mut finished = false;
    while !finished {
        let step = job.step(4096);
        finished = step.finished;
        if let Some(batch) = step.batch {
            index.apply_batch(batch);
        }
    }
    assert_eq!(index.frontier(), edited_line);
    assert!(index.needs_scan());
    scan(&mut index, &document, 1 << 20);
    assert_eq!(index.status(), FenceIndexStatus::Complete);
    assert_matches_reference(&index, &document, "after resumed scan");
}

#[test]
fn edits_above_a_running_scan_shift_its_results() {
    let _metrics = metrics_guard();
    let text = sample_markdown(100_000, "\n");
    let mut document = TextDocument::new(text);
    let mut index = FenceIndex::new();
    let mut job = index.begin_scan(1, document.snapshot());
    assert!(index.apply_batch(job.step(4096).batch.unwrap()));
    // Two new prose lines near the top, while the scan is below them.
    let at = char_offset_of_line(&document, 1);
    index.apply_edit(&edit(&mut document, at, at, "new\nprose\n"));
    assert_eq!(index.status(), FenceIndexStatus::Scanning);
    loop {
        let step = job.step(4096);
        if let Some(batch) = step.batch {
            assert!(index.apply_batch(batch));
        }
        if step.finished {
            break;
        }
    }
    assert_eq!(index.status(), FenceIndexStatus::Complete);
    assert_eq!(
        index.frontier(),
        document.piece_tree().metrics().newlines + 1
    );
    assert_matches_reference(&index, &document, "shifted scan");
}

#[test]
fn an_edit_straddling_the_frontier_keeps_only_what_it_can_prove() {
    let _metrics = metrics_guard();
    let text = sample_markdown(100_000, "\n");
    let mut document = TextDocument::new(text);
    let mut index = FenceIndex::new();
    let mut job = index.begin_scan(1, document.snapshot());
    assert!(index.apply_batch(job.step(4096).batch.unwrap()));
    let frontier = index.frontier();
    let start = char_offset_of_line(&document, frontier - 2);
    let end = char_offset_of_line(&document, frontier + 2);
    index.apply_edit(&edit(&mut document, start, end, "joined "));
    assert_eq!(index.frontier(), frontier - 1);
    assert!(index.needs_scan());
    assert!(job.step(4096).finished, "the old scan is cancelled");
    scan(&mut index, &document, 1 << 20);
    assert_matches_reference(&index, &document, "after straddle");
}

#[test]
fn edits_without_resident_text_rescan_from_the_edit() {
    let _metrics = metrics_guard();
    let (mut index, document) = scanned(&sample_markdown(100, "\n"));
    let rescan = FenceEdit::after_edit(
        document.piece_tree(),
        EditedSpan {
            start_char: char_offset_of_line(&document, 40),
            removed_text: None,
            inserted_text: "",
        },
    );
    assert_eq!(rescan, FenceEdit::Rescan { first_line: 40 });
    index.apply_edit(&rescan);
    assert_eq!(index.frontier(), 40);
    assert!(index.entries().all(|entry| entry.line < 40));
    assert!(index.needs_scan());

    // A line longer than the probe on either side is not read.
    let long = "x".repeat(crate::app::domain::markdown::EDIT_LINE_PROBE_CHARS * 3);
    let document = TextDocument::new(format!("a\n{long}\nb"));
    let middle = 2 + long.len() / 2;
    let edit = FenceEdit::after_edit(
        document.piece_tree(),
        EditedSpan {
            start_char: middle,
            removed_text: Some(""),
            inserted_text: "",
        },
    );
    assert_eq!(edit, FenceEdit::Rescan { first_line: 1 });
}

#[test]
fn several_replacements_rescan_from_the_first() {
    let _metrics = metrics_guard();
    let document = TextDocument::new("a\nb\nc\nd\n".to_owned());
    let spans = [
        EditedSpan {
            start_char: 6,
            removed_text: Some(""),
            inserted_text: "x",
        },
        EditedSpan {
            start_char: 2,
            removed_text: Some(""),
            inserted_text: "y",
        },
    ];
    assert_eq!(
        FenceEdit::after_edits(document.piece_tree(), &spans),
        FenceEdit::Rescan { first_line: 1 }
    );
}

/// Text the randomised edits are made of: fence lines, and what makes their
/// meaning depend on context (list items, block quotes, HTML, indentation,
/// tabs, carriage returns).
pub(super) const PIECES: &[&str] = &[
    "```", "````", "~~~", "```js", "~~~ x", "   ```", "    ```", "text", "# h", "| a |", "\n",
    "\n", "\n", "`", "~", " ", "é", "- ", "- ```", "  ```", "1. ", "2) ", "> ", "> ```", "<div>",
    "<!--", "-->", "<pre>", "\r", "\r\n", "\t", "  ", "* ",
];

#[test]
fn randomized_edits_match_a_full_rescan() {
    let _metrics = metrics_guard();
    for seed in 0..40 {
        let mut rng = StdRng::seed_from_u64(seed);
        let mut text = String::new();
        for _ in 0..60 {
            text.push_str(PIECES[rng.random_range(0..PIECES.len())]);
        }
        let mut document = TextDocument::new(text);
        let mut index = FenceIndex::new();
        scan(&mut index, &document, 16);
        for step in 0..60 {
            let len = document.piece_tree().len_chars();
            let start = rng.random_range(0..=len);
            let end = rng.random_range(start..=len.min(start + 8));
            let inserted: String = (0..rng.random_range(0..3))
                .map(|_| PIECES[rng.random_range(0..PIECES.len())])
                .collect();
            let fence_edit = edit(&mut document, start, end, &inserted);
            index.apply_edit(&fence_edit);
            let context = format!("seed {seed} step {step} edit {fence_edit:?}");
            assert_matches_reference(&index, &document, &context);
            if index.needs_scan() {
                scan(&mut index, &document, 16);
            }
            assert_eq!(index.status(), FenceIndexStatus::Complete, "{context}");
            assert_matches_reference(&index, &document, &context);
        }
    }
}

#[test]
fn a_read_failure_leaves_lines_unknown_without_panicking() {
    let _metrics = metrics_guard();
    let text = sample_markdown(100_000, "\n");
    let stored = store_document(&text);
    let mut index = FenceIndex::new();
    let mut job = index.begin_scan(1, stored.document.snapshot());
    assert!(index.apply_batch(job.step(16 * 1024).batch.unwrap()));
    let frontier = index.frontier();
    assert!(frontier > 0);
    stored.document.piece_tree().inject_read_failure_for_test();
    let step = job.step(16 * 1024);
    assert!(step.finished);
    let batch = step.batch.unwrap();
    assert!(
        matches!(batch.status, FenceScanStatus::ReadFailed(_)),
        "{:?}",
        batch.status
    );
    assert!(index.apply_batch(batch));
    assert_eq!(index.status(), FenceIndexStatus::ReadFailed);
    assert!(!index.needs_scan());
    assert_eq!(index.frontier(), frontier);
    assert_eq!(index.state_at(frontier), FenceState::Unknown);
    assert_eq!(index.state_at(99_999), FenceState::Unknown);

    // A new scan fails at once, before reading anything.
    index.clear_failure();
    let batches = scan(&mut index, &stored.document, 16 * 1024);
    assert!(matches!(batches[0].status, FenceScanStatus::ReadFailed(_)));
    assert_eq!(index.frontier(), frontier);
}

#[test]
fn the_entry_cap_stops_the_index_and_leaves_the_rest_unknown() {
    let _metrics = metrics_guard();
    let text = "```\na\n```\nb\n```\nc\n```\nd\n```\ne\n```\n";
    let document = TextDocument::new(text.to_owned());
    let mut index = FenceIndex::with_entry_cap(3);
    let batches = scan(&mut index, &document, 1 << 20);
    assert_eq!(batches.last().unwrap().status, FenceScanStatus::OverBudget);
    assert_eq!(index.status(), FenceIndexStatus::OverBudget);
    assert_eq!(index.entry_count(), 3);
    assert_eq!(index.frontier(), 6, "the fourth fence line stays unknown");
    assert_eq!(index.state_at(5), INSIDE_3);
    assert_eq!(index.state_at(6), FenceState::Unknown);
    let stored = crate::app::domain::markdown::fence_index::STORED_ENTRY_BYTES;
    assert_eq!(stored, 16, "an entry is stored as its line and one state");
    assert!(index.charged_bytes() >= 3 * stored);
}

#[test]
fn the_layout_key_ignores_scan_progress_outside_the_range() {
    let _metrics = metrics_guard();
    let text = sample_markdown(100_000, "\n");
    let document = TextDocument::new(text);
    let mut index = FenceIndex::new();
    let mut job = index.begin_scan(1, document.snapshot());
    assert!(index.apply_batch(job.step(4096).batch.unwrap()));
    let near_top = 0..10;
    let far = 90_000..90_040;
    let (top_key, far_key) = (
        index.layout_key(near_top.clone()),
        index.layout_key(far.clone()),
    );
    assert_eq!(top_key.known_until, 10);
    assert_eq!(far_key.known_until, 90_000);
    let generation = index.generation();
    assert!(
        index.apply_batch(job.step(64 * 1024).batch.unwrap_or_else(|| {
            let mut batch = None;
            while batch.is_none() {
                batch = job.step(64 * 1024).batch;
            }
            batch.unwrap()
        }))
    );
    assert_ne!(index.generation(), generation);
    assert_eq!(index.layout_key(near_top), top_key);
    if index.frontier() < 90_000 {
        assert_eq!(index.layout_key(far), far_key);
    }
}
