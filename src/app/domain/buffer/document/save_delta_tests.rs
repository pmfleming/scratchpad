//! The tracker marks the lines each edit touched, never fewer than differ
//! from the text it started from; a change it was not told of makes it
//! unknown.
use super::{LineRun, MAX_RUNS};
use crate::app::app_state::test_support::Lcg;
use crate::app::domain::buffer::{PieceSource, TextDocument};
use crate::app::domain::{CharCursor, CursorRange, LineEndingStyle};
use std::ops::Range;

enum Edit {
    Insert(usize, &'static str),
    Delete(Range<usize>),
    /// One operation of several replacements, in descending order.
    Replace(&'static [(Range<usize>, &'static str)]),
    Undo,
}

fn tracked(text: &str) -> TextDocument {
    // The tests write line feeds; Windows would make CR LF of typed ones.
    let mut document =
        TextDocument::with_preferred_line_ending(text.to_owned(), LineEndingStyle::Lf);
    document.start_save_delta(true);
    document
}

fn apply(document: &mut TextDocument, edit: &Edit) {
    match edit {
        Edit::Insert(at, text) => document.insert_direct(*at, text),
        Edit::Delete(range) => document.delete_char_range_direct(range.clone()),
        Edit::Replace(replacements) => {
            let owned: Vec<(Range<usize>, String)> = replacements
                .iter()
                .map(|(range, text)| (range.clone(), (*text).to_owned()))
                .collect();
            let cursor = CursorRange::one(CharCursor::new(0));
            document
                .replace_char_ranges_with_source(&owned, cursor, cursor, PieceSource::Edit)
                .expect("valid replacements");
        }
        Edit::Undo => {
            document.undo_last_operation();
        }
    }
}

fn runs(document: &TextDocument) -> Vec<(usize, usize)> {
    let runs = document.save_delta_runs().expect("known");
    runs.iter().map(|run| (run.start, run.len)).collect()
}

/// A case: its label, the text, the edits and the runs they leave.
type Case = (
    &'static str,
    &'static str,
    &'static [Edit],
    &'static [(usize, usize)],
);

fn check(cases: &[Case]) {
    for (label, text, edits, expected) in cases {
        let mut document = tracked(text);
        for edit in *edits {
            apply(&mut document, edit);
        }
        assert_eq!(runs(&document), *expected, "{label}");
    }
}

#[test]
fn each_edit_marks_the_lines_it_touched() {
    let cases: [Case; 15] = [
        (
            "typing in a line",
            "a\nb\nc",
            &[Edit::Insert(2, "x")],
            &[(1, 1)],
        ),
        (
            "Enter at a line's end",
            "a\nb\nc",
            &[Edit::Insert(1, "\n")],
            &[(1, 1)],
        ),
        (
            "Enter at a line's start",
            "a\nb\nc",
            &[Edit::Insert(2, "\n")],
            &[(1, 1)],
        ),
        (
            "Enter mid line",
            "ab\nc",
            &[Edit::Insert(1, "\n")],
            &[(0, 2)],
        ),
        (
            "a whole line inserted before B",
            "A\nB",
            &[Edit::Insert(2, "X\n")],
            &[(1, 1)],
        ),
        (
            "a line inserted after the last",
            "A\nB",
            &[Edit::Insert(3, "\nX")],
            &[(2, 1)],
        ),
        (
            "a paste of lines mid line",
            "abc\nd",
            &[Edit::Insert(1, "1\n2\n3")],
            &[(0, 3)],
        ),
        (
            "delete across lines",
            "ab\ncd\nef",
            &[Edit::Delete(1..4)],
            &[(0, 1)],
        ),
        (
            "delete whole lines",
            "a\nb\nc\nd",
            &[Edit::Delete(2..6)],
            &[(1, 0)],
        ),
        (
            "delete a line break joins the lines",
            "a\nb",
            &[Edit::Delete(1..2)],
            &[(0, 1)],
        ),
        (
            "delete the last line",
            "a\nb",
            &[Edit::Delete(1..3)],
            &[(1, 0)],
        ),
        (
            "delete an empty line",
            "a\n\nb",
            &[Edit::Delete(2..3)],
            &[(1, 0)],
        ),
        (
            "delete everything",
            "a\nb",
            &[Edit::Delete(0..3)],
            &[(0, 1)],
        ),
        (
            "CRLF: a whole line inserted",
            "a\r\nb",
            &[Edit::Insert(3, "x\r\n")],
            &[(1, 1)],
        ),
        (
            "CRLF: Enter at a line's end",
            "a\r\nb",
            &[Edit::Insert(1, "\r\n")],
            &[(1, 1)],
        ),
    ];
    check(&cases);
}

#[test]
fn runs_join_move_and_mark_deletions() {
    let cases: [Case; 3] = [
        (
            "edits apart, then one between joins them",
            "a\nb\nc\nd",
            &[
                Edit::Insert(0, "x"),
                Edit::Insert(7, "x"),
                Edit::Insert(3, "x"),
            ],
            &[(0, 2), (3, 1)],
        ),
        (
            "a later run moves with lines inserted above",
            "a\nb\nc",
            &[Edit::Insert(4, "x"), Edit::Insert(0, "1\n2\n")],
            &[(0, 2), (4, 1)],
        ),
        (
            "undo of an insertion marks where it was",
            "a\nb\nc",
            &[Edit::Replace(&[(2..2, "x\n")]), Edit::Undo],
            &[(1, 0)],
        ),
    ];
    check(&cases);
}

#[test]
fn a_bulk_replacement_marks_its_first_line_to_its_last() {
    let mut text = String::from("keep\n");
    for _ in 0..300 {
        text.push_str("ab\n");
    }
    text.push_str("keep");
    let mut document = tracked(&text);
    // More than 256 replacements: stored by reference, one covering edit.
    let replacements: Vec<(Range<usize>, String)> = (1..=300)
        .rev()
        .map(|line| {
            (
                5 + (line - 1) * 3..5 + (line - 1) * 3 + 1,
                "x\ny".to_owned(),
            )
        })
        .collect();
    let cursor = CursorRange::one(CharCursor::new(0));
    document
        .replace_char_ranges_with_source(&replacements, cursor, cursor, PieceSource::SearchReplace)
        .expect("valid");
    assert_eq!(runs(&document), [(1, 600)], "lines 1 to 600 changed");
}

#[test]
fn past_the_cap_the_nearest_runs_merge() {
    let lines = (MAX_RUNS + 1) * 3;
    let mut document = tracked(&"a\n".repeat(lines));
    for run in (0..=MAX_RUNS).rev() {
        document.insert_direct(run * 3 * 2, "x");
    }
    let runs = runs(&document);
    assert_eq!(runs.len(), MAX_RUNS, "capped");
    assert_eq!(runs[0], (0, 4), "the first two (as near as any) merged");
    assert!(runs[1..].iter().all(|run| run.1 == 1), "the rest one line");
}

#[test]
fn a_change_the_tracker_was_not_told_of_makes_it_unknown() {
    let mut document = tracked("a\nb");
    document.insert_direct(0, "x");
    // A path with no hook: the tree changed behind the delta's back.
    std::sync::Arc::make_mut(&mut document.content.piece_tree).insert_with_source(
        3,
        "y",
        PieceSource::Edit,
    );
    assert!(document.save_delta_is_unknown(), "unknown at once");
    assert_eq!(document.save_delta_runs(), None, "nothing shown");
    document.insert_direct(0, "z");
    assert!(
        document.save_delta_is_unknown(),
        "still unknown after an edit"
    );
    document.set_save_delta_runs(vec![LineRun { start: 0, len: 2 }]);
    document.insert_direct(0, "w");
    assert_eq!(runs(&document), [(0, 2)], "known again once compared");
    document.clear_save_delta();
    assert_eq!(runs(&document), [], "equal to the disk file again");
}

#[test]
fn a_failed_replay_rolls_the_runs_back_with_the_text() {
    let mut document = tracked("");
    let cursor = CursorRange::one(CharCursor::new(0));
    for (at, text) in [(0, "a"), (1, "\nb"), (3, "\nc")] {
        let replacement = [(at..at, text.to_owned())];
        document
            .replace_char_ranges_with_undo(&replacement, cursor, cursor)
            .expect("valid");
        document.seal_history_group();
    }
    // Changed without history: undoing "\nb" no longer finds it.
    document.delete_char_range_direct(2..3);
    document.insert_direct(2, "x");
    let before = runs(&document);
    let target = document.history_entries()[0].id;
    assert!(
        document.navigate_history(target).is_err(),
        "the replay fails"
    );
    assert_eq!(document.extract_text(), "a\nx\nc");
    assert_eq!(runs(&document), before, "the runs as before the replay");
}

#[test]
fn untracked_documents_record_nothing() {
    let mut document = TextDocument::new("a\nb".to_owned());
    document.start_save_delta(true);
    document.stop_save_delta();
    document.insert_direct(0, "x");
    assert!(!document.has_save_delta());
    assert_eq!(document.save_delta_runs(), None);
    assert!(!document.save_delta_is_unknown());
}

thread_local! {
    /// Line lookups the tracker made on this thread.
    pub(super) static LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[test]
fn a_128_mib_paste_is_recorded_with_a_few_line_lookups() {
    let line = format!("{}\n", "p".repeat(63));
    let paste = line.repeat(128 * 1024 * 1024 / line.len());
    let mut document = tracked("a\nb\nc");
    LOOKUPS.set(0);
    document.insert_direct(2, &paste);
    assert!(LOOKUPS.get() <= 6, "lookups, not a scan: {}", LOOKUPS.get());
    let lines = paste.len() / line.len();
    assert_eq!(runs(&document), [(1, lines)], "the pasted lines only");
}

/// What the random texts and edits are made of.
const PIECES: [&str; 6] = ["a", "b", "\n", "x\n", "\ny", ""];

#[test]
fn after_any_edits_undo_and_redo_the_unmarked_lines_are_the_starting_texts() {
    let mut random = Lcg(0x9e37_79b9);
    for case in 0..400 {
        let base: String = (0..random.below(8))
            .map(|_| PIECES[random.below(4)])
            .collect();
        let mut document = tracked(&base);
        for _ in 0..random.below(10) {
            edit_at_random(&mut document, &mut random);
        }
        let kept = unmarked_lines(&document);
        if kept.is_empty() {
            continue;
        }
        // The unmarked lines, in order, are lines of the text it started
        // from: comparing them with it finds deletions only.
        let found = crate::app::domain::buffer::line_diff::changed_lines(&base, &kept.join("\n"));
        assert!(
            found.iter().all(|run| run.len == 0),
            "case {case}: {base:?} -> {:?}: {:?} leaves {kept:?} unmarked",
            document.extract_text(),
            document.save_delta_runs()
        );
    }
}

/// An undo, a redo, or a replacement of a random range with one of
/// [`PIECES`] as a history step of its own.
fn edit_at_random(document: &mut TextDocument, random: &mut Lcg) {
    let len = document.piece_tree().len_chars();
    match random.below(4) {
        0 => {
            document.undo_last_operation();
        }
        1 => {
            document.redo_last_operation();
        }
        _ => {
            let start = random.below(len + 1);
            let range = start..start + random.below(len - start + 1);
            let text = PIECES[random.below(PIECES.len())].to_owned();
            let cursor = CursorRange::one(CharCursor::new(0));
            let _ = document.replace_char_ranges_with_undo(&[(range, text)], cursor, cursor);
            document.seal_history_group();
        }
    }
}

/// The lines of `document` that no run of its tracker marks, in order.
fn unmarked_lines(document: &TextDocument) -> Vec<String> {
    let runs = document.save_delta_runs().expect("known");
    let marked = |line: &usize| runs.iter().any(|run| (run.start..run.end()).contains(line));
    let text = document.extract_text();
    text.split('\n')
        .enumerate()
        .filter(|(line, _)| !marked(line))
        .map(|(_, text)| text.to_owned())
        .collect()
}

#[test]
fn typing_on_where_the_last_edit_ended_needs_no_line_lookup() {
    let mut document = tracked("a\nb\nc");
    document.insert_direct(2, "x");
    LOOKUPS.set(0);
    document.insert_direct(3, "y");
    document.insert_direct(4, "z");
    document.delete_char_range_direct(4..5);
    document.delete_char_range_direct(3..4);
    assert_eq!(
        LOOKUPS.get(),
        0,
        "typed chars and backspaces where typing ended"
    );
    assert_eq!(runs(&document), [(1, 1)]);
}
