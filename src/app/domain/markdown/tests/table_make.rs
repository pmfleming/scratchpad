//! "Make this a table": what it makes of the lines pointed at, what it
//! refuses, and that it loses no text and always makes a grid.
use super::support::{metrics_guard, random_pieces, started};
use crate::app::domain::TextDocument;
use crate::app::domain::markdown::{
    MAX_ROW_BYTES, MAX_TABLE_COLUMNS, MAX_TABLE_ROWS, MakeTable, PointedLines, SliceLines,
    make_table, plain_text, table_delimiter,
};
use rand::{RngExt, SeedableRng, rngs::StdRng};
use std::ops::Range;

const CARET: char = '‸';

fn grids(text: &str) -> Vec<Range<usize>> {
    let mut document = TextDocument::new(text.to_owned());
    let mut fences = started(&mut document);
    let slice = SliceLines {
        text,
        first_line: 0,
    };
    let grids = fences.grid_tables(document.piece_tree(), slice);
    grids.iter().map(|table| table.lines()).collect()
}

/// What the command makes of `text`, and where it puts the caret, which was
/// at char `caret`. `None` when not offered, an error when refused.
fn made(text: &str, pointed: &PointedLines, caret: usize) -> Option<Result<(String, usize), ()>> {
    let mut document = TextDocument::new(text.to_owned());
    let fences = started(&mut document);
    let tree = document.piece_tree();
    let table = match make_table(tree, fences.index(), pointed)? {
        MakeTable::Refused => return Some(Err(())),
        MakeTable::Possible(table) => table,
    };
    let start = tree.line_info(table.lines.start).start_char;
    let caret = caret
        .checked_sub(start)
        .map_or(caret, |at| start + table.moved(at));
    let mut chars: Vec<char> = text.chars().collect();
    let replacements = table.into_replacements();
    for pair in replacements.windows(2) {
        assert!(
            pair[0].0.end <= pair[1].0.start,
            "ascending: {replacements:?}"
        );
    }
    for (range, new) in replacements.into_iter().rev() {
        chars.splice(start + range.start..start + range.end, new.chars());
    }
    Some(Ok((chars.into_iter().collect(), caret)))
}

/// The command on `text` with a caret in it (`‸`), the caret kept in the
/// outcome; "refused" or "not offered" when it makes nothing.
fn at_caret(text: &str) -> String {
    let caret = text.chars().position(|char| char == CARET).unwrap();
    let line = text
        .chars()
        .take(caret)
        .filter(|char| *char == '\n')
        .count();
    outcome(made(
        &text.replace(CARET, ""),
        &PointedLines::Caret(line),
        caret,
    ))
}

fn outcome(made: Option<Result<(String, usize), ()>>) -> String {
    match made {
        None => "not offered".to_owned(),
        Some(Err(())) => "refused".to_owned(),
        Some(Ok((text, caret))) => {
            assert_eq!(grids(&text).len(), 1, "one grid in\n{text}");
            let mut chars: Vec<char> = text.chars().collect();
            chars.insert(caret, CARET);
            chars.into_iter().collect()
        }
    }
}

fn selected(text: &str, lines: Range<usize>) -> String {
    let made = made(text, &PointedLines::Selected(lines), 0);
    outcome(made).replace(CARET, "")
}

#[test]
fn text_around_a_table_gets_blank_lines_between() {
    let _metrics = metrics_guard();
    let table = "| a | b |\n|---|---|\n| 1 | 2‸ |\n";
    assert_eq!(
        at_caret(&format!("Kit.\n{table}Delegates: x\nmore\n")),
        format!("Kit.\n\n{table}\nDelegates: x\nmore\n")
    );
    // Only where they are missing.
    assert_eq!(
        at_caret("- item\n\n| ‸a |\n"),
        "- item\n\n| ‸a |\n| --- |\n"
    );
    assert_eq!(
        at_caret(&format!("# Kit\n{table}Delegates\n")),
        format!("# Kit\n{table}\nDelegates\n")
    );
    assert_eq!(
        at_caret(&format!("- item\n{table}\nend\n")),
        format!("- item\n\n{table}\nend\n"),
        "out of the list item it would continue"
    );
    assert_eq!(
        at_caret("x\r\n| a |\r\n|---|\r\n| ‸1 |\r\ny\r\n"),
        "x\r\n\r\n| a |\r\n|---|\r\n| ‸1 |\r\n\r\ny\r\n"
    );
}

#[test]
fn rows_get_their_pipes_and_cells() {
    let _metrics = metrics_guard();
    for (text, expected) in [
        (
            "a | b\n---|---\n‸1 | 2\n",
            "| a | b |\n| ---|--- |\n| ‸1 | 2 |\n",
        ),
        (
            "| a | b |\n|---|---|\n| 1‸ |\n| 1 | 2 | 3 |\n",
            "| a | b |  |\n|---|---|---|\n| 1‸ |  |  |\n| 1 | 2 | 3 |\n",
        ),
        ("  | a |  \n|---|\n| é‸", "| a |\n|---|\n| é‸ |"),
        // No delimiter row, or nothing above it.
        ("a | b\n1 | 2‸\n", "| a | b |\n| --- | --- |\n| 1 | 2‸ |\n"),
        ("| a‸ | b |\n", "| a‸ | b |\n| --- | --- |\n"),
        (
            "|---|---|\n| ‸1 | 2 |\n",
            "|  |  |\n|---|---|\n| ‸1 | 2 |\n",
        ),
        // The delimiter row says where the header is.
        (
            "x | y | z\n| a | b |\n| --- | --- |\n| 1‸ |\n",
            "x | y | z\n\n| a | b |\n| --- | --- |\n| 1‸ |  |\n",
        ),
        // An escaped pipe is text; the row ends without one.
        ("a \\| b | c\\|‸\n", "| a \\| b | c\\|‸ |\n| --- | --- |\n"),
        ("|\n| a‸ |\n", "|  |\n| --- |\n| a‸ |\n"),
    ] {
        assert_eq!(at_caret(text), expected, "{text:?}");
    }
}

#[test]
fn a_selection_says_which_lines() {
    let _metrics = metrics_guard();
    let text = "intro\n\na | b\n\n1 | 2\nplain\n\nend | of | text\n";
    assert_eq!(
        selected(text, 1..7),
        "intro\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n| plain |  |\n\nend | of | text\n"
    );
    assert_eq!(selected(text, 0..2), "not offered");
    // Selected list items become rows.
    assert_eq!(
        selected("- a | b\n- c\n", 0..2),
        "| - a | b |\n| --- | --- |\n| - c |  |\n"
    );
}

#[test]
fn what_cannot_be_a_grid_is_refused() {
    let _metrics = metrics_guard();
    let rows = |count: usize| format!("| ‸a |\n|---|\n{}", "| b |\n".repeat(count));
    for (text, expected) in [
        ("no pipe‸ here\n| a |\n".to_owned(), "not offered"),
        ("an escaped \\| ‸pipe\n".to_owned(), "not offered"),
        ("‸\n| a |\n".to_owned(), "not offered"),
        ("```\n| ‸a |\n```\n".to_owned(), "refused"),
        ("<div>\n| ‸a |\n".to_owned(), "refused"),
        ("- x\n  | ‸a |\n".to_owned(), "refused"),
        (rows(MAX_TABLE_ROWS - 1), "refused"),
        (
            format!("‸{}", "|a".repeat(MAX_TABLE_COLUMNS + 1)),
            "refused",
        ),
        // Already a grid (one not drawn yet, say).
        ("| ‸a |\n|---|\n".to_owned(), "refused"),
    ] {
        assert_eq!(at_caret(&text), expected, "{:?}", text.get(..40));
    }
}

/// "Make this plain text" on the table at the start of `text`, and what
/// moves a caret that was at char `caret`.
fn made_plain(text: &str, caret: usize) -> (String, usize) {
    let mut document = TextDocument::new(text.to_owned());
    let mut fences = started(&mut document);
    let table = fences.table_at_line(document.piece_tree(), 0).unwrap();
    let made = plain_text(&table);
    let caret = made.moved(caret);
    let mut chars: Vec<char> = text.chars().collect();
    for (range, new) in made.into_replacements().into_iter().rev() {
        chars.splice(range, new.chars());
    }
    (chars.into_iter().collect(), caret)
}

#[test]
fn a_table_made_plain_text_is_no_table_until_it_is_made_one_again() {
    let _metrics = metrics_guard();
    for (table, plain) in [
        (
            "| a | b |\n|---|---|\n| 1 | 2 |\n",
            "| a | b |\n\\|---|---|\n| 1 | 2 |\n",
        ),
        ("| é |\r\n| :-: |\r\n", "| é |\r\n\\| :-: |\r\n"),
        // The rows around a second line of dashes are not left a table.
        (
            "| a |\n|---|\n| b |\n|---|\n| c |",
            "| a |\n\\|---|\n| b |\n\\|---|\n| c |",
        ),
    ] {
        let last = table.chars().count();
        let backslashes = plain.chars().count() - last;
        assert_eq!(
            made_plain(table, last),
            (plain.to_owned(), last + backslashes)
        );
        assert_eq!(made_plain(table, 2).1, 2, "before the backslash");
        assert!(grids(plain).is_empty(), "{plain:?}");
        for line in 0..plain.lines().count() {
            let again = made(plain, &PointedLines::Caret(line), 2);
            assert_eq!(again, Some(Ok((table.to_owned(), 2))), "{plain:?}, {line}");
        }
    }
}

/// What was made plain text comes back as it was, whatever it looks like and
/// whatever is above it; a backslash that belongs to the text stays.
#[test]
fn only_what_was_made_plain_text_loses_its_backslash() {
    let _metrics = metrics_guard();
    let dashes = "|---|\n|---|\n| x |\n";
    let (plain, _) = made_plain(dashes, 0);
    assert_eq!(plain, "\\|---|\n\\|---|\n| x |\n");
    let again = made(&plain, &PointedLines::Caret(2), 0);
    assert_eq!(again, Some(Ok((dashes.to_owned(), 0))));
    for (text, expected) in [
        (
            "intro\n| a | b‸ |\n\\|---|---|\n| 1 | 2 |\n",
            "intro\n| a | b‸ |\n|---|---|\n| 1 | 2 |\n",
        ),
        (
            "- item\n\\|---|---|\n| 1 | 2‸ |\n",
            "- item\n\n|  |  |\n|---|---|\n| 1 | 2‸ |\n",
        ),
        (
            "a|b\n---|---\n\\|---|---|‸\n",
            "| a|b |\n| ---|--- |\n| \\|---|---|‸\n",
        ),
        // The line breaks of the lines above, where it has none.
        ("x\r\na | ‸b", "x\r\n\r\n| a | ‸b |\r\n| --- | --- |"),
    ] {
        assert_eq!(at_caret(text), expected, "{text:?}");
    }
}

/// What is made is a grid under every cap, and what is not is refused before
/// its rows are built.
#[test]
fn rows_over_a_cap_are_refused() {
    let _metrics = metrics_guard();
    let long = |bytes: usize| format!("a | {}‸\n1 | 2\n", "x".repeat(bytes - 4));
    // Two bytes before it and two behind.
    assert_ne!(at_caret(&long(MAX_ROW_BYTES - 4)), "refused");
    assert_eq!(at_caret(&long(MAX_ROW_BYTES - 3)), "refused");
    let crlf = long(MAX_ROW_BYTES - 4).replace('\n', "\r\n");
    assert_eq!(at_caret(&crlf), "refused");
    let wide = "|".repeat(MAX_ROW_BYTES);
    let started = std::time::Instant::now();
    let text = format!("{wide}‸\n{}", "|x|\n".repeat(MAX_TABLE_ROWS - 2));
    assert_eq!(at_caret(&text), "refused");
    assert!(started.elapsed().as_secs() < 20, "no cells were built");
}

const PIECES: &[&str] = &[
    "a",
    "b c",
    "é",
    "|",
    "|",
    "|",
    " | ",
    "| ",
    " |",
    "\\|",
    "\\",
    "\n",
    "\n",
    "\n",
    "\r\n",
    "\n\n",
    "---",
    "|---|",
    ":-:",
    "- ",
    "# ",
    "> ",
    "    ",
    "```\n",
    "| a | b |\n",
    "|---|---|\n",
];

/// Whatever the text and the lines pointed at: the edit makes a grid of the
/// lines, leaves the rest as it was and loses nothing but blanks.
#[test]
fn it_makes_a_grid_and_loses_no_text() {
    let _metrics = metrics_guard();
    let mut tables = 0;
    for seed in 0..20_000 {
        let mut rng = StdRng::seed_from_u64(seed);
        let count = rng.random_range(3..20);
        let text = random_pieces(&mut rng, PIECES, count);
        let lines = text.split('\n').count();
        let first = rng.random_range(0..lines);
        let pointed = if rng.random_range(0..2) == 0 {
            PointedLines::Caret(first)
        } else {
            PointedLines::Selected(first..(first + rng.random_range(2..6)).min(lines))
        };
        let caret = rng.random_range(0..=text.chars().count());
        let Some(Ok((after, moved))) = made(&text, &pointed, caret) else {
            continue;
        };
        tables += 1;
        let context = format!("seed {seed}, {pointed:?} in\n{text}\nafter\n{after}");
        let grids = grids(&after);
        assert!(!grids.is_empty(), "{context}");
        // A delimiter row made plain text gets its first pipe back.
        let plain = text.lines().any(|line| {
            let row = line.trim().strip_prefix('\\');
            row.is_some_and(|row| table_delimiter(row).is_some())
        });
        let added = |char: &char| {
            char.is_whitespace() || matches!(char, '|' | '-') || (plain && *char == '\\')
        };
        let words = |text: &str| text.chars().filter(|char| !added(char)).collect::<String>();
        assert_eq!(words(&after), words(&text), "{context}");
        let before = |text: &str, at| words(&text.chars().take(at).collect::<String>());
        assert_eq!(
            before(&after, moved),
            before(&text, caret),
            "caret, {context}"
        );
    }
    assert!(tables > 3_000, "{tables}");
}
