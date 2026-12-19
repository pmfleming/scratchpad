//! Scrolling past grids, whose hidden delimiter rows take no room: the
//! text below a grid sits a row higher than its line, and the slice's
//! galley is drawn lower by the hidden rows above the view, so the line the
//! view is scrolled to is at its top, with Markdown on or off.
use super::support::{Ed, SCALES, line_of, line_start, metrics_guard};
use crate::app::ui::scrolling::DisplayRow;
use eframe::egui;
use std::fmt::Write as _;

/// Small grids one after another, a header-only one, then plain lines.
fn text() -> String {
    let mut text = String::from("Intro\n\n");
    for table in 0..12 {
        let _ = write!(text, "| t{table} | b |\n|---|---|\n| x | y |\n\n");
    }
    text.push_str("| only | header |\n|---|---|\n\n");
    for line in 0..40 {
        let _ = writeln!(text, "Filler line {line}.");
    }
    text
}

/// Whether document line `line` of `text` is a delimiter line.
fn hidden(text: &str, line: usize) -> bool {
    text.lines()
        .nth(line)
        .is_some_and(|text| text == "|---|---|")
}

/// Content y of the top of document line `line` in the last snapshot.
fn line_top(ed: &Ed, line: usize) -> Option<f32> {
    let snapshot = ed.snapshot();
    (0..snapshot.row_count())
        .map(DisplayRow)
        .find(|row| snapshot.logical_line_for(*row) == Some(line as u32))
        .and_then(|row| snapshot.row_top(row))
}

fn row_height(ed: &Ed) -> f32 {
    ed.snapshot().row_height()
}

/// Content y of the top of every line from 0 to 60 that is not hidden,
/// scrolled to it, at `scale`.
fn scrolled_tops(text: &str, markdown: bool, scale: f32) -> Vec<f32> {
    let mut ed = Ed::new(text, markdown);
    ed.ctx.set_pixels_per_point(scale);
    ed.settle();
    assert_eq!(ed.parts().is_some(), markdown, "{scale}: a grid");
    (0..60)
        .filter(|line| !hidden(text, *line))
        .map(|line| {
            ed.top_line = line;
            ed.settle();
            line_top(&ed, line).unwrap()
        })
        .collect()
}

/// Scrolled to a line, that line is at the top of the view exactly where it
/// is with Markdown off (within the rounding of rows to pixels), so turning Markdown on or off, or grids above the
/// view becoming grids, keeps the first line in view where it was.
#[test]
fn the_line_scrolled_to_is_where_plain_text_puts_it() {
    let _metrics = metrics_guard();
    let text = text();
    for scale in SCALES {
        let plain = scrolled_tops(&text, false, scale);
        let grids = scrolled_tops(&text, true, scale);
        for (index, (grid, plain)) in grids.iter().zip(&plain).enumerate() {
            assert!(
                (grid - plain).abs() <= 0.5 / scale,
                "{scale}: the {index}th line at {grid}, plain {plain}"
            );
        }
    }
}

/// Scrolled a quarter row at a time across the grids, a line in view moves
/// up by at most the scroll step, and down by no more than plain text moves
/// when the slice moves (its rows are rounded to pixels, the scroll step is
/// not).
#[test]
fn scrolling_down_never_moves_a_row_down() {
    let _metrics = metrics_guard();
    let text = text();
    let watched = line_of(&text, line_start(&text, 50));
    let mut ed = Ed::new(&text, true);
    let frame = ed.settle();
    let height = row_height(&ed);
    let laid = frame.galley.rows[0].rect().height();
    let slack = (laid - height).abs() + 1e-3;
    let mut last: Option<f32> = None;
    for step in 0..160 {
        let rows = step as f32 / 4.0;
        ed.top_line = rows.floor() as usize;
        ed.top_rows = rows.fract();
        ed.settle();
        assert!(ed.parts().is_some(), "step {step}: grids");
        let top = line_top(&ed, watched).unwrap() - rows * height;
        if let Some(last) = last {
            assert!(
                top <= last + slack,
                "step {step}: line {watched} moved down"
            );
            assert!(
                last - top <= laid / 4.0 + slack,
                "step {step}: moved too far"
            );
        }
        last = Some(top);
    }
}

/// After scrolling past several grids a click lands on the row under the
/// pointer, by the rows drawn.
#[test]
fn clicks_after_scrolling_past_grids_land_on_the_row_under_the_pointer() {
    let _metrics = metrics_guard();
    let text = text();
    let mut ed = Ed::new(&text, true);
    ed.settle();
    for top in [9, 22, 30] {
        ed.top_line = top;
        let frame = ed.settle();
        for line in (top..top + 12).filter(|line| !hidden(&text, *line)) {
            let start = line_start(&text, line);
            let snapshot_start = ed.snapshot().row_char_range(DisplayRow(0)).unwrap().start;
            let local = start - snapshot_start as usize;
            let row = frame
                .galley
                .layout_from_cursor(egui::text::CCursor::new(local))
                .row;
            let placed = &frame.galley.rows[row];
            let pos = frame.origin + egui::vec2(2.0, placed.rect().center().y);
            for _ in 0..30 {
                let _ = ed.frame(Vec::new());
            }
            ed.click(pos);
            assert_eq!(line_of(&text, ed.cursor()), line, "scrolled to {top}");
        }
    }
}
