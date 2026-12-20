//! The band rows are found again only when the galley, the slice's first
//! line or its runs of fenced lines changed.
use super::CodeBandRows;
use eframe::egui::{self, Rangef};
use std::ops::Range;
use std::sync::Arc;

fn galleys() -> [Arc<egui::Galley>; 2] {
    let ctx = egui::Context::default();
    let mut galleys = None;
    let output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let layout = |text: &str| {
            let font = egui::FontId::monospace(14.0);
            ui.fonts_mut(|fonts| fonts.layout_no_wrap(text.into(), font, egui::Color32::WHITE))
        };
        galleys = Some([layout("a\nb"), layout("c\nd")]);
    });
    output.drop_without_applying_deltas();
    galleys.expect("laid out")
}

/// A frame: its label, galley, first line and runs (start, end), and whether
/// the rows are found again.
type Step<'a> = (
    &'a str,
    &'a Arc<egui::Galley>,
    usize,
    &'a [(usize, usize)],
    bool,
);

#[test]
fn rows_are_found_again_only_when_what_they_depend_on_changed() {
    let [first, second] = galleys();
    let mut rows = CodeBandRows::default();
    let steps: [Step<'_>; 9] = [
        ("first frame", &first, 0, &[(1, 2)], true),
        ("same galley, line and runs", &first, 0, &[(1, 2)], false),
        ("other runs", &first, 0, &[(0, 2)], true),
        ("other first line", &first, 4, &[(0, 2)], true),
        ("other galley", &second, 4, &[(0, 2)], true),
        ("same again", &second, 4, &[(0, 2)], false),
        ("a run more", &second, 4, &[(0, 2), (3, 4)], true),
        ("a run fewer", &second, 4, &[(0, 2)], true),
        ("same once more", &second, 4, &[(0, 2)], false),
    ];
    for (label, galley, first_line, runs, found) in steps {
        let runs: Vec<Range<usize>> = runs.iter().map(|&(start, end)| start..end).collect();
        let mut called = false;
        let bands = rows.bands(galley, first_line, runs.iter().cloned(), |seen, bands| {
            called = true;
            assert_eq!(seen, runs, "{label}: the runs are handed over");
            bands.push(Rangef::new(first_line as f32, 1.0));
        });
        assert_eq!(bands, [Rangef::new(first_line as f32, 1.0)], "{label}");
        assert_eq!(called, found, "{label}");
    }
}
