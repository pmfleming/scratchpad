//! A layout through the paragraph galleys is the galley egui's `layout_job`
//! returns; the paragraphs of a view's last layout are reused by its next one
//! across frames that laid nothing out, until egui's fonts change.
use super::super::{FontsEpoch, LayoutCache};
use super::ParagraphGalleys;
use crate::app::app_state::test_support::{
    monospace_as_proportional_fonts, sample_layout_cache_key,
};
use eframe::egui::{self, text::LayoutJob};
use std::sync::Arc;

fn plain(text: &str, wrap_width: f32) -> LayoutJob {
    let font = egui::FontId::monospace(14.0);
    LayoutJob::simple(text.to_owned(), font, egui::Color32::WHITE, wrap_width)
}

/// Sections that start, end and cross line breaks, one with leading space.
fn sectioned() -> LayoutJob {
    let mut job = LayoutJob::default();
    let font = egui::FontId::monospace(14.0);
    for (text, leading_space, color) in [
        ("first λ line\nsec", 0.0, egui::Color32::WHITE),
        ("ond line", 6.0, egui::Color32::RED),
        ("\n\nfourth", 0.0, egui::Color32::GREEN),
        (" line\n", 2.5, egui::Color32::WHITE),
    ] {
        let format = egui::TextFormat::simple(font.clone(), color);
        job.append(text, leading_space, format);
    }
    job.wrap.max_width = 80.3;
    job
}

fn jobs() -> [(&'static str, LayoutJob); 9] {
    let long = "a line long enough to wrap at the width ".repeat(4);
    let mut first_row_min_height = plain("one\ntwo", f32::INFINITY);
    first_row_min_height.first_row_min_height = 40.0;
    let mut right_aligned = plain("one\nlonger two", 200.0);
    right_aligned.halign = egui::Align::RIGHT;
    [
        ("one line", plain("one line", f32::INFINITY)),
        ("lines", plain("one\ntwo\nthree", f32::INFINITY)),
        ("a final line break", plain("one\ntwo\n", f32::INFINITY)),
        ("only a line break", plain("\n", f32::INFINITY)),
        ("empty lines", plain("\n\nmiddle\n\n", f32::INFINITY)),
        ("sections across lines", sectioned()),
        ("wrapped lines", plain(&format!("{long}\n{long}"), 120.6)),
        ("a first row height", first_row_min_height),
        ("right aligned", right_aligned),
    ]
}

#[test]
fn a_layout_is_the_galley_egui_lays_the_job_out_as() {
    for (label, job) in jobs() {
        let ctx = egui::Context::default();
        let mut paragraphs = ParagraphGalleys::default();
        let mut galleys = None;
        let shared = Arc::new(job.clone());
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let kept = paragraphs.layout(ui.ctx(), Arc::clone(&shared));
            let fresh = ui.fonts_mut(|fonts| fonts.layout_job(job.clone()));
            galleys = Some((kept, fresh));
        });
        output.drop_without_applying_deltas();
        let (kept, fresh) = galleys.expect("a pass ran");
        assert!(*kept == *fresh, "{label}: differs from egui's layout");
        let joined = job.text.contains('\n') && job.wrap.max_width == job.wrap.max_width.round();
        assert_eq!(
            Arc::ptr_eq(&kept.job, &shared),
            joined,
            "{label}: a galley joined from paragraphs shares the job"
        );
    }
}

type Change = fn(&egui::Context);

/// One layout, after frames that laid nothing out: what changed before it,
/// its text, whether it is italic, and whether each of its lines is a row laid out by
/// an earlier step.
struct Step {
    label: &'static str,
    change: Change,
    text: &'static str,
    italics: bool,
    reused: [bool; 3],
}

const STEPS: [Step; 9] = [
    step("first layout", "one\ntwo\nthree", [false; 3]),
    step("a line changed", "one\n2\nthree", [true, false, true]),
    step(
        "the lines of the layout before the last",
        "one\ntwo\nthree",
        [true; 3],
    ),
    step("another line", "one\nX\nthree", [true, false, true]),
    step("yet another line", "one\nY\nthree", [true, false, true]),
    step(
        "a line no layout of the last two had",
        "one\n2\nthree",
        [true, false, true],
    ),
    Step {
        italics: true,
        ..step("the same text in italics", "one\n2\nthree", [false; 3])
    },
    Step {
        change: |ctx| ctx.set_fonts(monospace_as_proportional_fonts()),
        ..step("new fonts", "one\n2\nthree", [false; 3])
    },
    Step {
        change: |ctx| ctx.set_pixels_per_point(2.0),
        ..step("a display scale", "one\n2\nthree", [false; 3])
    },
];

/// A plain layout after nothing changed.
const fn step(label: &'static str, text: &'static str, reused: [bool; 3]) -> Step {
    Step {
        label,
        change: |_| {},
        text,
        italics: false,
        reused,
    }
}

#[test]
fn paragraphs_are_reused_across_idle_frames_until_the_fonts_change() {
    let ctx = egui::Context::default();
    let mut cache = LayoutCache::default();
    let mut earlier: Vec<Arc<egui::Galley>> = Vec::new();
    for step in STEPS {
        (step.change)(&ctx);
        // A frame that finds its layout cached notes the fonts and nothing
        // else.
        let idle = ctx.run_ui(egui::RawInput::default(), |ui| {
            cache.note_fonts(FontsEpoch::current(ui.ctx()));
        });
        idle.drop_without_applying_deltas();
        let mut laid_out = None;
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            cache.note_fonts(FontsEpoch::current(ui.ctx()));
            let mut job = plain(step.text, f32::INFINITY);
            job.sections[0].format.italics = step.italics;
            let galley = cache.paragraphs().layout(ui.ctx(), Arc::new(job.clone()));
            let fresh = ui.fonts_mut(|fonts| fonts.layout_job(job));
            laid_out = Some((galley, fresh));
        });
        output.drop_without_applying_deltas();
        let (galley, fresh) = laid_out.expect("a pass ran");
        assert!(
            *galley == *fresh,
            "{}: differs from egui's layout",
            step.label
        );
        for (line, reused) in step.reused.iter().enumerate() {
            let row = &galley.rows[line].row;
            let found = earlier
                .iter()
                .flat_map(|galley| &galley.rows)
                .any(|earlier| Arc::ptr_eq(&earlier.row, row));
            assert_eq!(found, *reused, "{}: line {line} reused", step.label);
        }
        earlier.push(galley);
    }
}

/// A copy of a view's cache (the view split) does not take over the
/// paragraphs the view kept: the copy lays its first slice out afresh, the
/// view still reuses its own.
#[test]
fn a_copy_of_the_cache_starts_its_paragraphs_over() {
    let ctx = egui::Context::default();
    let layout = |cache: &mut LayoutCache| {
        let mut galley = None;
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            cache.note_fonts(FontsEpoch::current(ui.ctx()));
            let job = Arc::new(plain("one\ntwo", f32::INFINITY));
            galley = Some(cache.paragraphs().layout(ui.ctx(), job));
        });
        output.drop_without_applying_deltas();
        galley.expect("a pass ran")
    };
    let reuses = |galley: &egui::Galley, earlier: &egui::Galley| {
        galley
            .rows
            .iter()
            .zip(&earlier.rows)
            .any(|(row, earlier)| Arc::ptr_eq(&row.row, &earlier.row))
    };
    let mut cache = LayoutCache::default();
    let first = layout(&mut cache);
    let idle = ctx.run_ui(egui::RawInput::default(), |ui| {
        cache.note_fonts(FontsEpoch::current(ui.ctx()));
    });
    idle.drop_without_applying_deltas();
    let mut copy = cache.clone();
    let copied = layout(&mut copy);
    assert!(
        *copied == *first,
        "the copy: differs from the view's layout"
    );
    assert!(!reuses(&copied, &first), "the copy: reuses the view's rows");
    let again = layout(&mut cache);
    assert!(reuses(&again, &first), "the view: lays its rows out again");
}

/// A copy of a view's cache (the view split) takes over the fonts its
/// galleys were laid out with: the copy's first frame under the same fonts
/// uses them without re-validating. Galleys kept without noting the fonts
/// are re-validated on their first hit, in the copy as in the view.
#[test]
fn a_copy_of_the_cache_keeps_its_galleys_current_under_the_same_fonts() {
    for (label, fonts_noted, revalidated) in [
        ("the fonts noted before the copy", true, false),
        ("no fonts noted before the copy", false, true),
    ] {
        let ctx = egui::Context::default();
        let mut cache = LayoutCache::default();
        ctx.run_ui(egui::RawInput::default(), |ui| {
            if fonts_noted {
                cache.note_fonts(FontsEpoch::current(ui.ctx()));
            }
            let galley = ui.painter().layout_no_wrap(
                "sample".to_owned(),
                egui::FontId::default(),
                egui::Color32::WHITE,
            );
            cache.insert(sample_layout_cache_key(), galley, 6);
        })
        .drop_without_applying_deltas();
        let mut copy = cache.clone();
        let mut asked = false;
        ctx.run_ui(egui::RawInput::default(), |ui| {
            copy.note_fonts(FontsEpoch::current(ui.ctx()));
            let _ = copy.get_with_parts(&sample_layout_cache_key(), |_| {
                asked = true;
                None
            });
        })
        .drop_without_applying_deltas();
        assert_eq!(asked, revalidated, "{label}: re-validation asked");
    }
}
