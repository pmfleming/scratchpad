//! The paragraphs of a view's last layout, kept for its next one.
//!
//! egui lays a job of several lines out one paragraph (line) at a time and
//! joins them, keeping the job's galley and each paragraph's in its own
//! cache, but only until a pass that does not ask for them. The layout cache
//! serves an unchanged slice without asking egui, so by the time the slice
//! changes (a scroll step, a selection, a keystroke) egui has let them go and
//! would lay every line out again. Here a layout splits its job into
//! paragraphs exactly as egui does, reuses what the view laid out in its last
//! two passes that laid anything out, asks egui only for the other
//! paragraphs, and joins them as egui does: the galley is the one
//! `layout_job` returns. Two, because a frame that edits first finds the
//! slice as it was (asking egui for it again kept the frame before's
//! paragraphs alive too): typing that moves a column's width back and forth
//! finds the rows of two frames ago.
//!
//! A galley is found by a hash of the cheap parts of what it is laid out
//! from (text, section ranges, spacing and colours) and then compared in
//! full; a paragraph is read from its job's text and sections, without
//! building its own job unless it has to be laid out. (Hashing every
//! section's format, as egui does, costs more than the comparison.)
mod rewrap;

pub(crate) use rewrap::word_ends;

use crate::app::memory_budget::{self, BudgetCategory};
use eframe::egui::{
    self, Galley,
    epaint::FontsView,
    text::{ByteIndex, LayoutJob, LayoutSection},
};
use rustc_hash::FxHashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

/// A galley kept, and the hashes of its paragraphs when it was joined from
/// paragraphs: reusing it keeps them too.
#[derive(Clone)]
struct Kept {
    galley: Arc<Galley>,
    paragraphs: Arc<[u64]>,
}

type Galleys = FxHashMap<u64, Kept>;

/// One view's job and paragraph galleys. Valid only with the fonts they
/// were laid out with: the owner clears them when egui's fonts change.
#[derive(Clone, Default)]
pub(crate) struct ParagraphGalleys {
    /// The egui pass `current` was laid out in.
    pass: u64,
    /// What the last two passes that laid anything out used, by hash,
    /// newest first.
    earlier: [Galleys; 2],
    /// What this pass used.
    current: Galleys,
    /// Text bytes of all, charged to the layout budget.
    bytes: usize,
}

impl ParagraphGalleys {
    /// `job` laid out as egui's `FontsView::layout_job` lays it out. A galley
    /// joined from paragraphs shares the job rather than a copy of it.
    pub(crate) fn layout(&mut self, ctx: &egui::Context, mut job: Arc<LayoutJob>) -> Arc<Galley> {
        if !(job.break_on_newline && job.wrap.max_rows == usize::MAX && job.text.contains('\n')) {
            return ctx.fonts_mut(|fonts| fonts.layout_job(Arc::unwrap_or_clone(job)));
        }
        self.begin(ctx.cumulative_pass_nr());
        // As egui rounds it before splitting.
        let rounded = job.wrap.max_width.round();
        if job.wrap.max_width.is_finite() && job.wrap.max_width != rounded {
            Arc::make_mut(&mut job).wrap.max_width = rounded;
        }
        let whole = Paragraph {
            job: &job,
            range: 0..job.text.len(),
            first_section: 0,
        };
        let hash = egui::util::hash(&whole);
        if let Some(galley) = self.reuse(hash, &whole) {
            return galley;
        }
        let (galleys, paragraphs): (Vec<_>, Vec<_>) =
            ctx.fonts_mut(|fonts| self.paragraphs(fonts, &job));
        let galley = Galley::concat(job, &galleys, ctx.pixels_per_point());
        self.keep(hash, Arc::new(galley), paragraphs.into())
    }

    /// `job`, of one line, laid out as egui lays it out and kept as a
    /// paragraph is. A line that wraps is made from the same line unwrapped,
    /// which is kept with it: at another width only that is cut anew. Not
    /// the first lines of all, as after each step of a zoom: they may well be
    /// shown at no other width.
    pub(crate) fn layout_line(&mut self, ctx: &egui::Context, job: &LayoutJob) -> Arc<Galley> {
        self.begin(ctx.cumulative_pass_nr());
        let whole = Paragraph {
            job,
            range: 0..job.text.len(),
            first_section: 0,
        };
        let hash = egui::util::hash(&whole);
        self.reuse(hash, &whole).unwrap_or_else(|| {
            if self.earlier.iter().any(|earlier| !earlier.is_empty()) && rewrap::can_cut(job) {
                let mut unwrapped = job.clone();
                unwrapped.wrap.max_width = f32::INFINITY;
                let (unwrapped, whole) = self.unwrapped(ctx, unwrapped);
                if let Some(galley) = rewrap::rewrap(&unwrapped, job.clone()) {
                    return self.keep(hash, Arc::new(galley), Arc::new([whole]));
                }
            }
            let galley = ctx.fonts_mut(|fonts| fonts.layout_job(job.clone()));
            self.keep(hash, galley, Arc::default())
        })
    }

    /// `job`, of one line that does not wrap, laid out, and its hash.
    fn unwrapped(&mut self, ctx: &egui::Context, job: LayoutJob) -> (Arc<Galley>, u64) {
        let whole = Paragraph {
            job: &job,
            range: 0..job.text.len(),
            first_section: 0,
        };
        let hash = egui::util::hash(&whole);
        let galley = self.reuse(hash, &whole).unwrap_or_else(|| {
            let galley = ctx.fonts_mut(|fonts| fonts.layout_job(job));
            self.keep(hash, galley, Arc::default())
        });
        (galley, hash)
    }

    /// Forgets every galley (new fonts).
    pub(crate) fn clear(&mut self) {
        self.earlier.iter_mut().for_each(Galleys::clear);
        self.current.clear();
        memory_budget::record_free(BudgetCategory::Layout, std::mem::take(&mut self.bytes));
    }

    /// Starts pass `pass`: what the last two passes that laid anything out
    /// used is kept until this one has looked it up. Nothing is kept while
    /// the layout budget is exceeded.
    fn begin(&mut self, pass: u64) {
        if pass == self.pass {
            return;
        }
        self.pass = pass;
        if memory_budget::over_budget(BudgetCategory::Layout) {
            self.clear();
            return;
        }
        let dropped = self.earlier[1].values().map(Kept::bytes).sum();
        self.refund(dropped);
        self.earlier[1].clear();
        self.earlier.swap(0, 1);
        std::mem::swap(&mut self.earlier[0], &mut self.current);
    }

    /// The galleys of `job`'s paragraphs, kept or laid out by egui, and their
    /// hashes.
    fn paragraphs(
        &mut self,
        fonts: &mut FontsView<'_>,
        job: &LayoutJob,
    ) -> (Vec<Arc<Galley>>, Vec<u64>) {
        let mut first_section = 0;
        paragraph_ranges(&job.text)
            .map(|range| {
                let start = ByteIndex(range.start);
                first_section += job.sections[first_section..]
                    .iter()
                    .take_while(|section| section.byte_range.end <= start)
                    .count();
                let paragraph = Paragraph {
                    job,
                    range,
                    first_section,
                };
                let hash = egui::util::hash(&paragraph);
                let galley = match self.reuse(hash, &paragraph) {
                    Some(galley) => galley,
                    None => self.keep(hash, fonts.layout_job(paragraph.job()), Arc::default()),
                };
                (galley, hash)
            })
            .collect()
    }

    /// The galley of `paragraph` (hashed as `hash`) if this pass or one of
    /// the last two laid it out; kept for this pass, with its paragraphs.
    fn reuse(&mut self, hash: u64, paragraph: &Paragraph<'_>) -> Option<Arc<Galley>> {
        let laid_out = |kept: &Kept| paragraph.is_job_of(&kept.galley);
        if let Some(kept) = self.current.get(&hash) {
            return laid_out(kept).then(|| Arc::clone(&kept.galley));
        }
        let earlier = self
            .earlier
            .iter()
            .position(|galleys| galleys.get(&hash).is_some_and(laid_out))?;
        let kept = self.earlier[earlier].remove(&hash)?;
        for paragraph in kept.paragraphs.iter() {
            if let Some(kept) = self.take_earlier(*paragraph) {
                self.current.insert(*paragraph, kept);
            }
        }
        let galley = Arc::clone(&kept.galley);
        self.current.insert(hash, kept);
        Some(galley)
    }

    fn take_earlier(&mut self, hash: u64) -> Option<Kept> {
        self.earlier
            .iter_mut()
            .find_map(|galleys| galleys.remove(&hash))
    }

    /// Keeps `galley`, hashed as `hash`, for this pass.
    fn keep(&mut self, hash: u64, galley: Arc<Galley>, paragraphs: Arc<[u64]>) -> Arc<Galley> {
        let kept = Kept {
            galley: Arc::clone(&galley),
            paragraphs,
        };
        self.bytes += kept.bytes();
        memory_budget::record_alloc(BudgetCategory::Layout, kept.bytes());
        if let Some(replaced) = self.current.insert(hash, kept) {
            self.refund(replaced.bytes());
        }
        galley
    }

    fn refund(&mut self, bytes: usize) {
        self.bytes = self.bytes.saturating_sub(bytes);
        memory_budget::record_free(BudgetCategory::Layout, bytes);
    }
}

impl Kept {
    /// What it is charged to the layout budget: its text.
    fn bytes(&self) -> usize {
        self.galley.job.text.len()
    }
}

/// The byte ranges of the paragraphs egui splits `text` into: one per line
/// without its line break, except that a final line break stays with the
/// last paragraph.
fn paragraph_ranges(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut start = 0;
    std::iter::from_fn(move || {
        if start >= text.len() {
            return None;
        }
        let mut end = text[start..].find('\n').map_or(text.len(), |at| start + at);
        if end + 1 == text.len() {
            end += 1;
        }
        let range = start..end;
        start = end + 1;
        Some(range)
    })
}

/// The paragraph at `range` of `job`, whose sections start at
/// `first_section` (the first that does not end before it).
struct Paragraph<'a> {
    job: &'a LayoutJob,
    range: Range<usize>,
    first_section: usize,
}

impl Paragraph<'_> {
    /// Its sections as egui cuts them: each one's leading space, the section,
    /// and its byte range in the paragraph.
    fn sections(&self) -> impl Iterator<Item = (f32, &LayoutSection, Range<ByteIndex>)> {
        let (start, end) = (ByteIndex(self.range.start), ByteIndex(self.range.end));
        self.job.sections[self.first_section..]
            .iter()
            .take_while(move |section| section.byte_range.start <= end)
            .map(move |section| {
                let range = &section.byte_range;
                let leading_space = if start <= range.start {
                    section.leading_space
                } else {
                    0.0
                };
                let clipped =
                    range.start.saturating_sub(start.0)..range.end.min(end).saturating_sub(start.0);
                (leading_space, section, clipped)
            })
    }

    /// Whether `galley` was laid out from its job.
    fn is_job_of(&self, galley: &Galley) -> bool {
        let (laid, job) = (&*galley.job, self.job);
        laid.text == job.text[self.range.clone()]
            && laid.wrap == job.wrap
            && laid.first_row_min_height == self.first_row_min_height()
            && (laid.break_on_newline, laid.halign, laid.justify)
                == (job.break_on_newline, job.halign, job.justify)
            && (laid.round_output_to_gui, laid.keep_trailing_whitespace)
                == (job.round_output_to_gui, job.keep_trailing_whitespace)
            && laid.sections.len() == self.sections().count()
            && laid.sections.iter().zip(self.sections()).all(
                |(laid, (leading_space, section, range))| {
                    laid.leading_space == leading_space
                        && laid.wrap_indent == section.wrap_indent
                        && laid.byte_range == range
                        && laid.format == section.format
                },
            )
    }

    fn first_row_min_height(&self) -> f32 {
        if self.range.start == 0 {
            self.job.first_row_min_height
        } else {
            0.0
        }
    }

    /// Its job, as egui builds it.
    fn job(&self) -> LayoutJob {
        let job = self.job;
        LayoutJob {
            text: job.text[self.range.clone()].to_owned(),
            sections: self
                .sections()
                .map(|(leading_space, section, byte_range)| LayoutSection {
                    leading_space,
                    wrap_indent: section.wrap_indent,
                    byte_range,
                    format: section.format.clone(),
                })
                .collect(),
            wrap: job.wrap,
            first_row_min_height: self.first_row_min_height(),
            break_on_newline: job.break_on_newline,
            halign: job.halign,
            justify: job.justify,
            round_output_to_gui: job.round_output_to_gui,
            keep_trailing_whitespace: job.keep_trailing_whitespace,
        }
    }
}

/// The parts of what it is laid out from that are cheap to hash; the rest
/// is compared (`Paragraph::is_job_of`).
impl Hash for Paragraph<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.job.text[self.range.clone()].hash(state);
        for (leading_space, section, range) in self.sections() {
            leading_space.to_bits().hash(state);
            section.wrap_indent.to_bits().hash(state);
            range.hash(state);
            section.format.color.hash(state);
            section.format.background.hash(state);
            if section.format.extra_letter_spacing != 0.0 {
                let spacing = section.format.extra_letter_spacing;
                spacing.to_bits().hash(state);
            }
        }
        self.job.wrap.max_width.to_bits().hash(state);
    }
}

#[cfg(test)]
#[path = "paragraph_galleys_tests.rs"]
mod tests;
