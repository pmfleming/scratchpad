//! The frame budget for cold grid-table work: a slice holding several
//! tables at the caps (or many small ones) lays at most one frame's worth
//! of them out per frame, draws the rest as plain source that does not
//! wrap, and finishes them on the following frames with no input; keys
//! pressed meanwhile act on what is drawn.
use super::super::layout::{COLD_CELLS_PER_FRAME, FORCED_ALLOWANCE, cold_cells_in_frame};
use super::support::{Ed, cells, line_start};
use crate::app::capacity_metrics::metrics_test_guard;
use crate::app::capacity_metrics::{capacity_metrics_snapshot, layout_cache_misses_here};
use eframe::egui;
use std::fmt::Write as _;

/// Cells of the largest table whose every cell is shaped for its width.
const SHAPED_CELLS: usize = 320;

/// Most cold cells one frame may spend: the budget, or the frame's first
/// table with widths to measure (all its widths and every cell shaped) on
/// top of the allowance.
const FRAME_BOUND: usize = if COLD_CELLS_PER_FRAME > FORCED_ALLOWANCE + 2 * SHAPED_CELLS + 1 {
    COLD_CELLS_PER_FRAME
} else {
    FORCED_ALLOWANCE + 2 * SHAPED_CELLS + 1
};

/// `count` adjacent tables of `rows` rows and 8 columns, every cell distinct,
/// after a lead line and a blank line; long cells make rows wider than the
/// test pane.
fn adjacent_tables(count: usize, rows: usize, long: bool) -> String {
    let filler = if long { "abcdefghijk" } else { "ab" };
    let mut text = String::from("Lead line.\n\n");
    for table in 0..count {
        for row in 0..rows {
            if row == 1 {
                text.push_str(&"|---".repeat(8));
            } else {
                for column in 0..8 {
                    let _ = write!(text, "| t{table:03}r{row:02}c{column}{filler} ");
                }
            }
            text.push_str("|\n");
        }
        text.push('\n');
    }
    text
}

/// Document line of the header of table `table` of [`adjacent_tables`].
fn header_line(table: usize, rows: usize) -> usize {
    2 + table * (rows + 1)
}

/// What one frame did.
struct Step {
    cold_cells: usize,
    measured: u64,
    misses: u64,
    /// Header lines of the tables drawn as grids.
    grids: Vec<usize>,
    deferred: usize,
    repaint: bool,
    galley: std::sync::Arc<egui::Galley>,
    /// Each row's top and height.
    rows: Vec<(f32, f32)>,
}

fn step(ed: &mut Ed, events: Vec<egui::Event>) -> Step {
    let number = ed.ctx.cumulative_frame_nr();
    let before = capacity_metrics_snapshot();
    let misses = layout_cache_misses_here();
    let frame = ed.frame(events);
    let after = capacity_metrics_snapshot();
    let drawn = ed.view.drawn_grids.as_ref().map(|(_, parts)| parts);
    Step {
        cold_cells: cold_cells_in_frame(&ed.ctx, number),
        measured: after.markdown_cell_width_measurement_count
            - before.markdown_cell_width_measurement_count,
        misses: layout_cache_misses_here() - misses,
        grids: drawn.map_or_else(Vec::new, |parts| {
            parts.tables.iter().map(|table| table.first_line).collect()
        }),
        deferred: drawn.map_or(0, |parts| parts.deferred),
        repaint: frame
            .output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .is_some_and(|viewport| viewport.repaint_delay.is_zero()),
        rows: frame
            .galley
            .rows
            .iter()
            .map(|row| (row.min_y(), row.rect().height()))
            .collect(),
        galley: frame.galley,
    }
}

/// Runs frames with no input until nothing is deferred, checking the
/// per-frame bound on each; the steps, the last one settled.
fn settle_within_budget(ed: &mut Ed, max_frames: usize) -> Vec<Step> {
    let mut steps = Vec::new();
    loop {
        let step = step(ed, Vec::new());
        assert!(
            step.cold_cells <= FRAME_BOUND,
            "frame {}: {} cold cells",
            steps.len(),
            step.cold_cells
        );
        assert!(
            step.measured <= SHAPED_CELLS as u64 + 1,
            "frame {}: {} widths measured",
            steps.len(),
            step.measured
        );
        if step.deferred > 0 {
            assert!(
                step.repaint,
                "a frame with deferred tables asks for another"
            );
        }
        let settled = step.deferred == 0;
        steps.push(step);
        if settled {
            return steps;
        }
        assert!(
            steps.len() < max_frames,
            "settles within {max_frames} frames"
        );
    }
}

/// An editor over [`adjacent_tables`] with no table widths cached, in a pane
/// wide enough for their rows when `wide`.
fn tables_editor(count: usize, rows: usize, long: bool, wide: bool) -> Ed {
    super::super::forget_table_widths();
    let mut ed = Ed::new(&adjacent_tables(count, rows, long), true);
    if wide {
        ed.viewport = egui::vec2(1150.0, 800.0);
    }
    ed
}

/// Four tables of 40 rows at the caps in a wide pane, the slice reaching
/// into the first three, settled within the budget.
fn settled_at_the_caps() -> Ed {
    let mut ed = tables_editor(4, CAP_ROWS, false, true);
    ed.top_line = header_line(1, CAP_ROWS) + 2;
    let steps = settle_within_budget(&mut ed, 4);
    assert!(
        steps[0].deferred > 0,
        "the first frame cannot take them all"
    );
    assert_eq!(steps[0].grids.len(), 1, "the nearest table first");
    assert_eq!(steps[0].grids[0], header_line(1, CAP_ROWS));
    let settled = steps.last().unwrap();
    let expected: Vec<usize> = (0..3).map(|table| header_line(table, CAP_ROWS)).collect();
    assert_eq!(settled.grids, expected, "every table in the slice a grid");
    assert!(steps.len() <= 3, "one more grid per frame at least");
    ed
}

/// Rows of the tables at the caps.
const CAP_ROWS: usize = 40;

/// Frames with no input after settling lay nothing out and spend nothing.
fn assert_stays_cached(ed: &mut Ed) {
    for _ in 0..4 {
        let step = step(ed, Vec::new());
        assert_eq!(step.misses, 0, "no layout once settled");
        assert_eq!(step.cold_cells, 0);
        assert_eq!(step.deferred, 0);
    }
}

#[test]
fn adjacent_tables_at_the_caps_share_the_frame_budget_and_all_become_grids() {
    let _metrics = metrics_test_guard();
    let mut ed = settled_at_the_caps();
    assert_stays_cached(&mut ed);
}

#[test]
fn many_small_tables_over_the_budget_are_spread_over_frames() {
    let _metrics = metrics_test_guard();
    let mut ed = tables_editor(40, 4, false, true);
    ed.top_line = 30;
    let steps = settle_within_budget(&mut ed, 6);
    assert!(
        steps.len() > 1,
        "more than one frame's worth of small tables"
    );
    assert!(steps[0].grids.len() > 1, "small tables share a frame");
    let settled = steps.last().unwrap();
    assert!(settled.grids.len() > steps[0].grids.len());
    assert_stays_cached(&mut ed);
}

/// A deferred table is drawn as plain source that does not wrap, so its
/// lines keep one display row each, the delimiter line's of no height as in
/// the grid, and every row of the slice keeps its place and height when the
/// table becomes a grid, also for a table above the viewport whose rows are
/// wider than the pane (plain text would wrap them).
#[test]
fn deferred_tables_keep_every_row_where_their_grids_put_it() {
    let _metrics = metrics_test_guard();
    let mut ed = tables_editor(4, CAP_ROWS, true, false);
    ed.keep_wide((0..4).map(|table| header_line(table, CAP_ROWS)));
    // The first table is above the viewport, in the slice's overscan.
    ed.top_line = header_line(1, CAP_ROWS) + 7;
    // The caret in view, so the first slice is the viewport's.
    ed.caret_at(line_start(&ed.text(), ed.top_line));
    let steps = settle_within_budget(&mut ed, 4);
    let first = &steps[0];
    assert!(
        !first.grids.contains(&header_line(0, CAP_ROWS)),
        "the table above the viewport is deferred"
    );
    let settled = steps.last().unwrap();
    assert!(settled.grids.contains(&header_line(0, CAP_ROWS)));
    let slice_lines = first.galley.text().split('\n').count();
    assert_eq!(first.galley.rows.len(), slice_lines, "one row per line");
    for (placed, (_, height)) in first.galley.rows.iter().zip(&first.rows) {
        let start: String = placed
            .glyphs
            .iter()
            .take(4)
            .map(|glyph| glyph.chr)
            .collect();
        assert_eq!(
            *height == 0.0,
            start == "|---",
            "{start}: no height for a delimiter line"
        );
    }
    for step in &steps {
        assert_eq!(step.rows, first.rows, "rows did not move");
    }
}

/// In right-to-left reading order a deferred table is drawn as its source,
/// one row per line, right-aligned like the text around it, as its grid is
/// once laid out.
#[test]
fn deferred_tables_right_to_left_are_right_aligned_source_rows() {
    let _metrics = metrics_test_guard();
    let mut ed = tables_editor(4, CAP_ROWS, false, true);
    ed.right_to_left = true;
    ed.top_line = header_line(1, CAP_ROWS) + 2;
    let steps = settle_within_budget(&mut ed, 4);
    assert!(steps[0].deferred > 0, "the first frame defers a table");
    let slice_lines = steps[0].galley.text().split('\n').count();
    assert_eq!(steps[0].galley.rows.len(), slice_lines, "one row per line");
    for (frame, step) in steps.iter().enumerate() {
        let half_pixel = 0.5 / step.galley.pixels_per_point + 1e-3;
        for (index, row) in step.galley.rows.iter().enumerate() {
            let right = row.pos.x + row.size.x;
            assert!(
                right.abs() <= half_pixel,
                "frame {frame}: row {index} ends at {right}"
            );
        }
    }
}

/// Resizing over settled grids reuses every width and laid-out row: no
/// table work, nothing deferred.
#[test]
fn resizing_over_settled_tables_spends_nothing() {
    let _metrics = metrics_test_guard();
    let mut ed = settled_at_the_caps();
    ed.keep_wide((0..4).map(|table| header_line(table, CAP_ROWS)));
    ed.settle();
    for _ in 0..10 {
        ed.viewport.x -= 20.0;
        let step = step(&mut ed, Vec::new());
        assert_eq!(step.measured, 0);
        assert_eq!(step.cold_cells, 0);
        assert_eq!(step.deferred, 0);
        assert_eq!(step.grids.len(), 3);
    }
}

/// Widths hold at any size of the text: at another zoom or scale every table
/// stays a grid, and only its rows are laid out again. (A cell whose text fits
/// but not the blank after it is measured without that, once.)
#[test]
fn zooming_and_a_new_scale_measure_nothing() {
    let _metrics = metrics_test_guard();
    let mut ed = settled_at_the_caps();
    // Every table in reach of the smallest text is known.
    ed.zoom_to(0.5);
    ed.settle();
    for again in [false, true] {
        for (zoom, scale) in [(1.1, 1.0), (1.2, 1.0), (0.5, 1.0), (4.0, 1.0), (1.0, 1.5)] {
            ed.zoom_to(zoom);
            ed.ctx.set_pixels_per_point(scale);
            let step = step(&mut ed, Vec::new());
            assert_eq!(step.deferred, 0, "{zoom} {scale}");
            assert!(!step.grids.is_empty(), "{zoom} {scale}");
            assert!(!again || step.measured == 0, "{zoom} {scale}");
        }
    }
    ed.settle();
    assert_stays_cached(&mut ed);
}

/// A key pressed in a table drawn as plain source while it waits for the
/// budget follows the plain rules (a typed pipe is written as is): table
/// rules act only on grids this view drew for the current text. Once the
/// table is drawn as a grid, the same key follows the table rules.
#[test]
fn a_key_in_a_deferred_table_follows_what_is_drawn() {
    let _metrics = metrics_test_guard();
    let mut ed = tables_editor(3, CAP_ROWS, false, true);
    let text = ed.text();
    ed.top_line = 20;
    // The caret in the third table, below the viewport (so the first two,
    // nearer the viewport's middle, go first), after a cell's first char.
    let third = header_line(2, CAP_ROWS);
    let caret = cells(&text, third + 2)[0].start + 1;
    ed.caret_at(caret);
    let first = step(&mut ed, Vec::new());
    assert_eq!(first.grids, vec![header_line(0, CAP_ROWS)]);
    // The next frame lays the second table out, the third still waits: the
    // pipe is typed into the third as plain source.
    let pressed = step(&mut ed, vec![egui::Event::Text("|".to_owned())]);
    assert!(!pressed.grids.contains(&third));
    // The text is ASCII: a char index is a byte index.
    let with = |inserted: &str| format!("{}{inserted}{}", &text[..caret], &text[caret..]);
    assert_eq!(ed.text(), with("|"), "a plain pipe, as drawn");
    // Undo, let the table become a grid, and type the pipe again.
    ed.press_with(egui::Key::Z, egui::Modifiers::COMMAND);
    assert_eq!(ed.text(), text);
    let steps = settle_within_budget(&mut ed, 4);
    assert!(steps.last().unwrap().grids.contains(&third));
    ed.caret_at(caret);
    ed.type_text("|");
    assert_eq!(ed.text(), with("\\|"), "an escaped pipe in the grid");
}
