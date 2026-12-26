//! The table locator: the strict grid rules, fence states, reads beyond the
//! slice, caching (negative results included) and incremental updates.
use super::support::{metrics_guard, scan, started, store_document};
use crate::app::app_state::test_support::Lcg;
use crate::app::capacity_metrics::capacity_metrics_snapshot;
use crate::app::domain::markdown::{
    DocumentFences, GridTable, MAX_TABLE_BYTES, MAX_TABLE_CELLS, MAX_TABLE_COLUMNS, MAX_TABLE_ROWS,
    SliceLines,
};
use crate::app::domain::{CursorRange, TextDocument};
use std::fmt::Write as _;
use std::ops::Range;
use std::sync::Arc;

const TABLE: &str = "| Name | Value |\n|------|------:|\n| alpha | 1 |\n| beta \\| gamma | 22 |\n";

fn line_count(document: &TextDocument) -> usize {
    document.piece_tree().metrics().newlines + 1
}

/// The text of document lines `lines`, as the editor's slice holds it.
fn slice_text(document: &TextDocument, lines: Range<usize>) -> String {
    let tree = document.piece_tree();
    let _pin = tree.pin_lines(lines.start..lines.end).unwrap();
    let start = tree.line_info(lines.start).start_char;
    let last = tree.line_info(lines.end - 1);
    tree.extract_range(start..last.start_char + last.char_len)
}

fn lookup(
    fences: &mut DocumentFences,
    document: &TextDocument,
    lines: Range<usize>,
) -> Vec<Arc<GridTable>> {
    let text = slice_text(document, lines.clone());
    fences.grid_tables(
        document.piece_tree(),
        SliceLines {
            text: &text,
            first_line: lines.start,
        },
    )
}

/// First lines of the grid tables of the whole document.
fn grids(text: &str) -> Vec<usize> {
    let mut document = TextDocument::new(text.to_owned());
    let mut fences = started(&mut document);
    let lines = 0..line_count(&document);
    lookup(&mut fences, &document, lines)
        .iter()
        .map(|table| table.first_line())
        .collect()
}

/// Rows of a table with the most columns and cells there may be.
const FULL_ROWS: usize = MAX_TABLE_CELLS / MAX_TABLE_COLUMNS;

fn table_with(rows: usize, columns: usize, cell: &str) -> String {
    let row = |text: &str| format!("|{}\n", format!("{text}|").repeat(columns));
    let mut table = row(cell);
    table.push_str(&row("---"));
    for _ in 2..rows {
        table.push_str(&row(cell));
    }
    table
}

#[test]
fn a_whole_block_of_strict_rows_is_a_grid() {
    let _metrics = metrics_guard();
    let text = format!("intro\n\n{TABLE}\nafter\n");
    let mut document = TextDocument::new(text);
    let mut fences = started(&mut document);
    let tables = lookup(&mut fences, &document, 0..line_count(&document));
    assert_eq!(tables.len(), 1);
    let table = &tables[0];
    assert_eq!(table.lines(), 2..6);
    assert_eq!(table.columns(), 2);
    let cells: Vec<_> = (0..2)
        .map(|column| table.rows()[3].cell_text(column).unwrap())
        .collect();
    assert_eq!(
        cells,
        [" beta \\| gamma ", " 22 "],
        "escaped pipes stay in a cell"
    );
    assert_eq!(table.rows()[2].cell_at_char(0), None, "the opening pipe");
    assert_eq!(table.rows()[2].cell_at_char(1), Some(0));
    assert_eq!(table.rows()[2].cell_at_char(8), Some(0), "the cell's end");
    assert_eq!(table.rows()[2].cell_at_char(9), Some(1));
    // At the start and end of the document, with and without a final break.
    for text in [TABLE.to_owned(), TABLE.trim_end().to_owned()] {
        assert_eq!(grids(&text), [0], "{text:?}");
    }
    // CRLF and non-ASCII.
    let crlf = format!("x\r\n\r\n{}\r\ny\r\n", TABLE.replace('\n', "\r\n"));
    assert_eq!(grids(&crlf), [2]);
    assert_eq!(grids("| é | 東京 |\n|:-:|---|\n| 🙂 | x |\n"), [0]);
    assert_eq!(grids("| a |\n|---|\n"), [0], "a header and delimiter only");
}

#[test]
fn anything_not_proven_stays_plain_source() {
    let _metrics = metrics_guard();
    let cases = [
        (
            "ragged rows",
            "| a | b |\n|---|---|\n| 1 | 2 | 3 |\n".to_owned(),
        ),
        ("no outer pipes", "a | b\n---|---\n1 | 2\n".to_owned()),
        (
            "one row without",
            "| a | b |\n|---|---|\n| 1 | 2\n".to_owned(),
        ),
        ("leading blank", "| a |\n|---|\n  | 1 |\n".to_owned()),
        ("trailing blank", "| a |\n|---|\n| 1 | \n".to_owned()),
        ("no delimiter", "| a |\n| b |\n| c |\n".to_owned()),
        ("text below", format!("{TABLE}more text\n")),
        (
            "a paragraph's second delimiter row",
            format!("a\n|---|---|\n{TABLE}"),
        ),
        ("a table in a table", format!("a | b\n---|---\n{TABLE}")),
        ("a list item's paragraph", format!("- item\n{TABLE}")),
        ("a quote's paragraph", format!("> quote\n{TABLE}")),
        ("an HTML block", format!("<div>\n{TABLE}")),
        ("escaped closing pipe", "| a |\n|---|\n| 1 \\|\n".to_owned()),
        (
            "rows over the cap",
            table_with(MAX_TABLE_ROWS + 1, 2, " x "),
        ),
        (
            "columns over the cap",
            table_with(3, MAX_TABLE_COLUMNS + 1, " x "),
        ),
        (
            "cells over the cap",
            table_with(FULL_ROWS + 1, MAX_TABLE_COLUMNS, "x"),
        ),
        (
            "bytes over the cap",
            table_with(1_100, 1, &"x".repeat(8_000)),
        ),
        ("a row over the cap", table_with(3, 1, &"x".repeat(8_191))),
    ];
    for (name, text) in cases {
        assert!(grids(&text).is_empty(), "{name}: {:?}", text.get(..200));
    }
    // Each cap admits a table exactly at it.
    for text in [
        table_with(MAX_TABLE_ROWS, 2, " x "),
        table_with(3, MAX_TABLE_COLUMNS, " x "),
        table_with(FULL_ROWS, MAX_TABLE_COLUMNS, "x"),
        table_with(1_000, 1, &"x".repeat(8_190)),
    ] {
        assert!(text.len() <= MAX_TABLE_BYTES);
        assert_eq!(grids(&text), [0]);
    }
}

/// A table needs no blank line above it, and ends where another block does.
#[test]
fn a_table_starts_in_a_paragraph_and_ends_at_the_next_block() {
    let _metrics = metrics_guard();
    for (above, first) in [
        ("intro\n", 1),
        ("two\nlines\n", 2),
        ("# heading\n", 1),
        ("a | b\n", 1),
        ("| note |\n", 1),
        ("title\n===\n", 2),
        ("---\n", 1),
        ("```\ncode\n```\n", 3),
        ("- item\n\ntext\n", 3),
        ("text\n2. no list\n", 2),
    ] {
        let below = ["", "\n", "\ntext\n", "# heading\n", "> quote\n", "- item\n"];
        let below = below
            .into_iter()
            .chain(["2. item\n", "```\ncode\n", "***\n", "<p>\n"]);
        for below in below.chain(["    code\n"]) {
            let text = format!("{above}{TABLE}{below}");
            assert_eq!(grids(&text), [first], "{text:?}");
        }
    }
    // A table directly after another's end.
    assert_eq!(
        grids(&format!("{TABLE}# h\n{TABLE}text\n\n{TABLE}")),
        [0, 11]
    );
}

/// The paragraph above a table is read back so far and no further, and a
/// line too long to tell what it is leaves the table plain source.
#[test]
fn the_paragraph_above_a_table_is_bounded() {
    let _metrics = metrics_guard();
    for (lines, grid) in [(100, true), (101, false)] {
        let text = format!("\n{}{TABLE}", "text\n".repeat(lines));
        let first = lines + 1;
        for slice in [0..first + 5, first..first + 1, first + 3..first + 4] {
            let expected = if grid { vec![first] } else { Vec::new() };
            assert_eq!(
                grids_in(&text, slice.clone()),
                expected,
                "{lines}, {slice:?}"
            );
        }
    }
    for (above, grid) in [("word ", true), (" ", false), ("-", false)] {
        let text = format!("{}\n{TABLE}", above.repeat(20_000));
        for slice in [0..5, 1..2, 3..4] {
            let found = !grids_in(&text, slice.clone()).is_empty();
            assert_eq!(found, grid, "20,000 times {above:?}, {slice:?}");
        }
    }
}

/// Edits of the lines around a table re-check those lines alone: the table
/// is not read again.
#[test]
fn typing_next_to_a_table_does_not_read_it() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let text = format!(
        "one\ntwo\n| h | v |\n|---|---|\n{}# end\n",
        numbered_rows(40)
    );
    let mut document = TextDocument::new(text);
    let mut fences = started(&mut document);
    let count = line_count(&document);
    assert_eq!(lookup(&mut fences, &document, 0..count).len(), 1);
    // (line, typed, a grid afterwards)
    for (line, typed, grid) in [
        (1, "x", true),
        (0, "y\n", true),
        (0, "\n", true),
        (46, "#", true),
        (46, "\n", true),
        (2, "a | b\n", true),
        (1, "|\n", true),
    ] {
        let at = document.piece_tree().line_lookup(line).0;
        document.insert_direct(at, typed);
        fences.catch_up(&mut document);
        if fences.index().needs_scan() {
            scan(fences.index_mut(), &document, 1 << 20);
        }
        let before = capacity_metrics_snapshot();
        let count = line_count(&document);
        let tables = lookup(&mut fences, &document, 0..count);
        let after = capacity_metrics_snapshot();
        assert_eq!(tables.len(), usize::from(grid), "{typed:?} at {line}");
        assert_eq!(tables, tables_of(&mut document.clone()));
        assert!(
            after.markdown_parse_count == before.markdown_parse_count,
            "{typed:?} at {line} parsed rows"
        );
    }
    // Text right below the table is a row of it; a block's start is not.
    let end = line_count(&document) - 3;
    for (line, typed, grid) in [
        (end, "text\n", false),
        (end, "# ", true),
        (2, "|---|\n", false),
    ] {
        let at = document.piece_tree().line_lookup(line).0;
        document.insert_direct(at, typed);
        fences.catch_up(&mut document);
        scan(fences.index_mut(), &document, 1 << 20);
        let count = line_count(&document);
        let tables = lookup(&mut fences, &document, 0..count);
        assert_eq!(tables.len(), usize::from(grid), "{typed:?}");
        assert_eq!(tables, tables_of(&mut document.clone()));
    }
}

#[test]
fn a_table_inside_a_fence_opened_thousands_of_lines_earlier_is_not_a_grid() {
    let _metrics = metrics_guard();
    let mut text = String::from("```\n");
    for line in 0..5_000 {
        let _ = writeln!(text, "code {line}");
    }
    let _ = write!(text, "\n{TABLE}\n```\n\n{TABLE}");
    let mut stored = store_document(&text);
    for document in [&mut TextDocument::new(text.clone()), &mut stored.document] {
        let mut fences = started(document);
        let count = line_count(document);
        let tables = lookup(&mut fences, document, count - 30..count);
        assert_eq!(tables.len(), 1, "only the table after the fence");
        assert_eq!(tables[0].first_line(), count - 5);
    }
}

#[test]
fn unknown_fence_states_and_failed_reads_leave_plain_source() {
    let _metrics = metrics_guard();
    // An index that has not scanned: every line unknown.
    let mut document = TextDocument::new(TABLE.to_owned());
    let mut fences = DocumentFences::start(&mut document);
    assert!(lookup(&mut fences, &document, 0..line_count(&document)).is_empty());
    scan(fences.index_mut(), &document, 1 << 20);
    assert_eq!(
        lookup(&mut fences, &document, 0..line_count(&document)).len(),
        1
    );

    // A store-bound table read beyond the slice, with reads failing.
    let text = format!("{}\n{TABLE}\nend\n", "line\n".repeat(50));
    let mut stored = store_document(&text);
    let mut fences = started(&mut stored.document);
    let slice = slice_text(&stored.document, 53..56);
    let mut control = started(&mut stored.document);
    assert_eq!(
        lookup(&mut control, &stored.document, 53..56).len(),
        1,
        "readable, the slice shows a grid"
    );
    stored.document.piece_tree().inject_read_failure_for_test();
    let tables = fences.grid_tables(
        stored.document.piece_tree(),
        SliceLines {
            text: &slice,
            first_line: 53,
        },
    );
    assert!(tables.is_empty());
}

#[test]
fn blocks_crossing_the_slice_are_read_beyond_it_once() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let body = numbered_rows(60);
    let text = format!(
        "{}\n| h | v |\n|---|---|\n{body}\n{}",
        "prose\n".repeat(200),
        "tail\n".repeat(200)
    );
    let mut stored = store_document(&text);
    let document = &mut stored.document;
    let mut fences = started(document);
    let first_line = 201;
    // A slice in the middle of the table.
    let before = capacity_metrics_snapshot();
    let tables = lookup(&mut fences, document, first_line + 20..first_line + 40);
    let after = capacity_metrics_snapshot();
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].lines(), first_line..first_line + 62);
    let reads = after.markdown_read_beyond_slice_count - before.markdown_read_beyond_slice_count;
    assert_eq!(reads, 2, "one range read above and one below");
    // Cached: the same and nearby slices read nothing more.
    let before = capacity_metrics_snapshot();
    for start in [first_line + 20, first_line + 10, first_line + 30] {
        assert_eq!(lookup(&mut fences, document, start..start + 20).len(), 1);
    }
    let after = capacity_metrics_snapshot();
    assert_eq!(
        after.markdown_read_beyond_slice_count,
        before.markdown_read_beyond_slice_count
    );
    assert_eq!(
        after.markdown_table_locator_call_count - before.markdown_table_locator_call_count,
        3
    );
}

#[test]
fn negative_results_are_cached_too() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    // A pipe block far over the row cap: plain source, read once.
    let body = "| r | x |\n".repeat(MAX_TABLE_ROWS + 300);
    let text = format!("| h | v |\n|---|---|\n{body}\n");
    let mut document = TextDocument::new(text);
    let mut fences = started(&mut document);
    assert!(lookup(&mut fences, &document, 200..230).is_empty());
    let before = capacity_metrics_snapshot();
    assert!(lookup(&mut fences, &document, 200..230).is_empty());
    assert!(lookup(&mut fences, &document, 210..220).is_empty());
    let after = capacity_metrics_snapshot();
    assert_eq!(
        after.markdown_read_beyond_slice_count,
        before.markdown_read_beyond_slice_count
    );
    assert_eq!(after.markdown_parse_count, before.markdown_parse_count);
}

#[test]
fn typing_in_a_cell_updates_that_row_without_reading_the_table() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let body = numbered_rows(40);
    let text = format!(
        "{}\n| h | v |\n|---|---|\n{body}\nend\n",
        "prose\n".repeat(100)
    );
    let mut stored = store_document(&text);
    let document = &mut stored.document;
    let mut fences = started(document);
    let slice = 110..130;
    assert_eq!(lookup(&mut fences, document, slice.clone()).len(), 1);
    let at = document.piece_tree().line_lookup(120).0 + 3;
    for (step, typed) in ["a", "b", "c"].into_iter().enumerate() {
        document.insert_direct(at + step, typed);
        fences.catch_up(document);
        let before = capacity_metrics_snapshot();
        let tables = lookup(&mut fences, document, slice.clone());
        let after = capacity_metrics_snapshot();
        assert_eq!(tables.len(), 1);
        assert_eq!(
            after.markdown_read_beyond_slice_count, before.markdown_read_beyond_slice_count,
            "the edited row is in the slice: nothing is read beyond it"
        );
        assert_eq!(after.markdown_parse_count - before.markdown_parse_count, 1);
        assert!(tables[0].rows()[19].text().starts_with("| ra"));
    }
    assert_eq!(
        tables_of(&mut document.clone()),
        lookup(&mut fences, document, 0..line_count(document))
    );
    // An edit that breaks the row: the table is plain source.
    document.insert_direct(at, "|");
    fences.catch_up(document);
    assert!(lookup(&mut fences, document, slice).is_empty());
}

/// A fresh locator's grid tables of the whole document.
fn tables_of(document: &mut TextDocument) -> Vec<Arc<GridTable>> {
    let mut fences = started(document);
    let lines = 0..line_count(document);
    lookup(&mut fences, document, lines)
}

const PIECES: &[&str] = &[
    "x",
    "|",
    "\n",
    "| a |",
    "|---|",
    "\n\n",
    " ",
    "\\",
    "```\n",
    "| 1 | 2 |\n",
    "\n\n| h | i |\n|---|---|\n| 1 | 2 |\n\n",
    "text\n",
    "\n# heading\n",
    "\n2. item\n",
    "\n| h | i |\n|---|---|\n",
];

/// After every edit of a scripted random sequence, lookups through the
/// incrementally updated locator give what a fresh locator gives.
#[test]
fn incremental_updates_equal_locating_from_scratch() {
    let _metrics = metrics_guard();
    let block = format!("prose line\n\n{TABLE}\n| a | b |\n|---|---|\n| 1 | 2 |\n\n");
    let text = block.repeat(12);
    let mut random = Lcg(7);
    let mut stored = store_document(&text);
    for document in [&mut TextDocument::new(text.clone()), &mut stored.document] {
        let mut fences = started(document);
        let mut steps_with_tables = 0;
        for step in 0..300 {
            random_edit(document, &mut random);
            fences.catch_up(document);
            if fences.index().needs_scan() {
                scan(fences.index_mut(), document, 4096);
            }
            let count = line_count(document);
            let start = random.below(count);
            let end = (start + 1 + random.below(30)).min(count);
            let expected = tables_of(&mut document.clone());
            let in_slice: Vec<_> = expected
                .iter()
                .filter(|table| table.first_line() < end && start < table.lines().end)
                .cloned()
                .collect();
            let actual = lookup(&mut fences, document, start..end);
            assert_eq!(actual, in_slice, "step {step}, lines {start}..{end}");
            if step % 4 == 0 {
                let actual = lookup(&mut fences, document, 0..count);
                assert_eq!(actual, expected, "step {step}, whole document");
            }
            steps_with_tables += usize::from(!expected.is_empty());
        }
        assert!(steps_with_tables > 200, "{steps_with_tables}");
    }
}

fn random_edit(document: &mut TextDocument, random: &mut Lcg) {
    let len = document.piece_tree().len_chars();
    let at = random.below(len + 1);
    match random.below(4) {
        0 if len > 0 => {
            let end = (at + 1 + random.below(12)).min(len);
            document.delete_char_range_direct(at.min(end)..end);
        }
        1 => {
            let end = (at + random.below(6)).min(len);
            let piece = PIECES[random.below(PIECES.len())].to_owned();
            document
                .replace_char_ranges_with_undo(
                    &[(at..end, piece)],
                    CursorRange::default(),
                    CursorRange::default(),
                )
                .unwrap();
        }
        _ => document.insert_direct(at, PIECES[random.below(PIECES.len())]),
    }
}

/// `count` body rows `| r0 | x |`, `| r1 | x |`, ...
fn numbered_rows(count: usize) -> String {
    (0..count).fold(String::new(), |mut rows, row| {
        let _ = writeln!(rows, "| r{row} | x |");
        rows
    })
}

/// A slice cut with a stale line count (it starts or runs past the last
/// line, its text clamped to the document's end) finds nothing and leaves
/// the cached tables alone, and a line past the end is in no table.
#[test]
fn a_slice_past_the_last_line_changes_nothing() {
    let _metrics = metrics_guard();
    let text = format!("intro\n\n{}", TABLE.trim_end());
    let mut document = TextDocument::new(text);
    let mut fences = started(&mut document);
    let lines = 0..line_count(&document);
    assert_eq!(lookup(&mut fences, &document, lines.clone()).len(), 1);
    let last_row = TABLE.trim_end().lines().last().unwrap();
    for (first_line, slice) in [(8, last_row.to_owned()), (4, slice_text(&document, 4..6))] {
        let tables = fences.grid_tables(
            document.piece_tree(),
            SliceLines {
                text: &format!("{slice}\n{last_row}"),
                first_line,
            },
        );
        assert!(tables.is_empty(), "slice at {first_line}");
    }
    let tree = document.piece_tree();
    assert_eq!(fences.table_at_line(tree, 9), None);
    assert_eq!(
        fences.table_at_line(tree, 5).map(|table| table.lines()),
        Some(2..6)
    );
    assert_eq!(lookup(&mut fences, &document, lines).len(), 1);
}

/// `intro`, a blank line and a table of exactly `bytes` bytes with line
/// ending `nl`, ending the document; its last row ends with `nl` when
/// `terminated`. Body rows are at most 1,000 bytes, so an edit in one is
/// classified for the fence index without a rescan.
fn table_at_the_end(bytes: usize, nl: &str, terminated: bool) -> String {
    const ROW: usize = 1000;
    let ending = if terminated { nl } else { "" };
    let mut table = format!("| A | B |{nl}|---|---|");
    // Each body row: the line break before it, "| ", filler, " | y |".
    let mut remaining = bytes - table.len() - ending.len();
    while remaining > 0 {
        let row = if remaining > ROW + 20 { ROW } else { remaining };
        let filler = "x".repeat(row - nl.len() - 8);
        let _ = write!(table, "{nl}| {filler} | y |");
        remaining -= row;
    }
    table.push_str(ending);
    assert_eq!(table.len(), bytes);
    format!("intro{nl}{nl}{table}")
}

/// The document line of the table's last row.
fn last_row(document: &TextDocument, terminated: bool) -> usize {
    line_count(document) - 1 - usize::from(terminated)
}

/// The byte cap counts the line breaks a table has: none after a last row
/// that ends the document unterminated. Exactly at the cap is a grid, one
/// byte over is not, for LF, CRLF and an unterminated last row, whether the
/// table is in the slice or read beyond it.
#[test]
fn the_byte_cap_counts_only_the_line_breaks_that_are_there() {
    let _metrics = metrics_guard();
    for nl in ["\n", "\r\n"] {
        for terminated in [true, false] {
            for (bytes, grid) in [(MAX_TABLE_BYTES, true), (MAX_TABLE_BYTES + 1, false)] {
                let text = table_at_the_end(bytes, nl, terminated);
                let mut document = TextDocument::new(text);
                let context = format!("{bytes} bytes, {nl:?}, terminated {terminated}");
                let last = last_row(&document, terminated);
                let mut fences = started(&mut document);
                let slices = [2..3, 0..line_count(&document), last..last + 1];
                // The rows are the same ones wherever the lookup starts.
                for slice in slices.into_iter().take(if grid { 3 } else { 1 }) {
                    fences.forget_tables();
                    let tables = lookup(&mut fences, &document, slice.clone());
                    assert_eq!(tables.len(), usize::from(grid), "{context}, {slice:?}");
                    if let Some(table) = tables.first() {
                        assert_eq!(table.bytes(), bytes, "{context}");
                    }
                }
            }
        }
    }
}

/// Typing in the last row of a table one byte under the cap updates that
/// row alone: at the cap it is still a grid, one byte over it is not.
#[test]
fn typing_up_to_the_byte_cap_in_the_last_row() {
    let _metrics = metrics_guard();
    for nl in ["\n", "\r\n"] {
        for terminated in [true, false] {
            let text = table_at_the_end(MAX_TABLE_BYTES - 1, nl, terminated);
            let mut document = TextDocument::new(text);
            let mut fences = started(&mut document);
            let lines = 0..line_count(&document);
            assert_eq!(lookup(&mut fences, &document, lines.clone()).len(), 1);
            let row = last_row(&document, terminated);
            let at = document.piece_tree().line_lookup(row).0 + 3;
            for (typed, grid) in [(1, true), (2, false)] {
                document.insert_direct(at, "x");
                fences.catch_up(&mut document);
                assert!(!fences.index().needs_scan(), "classified without a rescan");
                let tables = lookup(&mut fences, &document, lines.clone());
                let context = format!("{nl:?}, terminated {terminated}, {typed} typed");
                assert_eq!(tables.len(), usize::from(grid), "{context}");
                if let Some(table) = tables.first() {
                    assert_eq!(table.bytes(), MAX_TABLE_BYTES, "{context}");
                }
            }
        }
    }
}

/// Read beyond the slice by `lookup`, which must find no grid.
fn bytes_read(
    fences: &mut DocumentFences,
    lookup: impl FnOnce(&mut DocumentFences) -> bool,
) -> u64 {
    let before = capacity_metrics_snapshot();
    assert!(!lookup(fences), "an oversized row is no grid row");
    let after = capacity_metrics_snapshot();
    after.markdown_read_beyond_slice_bytes - before.markdown_read_beyond_slice_bytes
}

/// A row that edits made longer than a whole table may be: a lookup that
/// reaches it never reads more of it than a window holds, whether it is a
/// dirty row outside the slice (single-line edits grew it to 32 KB) or the
/// caret's line (160 KiB, not cached): that one is rejected from its
/// length, without reading any of it.
#[test]
fn an_oversized_row_is_rejected_without_reading_it() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let text = format!("intro\n\n{TABLE}\nafter\n");
    for store_bound in [false, true] {
        let mut stored = store_bound.then(|| store_document(&text));
        let mut owned = TextDocument::new(text.clone());
        let document = stored
            .as_mut()
            .map_or(&mut owned, |stored| &mut stored.document);
        let mut fences = started(document);
        assert_eq!(
            lookup(&mut fences, document, 0..line_count(document)).len(),
            1
        );
        let row_start = document.piece_tree().line_lookup(4).0;
        // Each insertion lands mid-row, inside the edit log's line probes, so
        // the row stays cached and is marked dirty.
        for _ in 0..16 {
            let row_chars = document.piece_tree().line_info(4).char_len;
            document.insert_direct(row_start + row_chars / 2, &"🦀".repeat(500));
            fences.catch_up(document);
        }
        assert!(document.piece_tree().line_info(4).char_len > 8_000);
        let header = slice_text(document, 2..3);
        let tree = document.piece_tree();
        let slice = SliceLines {
            text: &header,
            first_line: 2,
        };
        let bytes = bytes_read(&mut fences, |fences| {
            !fences.grid_tables(tree, slice).is_empty()
        });
        assert!(
            bytes <= 5 * 8 * 1024,
            "the dirty row was read: {bytes} bytes"
        );
        document.insert_direct(row_start + 2, &"x".repeat(160 * 1024));
        fences.catch_up(document);
        let tree = document.piece_tree();
        let bytes = bytes_read(&mut fences, |fences| {
            fences.table_at_line(tree, 4).is_some()
        });
        assert_eq!(bytes, 0, "the caret's line was read");
    }
}

/// First lines of the grids a fresh locator finds in `lines` of `text`.
fn grids_in(text: &str, lines: Range<usize>) -> Vec<usize> {
    let mut document = TextDocument::new(text.to_owned());
    let mut fences = started(&mut document);
    lookup(&mut fences, &document, lines)
        .iter()
        .map(|table| table.first_line())
        .collect()
}

/// Reproduced case: a lookup whose slice ended at a table could not see the
/// end of the very long blank line below it, cached "no grid", and a later
/// lookup of the whole document found none either, though a fresh one did.
/// So many bytes of a line decide what it is, however it is read, so every
/// lookup gives one answer.
#[test]
fn a_tables_status_does_not_depend_on_the_slice_that_first_saw_it() {
    let _metrics = metrics_guard();
    let text = format!("|a|\n|-|\n{}\n# after", " ".repeat(8300));
    let mut document = TextDocument::new(text.clone());
    let mut fences = started(&mut document);
    let narrow = lookup(&mut fences, &document, 0..2).len();
    let whole = lookup(&mut fences, &document, 0..line_count(&document)).len();
    assert_eq!((narrow, whole), (0, 0));
    assert_eq!(
        grids_in(&text, 0..4),
        Vec::<usize>::new(),
        "a fresh whole lookup"
    );
    let short = format!("|a|\n|-|\n{}\n# after", " ".repeat(8));
    let mut document = TextDocument::new(short);
    let mut fences = started(&mut document);
    let narrow = lookup(&mut fences, &document, 0..2).len();
    let whole = lookup(&mut fences, &document, 0..line_count(&document)).len();
    assert_eq!((narrow, whole), (1, 1));
}

/// The blank line around a grid may hold 256 bytes (its `\r` included), above
/// or below, whether the lookup's slice holds it or reads it.
#[test]
fn a_grid_s_blank_lines_hold_at_most_256_bytes() {
    let _metrics = metrics_guard();
    for (spaces, nl, grid) in [(256, "\n", true), (257, "\n", false), (255, "\r\n", true)] {
        let blank = " ".repeat(spaces);
        let below = format!("|a|{nl}|-|{nl}{blank}{nl}after");
        let above = format!("before{nl}{blank}{nl}|a|{nl}|-|");
        for (text, first, read, side) in [(&below, 0, 0..2, "below"), (&above, 2, 2..4, "above")] {
            let expected = if grid { vec![first] } else { Vec::new() };
            for (lines, how) in [(0..4, "in the slice"), (read, "read")] {
                assert_eq!(grids_in(text, lines), expected, "{spaces} {side}, {how}");
            }
        }
    }
}
