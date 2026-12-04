//! Unrounded text widths for column alignment, and the column positions of
//! a grid table.
//!
//! A width is the advance of the text shaped as one section, unrounded, the
//! way the layout engine advances its pen over that section. Widths are
//! cached by text, font family, font size and pixels per point; a lookup
//! hashes the text in place and allocates nothing.
use crate::app::capacity_metrics;
use crate::app::domain::markdown::GridTable;
use crate::app::memory_budget::{self, BudgetCategory};
use eframe::egui;
use rustc_hash::{FxHashMap, FxHasher};
use std::cell::RefCell;
use std::hash::{Hash, Hasher};

/// Column widths grow in steps of this many points, so that most keystrokes
/// in a cell change no column and re-shape no other row.
pub(super) const COLUMN_QUANTUM_PT: f32 = 16.0;
/// Space after a column's widest cell, in points: a highlight that splits a
/// kerning pair widens a cell by up to about a point, which must not push a
/// glyph onto the grid line.
pub(super) const COLUMN_SLACK_PT: f32 = 2.0;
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

impl ColumnLayout {
    /// The columns of `table`: each as wide as its widest cell over the whole
    /// table (unsplit, padding and delimiter dashes included), grown to the
    /// quantum, plus the slack, then snapped up to a physical pixel.
    pub(super) fn of(ui: &egui::Ui, table: &GridTable, font: &egui::FontId) -> Self {
        let pixels_per_point = ui.ctx().pixels_per_point();
        let width = |text: &str| text_width(ui, text, font, pixels_per_point);
        let pipe_width = width("|");
        let mut widest = vec![0.0_f32; table.columns()];
        for row in table.rows() {
            for (column, widest) in widest.iter_mut().enumerate() {
                *widest = widest.max(width(row.cell_text(column).unwrap_or_default()));
            }
        }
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

    /// From the opening pipe's left edge to the closing pipe's right edge.
    pub(super) fn width(&self) -> f32 {
        self.pipe_x.last().copied().unwrap_or_default() + self.pipe_width
    }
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
    if text.is_empty() {
        return 0.0;
    }
    let key = width_key(text, font, pixels_per_point);
    if let Some(width) = WIDTHS.with_borrow(|widths| widths.get(&key).copied()) {
        return width;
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
    let width = ui
        .fonts_mut(|fonts| fonts.layout_job(job))
        .intrinsic_size()
        .x;
    remember(key, width);
    width
}

fn width_key(text: &str, font: &egui::FontId, pixels_per_point: f32) -> u64 {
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
    WIDTHS.with_borrow_mut(|widths| {
        memory_budget::record_free(
            BudgetCategory::MarkdownTables,
            widths.len() * CACHED_WIDTH_BYTES,
        );
        widths.clear();
    });
}
