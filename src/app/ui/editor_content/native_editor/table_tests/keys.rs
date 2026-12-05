//! Keyboard movement in grid tables: Left, Right, word movement, Home, End,
//! Up, Down, Tab, Shift+Tab and Enter, at table edges and in empty cells;
//! caret normalisation; and the keys that stay plain.
use super::support::{Ed, cells, char_index, glyph_left, key_event, line_start, metrics_guard};
use eframe::egui::{self, Key, Modifiers};

const TEXT: &str = "Intro\n\n| Name | Qty |\n|---|---|\n| apple pie | 3 |\n|  | 10 |\n\nAfter";

/// The fixture's editor, settled, with a grid.
fn grid(text: &str) -> Ed {
    let mut ed = Ed::new(text, true);
    ed.settle();
    assert!(ed.parts().is_some(), "a grid");
    ed
}

/// Puts the caret at `from`, presses `key` and returns the caret.
fn after(ed: &mut Ed, from: usize, key: Key, modifiers: Modifiers) -> usize {
    ed.caret_at(from);
    ed.press_with(key, modifiers);
    assert!(ed.view.cursor_range.unwrap().is_empty());
    ed.cursor()
}

#[test]
fn left_and_right_step_through_cells_and_out_of_the_table() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    let (header, body, last) = (cells(TEXT, 2), cells(TEXT, 4), cells(TEXT, 5));
    let none = Modifiers::NONE;
    assert_eq!(
        after(&mut ed, body[0].start, Key::ArrowRight, none),
        body[0].start + 1
    );
    assert_eq!(
        after(&mut ed, body[0].start + 1, Key::ArrowLeft, none),
        body[0].start
    );
    assert_eq!(
        after(&mut ed, header[0].end, Key::ArrowRight, none),
        header[1].start
    );
    assert_eq!(
        after(&mut ed, header[1].start, Key::ArrowLeft, none),
        header[0].end
    );
    // Across rows, skipping the delimiter row.
    assert_eq!(
        after(&mut ed, header[1].end, Key::ArrowRight, none),
        body[0].start
    );
    assert_eq!(
        after(&mut ed, body[0].start, Key::ArrowLeft, none),
        header[1].end
    );
    assert_eq!(
        after(&mut ed, last[0].start, Key::ArrowLeft, none),
        body[1].end
    );
    // Out of the table at its first and last cell.
    assert_eq!(
        after(&mut ed, header[0].start, Key::ArrowLeft, none),
        line_start(TEXT, 1)
    );
    assert_eq!(
        after(&mut ed, last[1].end, Key::ArrowRight, none),
        line_start(TEXT, 6)
    );
    assert_eq!(ed.text(), TEXT, "movement changes no bytes");
}

#[test]
fn at_the_document_edges_the_caret_stays_in_the_table() {
    let _metrics = metrics_guard();
    let text = "| a | b |\n|---|---|\n| c | d |";
    let mut ed = grid(text);
    let (header, body) = (cells(text, 0), cells(text, 2));
    let none = Modifiers::NONE;
    assert_eq!(
        after(&mut ed, header[0].start, Key::ArrowLeft, none),
        header[0].start
    );
    assert_eq!(
        after(&mut ed, body[1].end, Key::ArrowRight, none),
        body[1].end
    );
    assert_eq!(
        after(&mut ed, header[1].start + 1, Key::ArrowUp, none),
        header[1].start + 1
    );
    assert_eq!(
        after(&mut ed, body[0].start + 1, Key::ArrowDown, none),
        body[0].start + 1
    );
}

#[test]
fn word_movement_stops_at_the_cell_edges() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    let body = cells(TEXT, 4);
    let apple = char_index(TEXT, "apple");
    let pie = char_index(TEXT, "pie");
    let ctrl = Modifiers::CTRL;
    assert_eq!(after(&mut ed, body[0].start, Key::ArrowRight, ctrl), apple);
    assert_eq!(after(&mut ed, apple, Key::ArrowRight, ctrl), pie);
    assert_eq!(after(&mut ed, pie, Key::ArrowRight, ctrl), body[0].end);
    assert_eq!(
        after(&mut ed, body[0].end, Key::ArrowRight, ctrl),
        body[1].start
    );
    assert_eq!(
        after(&mut ed, body[1].start + 2, Key::ArrowLeft, ctrl),
        body[1].start + 1
    );
    assert_eq!(
        after(&mut ed, body[1].start + 1, Key::ArrowLeft, ctrl),
        body[1].start
    );
    assert_eq!(
        after(&mut ed, body[1].start, Key::ArrowLeft, ctrl),
        body[0].end
    );
    assert_eq!(after(&mut ed, apple, Key::ArrowLeft, ctrl), body[0].start);
}

#[test]
fn home_and_end_go_to_the_cell_content() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    let (body, last) = (cells(TEXT, 4), cells(TEXT, 5));
    let none = Modifiers::NONE;
    let pie = char_index(TEXT, "pie");
    assert_eq!(after(&mut ed, pie, Key::Home, none), body[0].start + 1);
    assert_eq!(after(&mut ed, pie, Key::End, none), body[0].end - 1);
    // An empty cell of two spaces: between them.
    assert_eq!(
        after(&mut ed, last[0].start, Key::End, none),
        last[0].start + 1
    );
    assert_eq!(
        after(&mut ed, last[0].end, Key::Home, none),
        last[0].start + 1
    );
    // Ctrl+Home and Ctrl+End stay plain: the document's start and end.
    assert_eq!(after(&mut ed, pie, Key::Home, Modifiers::COMMAND), 0);
    assert_eq!(
        after(&mut ed, pie, Key::End, Modifiers::COMMAND),
        TEXT.chars().count()
    );
}

#[test]
fn up_and_down_keep_the_column_and_skip_the_delimiter_row() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    let (header, body, last) = (cells(TEXT, 2), cells(TEXT, 4), cells(TEXT, 5));
    let none = Modifiers::NONE;
    // " app|le pie " is 4 chars into its cell; " Name " has room for it.
    assert_eq!(
        after(&mut ed, body[0].start + 4, Key::ArrowUp, none),
        header[0].start + 4
    );
    assert_eq!(
        after(&mut ed, header[0].start + 4, Key::ArrowDown, none),
        body[0].start + 4
    );
    // Not past the end of the target cell's content.
    assert_eq!(
        after(&mut ed, body[0].start + 8, Key::ArrowUp, none),
        header[0].end - 1
    );
    assert_eq!(
        after(&mut ed, header[1].start + 3, Key::ArrowDown, none),
        body[1].end - 1
    );
    assert_eq!(
        after(&mut ed, body[1].start + 2, Key::ArrowDown, none),
        last[1].start + 2
    );
    // Into an empty cell: after its first padding space.
    assert_eq!(
        after(&mut ed, body[0].start + 4, Key::ArrowDown, none),
        last[0].start + 1
    );
    // Out of the table above the header and below the last row.
    assert_eq!(
        after(&mut ed, header[0].start + 2, Key::ArrowUp, none),
        line_start(TEXT, 1)
    );
    assert_eq!(
        after(&mut ed, last[1].start + 1, Key::ArrowDown, none),
        line_start(TEXT, 6)
    );
}

#[test]
fn tab_and_shift_tab_select_the_next_and_previous_cell() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    let (header, body, last) = (cells(TEXT, 2), cells(TEXT, 4), cells(TEXT, 5));
    let content = |cell: &std::ops::Range<usize>| cell.start + 1..cell.end - 1;
    ed.caret_at(header[0].start + 2);
    ed.press(&[Key::Tab]);
    assert_eq!(ed.selection(), content(&header[1]));
    ed.press(&[Key::Tab]);
    assert_eq!(
        ed.selection(),
        content(&body[0]),
        "the next row, not the delimiter"
    );
    assert_eq!(
        ed.cursor(),
        body[0].end - 1,
        "the caret at the content's end"
    );
    ed.press(&[Key::Tab, Key::Tab]);
    assert_eq!(
        ed.selection(),
        last[0].start + 1..last[0].start + 1,
        "an empty cell"
    );
    ed.press_with(Key::Tab, Modifiers::SHIFT);
    assert_eq!(ed.selection(), content(&body[1]));
    ed.caret_at(header[1].start);
    ed.press_with(Key::Tab, Modifiers::SHIFT);
    assert_eq!(ed.selection(), content(&header[0]));
    ed.press_with(Key::Tab, Modifiers::SHIFT);
    assert_eq!(
        ed.selection(),
        content(&header[0]),
        "Shift+Tab in the first cell"
    );
    assert_eq!(ed.text(), TEXT);
}

#[test]
fn enter_goes_to_the_cell_below() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    let (header, body, last) = (cells(TEXT, 2), cells(TEXT, 4), cells(TEXT, 5));
    assert_eq!(
        after(&mut ed, header[1].start, Key::Enter, Modifiers::NONE),
        body[1].end - 1
    );
    assert_eq!(
        after(&mut ed, body[0].start, Key::Enter, Modifiers::NONE),
        last[0].start + 1
    );
    assert_eq!(ed.text(), TEXT);
}

#[test]
fn a_caret_outside_the_cells_moves_into_the_nearest_cell_first() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    let (header, body) = (cells(TEXT, 2), cells(TEXT, 4));
    let (depth, revision) = (ed.undo_depth(), ed.buffer.document_revision());
    // Before the opening pipe (as go-to-line leaves it): the first cell.
    assert_eq!(
        after(
            &mut ed,
            line_start(TEXT, 4),
            Key::ArrowRight,
            Modifiers::NONE
        ),
        body[0].start + 1
    );
    // After the closing pipe: the last cell.
    let row_end = line_start(TEXT, 5) - 1;
    assert_eq!(
        after(&mut ed, row_end, Key::ArrowLeft, Modifiers::NONE),
        body[1].end - 1
    );
    // In the delimiter row: the header row's cell above.
    let rule = line_start(TEXT, 3) + 6;
    assert_eq!(
        after(&mut ed, rule, Key::End, Modifiers::NONE),
        header[1].end - 1
    );
    assert_eq!(
        (ed.undo_depth(), ed.buffer.document_revision()),
        (depth, revision)
    );
}

#[test]
fn a_click_in_the_delimiter_row_goes_to_a_neighbouring_row() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    let frame = ed.settle();
    let (header, body) = (cells(TEXT, 2), cells(TEXT, 4));
    let rule = line_start(TEXT, 3) + 2;
    let (row, x, middle) = glyph_left(&frame.galley, rule);
    let placed = &frame.galley.rows[row];
    let upper = frame.origin + egui::vec2(x, f32::midpoint(placed.min_y(), middle));
    let lower = frame.origin + egui::vec2(x, f32::midpoint(middle, placed.max_y()));
    ed.click(upper);
    assert!(header[0].contains(&ed.cursor()) || ed.cursor() == header[0].end);
    ed.click(lower);
    assert!(body[0].contains(&ed.cursor()) || ed.cursor() == body[0].end);
}

/// Keys that are not table rules do what they do with Markdown off.
#[test]
fn shift_movement_and_page_keys_stay_plain() {
    let _metrics = metrics_guard();
    let header = cells(TEXT, 2);
    for (from, key, modifiers) in [
        (header[0].end, Key::ArrowRight, Modifiers::SHIFT),
        (header[1].start, Key::ArrowLeft, Modifiers::SHIFT),
        (header[0].start + 2, Key::ArrowDown, Modifiers::SHIFT),
        (header[0].start + 2, Key::End, Modifiers::SHIFT),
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
