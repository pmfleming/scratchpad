//! Column widths of a large table, without shaping its text.
//!
//! Shaping a cell to measure it takes microseconds: too long for thousands
//! of cells in one frame. A large table's column is instead as wide as its
//! widest cell by the sum of the cells' glyph advances, which is a cell's
//! width but for kerning and joined letters, and at least as wide as each
//! of its cells that were shown, whose text is shaped anyway. So a cell
//! never runs over the grid line beside it, and scrolling widens a column
//! only where shaping made a cell wider than its glyphs.
//!
//! The widths are kept per block of rows (see `domain::markdown::RowBlock`):
//! typing in one cell adds up one block again, scrolling none.
use super::measure::{cached_width, text_key};
use crate::app::domain::markdown::{GridRow, GridTable, RowBlock};
use crate::app::memory_budget::{self, BudgetCategory};
use eframe::egui;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

/// Blocks in each half of the cache: several of the largest tables.
const MAX_BLOCKS: usize = 1 << 13;
/// Fonts whose ASCII advances are kept.
const MAX_FONTS: usize = 16;
/// Budget charge of a block's widths, besides the widths.
const BLOCK_BYTES: usize = 48;

thread_local! {
    static CACHE: RefCell<BlockWidths> = RefCell::new(BlockWidths::default());
}

type Widths = Box<[f32]>;

/// A block's id and its font and scale.
type BlockKey = (u64, u64);

/// The widest cell of each column of the blocks drawn lately. A full
/// `recent` half replaces the other one, so what is in use stays.
#[derive(Default)]
struct BlockWidths {
    /// The advances of the ASCII characters in each font used.
    ascii: FxHashMap<u64, Rc<[f32]>>,
    recent: FxHashMap<BlockKey, Widths>,
    older: FxHashMap<BlockKey, Widths>,
}

/// Adds up glyph advances in one font.
struct Advances<'a> {
    ui: &'a egui::Ui,
    font: &'a egui::FontId,
    ascii: Rc<[f32]>,
}

/// What the widths of a table's columns are now.
pub(super) struct Estimate {
    pub(super) widest: Vec<f32>,
    /// Cells added up for it.
    pub(super) cells: usize,
    /// Cells of the rows shown that are still to be shaped; all of the table
    /// if some were to be added up and may not be.
    pub(super) missing: usize,
}

/// The widest cell of each column of `table`, whose rows `shown` are to be
/// drawn. `may_add`: cells not added up yet may be.
pub(super) fn widest_cells(
    ui: &egui::Ui,
    table: &GridTable,
    shown: &Range<usize>,
    font: &egui::FontId,
    may_add: bool,
) -> Estimate {
    let pixels_per_point = ui.ctx().pixels_per_point();
    CACHE.with_borrow_mut(|cache| {
        let key = text_key("", font, pixels_per_point);
        let advances = cache.advances(key, ui, font);
        let mut estimate = Estimate {
            widest: vec![0.0; table.columns()],
            cells: 0,
            missing: 0,
        };
        let shaped = |text: &str| cached_width(text, font, pixels_per_point);
        let mut first_row = 0;
        for block in table.rows().blocks() {
            let rows = first_row..first_row + block.rows().len();
            first_row = rows.end;
            let block_key = (block.id(), key);
            let known = cache.take(block_key);
            if known.is_none() && !may_add {
                estimate.missing = table.rows().len() * table.columns();
                break;
            }
            let mut widths = known.unwrap_or_else(|| {
                estimate.cells += rows.len() * table.columns();
                advances.new_widths(block, table.columns())
            });
            let shown = shown.start.max(rows.start)..shown.end.min(rows.end);
            let shown = shown.map(|row| &block.rows()[row - rows.start]);
            let missing = shown.map(|row| widen(&mut widths, row, shaped));
            estimate.missing += missing.sum::<usize>();
            for (widest, width) in estimate.widest.iter_mut().zip(&widths) {
                *widest = widest.max(*width);
            }
            cache.keep(block_key, widths);
        }
        estimate
    })
}

/// Makes `widths` those of the cells of `row` at least, as far as `shaped`
/// knows them. Returns how many it does not know.
fn widen(widths: &mut [f32], row: &GridRow, shaped: impl Fn(&str) -> Option<f32>) -> usize {
    let mut unknown = 0;
    for (column, width) in widths.iter_mut().enumerate() {
        match shaped(row.cell_text(column).unwrap_or_default()) {
            Some(shaped) => *width = width.max(shaped),
            None => unknown += 1,
        }
    }
    unknown
}

impl BlockWidths {
    /// The advances of `font`, whose key is `key`.
    fn advances<'a>(&mut self, key: u64, ui: &'a egui::Ui, font: &'a egui::FontId) -> Advances<'a> {
        if self.ascii.len() >= MAX_FONTS && !self.ascii.contains_key(&key) {
            self.ascii.clear();
        }
        let ascii = self.ascii.entry(key).or_insert_with(|| {
            ui.fonts_mut(|fonts| {
                (0..128_u8)
                    .map(|byte| fonts.glyph_width(font, char::from(byte)))
                    .collect()
            })
        });
        let ascii = Rc::clone(ascii);
        Advances { ui, font, ascii }
    }

    fn take(&mut self, key: BlockKey) -> Option<Widths> {
        self.recent.remove(&key).or_else(|| self.older.remove(&key))
    }

    fn keep(&mut self, key: BlockKey, widths: Widths) {
        if self.recent.len() >= MAX_BLOCKS {
            let recent = std::mem::take(&mut self.recent);
            release(&std::mem::replace(&mut self.older, recent));
        }
        self.recent.insert(key, widths);
    }

    fn clear(&mut self) {
        self.ascii.clear();
        release(&std::mem::take(&mut self.recent));
        release(&std::mem::take(&mut self.older));
    }
}

fn charge(widths: &Widths) -> usize {
    BLOCK_BYTES + std::mem::size_of_val::<[f32]>(widths)
}

fn release(blocks: &FxHashMap<BlockKey, Widths>) {
    let bytes = blocks.values().map(charge).sum();
    memory_budget::record_free(BudgetCategory::MarkdownTables, bytes);
}

impl Advances<'_> {
    /// The widths to keep for `block`, added up now.
    fn new_widths(&self, block: &RowBlock, columns: usize) -> Widths {
        let widths = self.widest(block, columns);
        memory_budget::record_alloc(BudgetCategory::MarkdownTables, charge(&widths));
        widths
    }

    /// The widest cell of each column of `block`.
    fn widest(&self, block: &RowBlock, columns: usize) -> Widths {
        let mut widest = vec![0.0_f32; columns].into_boxed_slice();
        for row in block.rows() {
            for (column, widest) in widest.iter_mut().enumerate() {
                let text = row.cell_text(column).unwrap_or_default();
                *widest = widest.max(self.sum(text));
            }
        }
        widest
    }

    /// The summed advances of the glyphs of `text`.
    fn sum(&self, text: &str) -> f32 {
        let ascii = |byte: u8| self.ascii.get(usize::from(byte)).copied();
        if text.is_ascii() {
            return text.bytes().filter_map(ascii).sum();
        }
        self.ui.fonts_mut(|fonts| {
            text.chars()
                .map(|char| {
                    let known = u8::try_from(char).ok().and_then(ascii);
                    known.unwrap_or_else(|| fonts.glyph_width(self.font, char))
                })
                .sum()
        })
    }
}

/// Forgets every width: the fonts changed.
pub(super) fn forget() {
    CACHE.with_borrow_mut(BlockWidths::clear);
}
