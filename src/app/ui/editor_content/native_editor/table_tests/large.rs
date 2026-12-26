//! Tables of thousands of cells: their columns are as wide as cells far
//! outside the view need, no cell runs over a grid line, and a command that
//! changes every row is one undo step after which the table is still drawn.
use super::super::layout::estimated_cells_in_frame;
use super::commands::{available, command, undo};
use super::support::{
    Ed, SCALES, cells, line_start, metrics_guard, pipe_columns, proportional_grid,
};
use crate::app::domain::markdown::TableCommand;
use eframe::egui;
use std::fmt::Write as _;

/// Texts whose glyphs are kerned, joined, or in a fallback font.
const TEXTS: [&str; 6] = ["AVATAR To. Wa", "office ffi", "東京", "é", "🦀👨‍👩‍👧", "x"];

/// A table of `rows` rows after a line and a blank line; the first cell of
/// row `widest` is by far the widest.
fn table(rows: usize, widest: usize) -> String {
    let mut text = String::from("Intro\n\n| No | Text | Same |\n|---|---|---|\n");
    for row in 2..rows {
        let filler = if row == widest { " and much more" } else { "" };
        let word = TEXTS[row % TEXTS.len()];
        let _ = writeln!(text, "| {row}{filler} | {word} {row} | same |");
    }
    text.push_str("\nAfter\n");
    text
}

/// The pipes of the rows drawn, which are the same in each.
fn pipes_of(galley: &egui::Galley, context: &str) -> Vec<f32> {
    let rows = pipe_columns(galley);
    assert!(rows.len() > 5, "{context}: rows of the table");
    for row in &rows {
        assert_eq!(row.len(), 4, "{context}");
        for (x, first) in row.iter().zip(&rows[0]) {
            assert!((x - first).abs() < 0.51, "{context}: {row:?} {:?}", rows[0]);
        }
    }
    for row in &galley.rows {
        for pair in row.glyphs.windows(2).filter(|pair| pair[1].chr == '|') {
            let end = pair[0].pos.x + pair[0].advance_width;
            assert!(end <= pair[1].pos.x + 0.01, "{context}: over a grid line");
        }
    }
    rows.into_iter().next().unwrap()
}

#[test]
fn no_cell_of_a_large_table_runs_over_a_grid_line() {
    let _metrics = metrics_guard();
    let text = table(900, 700);
    for scale in SCALES {
        let (mut ed, _) = proportional_grid(&text, scale, false);
        for top_line in [0, 300, 690, 870, 0] {
            ed.top_line = top_line;
            let frame = ed.settle();
            pipes_of(&frame.galley, &format!("scale {scale}, line {top_line}"));
        }
    }
}

/// Two large tables that come into view together become grids one after the
/// other: the columns of the second are not worked out in the same frame.
#[test]
fn the_columns_of_large_tables_are_worked_out_in_different_frames() {
    let _metrics = metrics_guard();
    super::super::forget_table_widths();
    let text = format!("{}\n{}", table(2_000, 9), table(2_001, 9));
    let mut ed = Ed::new(&text, true);
    ed.top_line = 1_990;
    ed.caret_at(line_start(&text, 1_995));
    let mut estimated = Vec::new();
    for _ in 0..4 {
        let number = ed.ctx.cumulative_frame_nr();
        let _ = ed.frame(Vec::new());
        estimated.push(estimated_cells_in_frame(&ed.ctx, number));
    }
    let mut worked: Vec<usize> = estimated.into_iter().filter(|cells| *cells > 0).collect();
    worked.sort_unstable();
    assert_eq!(
        worked,
        [2_000 * 3, 2_001 * 3],
        "each once, in a frame of its own"
    );
    assert_eq!(ed.parts().map_or(0, |parts| parts.tables.len()), 2);
}

/// The widths come from every row, not from those drawn: scrolling to the
/// widest cell does not move a column, and changing it does.
#[test]
fn columns_of_a_large_table_stay_while_it_is_scrolled() {
    let _metrics = metrics_guard();
    let text = table(900, 700).replace("👨‍👩‍👧", "").replace("ffi", "");
    let mut ed = Ed::new(&text, true);
    let mut seen = Vec::new();
    for top_line in [0, 690, 300] {
        ed.top_line = top_line;
        let frame = ed.settle();
        seen.push(pipes_of(&frame.galley, &format!("line {top_line}")));
    }
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[0], seen[2]);
    let at = line_start(&text, 702) + 3;
    ed.buffer.document_mut().insert_direct(at, &"w".repeat(30));
    ed.top_line = 0;
    let frame = ed.settle();
    let wider = pipes_of(&frame.galley, "after an edit out of view");
    assert!(wider[1] > seen[0][1] + 50.0, "{wider:?} {:?}", seen[0]);
}

#[test]
fn a_column_command_on_thousands_of_rows_is_one_step_and_keeps_the_grid() {
    let _metrics = metrics_guard();
    let text = table(5_000, 9);
    for (table_command, new_cell) in [
        (TableCommand::InsertColumnRight, true),
        (TableCommand::DeleteColumn, false),
    ] {
        let mut ed = Ed::new(&text, true);
        ed.top_line = 2_000;
        ed.settle();
        let caret = cells(&text, 2_010)[1].start + 1;
        ed.caret_at(caret);
        ed.settle();
        let depth = ed.undo_depth();
        assert!(command(&mut ed, table_command));
        assert_eq!(ed.undo_depth(), depth + 1);
        let fences = |ed: &Ed| {
            let fences = ed.fences.as_ref().unwrap();
            fences.borrow().index().needs_scan()
        };
        assert!(available(&mut ed).is_some(), "still a table");
        assert!(!fences(&ed), "nothing is scanned again");
        let expected: Vec<String> = text
            .split('\n')
            .map(|line| {
                let mut parts: Vec<&str> = line.split('|').collect();
                match (parts.len(), new_cell) {
                    (5, true) if line.starts_with("|-") => parts.insert(3, "---"),
                    (5, true) => parts.insert(3, "  "),
                    (5, false) => drop(parts.remove(2)),
                    _ => {}
                }
                parts.join("|")
            })
            .collect();
        assert_eq!(ed.text(), expected.join("\n"));
        ed.settle();
        assert!(ed.parts().is_some(), "a grid after {table_command:?}");
        assert!(undo(&mut ed).is_some());
        assert_eq!(ed.text(), text);
        ed.settle();
        assert!(ed.parts().is_some(), "a grid after undo");
        assert!(!fences(&ed), "nor after undo");
    }
}
