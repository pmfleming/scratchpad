//! Where the band under fenced code (Markdown view) lies on the galley a
//! view last painted it on.
//!
//! The band's rows follow from the galley's rows and the runs of fenced
//! lines in its slice, which change only with a new layout or a fence
//! change. A frame that paints the same galley with the same runs reuses
//! them, so it only offsets and paints them; the walk over the galley's
//! rows runs again only when either changed.
use eframe::egui::{Galley, Rangef};
use std::ops::Range;
use std::sync::{Arc, Weak};

/// One view's band rows, for the galley it last painted.
#[derive(Clone, Default)]
pub(crate) struct CodeBandRows {
    /// The galley they were found on: compared by address, which a weak
    /// reference keeps from being reused by another galley.
    galley: Weak<Galley>,
    first_line: usize,
    runs: Vec<Range<usize>>,
    /// Galley-local y ranges, in order.
    bands: Vec<Rangef>,
}

impl CodeBandRows {
    /// The band rows of `galley`, laid out from the slice starting at
    /// document line `first_line` whose runs of fenced lines `runs` yields:
    /// the last frame's when all three are the same, else what `find` puts
    /// in an empty list given the runs.
    pub(crate) fn bands<I: Iterator<Item = Range<usize>>>(
        &mut self,
        galley: &Arc<Galley>,
        first_line: usize,
        runs: impl Fn() -> I,
        find: impl FnOnce(&[Range<usize>], &mut Vec<Rangef>),
    ) -> &[Rangef] {
        let same = std::ptr::eq(self.galley.as_ptr(), Arc::as_ptr(galley))
            && self.first_line == first_line
            && self.runs.iter().cloned().eq(runs());
        if !same {
            self.galley = Arc::downgrade(galley);
            self.first_line = first_line;
            self.runs.clear();
            self.runs.extend(runs());
            self.bands.clear();
            find(&self.runs, &mut self.bands);
        }
        &self.bands
    }
}

#[cfg(test)]
#[path = "code_band_rows_tests.rs"]
mod tests;
