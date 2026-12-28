use super::{LONGEST_WORD_EMS, forget_widths, longest_word, scales, text_width};
use crate::app::fonts::{
    EDITOR_FONT_FAMILY, EditorFontPreset, EditorFontSelection, apply_editor_fonts,
};
use eframe::egui;

/// What lets a zoomed view use the widths it has: text shaped at one size and
/// scale is as wide, in ems, as at any other.
#[test]
fn widths_in_ems_hold_at_any_size() {
    let _metrics = crate::app::capacity_metrics::markdown_work_guard();
    let ctx = egui::Context::default();
    let preset = EditorFontSelection::scratchpad(EditorFontPreset::Standard);
    apply_editor_fonts(&ctx, &preset, 4.0).unwrap();
    let family = egui::FontFamily::Name(EDITOR_FONT_FAMILY.into());
    let texts = [
        "A plain cell with AV and To, fi and ffl: 12,345.67",
        "caf\u{e9} \u{1ec7} \u{3b1}\u{3b2}\u{3b3} \u{436}\u{438}\u{437}\u{43d}\u{44c}",
        "\u{65e5}\u{672c}\u{8a9e}\u{306e}\u{6587}\u{7ae0}\u{3002}\u{d55c}\u{ad6d}\u{c5b4}",
        "\u{201c}It\u{2019}s\u{201d} \u{2013} done\u{2026} \u{2022} 5 \u{20ac} \u{2192} \u{2264} 7 \u{2014} \u{2713}",
        "|",
    ];
    for text in texts {
        assert!(scales(text), "{text}");
        let mut widths = Vec::new();
        for (size, scale) in [
            (3.5, 1.0),
            (14.0, 1.0),
            (15.4, 1.25),
            (33.0, 1.75),
            (56.0, 2.0),
        ] {
            forget_widths();
            ctx.set_pixels_per_point(scale);
            let font = egui::FontId::new(size, family.clone());
            let mut width = 0.0;
            let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
            output.textures_delta.clear();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert_eq!(ui.ctx().pixels_per_point(), scale);
                width = text_width(ui, text, &font, scale) / size;
            });
            output.textures_delta.clear();
            widths.push(width);
        }
        let off = |width: &f32| (width / widths[0] - 1.0).abs();
        assert!(
            widths.iter().all(|width| off(width) < 1e-4),
            "{text}: {widths:?}"
        );
    }
    for emoji in ["\u{1F600}", "\u{231a}", "1\u{20e3}", "\u{2194}", "\u{2714}"] {
        assert!(!scales(emoji), "{emoji}");
    }
    forget_widths();
}

#[test]
fn the_longest_word_has_the_blanks_around_it() {
    let longest = |text: &str| longest_word(text.chars().map(|chr| (chr, 0.5)));
    for (text, chars) in [
        ("", 0),
        ("word", 4),
        (" a word of  ", 6),
        ("well-known", 5),
        ("\u{65e5}\u{672c}\u{8a9e}", 1),
        ("a/path/of/very/many/names", 0),
        ("see a/path/of/very/many/names", 4),
        ("|", 1),
    ] {
        assert_eq!(longest(text), chars as f32 * 0.5, "{text}");
    }
    const { assert!(LONGEST_WORD_EMS > 4.0) };
}
