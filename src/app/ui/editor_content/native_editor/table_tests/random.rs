//! Randomised: sequences of keys, text, pastes and in-cell selections
//! inside a grid never change a row's cell count or the delimiter row, and
//! the table stays a grid, on owned and store-bound buffers.
use super::support::{Ed, cells, key_event, metrics_guard};
use crate::app::domain::markdown::GridRow;
use eframe::egui::{self, Key, Modifiers};

pub(super) const TEXT: &str =
    "Notes\n\n| Name | Qty | Note |\n|:---|---:|---|\n| a\\|b | 1 | x |\n|c|  | y z |\n\nAfter\n";
const FIRST: usize = 2;
const COLUMNS: usize = 3;
const DELIMITER: &str = "|:---|---:|---|";
const STEPS: usize = 160;

/// A small generator, so every run makes the same sequence.
pub(super) struct Lcg(pub(super) u64);

impl Lcg {
    pub(super) fn below(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % bound.max(1)
    }
}

const TEXTS: &[&str] = &["a", "|", "\\", "é", " ", "x|y", "\\|", "東"];
const PASTES: &[&str] = &["p|q\nr", "\\", "a\r\nb|", "|\\|"];
const DELETIONS: &[(Key, Modifiers)] = &[
    (Key::Backspace, Modifiers::NONE),
    (Key::Delete, Modifiers::NONE),
    (Key::Backspace, Modifiers::CTRL),
    (Key::Delete, Modifiers::CTRL),
];
const KEYS: &[(Key, Modifiers)] = &[
    (Key::ArrowLeft, Modifiers::NONE),
    (Key::ArrowRight, Modifiers::NONE),
    (Key::ArrowUp, Modifiers::NONE),
    (Key::ArrowDown, Modifiers::NONE),
    (Key::ArrowLeft, Modifiers::CTRL),
    (Key::ArrowRight, Modifiers::CTRL),
    (Key::Home, Modifiers::NONE),
    (Key::End, Modifiers::NONE),
    (Key::Tab, Modifiers::NONE),
    (Key::Tab, Modifiers::SHIFT),
    (Key::Enter, Modifiers::NONE),
    (Key::Backspace, Modifiers::NONE),
    (Key::Delete, Modifiers::NONE),
    (Key::Backspace, Modifiers::CTRL),
    (Key::Delete, Modifiers::CTRL),
];

/// The table's rows in `text`: from its header to the blank line after it.
fn table_rows(text: &str) -> Vec<&str> {
    text.split('\n')
        .skip(FIRST)
        .take_while(|line| !line.trim().is_empty())
        .collect()
}

/// One random event; with `edits_only`, none that can move the caret out
/// of the table (several events in one frame), so the sequence stays inside.
pub(super) fn random_event(rng: &mut Lcg, edits_only: bool) -> egui::Event {
    match rng.below(10) {
        0..=2 => egui::Event::Text(TEXTS[rng.below(TEXTS.len())].to_owned()),
        3 => egui::Event::Paste(PASTES[rng.below(PASTES.len())].to_owned()),
        4 => egui::Event::Cut,
        _ if edits_only => {
            let (key, modifiers) = DELETIONS[rng.below(DELETIONS.len())];
            key_event(key, modifiers)
        }
        _ => {
            let (key, modifiers) = KEYS[rng.below(KEYS.len())];
            key_event(key, modifiers)
        }
    }
}

/// Puts the caret, or a selection inside one cell, in a random cell, as a
/// click or a drag inside the cell would.
fn place_in_a_cell(ed: &mut Ed, rng: &mut Lcg) {
    let text = ed.text();
    let rows = table_rows(&text).len();
    let row = [0, 2 + rng.below(rows - 2)][rng.below(2)];
    let cell = cells(&text, FIRST + row)[rng.below(COLUMNS)].clone();
    let span = cell.len() + 1;
    let (a, b) = (cell.start + rng.below(span), cell.start + rng.below(span));
    if rng.below(3) == 0 {
        ed.select(a, b);
    } else {
        ed.caret_at(a);
    }
}

pub(super) fn caret_in_table(ed: &Ed) -> bool {
    let text = ed.text();
    let first = super::support::line_start(&text, FIRST);
    let rows = table_rows(&text);
    let end = first
        + rows
            .iter()
            .map(|row| row.chars().count() + 1)
            .sum::<usize>();
    let selection = ed.selection();
    first <= selection.start && selection.end < end
}

fn run(mut ed: Ed, seed: u64) {
    ed.viewport = egui::vec2(1150.0, 800.0);
    ed.settle();
    let mut rng = Lcg(seed);
    for step in 0..STEPS {
        if !caret_in_table(&ed) || rng.below(6) == 0 {
            place_in_a_cell(&mut ed, &mut rng);
        }
        let count = 1 + rng.below(3);
        let events: Vec<egui::Event> = (0..count)
            .map(|_| random_event(&mut rng, count > 1))
            .collect();
        let _ = ed.send(events.clone());
        let text = ed.text();
        let rows = table_rows(&text);
        assert!(rows.len() >= 3, "step {step} {events:?}: {text:?}");
        assert_eq!(rows[1], DELIMITER, "step {step} {events:?}");
        for row in &rows {
            let parsed = GridRow::parse(row);
            assert_eq!(
                parsed.map(|row| row.cells().len()),
                Some(COLUMNS),
                "step {step} {events:?}: {row:?}"
            );
        }
        assert!(
            ed.parts().is_some_and(|parts| parts.tables.len() == 1),
            "step {step} {events:?}: still a grid: {text:?}"
        );
    }
}

#[test]
fn random_input_inside_a_table_keeps_it_a_grid() {
    let _metrics = metrics_guard();
    for seed in [1, 7, 42] {
        run(Ed::new(TEXT, true), seed);
    }
}

#[test]
fn random_input_inside_a_store_bound_table_keeps_it_a_grid() {
    let _metrics = metrics_guard();
    run(Ed::stored(TEXT, true), 99);
}
