//! The caret and the pointer around a grid's hidden delimiter row, which
//! has no height: a collapsed caret placed there (go to line, undo, find)
//! moves to the header row in the frame that draws the grid; a selection's
//! end there is drawn in the header row; a point below a header-only table
//! at the end of the file lands in the header row; never a caret of no
//! height, nor one over the first body row.
use super::super::hidden_rows::{caret_rect, cursor_at};
use super::support::{Ed, cells, grid, line_start, metrics_guard, scales_and_directions};
use eframe::egui;

const TEXT: &str = "Intro\n\n| Name | Qty |\n|------|-----:|\n| apple pie | 3 |\n\nAfter";

/// The screen y range of the galley row holding char `index`.
fn band(ed: &mut Ed, index: usize) -> egui::Rangef {
    let frame = ed.settle();
    let row = frame
        .galley
        .layout_from_cursor(egui::text::CCursor::new(index))
        .row;
    let rect = frame.galley.rows[row].rect();
    egui::Rangef::new(rect.min.y + frame.origin.y, rect.max.y + frame.origin.y)
}

/// The caret rectangle the editor publishes for IME, on screen.
fn ime_caret(ed: &mut Ed) -> egui::Rect {
    ed.view.clear_ime_output();
    let frame = ed.frame(Vec::new());
    frame.output.platform_output.ime.unwrap().cursor_rect
}

#[test]
fn a_caret_placed_in_the_hidden_row_moves_to_the_header_row() {
    let _metrics = metrics_guard();
    let header = cells(TEXT, 2);
    let rule = line_start(TEXT, 3);
    let rule_cells = cells(TEXT, 3);
    let cases = [
        ("before the opening pipe", rule, header[0].start),
        (
            "in the first cell",
            rule_cells[0].start + 2,
            header[0].start + 2,
        ),
        (
            "past the header cell's end",
            rule_cells[0].end,
            header[0].end,
        ),
        (
            "in the last cell",
            rule_cells[1].start + 1,
            header[1].start + 1,
        ),
        (
            "past the closing pipe",
            line_start(TEXT, 4) - 1,
            header[1].end,
        ),
    ];
    for (scale, right_to_left) in scales_and_directions() {
        for (label, from, to) in cases {
            let label = format!("{label} at {scale}, right to left {right_to_left}");
            let mut ed = Ed::new(TEXT, true);
            ed.ctx.set_pixels_per_point(scale);
            ed.right_to_left = right_to_left;
            ed.settle();
            let depth = ed.undo_depth();
            ed.caret_at(from);
            let caret = ime_caret(&mut ed);
            assert_eq!(ed.cursor(), to, "{label}");
            assert_eq!(ed.undo_depth(), depth, "{label}: no undo step");
            let header_band = band(&mut ed, header[0].start);
            assert!(
                (caret.center().y - header_band.center()).abs() < 1e-3,
                "{label}: caret {caret:?} against the header row {header_band:?}"
            );
        }
    }
}

/// A selection ending in the hidden row (a search match there) draws its
/// caret in the header row, a row high.
#[test]
fn a_selection_ending_in_the_hidden_row_draws_its_caret_in_the_header_row() {
    let _metrics = metrics_guard();
    let rule = line_start(TEXT, 3);
    let mut ed = grid(TEXT);
    let header_band = band(&mut ed, line_start(TEXT, 2));
    ed.select(rule + 1, rule + 4);
    let caret = ime_caret(&mut ed);
    assert_eq!(ed.selection(), rule + 1..rule + 4, "the selection stays");
    assert!(
        (caret.center().y - header_band.center()).abs() < 1e-3
            && (caret.height() - header_band.span()).abs() < 4.0,
        "caret {caret:?} against the header row {header_band:?}"
    );
}

/// The galley helpers on a header-only table at the end of the text: the
/// caret on the hidden row is drawn on the header row, and a point below
/// the table lands on the header row.
#[test]
fn below_a_header_only_table_the_caret_and_pointer_stay_on_the_header() {
    let _metrics = metrics_guard();
    let text = "Intro\n\n| Name | Qty |\n|---|---|";
    let mut ed = grid(text);
    let frame = ed.settle();
    let galley = &frame.galley;
    let header = galley.rows[2].rect();
    let end = egui::text::CCursor::new(text.chars().count());
    let rect = caret_rect(galley, end);
    assert_eq!(rect.y_range(), header.y_range(), "the caret at the end");
    for dy in [1.0, 4.0, 40.0] {
        let below = egui::vec2(header.center().x, header.max.y + dy);
        let row = galley
            .layout_from_cursor(cursor_at(galley, below, ed.parts().as_deref()))
            .row;
        assert_eq!(row, 2, "a point {dy} below the table");
    }
}
