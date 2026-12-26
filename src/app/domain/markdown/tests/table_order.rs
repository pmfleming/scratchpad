//! Whether a table is a grid follows from the text alone: not from which
//! lines were looked up before, nor from the edits that led to the text.
use super::support::{metrics_guard, random_pieces, scan, started};
use crate::app::domain::TextDocument;
use crate::app::domain::markdown::{DocumentFences, SliceLines};
use rand::{RngExt, SeedableRng, rngs::StdRng};
use std::ops::Range;

/// The lines of the grids `fences` finds in `lines` of `document`, whose text
/// is `text`.
fn found(
    fences: &mut DocumentFences,
    document: &TextDocument,
    lines: Range<usize>,
) -> Vec<Range<usize>> {
    let text = document.extract_text();
    let slice: Vec<&str> = text
        .split('\n')
        .skip(lines.start)
        .take(lines.len())
        .collect();
    let slice = SliceLines {
        text: &slice.join("\n"),
        first_line: lines.start,
    };
    let grids = fences.grid_tables(document.piece_tree(), slice);
    grids.iter().map(|table| table.lines()).collect()
}

/// The same for a locator that has seen nothing before.
fn found_afresh(document: &TextDocument, lines: Range<usize>) -> Vec<Range<usize>> {
    let mut document = TextDocument::new(document.extract_text());
    let mut fences = started(&mut document);
    found(&mut fences, &document, lines)
}

/// Follows the edits of `document`, as the editor and its background scan do.
fn caught_up(fences: &mut DocumentFences, document: &mut TextDocument) {
    fences.catch_up(document);
    if fences.index().needs_scan() {
        scan(fences.index_mut(), document, 1 << 20);
    }
}

/// Looks at `seen` in `text`, puts `new` in the place of line `line`, and
/// looks at each of `slices`: what is found there afterwards, each as a fresh
/// lookup finds it.
fn after_an_edit(
    text: &str,
    seen: Range<usize>,
    (line, new): (usize, &str),
    slices: &[Range<usize>],
) -> Vec<Vec<Range<usize>>> {
    let look = |slice: &Range<usize>| {
        let mut document = TextDocument::new(text.to_owned());
        let mut fences = started(&mut document);
        found(&mut fences, &document, seen.clone());
        let info = document.piece_tree().line_info(line);
        let end = info.start_char + info.char_len;
        document.delete_char_range_direct(info.start_char..end);
        document.insert_direct(info.start_char, new);
        caught_up(&mut fences, &mut document);
        let actual = found(&mut fences, &document, slice.clone());
        assert_eq!(
            actual,
            found_afresh(&document, slice.clone()),
            "{new:?} in line {line}, lines {slice:?} of\n{text}"
        );
        actual
    };
    slices.iter().map(look).collect()
}

/// Typed over in one edit, the header of a table with text above it becomes a
/// delimiter row: the text starts the table then, or rules one out.
#[test]
fn a_header_that_becomes_a_delimiter_row_is_no_header() {
    let _metrics = metrics_guard();
    let typed_over = |text: &str, new: &str| {
        let mut document = TextDocument::new(text.to_owned());
        let mut fences = started(&mut document);
        found(&mut fences, &document, 0..4);
        let info = document.piece_tree().line_info(1);
        let cells = info.start_char + 1..info.start_char + info.char_len - 1;
        document
            .replace_char_ranges_with_undo(
                &[(cells, new.to_owned())],
                crate::app::domain::CursorRange::default(),
                crate::app::domain::CursorRange::default(),
            )
            .unwrap();
        caught_up(&mut fences, &mut document);
        for slice in [0..1, 0..4, 1..3] {
            let actual = found(&mut fences, &document, slice.clone());
            assert_eq!(actual, found_afresh(&document, slice), "{text}");
        }
        found(&mut fences, &document, 0..4)
    };
    assert_eq!(
        typed_over("| h |\n| a |\n|---|\n| 1 |\n", "---"),
        vec![0..4]
    );
    let misfit = typed_over("hello\n| a | b |\n|---|---|\n| 1 | 2 |\n", "---|---");
    assert!(misfit.is_empty());
    let first = typed_over("\n| a |\n|---|\n| 1 |\n", "---");
    assert_eq!(first, vec![1..4], "nothing above it");
}

/// The line below a lookup's slice is read to know its last line, but what
/// it is itself is not decided by that.
#[test]
fn the_line_after_a_slice_is_looked_at_again() {
    let _metrics = metrics_guard();
    let text = "\n| note |\n| a | b |\n|---|---|\n| 1 | 2 |\n";
    let mut document = TextDocument::new(text.to_owned());
    let mut fences = started(&mut document);
    assert!(found(&mut fences, &document, 0..2).is_empty());
    assert_eq!(found(&mut fences, &document, 0..3), vec![2..5]);
    fences.forget_tables();
    assert!(found(&mut fences, &document, 1..2).is_empty());
    let table = fences.table_at_line(document.piece_tree(), 2);
    assert_eq!(table.map(|table| table.lines()), Some(2..5));
}

/// A table's distance from the blank line above it counts from the text as it
/// is now, though a table between them was the one edited.
#[test]
fn a_table_below_an_edited_table_is_found() {
    let _metrics = metrics_guard();
    let text = format!(
        "{}| a |\n|---|\n| 1 |\n|\n| b |\n|---|\n| 2 |\n",
        "text\n".repeat(99)
    );
    let slices = [103..106, 0..106];
    let broken = after_an_edit(&text, 0..106, (101, ""), &slices);
    assert_eq!(broken[0], vec![103..106]);
    assert_eq!(broken[1], [99..101, 103..106]);
    after_an_edit(&text, 0..106, (101, "| 1 |\n| 2 |"), &[0..5, 104..107]);
}

/// How long a line is does not change what it is, wherever it is read.
#[test]
fn a_lone_pipe_is_one_wherever_it_is_read() {
    let _metrics = metrics_guard();
    let table = "| a |\n|---|\n| 1 |\n";
    for (line, grids) in [
        (" |".to_owned(), 1),
        ("   |  \t".to_owned(), 1),
        ("    |".to_owned(), 1),
        (" | x".to_owned(), 0),
        // A cell may be padded that far; a line longer than a row may not be
        // read whole.
        (format!("|{}|", " ".repeat(400)), 1),
        (format!("|{}", " ".repeat(400)), 1),
        (format!("|{}x", " ".repeat(9_000)), 0),
        (format!("  |{}x", " ".repeat(9_000)), 0),
        (format!("|{}", " ".repeat(9_000)), 0),
        (format!("|x{}", " ".repeat(9_000)), 0),
    ] {
        let document = TextDocument::new(format!("{table}{line}\n"));
        for slice in [0..2, 0..3, 0..4, 0..5] {
            let actual = found_afresh(&document, slice.clone());
            assert_eq!(actual.len(), grids, "{} bytes, {slice:?}", line.len());
        }
    }
}

const PIECES: &[&str] = &[
    "| a |\n|---|\n",
    "| a | b |\n|---|---|\n| 1 | 2 |\n",
    "| a |\n",
    "| a |\n",
    "| 1 | 2 |\n",
    "|---|\n",
    "|---|---|\n",
    "|\n",
    " |\n",
    "text\n",
    "text\n",
    "\n",
    "\n",
    "    code\n",
    "===\n",
    "2. item\n",
    "<!-- x\n",
    "-->\n",
];

/// Slices of one document in any order, and its lines asked for one by one,
/// give what each gives alone.
#[test]
fn lookups_in_any_order_agree() {
    let _metrics = metrics_guard();
    let mut tables = 0;
    for seed in 0..1_500 {
        let mut rng = StdRng::seed_from_u64(seed);
        let text = random_pieces(&mut rng, PIECES, 12);
        let mut document = TextDocument::new(text.clone());
        let mut fences = started(&mut document);
        let count = text.split('\n').count();
        for _ in 0..8 {
            let start = rng.random_range(0..count);
            let slice = start..(start + rng.random_range(1..5)).min(count);
            let actual = found(&mut fences, &document, slice.clone());
            let expected = found_afresh(&document, slice.clone());
            assert_eq!(actual, expected, "seed {seed}, lines {slice:?} of\n{text}");
            let line = rng.random_range(0..count);
            let at_line = fences.table_at_line(document.piece_tree(), line);
            let at_line: Vec<_> = at_line.iter().map(|table| table.lines()).collect();
            let expected = found_afresh(&document, line..line + 1);
            assert_eq!(at_line, expected, "seed {seed}, line {line} of\n{text}");
            tables += expected.len();
        }
    }
    assert!(tables > 500, "{tables}");
}
