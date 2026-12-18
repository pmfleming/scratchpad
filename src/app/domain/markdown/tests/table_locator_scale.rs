//! The table locator with thousands of tables cached: the work of one
//! keystroke in a cell stays bounded, and its memory charge stays exact.
//! The tables charge more than the global table budget that other Markdown
//! tests lay out within, so these tests hold the metrics lock exclusively.
use super::support::scan;
use crate::app::capacity_metrics::metrics_test_guard;
use crate::app::domain::TextDocument;
use crate::app::domain::markdown::table_locator::take_table_visits;
use crate::app::domain::markdown::{DocumentFences, FenceIndexStatus, SliceLines};
use std::ops::Range;

const TABLE: &str = "| key | value |\n|---|---|\n| a | 1 |\n\n";
const TABLES: usize = 2_000;

fn started(document: &mut TextDocument) -> DocumentFences {
    let mut fences = DocumentFences::start(document);
    scan(fences.index_mut(), document, 1 << 20);
    assert_eq!(fences.index().status(), FenceIndexStatus::Complete);
    fences
}

/// Looks up document lines `lines` as a slice.
fn lookup(fences: &mut DocumentFences, document: &TextDocument, lines: Range<usize>) -> usize {
    let text = document.extract_text();
    let slice: Vec<&str> = text
        .split('\n')
        .skip(lines.start)
        .take(lines.len())
        .collect();
    fences
        .grid_tables(
            document.piece_tree(),
            SliceLines {
                text: &slice.join("\n"),
                first_line: lines.start,
            },
        )
        .len()
}

#[test]
fn typing_in_one_cell_visits_only_the_tables_it_meets() {
    let _metrics = metrics_test_guard();
    let mut document = TextDocument::new(TABLE.repeat(TABLES));
    let mut fences = started(&mut document);
    let lines = document.piece_tree().metrics().newlines + 1;
    assert_eq!(lookup(&mut fences, &document, 0..lines), TABLES);
    let at = document.piece_tree().line_lookup(2).0 + 3;
    for (step, typed) in ["x", "y", "z"].into_iter().enumerate() {
        document.insert_direct(at + step, typed);
        take_table_visits();
        fences.catch_up(&mut document);
        assert_eq!(lookup(&mut fences, &document, 0..80), 20);
        assert!(fences.table_at_line(document.piece_tree(), 2).is_some());
        let visits = take_table_visits();
        assert!(visits <= 64, "one keystroke visited {visits} cached tables");
    }
}

/// A small generator, so the sequence is the same on every run.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % bound.max(1)
    }
}

const EDITS: &[&str] = &[
    "x",
    "|",
    "\n",
    "\n\n",
    "| 1 | 2 |\n",
    "\n| h | i |\n|---|---|\n| 3 | 4 |\n\n",
];

/// After every step of a scripted random sequence (lookups of random
/// slices, edits of every kind, tables held by a "layout" so that changing
/// them copies them, memory pressure), the locator's running charge equals
/// a count from scratch.
#[test]
fn the_running_charge_equals_a_recount_after_random_operations() {
    let _metrics = metrics_test_guard();
    let mut document = TextDocument::new(TABLE.repeat(300));
    let mut fences = started(&mut document);
    let mut random = Lcg(17);
    let mut held = Vec::new();
    for step in 0..600 {
        let lines = document.piece_tree().metrics().newlines + 1;
        match random.below(6) {
            0 | 1 => {
                let start = random.below(lines);
                let end = (start + 1 + random.below(120)).min(lines);
                let text = document.extract_text();
                let slice: Vec<&str> = text.split('\n').skip(start).take(end - start).collect();
                held.extend(fences.grid_tables(
                    document.piece_tree(),
                    SliceLines {
                        text: &slice.join("\n"),
                        first_line: start,
                    },
                ));
            }
            2 => held.clear(),
            3 if step % 50 == 3 => {
                let cap = usize::try_from(crate::app::memory_budget::MARKDOWN_TABLES_BUDGET_BYTES)
                    .unwrap()
                    + 1;
                crate::app::memory_budget::record_alloc(
                    crate::app::memory_budget::BudgetCategory::MarkdownTables,
                    cap,
                );
                let _ = lookup(&mut fences, &document, 0..lines.min(40));
                crate::app::memory_budget::record_free(
                    crate::app::memory_budget::BudgetCategory::MarkdownTables,
                    cap,
                );
            }
            _ => {
                let at = random.below(document.piece_tree().len_chars());
                if random.below(3) == 0 && at < document.piece_tree().len_chars() {
                    document.delete_char_range_direct(at..at + 1);
                } else {
                    document.insert_direct(at, EDITS[random.below(EDITS.len())]);
                }
                fences.catch_up(&mut document);
            }
        }
        let locator = fences.tables();
        assert_eq!(
            locator.charged_bytes(),
            locator.recounted_bytes(),
            "step {step}"
        );
    }
}
