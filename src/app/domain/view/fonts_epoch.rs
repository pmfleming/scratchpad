//! Whether galleys kept across frames still match egui's fonts.
//!
//! A galley's glyphs address egui's font atlas and were measured with its
//! fonts at one scale. egui empties its galley cache whenever that stops
//! holding: when it starts the atlas over (full, or new text options), when
//! it replaces its fonts (new definitions, providers or rasterizers), and a
//! different scale is a different cache entry. None of these happen in a
//! pass after text was laid out in it. So egui's galley for an empty job,
//! asked for at the start of the editor's work in a frame, is the very
//! galley it returned last time exactly when every galley kept since then
//! may still be painted. egui also drops it after a pass that did not ask
//! for it; that only costs a re-validation.
use eframe::egui;
use std::sync::Arc;

/// The fonts kept galleys were laid out or last re-validated with.
#[derive(Clone, Default)]
pub(crate) struct FontsEpoch(Option<Arc<egui::Galley>>);

impl FontsEpoch {
    /// egui's current fonts, as the token [`Self::advance`] compares. Holding
    /// the previous token keeps its address from being reused.
    pub(crate) fn current(ctx: &egui::Context) -> Arc<egui::Galley> {
        ctx.fonts_mut(|fonts| fonts.layout_job(egui::text::LayoutJob::default()))
    }

    /// Records `current`; whether it differs from the fonts recorded before,
    /// so galleys kept since then must be re-validated.
    pub(crate) fn advance(&mut self, current: Arc<egui::Galley>) -> bool {
        if self
            .0
            .as_ref()
            .is_some_and(|held| Arc::ptr_eq(held, &current))
        {
            return false;
        }
        self.0 = Some(current);
        true
    }
}
