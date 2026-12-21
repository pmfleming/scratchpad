//! What the index stores for list- and quote-heavy text: entries where the
//! stored state changes (a fence, a container starting or ending, the list
//! item column changing), not one per list item or blank line, and the
//! same entries whether built by one scan or kept current across edits.
use super::index::assert_matches_reference;
use super::support::{
    edit, metrics_guard, random_edit, random_pieces, reference_states, scan, scanned, states,
};
use crate::app::domain::TextDocument;
use crate::app::domain::markdown::{FenceEdit, FenceEntry, FenceIndex, FenceIndexStatus};
use rand::{RngExt, SeedableRng, rngs::StdRng};
use std::fmt::Write as _;

/// Entries for `text`, after checking every state against the reference.
fn entries_for(text: &str) -> usize {
    let (index, _) = scanned(text);
    let lines = text.split('\n').count();
    assert_eq!(states(&index, lines), reference_states(text));
    index.entry_count()
}

fn loose_list(items: usize) -> String {
    let mut text = String::from("# Tasks\n\n");
    for item in 0..items {
        let _ = write!(text, "- item {item}\n  continued\n\n");
    }
    text.push_str("After the list.\n");
    text
}

fn quotes(paragraphs: usize) -> String {
    let mut text = String::from("Intro.\n\n");
    for paragraph in 0..paragraphs {
        let _ = write!(text, "> quoted {paragraph}\n> more\n>\n> again\n\n");
    }
    text.push_str("After the quotes.\n");
    text
}

/// A heading, prose, a loose list holding fenced code, a block quote and a
/// fence, repeated.
fn mixed(sections: usize) -> String {
    let mut text = String::new();
    for section in 0..sections {
        let _ = write!(text, "## Section {section}\n\nProse.\n\n");
        for item in 0..6 {
            let _ = write!(text, "- step {item}\n\n");
        }
        text.push_str("- with code:\n\n  ```sh\n  run\n  ```\n\n");
        text.push_str("> a note\n>\n> on two lines\n\n```\ncode\n```\n\n");
    }
    text
}

/// A loose list of any length costs two entries (it starts, it ends).
#[test]
fn a_loose_list_costs_entries_for_its_start_and_end_only() {
    let _metrics = metrics_guard();
    assert_eq!(entries_for(&loose_list(3)), 2);
    assert_eq!(entries_for(&loose_list(2_000)), 2);
}

/// Quote paragraphs separated by blank lines are one run of unknown lines.
#[test]
fn quote_paragraphs_cost_entries_for_the_run_only() {
    let _metrics = metrics_guard();
    assert_eq!(entries_for(&quotes(3)), 2);
    assert_eq!(entries_for(&quotes(2_000)), 2);
}

/// Mixed text: a fixed number of entries per section (two for the list
/// and quote run around the contained fence, and the fence's own), however
/// many list items each section has.
#[test]
fn mixed_text_costs_a_fixed_number_of_entries_per_section() {
    let _metrics = metrics_guard();
    let one = entries_for(&mixed(1));
    assert!(one <= 8, "{one} entries for one section");
    assert_eq!(entries_for(&mixed(500)), 500 * one);
}

/// Pieces of list, quote and HTML text, blank lines and fences, whose
/// meaning depends on the lines around them.
const CONTAINER_PIECES: &[&str] = &[
    "- ", "1. ", "10. ", "> ", "  ", "    ", "\n", "\n", "\n\n", "text", "# h", "```", "  ```",
    "   ```", "~~~", "<div>", "\t", "* ", "\r", "**a** ", "2. ", "- - ", "* * *", "---", "===",
    "<pre>", "</pre>", "<!--", "-->", "<span>", "|-|", "| a |", "-\t", ">",
];

/// The entries of an index built by one scan of the document's text.
fn fresh_entries(document: &TextDocument) -> Vec<FenceEntry> {
    let fresh = TextDocument::new(document.extract_text());
    let mut index = FenceIndex::new();
    scan(&mut index, &fresh, 1 << 20);
    index.entries().collect()
}

/// Random edits to container-heavy text, scanned with tiny steps so scans
/// stop and resume inside lists: after every edit the index agrees with
/// the reference wherever it knows a line, and once rescanned it holds
/// exactly the entries one full scan of the text gives.
#[test]
fn edits_inside_containers_keep_exactly_the_entries_of_a_full_scan() {
    let _metrics = metrics_guard();
    for seed in 0..48 {
        let mut rng = StdRng::seed_from_u64(seed);
        let mut document = TextDocument::new(random_pieces(&mut rng, CONTAINER_PIECES, 80));
        let mut index = FenceIndex::new();
        scan(&mut index, &document, 8);
        for step in 0..60 {
            let fence_edit = random_edit(&mut rng, &mut document, CONTAINER_PIECES, 6);
            index.apply_edit(&fence_edit);
            let context = format!("seed {seed} step {step} edit {fence_edit:?}");
            assert_matches_reference(&index, &document, &context);
            if index.needs_scan() {
                scan(&mut index, &document, 8);
            }
            assert_eq!(index.status(), FenceIndexStatus::Complete, "{context}");
            let entries: Vec<FenceEntry> = index.entries().collect();
            assert_eq!(entries, fresh_entries(&document), "{context}");
        }
    }
}

/// Typing in a list item, a blank line added and removed inside a list, and
/// a lazy line made a paragraph after a blank line: each keeps the index
/// complete (no rescan) unless what the next line makes of it changes.
#[test]
fn edits_in_a_loose_list_shift_without_a_rescan() {
    let _metrics = metrics_guard();
    let text = loose_list(50);
    let (mut index, mut document) = scanned(&text);
    let item = super::index::char_offset_of_line(&document, 5);
    index.apply_edit(&edit(&mut document, item + 2, item + 2, "typed "));
    assert_eq!(index.status(), FenceIndexStatus::Complete, "typing");
    let blank = super::index::char_offset_of_line(&document, 4);
    index.apply_edit(&edit(&mut document, blank, blank + 1, ""));
    assert_eq!(index.status(), FenceIndexStatus::Complete, "blank removed");
    index.apply_edit(&edit(&mut document, blank, blank, "\n"));
    assert_eq!(index.status(), FenceIndexStatus::Complete, "blank added");
    assert_eq!(
        index.entries().collect::<Vec<_>>(),
        fresh_entries(&document)
    );
}

/// A scan stopped after its first step and resumed by a new job, at every
/// step size: the new job starts from the exact machine the first one
/// reached (blank lines inside a container included), so the entries are
/// those of one full scan.
#[test]
fn a_scan_resumed_inside_a_container_gives_the_entries_of_a_full_scan() {
    let _metrics = metrics_guard();
    for seed in 0..24 {
        let mut rng = StdRng::seed_from_u64(seed);
        // One piece per insertion, so a step (whole pieces) can end anywhere.
        // Inserted back to front, one piece each.
        let mut document = TextDocument::new(String::new());
        for _ in 0..60 {
            let piece = CONTAINER_PIECES[rng.random_range(0..CONTAINER_PIECES.len())];
            document.insert_direct(0, piece);
        }
        let expected = fresh_entries(&document);
        for step_bytes in 1..24 {
            let mut index = FenceIndex::new();
            let mut first = index.begin_scan(1, document.snapshot());
            if let Some(batch) = first.step(step_bytes).batch {
                index.apply_batch(batch);
            }
            // The new scan cancels the first and resumes from its frontier.
            let batches = scan(&mut index, &document, 1 << 20);
            let context = format!("seed {seed} step {step_bytes} {batches:?}");
            assert_eq!(index.status(), FenceIndexStatus::Complete, "{context}");
            assert_eq!(index.entries().collect::<Vec<_>>(), expected, "{context}");
        }
    }
}

/// The plainest case of the above: a scan step ends right after a blank
/// line in a list item; the text at column 0 after it ends the list.
#[test]
fn a_scan_resumed_after_a_blank_line_in_a_list_knows_the_list_ended() {
    let _metrics = metrics_guard();
    let mut document = TextDocument::new(String::new());
    for piece in ["b\n", "\n", "- a\n"] {
        document.insert_direct(0, piece);
    }
    let mut index = FenceIndex::new();
    let mut first = index.begin_scan(1, document.snapshot());
    let batch = first.step(5).batch.expect("the first step publishes");
    assert_eq!(batch.to_line, 2, "the step ends after the blank line");
    index.apply_batch(batch);
    scan(&mut index, &document, 1 << 20);
    assert_eq!(
        index.entries().collect::<Vec<_>>(),
        fresh_entries(&document)
    );
    assert_eq!(
        states(&index, 4),
        reference_states(&document.extract_text())
    );
}

/// A rescan from any line resumes from the stored state without the flags
/// the entries leave out: the scan reads the line before to recover them,
/// and the entries are those of one full scan.
#[test]
fn a_rescan_from_any_line_gives_the_entries_of_a_full_scan() {
    let _metrics = metrics_guard();
    for seed in 0..24 {
        let mut rng = StdRng::seed_from_u64(seed);
        let document = TextDocument::new(random_pieces(&mut rng, CONTAINER_PIECES, 40));
        let expected = fresh_entries(&document);
        let lines = document.piece_tree().metrics().newlines + 1;
        for line in 0..lines {
            let mut index = FenceIndex::new();
            scan(&mut index, &document, 1 << 20);
            index.apply_edit(&FenceEdit::rescan_from(line));
            scan(&mut index, &document, 7);
            let context = format!("seed {seed} line {line}");
            assert_eq!(index.status(), FenceIndexStatus::Complete, "{context}");
            assert_eq!(index.entries().collect::<Vec<_>>(), expected, "{context}");
        }
    }
}

/// An edit whose line before could not be read: lines whose step needs it
/// are left to the scan, and the result is that of one full scan.
#[test]
fn an_edit_without_the_line_before_gives_the_entries_of_a_full_scan() {
    let _metrics = metrics_guard();
    for seed in 0..24 {
        let mut rng = StdRng::seed_from_u64(seed);
        let mut document = TextDocument::new(random_pieces(&mut rng, CONTAINER_PIECES, 60));
        let mut index = FenceIndex::new();
        scan(&mut index, &document, 1 << 20);
        for step in 0..40 {
            let mut fence_edit = random_edit(&mut rng, &mut document, CONTAINER_PIECES, 6);
            if let FenceEdit::Lines { previous, .. } = &mut fence_edit {
                *previous = None;
            }
            index.apply_edit(&fence_edit);
            if index.needs_scan() {
                scan(&mut index, &document, 1 << 20);
            }
            let context = format!("seed {seed} step {step} edit {fence_edit:?}");
            assert_eq!(index.status(), FenceIndexStatus::Complete, "{context}");
            assert_eq!(
                index.entries().collect::<Vec<_>>(),
                fresh_entries(&document),
                "{context}"
            );
        }
    }
}
