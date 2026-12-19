//! A galley kept in the layout cache is painted again as it is on later
//! frames, and laid out again before it is painted once egui's fonts, the
//! display scale or the theme changed (prose and grid layouts alike).
use super::support::{Ed, metrics_guard};
use crate::app::app_state::test_support::{fill_font_atlas, monospace_as_proportional_fonts};
use eframe::egui;
use std::sync::Arc;

const TEXT: &str = "Prose before.\n\n| a | b |\n| --- | --- |\n| one | two |\n\nProse after.";

type Change = fn(&mut Ed);

/// Each change between two settled frames, and whether the galley painted
/// before it is painted again after it.
const CHANGES: [(&str, Change, bool); 5] = [
    ("nothing", |_| {}, true),
    ("an atlas reset", |ed| fill_font_atlas(&ed.ctx), false),
    (
        "new fonts",
        |ed| ed.ctx.set_fonts(monospace_as_proportional_fonts()),
        false,
    ),
    (
        "a display scale",
        |ed| ed.ctx.set_pixels_per_point(2.0),
        false,
    ),
    (
        "a theme",
        |ed| ed.ctx.set_visuals(egui::Visuals::light()),
        false,
    ),
];

#[test]
fn a_kept_galley_is_painted_again_until_the_fonts_change_and_never_stale() {
    let _guard = metrics_guard();
    for markdown in [false, true] {
        for (change, apply, reused) in CHANGES {
            let label = format!("{change}, Markdown on: {markdown}");
            let mut ed = Ed::new(TEXT, markdown);
            let before = ed.settle().galley;
            assert_eq!(ed.parts().is_some(), markdown, "{label}: a grid");
            apply(&mut ed);
            let after = ed.settle().galley;
            assert_eq!(Arc::ptr_eq(&before, &after), reused, "{label}: kept");
            assert!(
                *after == *fresh(&ed, &after),
                "{label}: painted with fonts other than egui's current ones"
            );
        }
    }
}

/// `painted` laid out again from its jobs with egui's current fonts and
/// joined as the editor joins parts.
fn fresh(ed: &Ed, painted: &egui::Galley) -> Arc<egui::Galley> {
    let Some(parts) = ed.parts() else {
        return ed
            .ctx
            .fonts_mut(|fonts| fonts.layout_job((*painted.job).clone()));
    };
    let galleys: Vec<_> = ed.ctx.fonts_mut(|fonts| {
        parts
            .part_jobs
            .iter()
            .map(|job| fonts.layout_job((**job).clone()))
            .collect()
    });
    let ppp = ed.ctx.pixels_per_point();
    Arc::new(egui::Galley::concat(
        Arc::clone(&parts.joined_job),
        &galleys,
        ppp,
    ))
}
