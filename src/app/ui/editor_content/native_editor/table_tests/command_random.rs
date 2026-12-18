//! Randomised: row and column commands mixed with keys, text, pastes and
//! in-cell selections keep every row's cell count equal, the delimiter row
//! valid and the table a grid, on owned and store-bound buffers.
use super::commands::{command, grid_shape, table_lines};
use super::random::{TEXT, caret_in_table, random_event};
use super::support::{Ed, line_start, metrics_guard};
use crate::app::app_state::test_support::Lcg;
use crate::app::domain::markdown::{GridRow, TableCommand};
use eframe::egui;

/// Document line of the table's header row in [`TEXT`].
const FIRST: usize = 2;
const STEPS: usize = 160;

/// Puts the caret, or a selection inside one cell, in a random cell of the
/// header or a body row.
fn place_in_a_cell(ed: &mut Ed, rng: &mut Lcg) {
    let text = ed.text();
    let rows = table_lines(&text).len();
    let row = if rows > 2 && rng.below(2) == 0 {
        2 + rng.below(rows - 2)
    } else {
        0
    };
    let line = text.split('\n').nth(FIRST + row).unwrap_or_default();
    let Some(parsed) = GridRow::parse(line) else {
        return;
    };
    let cell = parsed.cells()[rng.below(parsed.cells().len())]
        .chars
        .clone();
    let start = line_start(&text, FIRST + row);
    let span = cell.len() + 1;
    let (a, b) = (cell.start + rng.below(span), cell.start + rng.below(span));
    if rng.below(3) == 0 {
        ed.select(start + a, start + b);
    } else {
        ed.caret_at(start + a);
    }
}

fn run(mut ed: Ed, seed: u64) {
    ed.viewport = egui::vec2(1150.0, 800.0);
    ed.settle();
    let mut rng = Lcg(seed);
    let mut applied = 0;
    for step in 0..STEPS {
        if !caret_in_table(&ed) || rng.below(6) == 0 {
            place_in_a_cell(&mut ed, &mut rng);
            ed.settle();
        }
        let done = if rng.below(3) == 0 {
            let table_command = TableCommand::ALL[rng.below(TableCommand::ALL.len())];
            applied += usize::from(command(&mut ed, table_command));
            ed.settle();
            format!("{table_command:?}")
        } else {
            let count = 1 + rng.below(3);
            let events: Vec<egui::Event> = (0..count)
                .map(|_| random_event(&mut rng, count > 1))
                .collect();
            let _ = ed.send(events.clone());
            format!("{events:?}")
        };
        let text = ed.text();
        let (rows, _) = grid_shape(&text);
        assert!(rows >= 2, "step {step} {done}: {text:?}");
        assert!(
            ed.parts().is_some_and(|parts| parts.tables.len() == 1),
            "step {step} {done}: still a grid: {text:?}"
        );
    }
    assert!(
        applied > STEPS / 8,
        "seed {seed}: {applied} commands applied"
    );
}

#[test]
fn random_commands_and_input_keep_the_table_a_grid() {
    let _metrics = metrics_guard();
    for seed in [3, 11, 58] {
        run(Ed::new(TEXT, true), seed);
    }
}

#[test]
fn random_commands_and_input_keep_a_store_bound_table_a_grid() {
    let _metrics = metrics_guard();
    run(Ed::stored(TEXT, true), 23);
}
