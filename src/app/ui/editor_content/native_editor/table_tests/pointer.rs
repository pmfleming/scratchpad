//! Pointer input in grid tables: the cell under the pointer is resolved
//! first, for clicks, right-clicks, middle-clicks, double-clicks and drags.
use super::support::{
    Ed, Frame, SCALES, char_index, glyph_left, glyph_right, metrics_guard, proportional_grid,
    scales_and_directions,
};
use eframe::egui;

const TABLE: &str = "| Name | A much wider header | Notes |\n|---|---|---|\n| alpha | 1 | wide content here |\n| b || z |\n";

struct Grid {
    ed: Ed,
    text: String,
    frame: Frame,
}

impl Grid {
    fn new(scale: f32, right_to_left: bool) -> Self {
        let text = format!("Intro\n\n{TABLE}\nAfter");
        let (ed, frame) = proportional_grid(&text, scale, right_to_left);
        Self { ed, text, frame }
    }

    fn index(&self, needle: &str) -> usize {
        char_index(&self.text, needle)
    }

    /// Screen point at galley-local `x`, in the middle of the row of `index`.
    fn point(&self, index: usize, x: f32) -> egui::Pos2 {
        let (_, _, y) = glyph_left(&self.frame.galley, index);
        self.frame.origin + egui::vec2(x, y)
    }

    fn left(&self, index: usize) -> f32 {
        glyph_left(&self.frame.galley, index).1
    }

    fn right(&self, index: usize) -> f32 {
        glyph_right(&self.frame.galley, index)
    }

    fn click_at(&mut self, index: usize, x: f32) -> usize {
        let pos = self.point(index, x);
        self.ed.click(pos);
        self.ed.cursor()
    }
}

#[test]
fn a_click_anywhere_in_a_cell_lands_in_that_cell() {
    let _metrics = metrics_guard();
    for (scale, right_to_left) in scales_and_directions() {
        let mut grid = Grid::new(scale, right_to_left);
        for (label, row, x, expected) in cell_clicks(&grid) {
            assert_eq!(
                grid.click_at(row, x),
                expected,
                "ppp={scale} rtl={right_to_left}: {label}"
            );
        }
    }
}

/// A click: its label, the char on whose row it is, its galley x, and the
/// char the caret lands on.
type Click = (String, usize, f32, usize);

/// Clicks in the gap after a cell's text, on a pipe's halves, in a word,
/// beside the table and in an empty cell, in that order.
fn cell_clicks(grid: &Grid) -> Vec<Click> {
    let one = grid.index("1 | wide");
    let cell_end = one + 2;
    let (content_right, pipe) = (grid.right(one + 1), grid.left(cell_end));
    assert!(pipe - content_right > 40.0, "a wide gap");
    let mut clicks = clicks_between("gap", one, (content_right, pipe), [0.1, 0.5, 0.9], cell_end);
    clicks.extend(edge_clicks(grid, one, cell_end));
    let empty = grid.index("|| z") + 1;
    let empty_cell = (grid.right(empty - 1), grid.left(empty));
    clicks.extend(clicks_between(
        "an empty cell",
        empty,
        empty_cell,
        [0.2, 0.5, 0.8],
        empty,
    ));
    clicks
}

/// Clicks on the row of char `row` at `fractions` of the way across
/// `span` (galley x), each landing on char `lands`.
fn clicks_between(
    label: &str,
    row: usize,
    (left, right): (f32, f32),
    fractions: [f32; 3],
    lands: usize,
) -> Vec<Click> {
    fractions
        .map(|fraction| {
            let x = left + (right - left) * fraction;
            (format!("{label} at {fraction}"), row, x, lands)
        })
        .into()
}

/// Clicks on the halves of the pipe that closes cell `one..cell_end`, in a
/// word, and either side of the table.
fn edge_clicks(grid: &Grid, one: usize, cell_end: usize) -> [Click; 5] {
    let alpha = grid.index("alpha");
    let last_pipe = grid.index("| wide content here |") + "| wide content here ".len();
    let pipe = grid.left(cell_end);
    [
        (
            "right half of a pipe".to_owned(),
            one,
            grid.right(cell_end) - 0.5,
            cell_end + 1,
        ),
        ("left half of a pipe".to_owned(), one, pipe + 0.5, cell_end),
        (
            "inside a word".to_owned(),
            alpha,
            grid.left(alpha + 1) + 1.0,
            alpha + 1,
        ),
        // The table starts at the pane's left edge: a point left of it is
        // outside the window, within egui's interaction radius.
        (
            "left of the table".to_owned(),
            alpha,
            grid.left(alpha - 2) - 2.0,
            alpha - 1,
        ),
        (
            "right of the table".to_owned(),
            alpha,
            grid.right(last_pipe) + 30.0,
            last_pipe,
        ),
    ]
}

#[test]
fn right_and_middle_clicks_place_the_caret_in_the_cell_first() {
    let _metrics = metrics_guard();
    let mut grid = Grid::new(1.0, false);
    let one = grid.index("1 | wide");
    let gap = grid.right(one + 1) + 30.0;
    let pos = grid.point(one, gap);
    grid.ed
        .click_with(pos, egui::PointerButton::Secondary, egui::Modifiers::NONE);
    assert_eq!(grid.ed.cursor(), one + 2, "a right-click in a gap");
    // Right of the row: the last cell's end, not past the closing pipe.
    let last_pipe = grid.index("| wide content here |") + "| wide content here ".len();
    let pos = grid.point(one, grid.right(last_pipe) + 30.0);
    grid.ed
        .click_with(pos, egui::PointerButton::Secondary, egui::Modifiers::NONE);
    assert_eq!(
        grid.ed.cursor(),
        last_pipe,
        "a right-click right of the table"
    );
    // A middle press pastes the primary selection on the same frame: the caret
    // must be in the cell before the paste is applied. Left of the row, that
    // is the first cell's start, not before the opening pipe.
    let alpha = grid.index("alpha");
    let pos = grid.point(alpha, -4.0);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let _ = grid.ed.frame(vec![
        egui::Event::PointerMoved(pos),
        button(true),
        egui::Event::Paste("X".to_owned()),
    ]);
    let _ = grid.ed.frame(vec![button(false)]);
    let text = grid.ed.buffer.document().piece_tree().extract_text();
    assert!(text.contains("|X alpha | 1 |"), "{text}");
}

#[test]
fn a_double_click_selects_a_word_without_crossing_a_pipe() {
    let _metrics = metrics_guard();
    for scale in SCALES {
        let mut grid = Grid::new(scale, false);
        let double = |grid: &mut Grid, index: usize, x: f32| {
            let pos = grid.point(index, x);
            grid.ed.click(pos);
            grid.ed.click(pos);
            grid.ed.selection()
        };
        let one = grid.index("1 | wide");
        let gap = grid.right(one + 1) + 30.0;
        let selected = double(&mut grid, one, gap);
        assert!(
            selected.end <= one + 2,
            "ppp={scale}: {selected:?} crossed the pipe"
        );
        let alpha = grid.index("alpha");
        let x = grid.left(alpha + 2);
        assert_eq!(double(&mut grid, alpha, x), alpha..alpha + 5, "a word");
        // The delimiter row is hidden and has no height: a double click at
        // its place (the rule under the header) selects in the row below.
        let rule_line = grid.index("|---|---|---|");
        let rule = rule_line + 2;
        let (row, x, _) = glyph_left(&grid.frame.galley, rule);
        let pos =
            grid.frame.origin + egui::vec2(x, grid.frame.galley.rows[row].min_y() + 0.5 / scale);
        grid.ed.click(pos);
        grid.ed.click(pos);
        let selected = grid.ed.selection();
        let cell = alpha - 1..alpha + 6; // " alpha "
        assert!(
            cell.start <= selected.start && selected.end <= cell.end && selected.start > rule_line,
            "ppp={scale}: {selected:?} is not in the cell below"
        );
        let empty = grid.index("|| z") + 1;
        let x = f32::midpoint(grid.right(empty - 1), grid.left(empty));
        let selected = double(&mut grid, empty, x);
        assert_eq!(selected, empty..empty, "ppp={scale}: an empty cell");
    }
}

#[test]
fn drags_and_shift_clicks_select_across_cells() {
    let _metrics = metrics_guard();
    let mut grid = Grid::new(1.25, false);
    let alpha = grid.index("alpha");
    let wide = grid.index("wide content");
    let start = grid.point(alpha, grid.left(alpha + 1));
    let end = grid.point(wide, grid.left(wide + 4));
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let _ = grid
        .ed
        .frame(vec![egui::Event::PointerMoved(start), button(start, true)]);
    for step in 1..=6 {
        let pos = start + (end - start) * (step as f32 / 6.0);
        let _ = grid.ed.frame(vec![egui::Event::PointerMoved(pos)]);
    }
    let _ = grid.ed.frame(vec![button(end, false)]);
    assert_eq!(
        grid.ed.selection(),
        alpha + 1..wide + 4,
        "a drag across cells"
    );

    for _ in 0..30 {
        let _ = grid.ed.frame(Vec::new()); // past the double-click interval
    }
    grid.ed.click(start);
    let below = grid.index("| z |") + 2;
    let pos = grid.point(below, grid.right(below) + 40.0);
    grid.ed
        .click_with(pos, egui::PointerButton::Primary, egui::Modifiers::SHIFT);
    assert_eq!(
        grid.ed.selection(),
        alpha + 1..below + 2,
        "shift+click to a cell end"
    );
}
