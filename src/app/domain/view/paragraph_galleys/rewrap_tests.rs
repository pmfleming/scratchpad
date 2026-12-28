//! A line wrapped by cutting its row is the galley egui lays it out as.
use super::super::ParagraphGalleys;
use super::{can_cut, rewrap};
use eframe::egui::{self, Color32, FontId, Galley, TextFormat, text::LayoutJob};

const TEXTS: [&str; 14] = [
    "The quick brown fox jumps over the lazy dog, twice over, and AVAST Tom.",
    "one_very_long_word_without_a_place_to_break_it_anywhere_at_all",
    "https://www.example.com/a/path/with-dashes/and.dots?and=more&so=on",
    "well-known half-way mother-in-law state-of-the-art",
    "また日本語の長い文章がここに入りますので、折り返しが必要になります（よね）。ッャ々",
    "mixed 日本語 and Latin漢字text in「one」cell",
    "blanks      in      the      middle   and at the end      ",
    "    blanks first",
    "no\u{a0}break\u{a0}spaces\u{202f}hold\u{2007}words together here",
    "e\u{301}clair cafe\u{301} na\u{ef}ve co\u{f6}perate Å Ω ﬁ ffi office",
    "👩‍👩‍👧‍👦 family 🇬🇧 flags 😀😀😀😀😀😀😀",
    "a\ttab and\tanother\ttab",
    "W",
    "ii iii iiii iiiii iiiiii iiiiiii",
];

fn job(text: &str, italics: bool, width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let split = text.char_indices().nth(text.chars().count() / 2);
    let (first, second) = text.split_at(split.map_or(0, |(at, _)| at));
    for (text, color) in [(first, Color32::WHITE), (second, Color32::RED)] {
        let format = TextFormat {
            italics,
            line_height: Some(22.0),
            ..TextFormat::simple(FontId::proportional(15.0), color)
        };
        if !text.is_empty() {
            job.append(text, 0.0, format);
        }
    }
    job.wrap.max_width = width;
    job
}

fn near(a: f32, b: f32) -> bool {
    // Bounds of nothing are infinite.
    a == b || (a - b).abs() < 1e-3
}

fn near_rects(a: egui::Rect, b: egui::Rect) -> bool {
    near(a.min.x, b.min.x)
        && near(a.min.y, b.min.y)
        && near(a.max.x, b.max.x)
        && near(a.max.y, b.max.y)
}

/// Checks `cut` is `laid_out`, but for the last bits of its coordinates.
fn assert_same(cut: &Galley, laid_out: &Galley, case: &str) {
    assert_eq!(cut.job, laid_out.job, "{case}");
    assert_eq!(cut.rows.len(), laid_out.rows.len(), "{case}");
    assert!(
        near_rects(cut.rect, laid_out.rect),
        "{case}: {} {}",
        cut.rect,
        laid_out.rect
    );
    assert!(near_rects(cut.mesh_bounds, laid_out.mesh_bounds), "{case}");
    let counts = |galley: &Galley| (galley.num_vertices, galley.num_indices, galley.elided);
    assert_eq!(counts(cut), counts(laid_out), "{case}");
    assert_eq!(cut.intrinsic_size(), laid_out.intrinsic_size(), "{case}");
    for (row, (cut, laid_out)) in cut.rows.iter().zip(&laid_out.rows).enumerate() {
        let case = format!("{case}: row {row}");
        assert!(near_rects(cut.rect(), laid_out.rect()), "{case}");
        assert_eq!(cut.ends_with_newline, laid_out.ends_with_newline, "{case}");
        assert_eq!(cut.glyphs.len(), laid_out.glyphs.len(), "{case}");
        for (a, b) in cut.glyphs.iter().zip(&laid_out.glyphs) {
            assert!(
                near(a.pos.x, b.pos.x) && near(a.pos.y, b.pos.y),
                "{case}: {a:?} {b:?}"
            );
            let mut moved = *a;
            moved.pos = b.pos;
            assert_eq!(moved, *b, "{case}");
        }
        let (a, b) = (&cut.visuals, &laid_out.visuals);
        assert!(near_rects(a.mesh_bounds, b.mesh_bounds), "{case}");
        assert_eq!(a.glyph_vertex_range, b.glyph_vertex_range, "{case}");
        assert_eq!(a.glyph_index_start, b.glyph_index_start, "{case}");
        assert_eq!(a.mesh.indices, b.mesh.indices, "{case}");
        assert_eq!(a.mesh.vertices.len(), b.mesh.vertices.len(), "{case}");
        for (a, b) in a.mesh.vertices.iter().zip(&b.mesh.vertices) {
            assert!(near(a.pos.x, b.pos.x) && near(a.pos.y, b.pos.y), "{case}");
            assert_eq!((a.uv, a.color), (b.uv, b.color), "{case}");
        }
    }
}

#[test]
fn a_cut_row_is_the_line_egui_wraps() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(scale);
        // The scale is taken up by the second pass.
        ctx.run_ui(egui::RawInput::default(), |_| ())
            .drop_without_applying_deltas();
        let mut wrapped = 0;
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for (text, italics) in TEXTS.iter().flat_map(|text| [(text, false), (text, true)]) {
                let unwrapped =
                    ui.fonts_mut(|fonts| fonts.layout_job(job(text, italics, f32::INFINITY)));
                for width in (1..400).step_by(3) {
                    let job = job(text, italics, width as f32);
                    assert!(can_cut(&job));
                    let Some(cut) = rewrap(&unwrapped, job.clone()) else {
                        continue;
                    };
                    wrapped += 1;
                    let laid_out = ui.fonts_mut(|fonts| fonts.layout_job(job));
                    let case = format!("{scale} {width} {italics} {text}");
                    assert_same(&cut, &laid_out, &case);
                }
            }
        });
        output.drop_without_applying_deltas();
        assert!(wrapped > 1000, "{scale}: {wrapped}");
    }
}

/// What a cut row would not show is laid out by egui.
#[test]
fn lines_with_more_than_glyphs_are_left_to_egui() {
    let plain = job(TEXTS[0], false, 90.0);
    let with = |change: fn(&mut LayoutJob)| {
        let mut job = plain.clone();
        change(&mut job);
        job
    };
    let changes: [fn(&mut LayoutJob); 6] = [
        |job| job.sections[1].format.background = Color32::GRAY,
        |job| job.sections[0].format.underline = egui::Stroke::new(1.0, Color32::RED),
        |job| job.sections[0].format.strikethrough = egui::Stroke::new(1.0, Color32::RED),
        |job| job.halign = egui::Align::RIGHT,
        |job| job.wrap.max_rows = 2,
        |job| job.wrap.max_width = f32::INFINITY,
    ];
    assert!(can_cut(&plain));
    for (index, change) in changes.into_iter().enumerate() {
        assert!(!can_cut(&with(change)), "{index}");
    }
    let mut taller = plain.clone();
    taller.sections[1].format.line_height = Some(30.0);
    let mut paragraphs = ParagraphGalleys::default();
    let ctx = egui::Context::default();
    let output = ctx.run_ui(egui::RawInput::default(), |ui| {
        for job in [&plain, &taller] {
            let kept = paragraphs.layout_line(ui.ctx(), job);
            let laid_out = ui.fonts_mut(|fonts| fonts.layout_job(job.clone()));
            assert_same(&kept, &laid_out, "through the paragraphs");
        }
    });
    output.drop_without_applying_deltas();
}
