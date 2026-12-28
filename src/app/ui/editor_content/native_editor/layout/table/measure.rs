//! Unrounded text widths for column alignment, and how wide the columns of
//! a grid table are by themselves.
//!
//! A width is the advance of the text shaped as one section, unrounded, the
//! way the layout engine advances its pen over that section. Widths are
//! cached by text and font family; a lookup hashes the text in place and
//! allocates nothing.
//!
//! They are kept in ems: advances grow with the font size, whatever the
//! scale, so a view that is zoomed has nothing to measure. Only text that may
//! hold emoji, which are pictures of whole pixels, is measured at each size.
use super::estimate::{self, widest_cells};
use crate::app::capacity_metrics;
use crate::app::domain::markdown::GridTable;
use crate::app::domain::word_ends;
use crate::app::memory_budget::{self, BudgetCategory};
use eframe::egui;
use rustc_hash::{FxHashMap, FxHasher};
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::ops::Range;

/// Column widths grow in steps of this many points (at 100 % zoom), so that
/// most keystrokes in a cell change no column and re-shape no other row.
pub(super) const COLUMN_QUANTUM_PT: f32 = 16.0;
/// Space after a column's widest cell, in points: a highlight that splits a
/// kerning pair widens a cell by up to about a point, which must not push a
/// glyph onto the grid line.
pub(super) const COLUMN_SLACK_PT: f32 = 2.0;
/// Most cells of a table that are all shaped to be measured; the columns of a
/// larger one are measured by glyph advances (see `estimate`).
pub(super) const MAX_SHAPED_CELLS: usize = 320;
/// Advances added up that take as long as shaping one cell, at least.
const ADVANCES_PER_SHAPED_CELL: usize = 128;
/// The longest word that a column makes room for, in ems: some sixteen
/// characters. An address or a path is cut, or it would leave the columns
/// beside it next to nothing.
pub(super) const LONGEST_WORD_EMS: f32 = 8.0;
/// Widths kept before the cache starts again.
const MAX_CACHED_WIDTHS: usize = 1 << 15;
/// Budget charge of one cached width (key, value, table overhead).
const CACHED_WIDTH_BYTES: usize = 24;

thread_local! {
    static WIDTHS: RefCell<FxHashMap<u64, Extent>> = RefCell::new(FxHashMap::default());
}

/// How much room text takes, in ems.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Extent {
    /// On one row.
    pub(super) width: f32,
    /// With as many rows as it takes and no word cut in two but the very
    /// long: its longest other word, with the blank after it and one before
    /// the text.
    pub(super) word: f32,
}

impl Extent {
    /// Room for either text.
    pub(super) fn max(self, other: Self) -> Self {
        Self {
            width: self.width.max(other.width),
            word: self.word.max(other.word),
        }
    }
}

/// What the columns of a table need, whatever it is shown in.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Natural {
    /// The largest of each column's cells.
    pub(super) columns: Vec<Extent>,
    /// Width of a pipe, in ems.
    pub(super) pipe: f32,
}

/// Where a grid table's pipes go.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ColumnLayout {
    /// Left edge of each pipe, `columns + 1` of them, from 0. Every one is on
    /// a physical pixel.
    pub(super) pipe_x: Vec<f32>,
    pub(super) pipe_width: f32,
    /// See `TableGeometry`.
    pub(super) line_inset: f32,
    /// See `TableGeometry`.
    pub(super) pipe_growth: f32,
    /// `TableGeometry::kept_columns`.
    pub(super) kept: u128,
    /// Some column is narrower than its widest cell (see `widths`).
    pub(super) narrowed: bool,
    /// Its columns share the pane's width (see `widths`).
    pub(super) wraps: bool,
}

impl ColumnLayout {
    /// From the first pipe's left edge to the last pipe's right edge.
    pub(super) fn width(&self) -> f32 {
        self.pipe_x.last().copied().unwrap_or_default() + self.pipe_width
    }

    /// Width column `column` has for text.
    pub(super) fn room(&self, column: usize) -> f32 {
        let edges = self.pipe_x.get(column).zip(self.pipe_x.get(column + 1));
        edges.map_or(0.0, |(left, right)| {
            right - left - self.pipe_width - COLUMN_SLACK_PT
        })
    }
}

/// What [`Natural::cached`] found.
pub(super) struct CachedColumns {
    /// The columns, or how many widths are still to be measured.
    pub(super) columns: Result<Natural, usize>,
    /// Cells whose glyph advances were added up to find out.
    pub(super) added: usize,
}

impl CachedColumns {
    /// What finding out cost, in shaped cells.
    pub(super) fn cost(&self) -> usize {
        self.added.div_ceil(ADVANCES_PER_SHAPED_CELL)
    }
}

impl Natural {
    /// The columns of `table`, whose rows `shown` are drawn: each as large as
    /// its largest cell over the whole table (unsplit, padding and delimiter
    /// dashes included). Measures what is not measured yet.
    pub(super) fn of(
        ui: &egui::Ui,
        table: &GridTable,
        shown: &Range<usize>,
        font: &egui::FontId,
    ) -> Self {
        let pixels_per_point = ui.ctx().pixels_per_point();
        let measure = |text: &str| text_extent(ui, text, font, pixels_per_point);
        let pipe = measure("|").width;
        if is_large(table) {
            let cells = table.rows().range(shown.clone()).flat_map(|row| {
                (0..table.columns()).map(|column| row.cell_text(column).unwrap_or_default())
            });
            cells.for_each(|text| {
                measure(text);
            });
            let columns = widest_cells(ui, table, shown, font, true).widest;
            return Self { columns, pipe };
        }
        let mut columns = vec![Extent::default(); table.columns()];
        for row in table.rows().iter() {
            for (column, widest) in columns.iter_mut().enumerate() {
                *widest = widest.max(measure(row.cell_text(column).unwrap_or_default()));
            }
        }
        Self { columns, pipe }
    }

    /// The columns of `table`, whose rows `shown` are drawn, if every width
    /// they need is cached already; otherwise how many widths are still to be
    /// measured. Shapes nothing; adds up glyph advances if it `may_add`.
    pub(super) fn cached(
        ui: &egui::Ui,
        table: &GridTable,
        shown: &Range<usize>,
        font: &egui::FontId,
        may_add: bool,
    ) -> CachedColumns {
        let pixels_per_point = ui.ctx().pixels_per_point();
        let pipe = cached_extent("|", font, pixels_per_point);
        let (columns, missing, added) = if is_large(table) {
            let estimate = widest_cells(ui, table, shown, font, may_add);
            (estimate.widest, estimate.missing, estimate.cells)
        } else {
            let (widest, missing) = cached_widest(table, font, pixels_per_point);
            (widest, missing, 0)
        };
        let columns = match pipe {
            Some(Extent { width: pipe, .. }) if missing == 0 => Ok(Self { columns, pipe }),
            _ => Err(missing + usize::from(pipe.is_none())),
        };
        CachedColumns { columns, added }
    }
}

/// The largest cell of each column of a small table among those whose width
/// is cached, and how many are not.
fn cached_widest(
    table: &GridTable,
    font: &egui::FontId,
    pixels_per_point: f32,
) -> (Vec<Extent>, usize) {
    let mut widest = vec![Extent::default(); table.columns()];
    let mut missing = 0;
    for row in table.rows().iter() {
        for (column, widest) in widest.iter_mut().enumerate() {
            let text = row.cell_text(column).unwrap_or_default();
            match cached_extent(text, font, pixels_per_point) {
                Some(extent) => *widest = widest.max(extent),
                None => missing += 1,
            }
        }
    }
    (widest, missing)
}

fn is_large(table: &GridTable) -> bool {
    table.rows().len() * table.columns() > MAX_SHAPED_CELLS
}

/// The unrounded advance of `text` as one section of `font`, in points.
pub(super) fn text_width(
    ui: &egui::Ui,
    text: &str,
    font: &egui::FontId,
    pixels_per_point: f32,
) -> f32 {
    text_extent(ui, text, font, pixels_per_point).width * font.size
}

fn text_extent(ui: &egui::Ui, text: &str, font: &egui::FontId, pixels_per_point: f32) -> Extent {
    if let Some(extent) = cached_extent(text, font, pixels_per_point) {
        return extent;
    }
    capacity_metrics::record_markdown_cell_width_measurement();
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat {
            font_id: font.clone(),
            ..Default::default()
        },
    );
    job.wrap.max_width = f32::INFINITY;
    job.round_output_to_gui = false;
    job.break_on_newline = false;
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let glyphs = galley.rows.iter().flat_map(|row| &row.glyphs);
    let word = longest_word(glyphs.map(|glyph| (glyph.chr, glyph.advance_width / font.size)));
    let extent = Extent {
        width: galley.intrinsic_size().x / font.size,
        word,
    };
    remember(extent_key(text, font, pixels_per_point), extent);
    extent
}

/// The extent of `text` (nothing for empty text), if it is cached.
pub(super) fn cached_extent(
    text: &str,
    font: &egui::FontId,
    pixels_per_point: f32,
) -> Option<Extent> {
    if text.is_empty() {
        return Some(Extent::default());
    }
    let key = extent_key(text, font, pixels_per_point);
    WIDTHS.with_borrow(|widths| widths.get(&key).copied())
}

/// [`Extent::word`] of the text whose chars and their advances in ems these
/// are.
pub(super) fn longest_word(glyphs: impl Iterator<Item = (char, f32)>) -> f32 {
    let mut glyphs = glyphs.peekable();
    let blank = |(chr, _): &(char, f32)| matches!(chr, ' ' | '\t');
    let leading = glyphs.next_if(blank).map_or(0.0, |(_, advance)| advance);
    let (mut longest, mut word) = (0.0_f32, 0.0);
    while let Some((chr, advance)) = glyphs.next() {
        word += advance;
        let next = glyphs.peek().map(|(next, _)| *next);
        if next.is_none() || word_ends(chr, next) {
            if word <= LONGEST_WORD_EMS {
                longest = longest.max(word);
            }
            word = 0.0;
        }
    }
    leading + longest
}

/// Whether the width of `text` in ems is the same at every font size: it holds
/// no char that may be drawn as a picture.
pub(super) fn scales(text: &str) -> bool {
    text.is_ascii() || text.chars().all(|chr| chr.is_ascii() || is_drawn(chr))
}

/// Whether `chr` is a letter, a mark of punctuation or a sign of a kind that
/// has no emoji among it, but for those left out here.
fn is_drawn(chr: char) -> bool {
    match chr {
        // The joiner of emoji, a frame around a key, !!, !?, TM, i and arrows.
        '\u{200D}' | '\u{20E3}' | '\u{203C}' | '\u{2049}' | '\u{2122}' | '\u{2139}' => false,
        '\0'..'\u{2194}' | '\u{2200}'..'\u{2300}' | '\u{2500}'..'\u{25A0}' => true,
        // Ticks and crosses, then Chinese, Japanese and Korean.
        _ => matches!(
            chr,
            '\u{2713}' | '\u{2717}' | '\u{2718}' | '\u{3000}'..'\u{A000}' | '\u{AC00}'..'\u{D7B0}'
        ),
    }
}

fn extent_key(text: &str, font: &egui::FontId, pixels_per_point: f32) -> u64 {
    if scales(text) {
        family_key(text, font)
    } else {
        text_key(text, font, pixels_per_point)
    }
}

/// Identifies `text` in the family of `font`, at any size.
pub(super) fn family_key(text: &str, font: &egui::FontId) -> u64 {
    let mut hasher = FxHasher::default();
    text.hash(&mut hasher);
    font.family.hash(&mut hasher);
    hasher.finish()
}

/// Identifies `text` as egui shapes it: its text, at one font and scale.
/// Keys the drawn grid rows in `budget`.
pub(super) fn text_key(text: &str, font: &egui::FontId, pixels_per_point: f32) -> u64 {
    let mut hasher = FxHasher::default();
    text.hash(&mut hasher);
    font.family.hash(&mut hasher);
    font.size.to_bits().hash(&mut hasher);
    pixels_per_point.to_bits().hash(&mut hasher);
    hasher.finish()
}

fn remember(key: u64, extent: Extent) {
    WIDTHS.with_borrow_mut(|widths| {
        if widths.len() >= MAX_CACHED_WIDTHS {
            memory_budget::record_free(
                BudgetCategory::MarkdownTables,
                widths.len() * CACHED_WIDTH_BYTES,
            );
            widths.clear();
        }
        if widths.insert(key, extent).is_none() {
            memory_budget::record_alloc(BudgetCategory::MarkdownTables, CACHED_WIDTH_BYTES);
        }
    });
}

/// Forgets every cached width: they no longer match the fonts (a laid-out
/// grid did not line up with them).
pub(in crate::app::ui::editor_content::native_editor) fn forget_widths() {
    estimate::forget();
    WIDTHS.with_borrow_mut(|widths| {
        memory_budget::record_free(
            BudgetCategory::MarkdownTables,
            widths.len() * CACHED_WIDTH_BYTES,
        );
        widths.clear();
    });
}

#[cfg(test)]
#[path = "measure_tests.rs"]
mod tests;
