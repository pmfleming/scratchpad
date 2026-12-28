//! Keyboard movement in grid tables: Left, Right, word movement, Home, End,
//! Up, Down, Tab, Shift+Tab and Enter, at table edges and in empty cells;
//! caret normalisation; and the keys that stay plain. Movement between
//! cells is the same in either reading order.
use super::support::{
    Ed, cells, char_index, grid, grid_in, key_event, line_of, line_start, metrics_guard,
};
use Key::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp, End, Enter, Home};
use eframe::egui::{Key, Modifiers};
use std::ops::Range;

const TEXT: &str = "Intro\n\n| Name | Qty |\n|---|---|\n| apple pie | 3 |\n|  | 10 |\n\nAfter";
/// A header-only table, with a line under it and at the end of the file.
const HEADER_ONLY: &str = "| Name | Qty |\n|---|---|\n\nnext";
const AT_END: &str = "Intro\n\n| Name | Qty |\n|---|---|";

/// A settled grid of [`TEXT`], the cells of its header, first and last body
/// rows, and the starts of the lines above and below the table.
fn table(right_to_left: bool) -> (Ed, [Vec<Range<usize>>; 3], [usize; 2]) {
    let rows = [2, 4, 5].map(|line| cells(TEXT, line));
    (
        grid_in(TEXT, right_to_left),
        rows,
        [1, 6].map(|line| line_start(TEXT, line)),
    )
}

/// One key press: a label, the caret before, the key and the caret after.
type Move = (&'static str, usize, Key, usize);

/// For each case, puts the caret at the start, presses the key with
/// `modifiers`, and expects an empty selection at the end.
fn moves(ed: &mut Ed, modifiers: Modifiers, cases: &[Move]) {
    for &(label, from, key, to) in cases {
        ed.caret_at(from);
        ed.press_with(key, modifiers);
        let context = format!(
            "{label}: {key:?} {modifiers:?} from {from}, right to left {}",
            ed.right_to_left
        );
        assert!(ed.view.cursor_range.unwrap().is_empty(), "{context}");
        assert_eq!(ed.cursor(), to, "{context}");
    }
}

#[test]
fn left_and_right_step_through_cells_and_out_of_the_table() {
    let _metrics = metrics_guard();
    for right_to_left in [false, true] {
        let (mut ed, [h, b, l], [above, below]) = table(right_to_left);
        let cases: &[Move] = &[
            ("in a cell", b[0].start, ArrowRight, b[0].start + 1),
            ("in a cell", b[0].start + 1, ArrowLeft, b[0].start),
            ("next cell", h[0].end, ArrowRight, h[1].start),
            ("previous cell", h[1].start, ArrowLeft, h[0].end),
            ("over the rule", h[1].end, ArrowRight, b[0].start),
            ("over the rule", b[0].start, ArrowLeft, h[1].end),
            ("previous row", l[0].start, ArrowLeft, b[1].end),
            ("out at the first cell", h[0].start, ArrowLeft, above),
            ("out at the last cell", l[1].end, ArrowRight, below),
        ];
        moves(&mut ed, Modifiers::NONE, cases);
        assert_eq!(ed.text(), TEXT, "movement changes no bytes");
    }
}

#[test]
fn at_the_document_edges_the_caret_stays_in_the_table() {
    let _metrics = metrics_guard();
    let text = "| a | b |\n|---|---|\n| c | d |";
    let mut ed = grid(text);
    let (h, b) = (cells(text, 0), cells(text, 2));
    let cases: &[Move] = &[
        ("first cell", h[0].start, ArrowLeft, h[0].start),
        ("last cell", b[1].end, ArrowRight, b[1].end),
        ("header row", h[1].start + 1, ArrowUp, h[1].start + 1),
        ("last row", b[0].start + 1, ArrowDown, b[0].start + 1),
    ];
    moves(&mut ed, Modifiers::NONE, cases);
}

#[test]
fn word_movement_stops_at_the_cell_edges() {
    let _metrics = metrics_guard();
    let (mut ed, [_, b, _], _) = table(false);
    let (apple, pie) = (char_index(TEXT, "apple"), char_index(TEXT, "pie"));
    let cases: &[Move] = &[
        ("first word", b[0].start, ArrowRight, apple),
        ("next word", apple, ArrowRight, pie),
        ("cell end", pie, ArrowRight, b[0].end),
        ("next cell", b[0].end, ArrowRight, b[1].start),
        ("in a cell", b[1].start + 2, ArrowLeft, b[1].start + 1),
        ("cell start", b[1].start + 1, ArrowLeft, b[1].start),
        ("previous cell", b[1].start, ArrowLeft, b[0].end),
        ("first word", apple, ArrowLeft, b[0].start),
    ];
    moves(&mut ed, Modifiers::CTRL, cases);
}

#[test]
fn home_and_end_go_to_the_cell_content() {
    let _metrics = metrics_guard();
    let (mut ed, [_, b, l], _) = table(false);
    let pie = char_index(TEXT, "pie");
    let cases: &[Move] = &[
        ("content start", pie, Home, b[0].start + 1),
        ("content end", pie, End, b[0].end - 1),
        // An empty cell of two spaces: between them.
        ("empty cell", l[0].start, End, l[0].start + 1),
        ("empty cell", l[0].end, Home, l[0].start + 1),
    ];
    moves(&mut ed, Modifiers::NONE, cases);
    // Ctrl+Home and Ctrl+End stay plain: the document's start and end.
    let end = TEXT.chars().count();
    let cases: &[Move] = &[("start", pie, Home, 0), ("end", pie, End, end)];
    moves(&mut ed, Modifiers::COMMAND, cases);
}

#[test]
fn up_and_down_keep_the_column_and_skip_the_delimiter_row() {
    let _metrics = metrics_guard();
    for right_to_left in [false, true] {
        let (mut ed, [h, b, l], [above, below]) = table(right_to_left);
        // " app|le pie " is 4 chars into its cell; " Name " has room for it.
        let cases: &[Move] = &[
            ("same column", b[0].start + 4, ArrowUp, h[0].start + 4),
            ("same column", h[0].start + 4, ArrowDown, b[0].start + 4),
            ("content end", b[0].start + 8, ArrowUp, h[0].end - 1),
            ("content end", h[1].start + 3, ArrowDown, b[1].end - 1),
            ("next row", b[1].start + 2, ArrowDown, l[1].start + 2),
            ("empty cell", b[0].start + 4, ArrowDown, l[0].start + 1),
            ("out above", h[0].start + 2, ArrowUp, above),
            ("out below", l[1].start + 1, ArrowDown, below),
        ];
        moves(&mut ed, Modifiers::NONE, cases);
    }
}

#[test]
fn tab_and_shift_tab_select_the_next_and_previous_cell() {
    let _metrics = metrics_guard();
    for right_to_left in [false, true] {
        let (mut ed, [header, body, last], _) = table(right_to_left);
        let content = |cell: &Range<usize>| cell.start + 1..cell.end - 1;
        ed.caret_at(header[0].start + 2);
        ed.press(&[Key::Tab]);
        assert_eq!(
            ed.selection(),
            content(&header[1]),
            "right to left {right_to_left}"
        );
        ed.press(&[Key::Tab]);
        assert_eq!(
            ed.selection(),
            content(&body[0]),
            "right to left {right_to_left}: the next row, not the delimiter"
        );
        assert_eq!(
            ed.cursor(),
            body[0].end - 1,
            "right to left {right_to_left}: the caret at the content's end"
        );
        ed.press(&[Key::Tab, Key::Tab]);
        assert_eq!(
            ed.selection(),
            last[0].start + 1..last[0].start + 1,
            "right to left {right_to_left}: an empty cell"
        );
        ed.press_with(Key::Tab, Modifiers::SHIFT);
        assert_eq!(
            ed.selection(),
            content(&body[1]),
            "right to left {right_to_left}"
        );
        ed.caret_at(header[1].start);
        ed.press_with(Key::Tab, Modifiers::SHIFT);
        assert_eq!(
            ed.selection(),
            content(&header[0]),
            "right to left {right_to_left}"
        );
        ed.press_with(Key::Tab, Modifiers::SHIFT);
        assert_eq!(
            ed.selection(),
            content(&header[0]),
            "right to left {right_to_left}: Shift+Tab in the first cell"
        );
        assert_eq!(ed.text(), TEXT, "right to left {right_to_left}");
    }
}

#[test]
fn enter_goes_to_the_cell_below() {
    let _metrics = metrics_guard();
    for right_to_left in [false, true] {
        let (mut ed, [h, b, l], _) = table(right_to_left);
        let cases: &[Move] = &[
            ("body", h[1].start, Enter, b[1].end - 1),
            ("empty cell", b[0].start, Enter, l[0].start + 1),
        ];
        moves(&mut ed, Modifiers::NONE, cases);
        assert_eq!(ed.text(), TEXT, "right to left {right_to_left}");
    }
}

#[test]
fn a_caret_outside_the_cells_moves_into_the_nearest_cell_first() {
    let _metrics = metrics_guard();
    let (mut ed, [h, b, _], _) = table(false);
    let (depth, revision) = (ed.undo_depth(), ed.buffer.document_revision());
    // Before the opening pipe (as go-to-line leaves it), after the closing
    // pipe, and in the delimiter row (the header row's cell above).
    let (row, row_end) = (line_start(TEXT, 4), line_start(TEXT, 5) - 1);
    let rule = line_start(TEXT, 3) + 6;
    let cases: &[Move] = &[
        ("first cell", row, ArrowRight, b[0].start + 1),
        ("last cell", row_end, ArrowLeft, b[1].end - 1),
        ("cell above", rule, End, h[1].end - 1),
    ];
    moves(&mut ed, Modifiers::NONE, cases);
    assert_eq!(
        (ed.undo_depth(), ed.buffer.document_revision()),
        (depth, revision)
    );
}

/// Keys that are not table rules and stay off the hidden delimiter row do
/// what they do with Markdown off.
#[test]
fn shift_movement_and_page_keys_stay_plain() {
    let _metrics = metrics_guard();
    let header = cells(TEXT, 2);
    for (from, key, modifiers) in [
        (header[1].start, ArrowLeft, Modifiers::SHIFT),
        (header[0].start + 2, End, Modifiers::SHIFT),
        (header[0].start + 2, Key::PageDown, Modifiers::NONE),
        (header[0].start + 2, Key::PageUp, Modifiers::NONE),
    ] {
        let mut results = Vec::new();
        for markdown in [true, false] {
            let mut ed = Ed::new(TEXT, markdown);
            ed.settle();
            ed.caret_at(from);
            let _ = ed.send(vec![key_event(key, modifiers)]);
            results.push((ed.view.cursor_range, ed.text()));
        }
        assert_eq!(results[0], results[1], "{key:?} {modifiers:?}");
    }
}

/// Plain movement that would rest on the hidden delimiter row (it has no
/// height) continues in the same direction to the next row that has
/// height, keeping the column going up or down; at the end of the file it
/// stays on the last row that has height. A selection takes the hidden
/// row whole.
#[test]
fn plain_movement_never_rests_on_the_hidden_row() {
    let _metrics = metrics_guard();
    let header = cells(TEXT, 2);
    let body = cells(TEXT, 4);
    let shift = Modifiers::SHIFT;
    // Text, label, caret before, key, modifiers, and the caret after.
    let cases: [(&str, &str, usize, Key, Modifiers, usize); 6] = [
        (
            TEXT,
            "Shift+Down",
            header[0].start + 2,
            ArrowDown,
            shift,
            body[0].start + 2,
        ),
        (
            TEXT,
            "Shift+Up",
            body[0].start + 2,
            ArrowUp,
            shift,
            header[0].start + 2,
        ),
        (
            TEXT,
            "Shift+Right",
            line_start(TEXT, 3) - 1,
            ArrowRight,
            shift,
            line_start(TEXT, 4),
        ),
        (
            TEXT,
            "Shift+Left",
            line_start(TEXT, 4),
            ArrowLeft,
            shift,
            line_start(TEXT, 3) - 1,
        ),
        (
            HEADER_ONLY,
            "Up from under",
            line_start(HEADER_ONLY, 2),
            ArrowUp,
            Modifiers::NONE,
            0,
        ),
        (
            AT_END,
            "Ctrl+End",
            0,
            End,
            Modifiers::COMMAND,
            line_start(AT_END, 3) - 1,
        ),
    ];
    for (text, label, from, key, modifiers, to) in cases {
        let mut ed = grid(text);
        ed.caret_at(from);
        ed.press_with(key, modifiers);
        let cursor = ed.view.cursor_range.unwrap();
        assert_eq!(cursor.primary.index, to, "{label} from {from}");
        let secondary = if modifiers.shift { from } else { to };
        assert_eq!(cursor.secondary.index, secondary, "{label}: the selection");
    }
}

/// Page Down with a page of one row passes over the hidden row as Down
/// does.
#[test]
fn page_keys_pass_over_the_hidden_row() {
    let _metrics = metrics_guard();
    let header = cells(TEXT, 2);
    let mut ed = grid(TEXT);
    let row_height = ed.settle().galley.rows[0].rect().height();
    ed.viewport.y = row_height * 1.2;
    ed.caret_at(header[0].start + 2);
    ed.press_with(Key::PageDown, Modifiers::NONE);
    assert_eq!(line_of(TEXT, ed.cursor()), 4, "Page Down");
    ed.press_with(Key::PageUp, Modifiers::NONE);
    assert_eq!(line_of(TEXT, ed.cursor()), 2, "Page Up");
}

/// Down from after "a" would end between a letter and its accent.
#[test]
fn moving_between_rows_does_not_part_a_letter_from_its_accent() {
    let _guard = metrics_guard();
    let text = "| a | b |\n|---|---|\n|e\u{301}x| c |\n";
    let mut ed = grid(text);
    let row = line_start(text, 2);
    ed.caret_at(2);
    ed.press(&[ArrowDown]);
    assert_eq!(ed.cursor(), row + 3);
    ed.press(&[Key::Backspace]);
    assert!(ed.text().ends_with("|x| c |\n"), "{:?}", ed.text());
}
