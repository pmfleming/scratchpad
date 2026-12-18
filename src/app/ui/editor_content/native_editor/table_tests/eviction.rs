//! A grid the view drew for the current text stays under table rules after
//! the locator evicts its table (memory pressure, or another view's
//! lookups): input never treats the missing proof as permission to edit the
//! hidden source as plain text. It is proven again when the budget allows;
//! otherwise the event is refused and the drawing invalidated, so the next
//! frame shows the truth.
use super::super::{MenuTableEdit, MenuTableOutcome, apply_table_command, table_edit_from_menu};
use super::support::{Ed, cells, key_event};
use crate::app::capacity_metrics::metrics_test_guard;
use crate::app::domain::markdown::{SliceLines, TableCommand};
use crate::app::memory_budget::{self, BudgetCategory, MARKDOWN_TABLES_BUDGET_BYTES};
use eframe::egui::{Key, Modifiers};

/// Document line of the far-away slice another view looks at.
const FAR_LINE: usize = 150;

fn text() -> String {
    format!(
        "| h | v |\n|---|---|\n| a | b |\n\n{}",
        "prose\n".repeat(200)
    )
}

/// Holds the table budget over its cap while alive. The global budget is
/// what every other Markdown test lays its tables out within, so the tests
/// here hold the metrics lock exclusively.
struct Pressure;

impl Pressure {
    fn on() -> Self {
        memory_budget::record_alloc(
            BudgetCategory::MarkdownTables,
            usize::try_from(MARKDOWN_TABLES_BUDGET_BYTES).unwrap() + 1,
        );
        Self
    }
}

impl Drop for Pressure {
    fn drop(&mut self) {
        memory_budget::record_free(
            BudgetCategory::MarkdownTables,
            usize::try_from(MARKDOWN_TABLES_BUDGET_BYTES).unwrap() + 1,
        );
    }
}

/// A view with the grid drawn.
fn drawn(text: &str) -> Ed {
    let mut ed = Ed::new(text, true);
    ed.settle();
    assert!(ed.parts().is_some_and(|parts| parts.tables.len() == 1));
    ed
}

/// The caret in the header cell `h`, then (under memory pressure) a lookup
/// of a distant slice through the same locator, as a second view makes: it
/// evicts the table this view drew.
fn evicted(ed: &mut Ed, text: &str) {
    ed.caret_at(cells(text, 0)[0].start + 2);
    let fences = ed.fences.as_ref().unwrap();
    let _ = fences.borrow_mut().grid_tables(
        ed.buffer.document().piece_tree(),
        SliceLines {
            text: "prose",
            first_line: FAR_LINE,
        },
    );
}

#[test]
fn enter_in_an_evicted_drawn_grid_never_splits_the_row() {
    let _metrics = metrics_test_guard();
    let text = text();
    let mut ed = drawn(&text);
    let _pressure = Pressure::on();
    evicted(&mut ed, &text);
    let _ = ed.frame(vec![key_event(Key::Enter, Modifiers::NONE)]);
    assert_eq!(
        ed.text(),
        text,
        "the hidden source was edited as plain text"
    );
    // The drawing is invalidated: the next frame lays the slice out again,
    // as plain source while the table cannot be proven.
    let _ = ed.frame(Vec::new());
    assert!(ed.parts().is_none(), "unprovable: drawn as plain source");
}

#[test]
fn an_evicted_table_is_proven_again_when_the_budget_allows() {
    let _metrics = metrics_test_guard();
    let text = text();
    let mut ed = drawn(&text);
    {
        let _pressure = Pressure::on();
        evicted(&mut ed, &text);
    }
    // The drawing is the cached one; the proof is gone but can be redone.
    ed.press(&[Key::Enter]);
    assert_eq!(ed.text(), text);
    assert!(cells(&text, 2)[0].contains(&ed.cursor()));
}

#[test]
fn menu_edits_and_commands_in_an_evicted_drawn_grid_are_refused() {
    let _metrics = metrics_test_guard();
    let text = text();
    let mut ed = drawn(&text);
    let _pressure = Pressure::on();
    evicted(&mut ed, &text);
    let fences = ed.fences.as_ref().unwrap();
    let outcome = table_edit_from_menu(
        &mut ed.buffer,
        &mut ed.view,
        &mut fences.borrow_mut(),
        MenuTableEdit::Insert("\n"),
    );
    assert_eq!(outcome, MenuTableOutcome::Refused);
    for command in TableCommand::ALL {
        let applied = apply_table_command(
            &mut ed.buffer,
            &mut ed.view,
            &mut fences.borrow_mut(),
            command,
        );
        assert!(!applied, "{command:?}");
    }
    assert_eq!(ed.text(), text);
}

/// A slice laid out while the table budget was spent shows its table as
/// plain source; once memory is freed below the budget the next frame shows
/// the grid, without an edit. While the budget stays spent, the plain
/// layout is kept: no frame lays the slice out again.
#[test]
fn a_table_laid_out_under_memory_pressure_becomes_a_grid_once_memory_is_freed() {
    let _metrics = metrics_test_guard();
    let text = text();
    let mut ed = Ed::new(&text, true);
    let pressure = Pressure::on();
    ed.settle();
    assert!(
        ed.view.drawn_grids.is_none(),
        "plain while the budget is spent"
    );
    let misses = crate::app::capacity_metrics::capacity_metrics_snapshot().layout_cache_miss_count;
    for _ in 0..5 {
        let _ = ed.frame(Vec::new());
    }
    let after = crate::app::capacity_metrics::capacity_metrics_snapshot().layout_cache_miss_count;
    assert_eq!(
        after, misses,
        "not laid out again while the budget is spent"
    );
    assert!(ed.view.drawn_grids.is_none());
    drop(pressure);
    let _ = ed.frame(Vec::new());
    let drawn = ed
        .view
        .drawn_grids
        .as_ref()
        .map(|(_, parts)| parts.tables.len());
    assert_eq!(drawn, Some(1), "a grid once memory is freed");
}
