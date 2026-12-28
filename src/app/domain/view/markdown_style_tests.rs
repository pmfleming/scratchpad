use super::MarkdownStyle;
use crate::app::color_contrast::{contrast_ratio, parse_hex_color};

#[test]
fn derived_colours_are_distinct_and_keep_their_contrast() {
    for (case, text, background, heading) in [
        ("dark preset", "#ffffff", "#15181d", "#689ae8"),
        ("light preset", "#000000", "#ffffff", "#4376cd"),
        ("custom grey", "#c8c8c8", "#3a3a3a", "#9ab0d0"),
        ("custom sepia", "#3b2f20", "#f4ecd8", "#8a4b2a"),
    ] {
        let rgb = |hex: &str| parse_hex_color(hex).unwrap();
        let (text, background, heading) = (rgb(text), rgb(background), rgb(heading));
        let style = MarkdownStyle::from_palette(text, background, heading);
        assert!(style.text_contrast(background) >= 4.5, "{case}: {style:?}");
        assert!(
            contrast_ratio(style.code_background, style.code_color) >= 4.5,
            "{case}: code on its band"
        );
        let marker = contrast_ratio(background, style.marker_color);
        assert!(
            (3.0..contrast_ratio(background, text)).contains(&marker),
            "{case}: marker {marker}"
        );
        assert_ne!(style.strong_color, heading, "{case}");
        assert_ne!(style.strong_color, text, "{case}");
        assert_ne!(style.link_color, heading, "{case}");
        assert_ne!(style.link_color, style.strong_color, "{case}");
        assert_ne!(style.code_background, background, "{case}");
        println!(
            "{case}: strong {:?} {:.1}:1, code {:?} {:.1}:1, marker {:?} {marker:.1}:1, band {:?}",
            style.strong_color,
            contrast_ratio(background, style.strong_color),
            style.code_color,
            contrast_ratio(background, style.code_color),
            style.marker_color,
            style.code_background,
        );
    }
}
