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
//! The widths are kept per block of rows (see `domain::markdown::RowBlock`),
//! in ems: typing in one cell adds up one block again, scrolling and zooming
//! none.
use super::measure::{Extent, LONGEST_WORD_EMS, cached_extent, family_key, longest_word, scales};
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

type Widths = Box<[Extent]>;

/// The advance of each ASCII character in a font, in ems, by its byte;
/// nothing for the bytes that are none.
type AsciiAdvances = [f32; 256];

/// A block's id and its font family.
type BlockKey = (u64, u64);

/// The widest cell of each column of the blocks drawn lately. A full
/// `recent` half replaces the other one, so what is in use stays.
#[derive(Default)]
struct BlockWidths {
    /// The advances of the ASCII characters in each font used.
    ascii: FxHashMap<u64, Rc<AsciiAdvances>>,
    recent: FxHashMap<BlockKey, Widths>,
    older: FxHashMap<BlockKey, Widths>,
}

/// Adds up glyph advances in one font, in ems.
struct Advances<'a> {
    ui: &'a egui::Ui,
    font: &'a egui::FontId,
    ascii: Rc<AsciiAdvances>,
}

/// What the widths of a table's columns are now.
pub(super) struct Estimate {
    pub(super) widest: Vec<Extent>,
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
        let key = family_key("", font);
        let advances = cache.advances(key, ui, font);
        let mut estimate = Estimate {
            widest: vec![Extent::default(); table.columns()],
            cells: 0,
            missing: 0,
        };
        let shaped = |text: &str| cached_extent(text, font, pixels_per_point);
        let advances = may_add.then_some(advances);
        let mut first_row = 0;
        for block in table.rows().blocks() {
            let rows = first_row..first_row + block.rows().len();
            first_row = rows.end;
            let known = cache.widths((block.id(), key), || {
                let widths = advances.as_ref()?.new_widths(block, table.columns());
                estimate.cells += rows.len() * table.columns();
                Some(widths)
            });
            let Some(widths) = known else {
                estimate.missing = table.rows().len() * table.columns();
                break;
            };
            let shown = shown.start.max(rows.start)..shown.end.min(rows.end);
            for row in shown.map(|row| &block.rows()[row - rows.start]) {
                estimate.missing += widen(widths, &mut estimate.widest, row, shaped);
            }
            for (widest, width) in estimate.widest.iter_mut().zip(widths.iter()) {
                *widest = widest.max(*width);
            }
        }
        estimate
    })
}

/// Makes `widths` those of the cells of `row` at least, as far as `shaped`
/// knows them, and `widest` where they are for one font size only. Returns how
/// many it does not know.
fn widen(
    widths: &mut [Extent],
    widest: &mut [Extent],
    row: &GridRow,
    shaped: impl Fn(&str) -> Option<Extent>,
) -> usize {
    let mut unknown = 0;
    for (column, (width, widest)) in widths.iter_mut().zip(widest).enumerate() {
        let text = row.cell_text(column).unwrap_or_default();
        match shaped(text) {
            Some(shaped) if scales(text) => *width = width.max(shaped),
            Some(shaped) => *widest = widest.max(shaped),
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
            let mut advances = [0.0; 256];
            ui.fonts_mut(|fonts| {
                for (byte, advance) in (0..128_u8).zip(&mut advances) {
                    *advance = fonts.glyph_width(font, char::from(byte)) / font.size;
                }
            });
            Rc::new(advances)
        });
        let ascii = Rc::clone(ascii);
        Advances { ui, font, ascii }
    }

    /// The widths of block `key`, or else those that `add` makes.
    fn widths(
        &mut self,
        key: BlockKey,
        add: impl FnOnce() -> Option<Widths>,
    ) -> Option<&mut Widths> {
        if !self.recent.contains_key(&key) {
            let widths = self.older.remove(&key).or_else(add)?;
            if self.recent.len() >= MAX_BLOCKS {
                let recent = std::mem::take(&mut self.recent);
                release(&std::mem::replace(&mut self.older, recent));
            }
            self.recent.insert(key, widths);
        }
        self.recent.get_mut(&key)
    }

    fn clear(&mut self) {
        self.ascii.clear();
        release(&std::mem::take(&mut self.recent));
        release(&std::mem::take(&mut self.older));
    }
}

fn charge(widths: &Widths) -> usize {
    BLOCK_BYTES + std::mem::size_of_val::<[Extent]>(widths)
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
        let mut widest = vec![Extent::default(); columns].into_boxed_slice();
        for row in block.rows() {
            for (column, widest) in widest.iter_mut().enumerate() {
                let text = row.cell_text(column).unwrap_or_default();
                self.add(text, widest);
            }
        }
        widest
    }

    /// Makes `widest` hold `text` too.
    fn add(&self, text: &str, widest: &mut Extent) {
        if text.is_ascii() {
            *widest = widest.max(ascii_extent(text, &self.ascii));
            return;
        }
        let ascii = |byte: u8| self.ascii[usize::from(byte)];
        let glyphs: Vec<(char, f32)> = self.ui.fonts_mut(|fonts| {
            let other = |fonts: &mut egui::epaint::text::FontsView<'_>, chr| {
                fonts.glyph_width(self.font, chr) / self.font.size
            };
            text.chars()
                .map(|chr| match u8::try_from(chr) {
                    Ok(byte) if byte.is_ascii() => (chr, ascii(byte)),
                    _ => (chr, other(fonts, chr)),
                })
                .collect()
        });
        *widest = widest.max(Extent {
            width: glyphs.iter().map(|(_, advance)| advance).sum(),
            word: longest_word(glyphs.into_iter()),
        });
    }
}

/// The extent of `text`, which is ASCII: `longest_word` and the sum of the
/// advances in one pass over its bytes, as millions of them are added up at
/// once.
fn ascii_extent(text: &str, advances: &AsciiAdvances) -> Extent {
    let advance = |byte: u8| advances[usize::from(byte)];
    let (leading, words) = match text.as_bytes() {
        [blank @ (b' ' | b'\t'), words @ ..] => (advance(*blank), words),
        words => (0.0, words),
    };
    let (mut width, mut word, mut longest) = (leading, 0.0, 0.0_f32);
    let mut end_word = |word: f32| {
        width += word;
        if word <= LONGEST_WORD_EMS {
            longest = longest.max(word);
        }
    };
    for &byte in words {
        word += advance(byte);
        // See `word_ends`.
        if matches!(byte, b'\t'..=b'\r' | b' ' | b'-') {
            end_word(word);
            word = 0.0;
        }
    }
    end_word(word);
    Extent {
        width,
        word: leading + longest,
    }
}

/// Forgets every width: the fonts changed.
pub(super) fn forget() {
    CACHE.with_borrow_mut(BlockWidths::clear);
}

#[cfg(test)]
mod tests {
    use super::{AsciiAdvances, ascii_extent, longest_word};

    #[test]
    fn ascii_text_is_measured_as_any_other() {
        // Sums of them are exact.
        let advances: AsciiAdvances = std::array::from_fn(|byte| {
            if byte < 128 {
                (byte % 7 + 1) as f32 / 8.0
            } else {
                0.0
            }
        });
        let every_char: String = (0..128_u8).map(char::from).collect();
        for text in [
            "",
            " ",
            "word",
            "  two  blanks ",
            "\tafter a tab",
            " self-made, a/path.and:more -- end-",
            "short averyveryveryverylongwordthatiscut more",
            &every_char,
        ] {
            let glyphs = || text.chars().map(|chr| (chr, advances[chr as usize]));
            let extent = ascii_extent(text, &advances);
            assert_eq!(extent.word, longest_word(glyphs()), "{text:?}");
            let width: f32 = glyphs().map(|(_, advance)| advance).sum();
            assert_eq!(extent.width, width, "{text:?}");
        }
    }
}
