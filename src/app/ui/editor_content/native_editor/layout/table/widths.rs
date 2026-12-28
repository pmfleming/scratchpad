//! The widths a table's columns are shown with: their natural ones, each as
//! wide as its widest cell, unless the table is wrapped, by the user or by
//! word wrap, or the user set a column's width.
//!
//! A wrapped table shares the pane's width: columns narrower than an equal
//! share keep their natural width, and the others share what is left equally.
//! So a short column never wraps, typing in a column that wraps already
//! changes no width, and the widths come from what was measured anyway. A
//! column gets more than its share if a word (no very long one) would not fit
//! it, as long as others can do with less. No column, set or shared, is narrower than one
//! character; a table whose columns do not fit even then is wider than the
//! pane, as any wide table. Word wrap alone wraps a table only if all its
//! columns can then be read in the pane, none narrower than [`READABLE_EMS`]
//! or its text: one of very many columns would be scrolled sideways either
//! way, and is left as it is.
//!
//! Zooming keeps a wrapped table's place in the window. How wide it is, and
//! whether word wrap wraps it, is found for the text at 100 % zoom; its
//! columns then share that width as their text at the present size needs it.
//! A width the user set is a share of the pane's, from one of the table's
//! lines to the next. Only a table that is not
//! wrapped grows with its text, and one with a word too long for it.
use super::measure::{COLUMN_QUANTUM_PT, COLUMN_SLACK_PT, ColumnLayout, Natural};
use crate::app::domain::markdown::TableView;

/// The narrowest word wrap alone makes a column, in ems: some eight
/// characters.
const READABLE_EMS: f32 = 4.0;
/// What egui adds to a row's width before a word is too long for it, and the
/// row's width is rounded.
const WRAP_ROUNDING_PT: f32 = 0.5;

/// What a table is shown in.
#[derive(Clone, Copy)]
pub(super) struct Pane {
    /// Width of the text area.
    pub(super) width: f32,
    /// What the line numbers take beside it, which grows with the text.
    pub(super) gutter: f32,
    /// As zoomed.
    pub(super) font_size: f32,
    /// How much larger than unzoomed the text is.
    pub(super) zoom: f32,
    pub(super) pixels_per_point: f32,
    /// Word wrap is on: tables the user did not change are wrapped.
    pub(super) word_wrap: bool,
}

impl Pane {
    /// The pane with its text at 100 %.
    fn unzoomed(self) -> Self {
        Self {
            width: self.width + self.gutter - self.gutter / self.zoom,
            gutter: self.gutter / self.zoom,
            font_size: self.font_size / self.zoom,
            zoom: 1.0,
            ..self
        }
    }

    fn round(self, x: f32) -> f32 {
        (x * self.pixels_per_point).round() / self.pixels_per_point
    }

    fn floor(self, x: f32) -> f32 {
        // A width already on a pixel stays there whatever the rounding.
        (x * self.pixels_per_point + 0.01).floor() / self.pixels_per_point
    }

    fn ceil(self, x: f32) -> f32 {
        (x * self.pixels_per_point - 0.01).ceil() / self.pixels_per_point
    }
}

/// The columns of a table with text of one size. A step is from a pipe's left
/// edge to the next one's.
struct Steps<'a> {
    natural: &'a Natural,
    pane: Pane,
    pipe_width: f32,
    /// Those of the natural widths.
    widest: Vec<f32>,
}

impl<'a> Steps<'a> {
    fn new(natural: &'a Natural, pane: Pane) -> Self {
        let pipe_width = natural.pipe * pane.font_size;
        let quantum = COLUMN_QUANTUM_PT * pane.zoom;
        let mut left = 0.0_f32;
        let widest = natural.columns.iter().map(|column| {
            // As at 100 %, whatever the rounding.
            let quanta = (column.width * pane.font_size / quantum - 1e-4).ceil();
            let start = left;
            let end = start + pipe_width + quanta * quantum + COLUMN_SLACK_PT;
            left = pane.ceil(end);
            left - start
        });
        Self {
            widest: widest.collect(),
            natural,
            pane,
            pipe_width,
        }
    }

    /// Width of the table with its columns `steps` wide.
    fn width(&self, steps: &[f32]) -> f32 {
        steps.iter().sum::<f32>() + self.pipe_width
    }

    /// Whether word wrap wraps the table: it fits the pane and can be read
    /// there.
    fn readable(&self) -> bool {
        let least = self.of_text(READABLE_EMS * self.pane.font_size);
        let steps = self.widest.iter().map(|step| step.min(least));
        self.pipe_width + steps.sum::<f32>() <= self.pane.width
    }

    /// For a column with room for text `width` wide: at least one character,
    /// which is at most an em wide.
    fn of_text(&self, width: f32) -> f32 {
        let width = width.max(self.pane.font_size);
        self.pane.ceil(self.pipe_width + width + COLUMN_SLACK_PT)
    }

    /// How much wider a pipe is than at 100 %, in whole pixels. The table's
    /// last line stays where it is, so its last column has that much less
    /// room.
    fn pipe_growth(&self) -> f32 {
        let growth = self.pipe_width - self.pipe_width / self.pane.zoom;
        self.pane.ceil(growth)
    }

    /// For column `column`, from one of the table's lines to the next `share`
    /// of the pane's width.
    fn of_share(&self, column: usize, share: f32) -> f32 {
        let last = column + 1 == self.widest.len();
        let growth = if last { self.pipe_growth() } else { 0.0 };
        self.pane
            .round(share * self.pane.width - growth)
            .max(self.of_text(0.0))
    }

    /// The columns whose width changes, a bit each, when another one of a
    /// table laid out in `steps` gets a width of its own: those zoomed text
    /// makes wider than they are at 100 %. The others make room for that one
    /// if they fill the pane; if they do not, all keep their widths.
    fn kept(&self, steps: &[f32], unzoomed: &Self) -> u128 {
        if self.pane.zoom == 1.0 {
            return 0;
        }
        let fills = self.width(steps) + 1.5 > self.pane.width;
        let wider = |column: usize| steps[column] > unzoomed.widest[column];
        let kept = (0..steps.len()).filter(|&column| !fills || wider(column));
        kept.fold(0, |kept, column| {
            kept | 1_u128.checked_shl(column as u32).unwrap_or(0)
        })
    }

    /// The narrowest `column` can be without a word cut in two.
    fn of_words(&self, column: usize) -> f32 {
        let word = self.natural.columns[column].word * self.pane.font_size;
        self.of_text(word + WRAP_ROUNDING_PT)
            .min(self.widest[column])
    }

    fn sum(&self, columns: &[usize]) -> f32 {
        columns.iter().map(|&column| self.widest[column]).sum()
    }

    fn layout(self, steps: &[f32], wraps: bool, kept: u128) -> ColumnLayout {
        let mut left = 0.0;
        let mut pipe_x = Vec::with_capacity(steps.len() + 1);
        pipe_x.push(left);
        for step in steps {
            left = self.pane.round(left + step);
            pipe_x.push(left);
        }
        let narrower = |(step, widest): (&f32, &f32)| step + 0.01 < *widest;
        ColumnLayout {
            pipe_x,
            pipe_width: self.pipe_width,
            line_inset: self.pipe_width / self.pane.zoom * 0.5,
            pipe_growth: self.pipe_growth(),
            kept,
            narrowed: steps.iter().zip(&self.widest).any(narrower),
            wraps,
        }
    }
}

/// `natural` as `view` says to show it in `pane`.
pub(super) fn shown(natural: &Natural, view: Option<&TableView>, pane: Pane) -> ColumnLayout {
    let unzoomed = Steps::new(natural, pane.unzoomed());
    let zoomed = Steps::new(natural, pane);
    let chosen = view.and_then(TableView::wrap);
    let fits = unzoomed.width(&unzoomed.widest) <= unzoomed.pane.width;
    let wraps = chosen.unwrap_or_else(|| pane.word_wrap && (fits || unzoomed.readable()));
    let set = view.map_or(&[][..], |view| view.widths(natural.columns.len()));
    let mut steps = zoomed.widest.clone();
    let mut automatic = Vec::with_capacity(steps.len());
    for (column, step) in steps.iter_mut().enumerate() {
        match set.get(column).copied().flatten() {
            Some(share) => *step = zoomed.of_share(column, share),
            None => automatic.push(column),
        }
    }
    if wraps {
        let taken = zoomed.width(&steps) - zoomed.sum(&automatic) - zoomed.pipe_width;
        let growth = zoomed.pipe_growth();
        let last = automatic.last() == Some(&(steps.len() - 1));
        let wanted = unzoomed.sum(&automatic) - if last { growth } else { 0.0 };
        let room = pane.floor(pane.width - unzoomed.pipe_width - taken) - growth;
        share(&zoomed, &mut steps, &automatic, (wanted, room));
    }
    let kept = if wraps {
        zoomed.kept(&steps, &unzoomed)
    } else {
        0
    };
    zoomed.layout(&steps, wraps, kept)
}

/// Makes the `automatic` columns of `steps` as wide together as they are
/// `wanted` to be, in `room`: wider if words need it, and all the same if
/// one character does.
fn share(zoomed: &Steps<'_>, steps: &mut [f32], automatic: &[usize], (wanted, room): (f32, f32)) {
    let pane = zoomed.pane;
    let natural = zoomed.sum(automatic);
    let words: Vec<f32> = automatic
        .iter()
        .map(|&column| zoomed.of_words(column))
        .collect();
    let for_words: f32 = words.iter().sum();
    let total = pane.floor(wanted).max(for_words).min(room);
    if natural <= total {
        let more = (total - natural) / natural.max(1.0);
        for &column in automatic {
            steps[column] += pane.floor(steps[column] * more);
        }
        give_rest(pane, steps, automatic, (automatic, total));
        return;
    }
    let least = zoomed.of_text(0.0);
    let bounds: Vec<(f32, f32)> = automatic
        .iter()
        .zip(&words)
        .map(|(&column, &word)| {
            let widest = steps[column];
            if for_words <= total {
                (word, widest)
            } else {
                (least.min(word), word)
            }
        })
        .collect();
    let level = level(&bounds, total);
    let mut levelled = Vec::with_capacity(automatic.len());
    for (&column, &(low, high)) in automatic.iter().zip(&bounds) {
        steps[column] = pane.floor(level).clamp(low, high);
        if low <= level && level < high {
            levelled.push(column);
        }
    }
    give_rest(pane, steps, &levelled, (automatic, total));
}

/// How wide the columns are that share what is left of `total` equally, when
/// each keeps within its `bounds`.
fn level(bounds: &[(f32, f32)], total: f32) -> f32 {
    let (mut low, mut high) = (0.0, total.max(0.0));
    // As exact as the numbers are.
    for _ in 0..f32::MANTISSA_DIGITS {
        let middle = f32::midpoint(low, high);
        let widths = bounds
            .iter()
            .map(|&(least, most)| middle.clamp(least, most));
        if widths.sum::<f32>() > total {
            high = middle;
        } else {
            low = middle;
        }
    }
    high
}

/// Gives the last of `columns`, which were rounded down, the pixels that `all`
/// of them lack of `total` together, one each.
fn give_rest(pane: Pane, steps: &mut [f32], columns: &[usize], (all, total): (&[usize], f32)) {
    let pixel = 1.0 / pane.pixels_per_point;
    let sum: f32 = all.iter().map(|&column| steps[column]).sum();
    let left = ((total - sum) / pixel + 0.01).max(0.0) as usize;
    for &column in columns.iter().rev().take(left) {
        steps[column] += pixel;
    }
}

#[cfg(test)]
#[path = "widths_tests.rs"]
mod tests;
