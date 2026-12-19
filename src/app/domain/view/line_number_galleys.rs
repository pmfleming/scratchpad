//! The gutter's line numbers as laid out on the last frame.
//!
//! Each number is its own galley, painted at its row. Asking egui for each
//! one again on every frame (a string, a job, and a hash of the job) made
//! the gutter the largest part of a steady frame; keeping them makes an
//! unchanged gutter a walk over the numbers it painted last.
use super::fonts_epoch::FontsEpoch;
use eframe::egui;
use std::sync::Arc;

type NumberGalley = (usize, Arc<egui::Galley>);

/// One view's line-number galleys.
#[derive(Clone, Default)]
pub(crate) struct LineNumberGalleys {
    fonts: FontsEpoch,
    style: Option<(egui::FontId, egui::Color32)>,
    /// The last frame's numbers, ascending.
    previous: Vec<NumberGalley>,
    /// This frame's, in the order they were asked for.
    current: Vec<NumberGalley>,
    /// The first of `previous` not passed yet.
    next: usize,
}

impl LineNumberGalleys {
    /// Starts a frame whose numbers are laid out in `font_id` and `color`
    /// with egui's fonts `fonts` (`FontsEpoch::current`): the last frame's
    /// galleys are kept only if all three are unchanged.
    pub(crate) fn begin(
        &mut self,
        fonts: Arc<egui::Galley>,
        font_id: &egui::FontId,
        color: egui::Color32,
    ) {
        std::mem::swap(&mut self.previous, &mut self.current);
        self.current.clear();
        self.next = 0;
        let fonts_changed = self.fonts.advance(fonts);
        let style_changed = self
            .style
            .as_ref()
            .is_none_or(|(font, kept)| font != font_id || *kept != color);
        if style_changed {
            self.style = Some((font_id.clone(), color));
        }
        if fonts_changed || style_changed {
            self.previous.clear();
        }
    }

    /// The galley of `number`: last frame's, or what `layout` makes. Numbers
    /// asked for in ascending order are found in one pass.
    pub(crate) fn galley(
        &mut self,
        number: usize,
        layout: impl FnOnce() -> Arc<egui::Galley>,
    ) -> Arc<egui::Galley> {
        while self
            .previous
            .get(self.next)
            .is_some_and(|(kept, _)| *kept < number)
        {
            self.next += 1;
        }
        let galley = match self.previous.get(self.next) {
            Some((kept, galley)) if *kept == number => Arc::clone(galley),
            _ => layout(),
        };
        self.current.push((number, Arc::clone(&galley)));
        galley
    }
}
