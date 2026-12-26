//! Unrounded text widths for column alignment, and the column positions of
//! a grid table.
//!
//! A width is the advance of the text shaped as one section, unrounded, the
//! way the layout engine advances its pen over that section. Widths are
//! cached by text, font family, font size and pixels per point; a lookup
//! hashes the text in place and allocates nothing.
use super::estimate::{self, widest_cells};
use crate::app::capacity_metrics;
use crate::app::domain::markdown::GridTable;
use crate::app::memory_budget::{self, BudgetCategory};
use eframe::egui;
use rustc_hash::{FxHashMap, FxHasher};
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::ops::Range;

/// Column widths grow in steps of this many points, so that most keystrokes
/// in a cell change no column and re-shape no other row.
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
/// Widths kept before the cache starts again.
const MAX_CACHED_WIDTHS: usize = 1 << 15;
/// Budget charge of one cached width (key, value, table overhead).
const CACHED_WIDTH_BYTES: usize = 24;

thread_local! {
    static WIDTHS: RefCell<FxHashMap<u64, f32>> = RefCell::new(FxHashMap::default());
}

/// Where a grid table's pipes go.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ColumnLayout {
    /// Left edge of each pipe, `columns + 1` of them, from 0. Every one is on
    /// a physical pixel.
    pub(super) pipe_x: Vec<f32>,
    pub(super) pipe_width: f32,
}

/// What [`ColumnLayout::cached`] found.
pub(super) struct CachedColumns {
    /// The columns, or how many widths are still to be measured.
    pub(super) columns: Result<ColumnLayout, usize>,
    /// Cells whose glyph advances were added up to find out.
    pub(super) added: usize,
}

impl CachedColumns {
    /// What finding out cost, in shaped cells.
    pub(super) fn cost(&self) -> usize {
        self.added.div_ceil(ADVANCES_PER_SHAPED_CELL)
    }
}

impl ColumnLayout {
    /// The columns of `table`, whose rows `shown` are drawn: each as wide as
    /// its widest cell over the whole table (unsplit, padding and delimiter
    /// dashes included), grown to the quantum, plus the slack, then snapped
    /// up to a physical pixel. Measures what is not measured yet.
    pub(super) fn of(
        ui: &egui::Ui,
        table: &GridTable,
        shown: &Range<usize>,
        font: &egui::FontId,
    ) -> Self {
        let pixels_per_point = ui.ctx().pixels_per_point();
        let width = |text: &str| text_width(ui, text, font, pixels_per_point);
        let pipe_width = width("|");
        if is_large(table) {
            let cells = table.rows().range(shown.clone()).flat_map(|row| {
                (0..table.columns()).map(|column| row.cell_text(column).unwrap_or_default())
            });
            cells.for_each(|text| {
                width(text);
            });
            let widest = widest_cells(ui, table, shown, font, true).widest;
            return Self::from_widest(widest, pipe_width, pixels_per_point);
        }
        let mut widest = vec![0.0_f32; table.columns()];
        for row in table.rows().iter() {
            for (column, widest) in widest.iter_mut().enumerate() {
                *widest = widest.max(width(row.cell_text(column).unwrap_or_default()));
            }
        }
        Self::from_widest(widest, pipe_width, pixels_per_point)
    }

    /// From the first pipe's left edge to the last pipe's right edge.
    pub(super) fn width(&self) -> f32 {
        self.pipe_x.last().copied().unwrap_or_default() + self.pipe_width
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
        let pipe_width = cached_width("|", font, pixels_per_point);
        let (widest, missing, added) = if is_large(table) {
            let estimate = widest_cells(ui, table, shown, font, may_add);
            (estimate.widest, estimate.missing, estimate.cells)
        } else {
            let (widest, missing) = Self::cached_widest(table, font, pixels_per_point);
            (widest, missing, 0)
        };
        let columns = match pipe_width {
            Some(pipe_width) if missing == 0 => {
                Ok(Self::from_widest(widest, pipe_width, pixels_per_point))
            }
            _ => Err(missing + usize::from(pipe_width.is_none())),
        };
        CachedColumns { columns, added }
    }

    /// The widest cell of each column of a small table among those whose width
    /// is cached, and how many are not.
    fn cached_widest(
        table: &GridTable,
        font: &egui::FontId,
        pixels_per_point: f32,
    ) -> (Vec<f32>, usize) {
        let mut widest = vec![0.0_f32; table.columns()];
        let mut missing = 0;
        for row in table.rows().iter() {
            for (column, widest) in widest.iter_mut().enumerate() {
                let text = row.cell_text(column).unwrap_or_default();
                match cached_width(text, font, pixels_per_point) {
                    Some(width) => *widest = widest.max(width),
                    None => missing += 1,
                }
            }
        }
        (widest, missing)
    }

    fn from_widest(widest: Vec<f32>, pipe_width: f32, pixels_per_point: f32) -> Self {
        let mut pipe_x = Vec::with_capacity(widest.len() + 1);
        let mut left = 0.0_f32;
        pipe_x.push(left);
        for widest in widest {
            let grown = (widest / COLUMN_QUANTUM_PT).ceil() * COLUMN_QUANTUM_PT;
            left = snap_up(
                left + pipe_width + grown + COLUMN_SLACK_PT,
                pixels_per_point,
            );
            pipe_x.push(left);
        }
        Self { pipe_x, pipe_width }
    }
}

fn is_large(table: &GridTable) -> bool {
    table.rows().len() * table.columns() > MAX_SHAPED_CELLS
}

fn snap_up(x: f32, pixels_per_point: f32) -> f32 {
    (x * pixels_per_point).ceil() / pixels_per_point
}

/// The unrounded advance of `text` as one section of `font`.
pub(super) fn text_width(
    ui: &egui::Ui,
    text: &str,
    font: &egui::FontId,
    pixels_per_point: f32,
) -> f32 {
    if let Some(width) = cached_width(text, font, pixels_per_point) {
        return width;
    }
    let key = text_key(text, font, pixels_per_point);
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
    let width = ui
        .fonts_mut(|fonts| fonts.layout_job(job))
        .intrinsic_size()
        .x;
    remember(key, width);
    width
}

/// The cached advance of `text` (zero for empty text), if any.
pub(super) fn cached_width(text: &str, font: &egui::FontId, pixels_per_point: f32) -> Option<f32> {
    if text.is_empty() {
        return Some(0.0);
    }
    let key = text_key(text, font, pixels_per_point);
    WIDTHS.with_borrow(|widths| widths.get(&key).copied())
}

/// Identifies `text` as egui shapes it: its text, at one font and scale.
/// Keys the width cache here and the drawn grid rows in `budget`.
pub(super) fn text_key(text: &str, font: &egui::FontId, pixels_per_point: f32) -> u64 {
    let mut hasher = FxHasher::default();
    text.hash(&mut hasher);
    font.family.hash(&mut hasher);
    font.size.to_bits().hash(&mut hasher);
    pixels_per_point.to_bits().hash(&mut hasher);
    hasher.finish()
}

fn remember(key: u64, width: f32) {
    WIDTHS.with_borrow_mut(|widths| {
        if widths.len() >= MAX_CACHED_WIDTHS {
            memory_budget::record_free(
                BudgetCategory::MarkdownTables,
                widths.len() * CACHED_WIDTH_BYTES,
            );
            widths.clear();
        }
        if widths.insert(key, width).is_none() {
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
