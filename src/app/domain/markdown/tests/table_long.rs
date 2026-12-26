//! Tables and pipe runs of hundreds of rows: an edit in one keeps what is
//! known of the rest, and the answers stay those of a fresh lookup.
use super::support::{metrics_guard, scan, started, store_document};
use crate::app::app_state::test_support::Lcg;
use crate::app::capacity_metrics::capacity_metrics_snapshot;
use crate::app::domain::TextDocument;
use crate::app::domain::markdown::{
    DocumentFences, GridTable, MAX_TABLE_BYTES, PointedLines, SliceLines,
};
use std::fmt::Write as _;
use std::ops::Range;
use std::sync::Arc;

fn line_count(document: &TextDocument) -> usize {
    document.piece_tree().metrics().newlines + 1
}

fn lookup(
    fences: &mut DocumentFences,
    document: &TextDocument,
    lines: Range<usize>,
) -> Vec<Arc<GridTable>> {
    let tree = document.piece_tree();
    let start = tree.line_info(lines.start).start_char;
    let last = tree.line_info(lines.end - 1);
    let text = tree.extract_range(start..last.start_char + last.char_len);
    let slice = SliceLines {
        text: &text,
        first_line: lines.start,
    };
    fences.grid_tables(tree, slice)
}

/// A table of `rows` rows; row `ragged` has a cell too many.
fn table(rows: usize, ragged: Option<usize>) -> String {
    let mut text = String::new();
    for row in 0..rows {
        let extra = if ragged == Some(row) { " x |" } else { "" };
        let _ = match row {
            1 => writeln!(text, "|---|---|"),
            _ => writeln!(text, "| r{row} | é |{extra}"),
        };
    }
    text
}

/// A document of tables and pipe runs, some with a flaw, some too long.
fn long_document() -> TextDocument {
    let mut text = String::from("intro\n\n");
    for (rows, ragged) in [
        (90, None),
        (400, Some(333)),
        (700, None),
        (60, Some(0)),
        (250, None),
        (250, None),
        (250, None),
        (250, None),
    ] {
        text.push_str(&table(rows, ragged));
        text.push_str("\nbetween\n\n");
    }
    // No delimiter row: a paragraph.
    text.push_str(&"| p | q |\n".repeat(500));
    text.push_str("\nend");
    TextDocument::new(text)
}

const INSERTED: &[&str] = &[
    "x",
    "x",
    "|",
    "\\",
    "\n",
    "\n\n",
    "\n| 1 | 2 |",
    "| 1 | 2 |\n",
    "\n| 1 | 2 |\n| 3 | 4 |",
    "\n|---|---|",
    "# ",
    "\n|\n",
];

/// One random edit near line `line`: typing, new rows, whole rows deleted,
/// several of them replaced.
fn random_edit(document: &mut TextDocument, line: usize, random: &mut Lcg) {
    let info = document.piece_tree().line_info(line);
    let end = info.start_char + info.char_len;
    match random.below(8) {
        0 => {
            let to = document.piece_tree().len_chars().min(end + 1);
            document.delete_char_range_direct(info.start_char..to);
        }
        1 => {
            let to = document.piece_tree().len_chars().min(end + 25);
            document.delete_char_range_direct(info.start_char..to);
            document.insert_direct(info.start_char, "| n | m |\n");
        }
        2 | 3 => document.insert_direct(end, "\n| n | m |"),
        4 => document.insert_direct(info.start_char, INSERTED[random.below(INSERTED.len())]),
        _ => {
            let at = info.start_char + random.below(info.char_len + 1);
            document.insert_direct(at, INSERTED[random.below(INSERTED.len())]);
        }
    }
}

#[test]
fn edits_in_long_tables_give_the_tables_of_a_fresh_lookup() {
    let _metrics = metrics_guard();
    let mut found = 0;
    for seed in 0..36 {
        let mut random = Lcg(seed + 1);
        let mut document = long_document();
        let mut fences = started(&mut document);
        let mut near = random.below(line_count(&document));
        for step in 0..20 {
            if random.below(6) == 0 {
                near = random.below(line_count(&document));
            }
            for _ in 0..=random.below(3) {
                let line = (near + random.below(30)).min(line_count(&document) - 1);
                random_edit(&mut document, line, &mut random);
            }
            let start = near + random.below(80);
            let tables = tables_of_a_fresh_lookup(&mut document, &mut fences, start);
            found += tables.unwrap_or_else(|error| panic!("seed {seed}, step {step}: {error}"));
        }
    }
    assert!(found > 100, "{found} tables compared");
}

/// Looks 40 lines from line `start` up, with `fences` and afresh. How many
/// tables both find, or how they differ.
fn tables_of_a_fresh_lookup(
    document: &mut TextDocument,
    fences: &mut DocumentFences,
    start: usize,
) -> Result<usize, String> {
    fences.catch_up(document);
    if fences.index().needs_scan() {
        scan(fences.index_mut(), document, 1 << 20);
    }
    let count = line_count(document);
    let start = start.min(count - 1);
    let slice = start..(start + 40).min(count);
    let actual = lookup(fences, document, slice.clone());
    let mut fresh = started(&mut TextDocument::new(document.extract_text()));
    let expected = lookup(&mut fresh, document, slice.clone());
    if actual == expected {
        Ok(expected.len())
    } else {
        Err(format!("lines {slice:?}: {actual:?}, not {expected:?}"))
    }
}

/// What `look` reads beyond the slices it is given.
fn bytes_read(look: impl FnOnce()) -> u64 {
    let before = capacity_metrics_snapshot().markdown_read_beyond_slice_bytes;
    look();
    capacity_metrics_snapshot().markdown_read_beyond_slice_bytes - before
}

/// Typing in a long run that is no grid, whatever makes it none, and
/// scrolling in it, reads no more than a few windows around the caret.
#[test]
fn typing_in_a_long_run_that_is_no_grid_reads_only_around_the_caret() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let paragraph = "| p | q |\n".repeat(1_500);
    let misfit = format!("| p |\n|---|---|\n{paragraph}");
    for text in [
        table(1_500, Some(20)),
        table(1_500, Some(1_400)),
        paragraph,
        misfit,
    ] {
        let mut document = TextDocument::new(format!("intro\n\n{text}\nend"));
        let mut fences = started(&mut document);
        assert!(lookup(&mut fences, &document, 700..760).is_empty());
        let read = bytes_read(|| {
            for start in 680..720 {
                assert!(lookup(&mut fences, &document, start..start + 60).is_empty());
            }
        });
        assert_eq!(read, 0, "scrolling");
        for typed in ["x", "y", "\n| new | row |"] {
            let info = document.piece_tree().line_info(730);
            document.insert_direct(
                info.start_char + info.char_len - usize::from(typed.len() == 1),
                typed,
            );
            let read = bytes_read(|| {
                fences.catch_up(&mut document);
                assert!(lookup(&mut fences, &document, 700..760).is_empty());
            });
            assert!(read < 1024, "{typed:?} read {read} bytes");
        }
    }
}

/// A table with more text than a grid may have is read again only once that
/// may have changed: not for a key, nor for each step scrolled up in it.
#[test]
fn a_table_over_the_byte_cap_is_not_read_for_every_key() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let mut text = String::from("intro\n\n| a |\n|---|\n");
    for row in 0..3_000 {
        let _ = writeln!(text, "| {row} {} |", "x".repeat(3_000));
    }
    text.push_str("\nend");
    let mut document = TextDocument::new(text);
    let mut fences = started(&mut document);
    assert!(lookup(&mut fences, &document, 700..740).is_empty());
    for line in [720, 720, 721, 722, 722] {
        let info = document.piece_tree().line_info(line);
        document.insert_direct(info.start_char + 3, "y");
        let read = bytes_read(|| {
            fences.catch_up(&mut document);
            assert!(lookup(&mut fences, &document, 700..740).is_empty());
        });
        assert!(read < 64 * 1024, "line {line}: read {read} bytes");
    }
    // The lines too far below its header to be part of a grid.
    assert!(lookup(&mut fences, &document, 2_980..2_990).is_empty());
    let read = bytes_read(|| {
        for start in (2_950..2_980).rev() {
            assert!(lookup(&mut fences, &document, start..start + 10).is_empty());
        }
    });
    assert!(read < 1024, "scrolling up read {read} bytes");
    // Under the cap it is a grid at once.
    for rows in 0..5 {
        let tree = document.piece_tree();
        let lines = 1_000..1_060;
        let range = tree.line_info(lines.start).start_char..tree.line_info(lines.end).start_char;
        document.delete_char_range_direct(range);
        fences.catch_up(&mut document);
        if fences.index().needs_scan() {
            scan(fences.index_mut(), &document, 1 << 20);
        }
        let mut fresh = started(&mut TextDocument::new(document.extract_text()));
        let slice = 700..740;
        let grids = lookup(&mut fences, &document, slice.clone()).len();
        assert_eq!(grids, lookup(&mut fresh, &document, slice).len(), "{rows}");
    }
    assert_eq!(lookup(&mut fences, &document, 700..740).len(), 1);
}

/// The row that keeps a long table from being a grid can be typed in without
/// reading the others, until it fits them.
#[test]
fn mending_the_one_ragged_row_of_a_long_table() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let text = format!("intro\n\n{}\nend", table(1_500, None));
    let mut document = TextDocument::new(text);
    let mut fences = started(&mut document);
    let line = 1_002;
    let info = document.piece_tree().line_info(line);
    let end = info.start_char + info.char_len;
    document.delete_char_range_direct(end - 1..end);
    fences.catch_up(&mut document);
    let slice = 980..1_020;
    assert!(lookup(&mut fences, &document, slice.clone()).is_empty());
    for typed in ["x", " ", "y"] {
        document.insert_direct(end - 1, typed);
        let read = bytes_read(|| {
            fences.catch_up(&mut document);
            assert!(lookup(&mut fences, &document, slice.clone()).is_empty());
        });
        assert!(read < 1024, "{typed:?} read {read} bytes");
    }
    document.insert_direct(end + 2, "|");
    fences.catch_up(&mut document);
    let grids = lookup(&mut fences, &document, slice);
    assert_eq!(grids.len(), 1);
    assert_eq!(grids[0].lines(), 2..1_502);
}

/// Neither finding a table nor the open menu reads or builds more than a
/// table may hold, however many lines with pipes there are.
#[test]
fn no_more_is_read_than_a_table_may_hold() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    // Above the lines, above those again (once), and below them.
    let most = 3 * u64::try_from(MAX_TABLE_BYTES + (1 << 20)).unwrap();
    for (line, count) in [
        (format!("| {} |\n", "x".repeat(4_000)), 8_000),
        ("| a | b |\n".to_owned(), 300_000),
    ] {
        let mut document = TextDocument::new(line.repeat(count));
        let mut fences = started(&mut document);
        for at in [250, count / 2] {
            let read = bytes_read(|| {
                assert!(lookup(&mut fences, &document, at..at + 40).is_empty());
            });
            assert!(read <= most, "a lookup at {at} read {read} bytes");
        }
        for pointed in [
            PointedLines::Caret(count / 2),
            PointedLines::Selected(0..count),
        ] {
            let mut answer = None;
            let read = bytes_read(|| {
                answer = fences.can_make_table(document.piece_tree(), 1, pointed.clone());
            });
            assert_eq!(answer, Some(false), "{pointed:?}");
            assert!(read <= most, "{pointed:?} read {read} bytes");
        }
    }
}

/// An edited row and the lines around a table are not waited for either, and
/// trying again does not keep more and more text in memory.
#[test]
fn an_edited_row_the_disk_has_not_delivered_is_read_later() {
    let _metrics = metrics_guard();
    let stored = store_document(&format!("intro\n\n{}\nend", table(20_000, None)));
    let mut document = stored.document;
    let mut fences = started(&mut document);
    let slice = 10_000..10_040;
    let text = "| r9998 | é |\n| r9999 | é |";
    let seen = SliceLines {
        text,
        first_line: 10_000,
    };
    assert_eq!(lookup(&mut fences, &document, slice).len(), 1);
    let at = document.piece_tree().line_info(15_000).start_char + 3;
    document.insert_direct(at, "x");
    document.insert_direct(0, "x");
    fences.catch_up(&mut document);
    let tree = document.piece_tree();
    let store = tree.store().unwrap();
    store.set_limits(16 * 1024 * 1024, 0);
    store.set_limits(16 * 1024 * 1024, 4 * 1024 * 1024);
    store.hurry_frames_for_test();
    let disk = store.disk_answers_for_test();
    let silent = disk.write().unwrap();
    assert!(fences.grid_tables(tree, seen).is_empty(), "not known yet");
    assert!(fences.tables().retries() > 0);
    fences.grid_tables(tree, seen);
    let held = fences.tables().held_bodies();
    for _ in 0..200 {
        fences.grid_tables(tree, seen);
    }
    assert!(
        fences.tables().held_bodies() <= held,
        "{held} held at first"
    );
    drop(silent);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while fences.grid_tables(tree, seen).is_empty() {
        assert!(std::time::Instant::now() < deadline, "the row is delivered");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(fences.tables().held_bodies(), 0);
}

/// Rows that are not in memory are not waited for: the lookup answers that
/// there is no table yet, says that it is to be tried again, and finds the
/// table once the disk has delivered them.
#[test]
fn a_table_whose_rows_the_disk_has_not_delivered_is_found_when_it_has() {
    let _metrics = metrics_guard();
    let stored = store_document(&format!("intro\n\n{}\nend", table(20_000, None)));
    let mut document = stored.document;
    let mut fences = started(&mut document);
    let tree = document.piece_tree();
    let store = tree.store().unwrap();
    store.set_limits(16 * 1024 * 1024, 4 * 1024 * 1024);
    store.hurry_frames_for_test();
    let text = "| r9998 | é |\n| r9999 | é |";
    let slice = SliceLines {
        text,
        first_line: 10_000,
    };
    let disk = store.disk_answers_for_test();
    let silent = disk.write().unwrap();
    assert!(fences.grid_tables(tree, slice).is_empty());
    assert!(fences.tables().retries() > 0, "to be tried again");
    let pointed = PointedLines::Caret(10_000);
    assert_eq!(fences.can_make_table(tree, 1, pointed.clone()), Some(false));
    drop(silent);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let found = loop {
        let found = fences.grid_tables(tree, slice);
        if !found.is_empty() || std::time::Instant::now() > deadline {
            break found;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].lines(), 2..20_002);
}

/// The open menu asks in every frame whether lines can be made a table: the
/// answer is worked out once, and again for other text or other lines.
#[test]
fn whether_lines_can_be_made_a_table_is_worked_out_once() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let rows = "| a | b |\n".repeat(3_000);
    let mut document = TextDocument::new(format!("{rows}\nno pipe\n"));
    let mut fences = started(&mut document);
    let ask = |document: &TextDocument, fences: &mut DocumentFences, revision, line| {
        let mut answer = None;
        let read = bytes_read(|| {
            let pointed = PointedLines::Caret(line);
            answer = fences.can_make_table(document.piece_tree(), revision, pointed);
        });
        (answer, read > 0)
    };
    assert_eq!(ask(&document, &mut fences, 1, 1_500), (Some(true), true));
    assert_eq!(ask(&document, &mut fences, 1, 1_500), (Some(true), false));
    assert_eq!(ask(&document, &mut fences, 1, 3_001), (None, true));
    assert_eq!(ask(&document, &mut fences, 1, 3_001), (None, false));
    document.insert_direct(0, "```\n");
    fences.catch_up(&mut document);
    scan(fences.index_mut(), &document, 1 << 20);
    assert_eq!(ask(&document, &mut fences, 2, 1_500), (Some(false), true));
}
