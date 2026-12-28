//! Phosphor icons for egui: the Regular icon font and the icon glyphs Scratchpad uses.
//!
//! The font file is the complete Phosphor Regular font. The constants below are the
//! subset of its icons that Scratchpad uses, each with its code point in the font; add
//! a constant here, with the code point from the Phosphor catalogue, before using
//! another icon.

const FONT_NAME: &str = "phosphor";
pub const FONT_FAMILY_NAME: &str = "phosphor-icons";

#[derive(Debug, Clone, Copy)]
pub enum Variant {
    Regular,
}

impl Variant {
    pub fn font_bytes(&self) -> &'static [u8] {
        match self {
            Variant::Regular => &*include_bytes!("../res/Phosphor.ttf"),
        }
    }

    pub fn font_data(&self) -> egui::FontData {
        egui::FontData::from_static(self.font_bytes())
    }
}

#[must_use]
pub fn font_family() -> egui::FontFamily {
    egui::FontFamily::Name(FONT_FAMILY_NAME.into())
}

#[must_use]
pub fn font_id(size: f32) -> egui::FontId {
    egui::FontId::new(size, font_family())
}

pub fn add_to_fonts(fonts: &mut egui::FontDefinitions, variant: Variant) {
    // Keep icons out of text fallback chains: Phosphor includes ASCII mappings, and its
    // private-use codepoints can overlap OS fonts such as Nerd Fonts.
    fonts
        .font_data
        .insert(FONT_NAME.into(), variant.font_data().into());
    fonts.families.insert(font_family(), vec![FONT_NAME.into()]);
}

pub const ARROW_CLOCKWISE: &str = "\u{E036}";
pub const ARROW_COUNTER_CLOCKWISE: &str = "\u{E038}";
pub const ARROW_DOWN: &str = "\u{E03E}";
pub const ARROW_LEFT: &str = "\u{E058}";
pub const ARROW_LINE_UP: &str = "\u{E066}";
pub const ARROW_RIGHT: &str = "\u{E06C}";
pub const ARROW_SQUARE_IN: &str = "\u{E5DC}";
pub const ARROW_SQUARE_UP: &str = "\u{E078}";
pub const ARROW_U_UP_LEFT: &str = "\u{E08A}";
pub const ARROW_UP: &str = "\u{E08E}";
pub const ARROWS_CLOCKWISE: &str = "\u{E094}";
pub const ARROWS_COUNTER_CLOCKWISE: &str = "\u{E096}";
pub const ARROWS_IN_LINE_HORIZONTAL: &str = "\u{E530}";
pub const ARROWS_IN_LINE_VERTICAL: &str = "\u{E532}";
pub const ARROWS_OUT_LINE_HORIZONTAL: &str = "\u{E534}";
pub const ARROWS_OUT_LINE_VERTICAL: &str = "\u{E536}";
pub const ARROWS_SPLIT: &str = "\u{ED3C}";
pub const BRACKETS_SQUARE: &str = "\u{E85E}";
pub const CARET_DOUBLE_DOWN: &str = "\u{E126}";
pub const CARET_DOUBLE_UP: &str = "\u{E12C}";
pub const CARET_DOWN: &str = "\u{E136}";
pub const CARET_LEFT: &str = "\u{E138}";
pub const CARET_RIGHT: &str = "\u{E13A}";
pub const CARET_UP_DOWN: &str = "\u{E140}";
pub const CHECK: &str = "\u{E182}";
pub const CLIPBOARD_TEXT: &str = "\u{E198}";
pub const CLOCK_COUNTER_CLOCKWISE: &str = "\u{E1A0}";
pub const COLUMNS: &str = "\u{E546}";
pub const COLUMNS_PLUS_LEFT: &str = "\u{E544}";
pub const COLUMNS_PLUS_RIGHT: &str = "\u{E542}";
pub const COPY: &str = "\u{E1CA}";
pub const DOT: &str = "\u{ECDE}";
pub const DOTS_SIX: &str = "\u{E794}";
pub const FILE: &str = "\u{E230}";
pub const FILE_PLUS: &str = "\u{E236}";
pub const FILE_TEXT: &str = "\u{E23A}";
pub const FILE_X: &str = "\u{E23C}";
pub const FLAG: &str = "\u{E244}";
pub const FLOPPY_DISK: &str = "\u{E248}";
pub const FOLDER_OPEN: &str = "\u{E256}";
pub const GEAR: &str = "\u{E270}";
pub const INFO: &str = "\u{E2CE}";
pub const MAGNIFYING_GLASS: &str = "\u{E30C}";
pub const MARKDOWN_LOGO: &str = "\u{E508}";
pub const MINUS: &str = "\u{E32A}";
pub const PENCIL_SIMPLE_LINE: &str = "\u{EBC6}";
pub const PLUS: &str = "\u{E3D4}";
pub const PUSH_PIN: &str = "\u{E3E2}";
pub const ROWS: &str = "\u{E5A2}";
pub const ROWS_PLUS_BOTTOM: &str = "\u{E59E}";
pub const ROWS_PLUS_TOP: &str = "\u{E5A0}";
pub const SCISSORS: &str = "\u{EAE0}";
pub const SELECTION_ALL: &str = "\u{E746}";
pub const SKIP_BACK: &str = "\u{E5A4}";
pub const SKIP_FORWARD: &str = "\u{E5A6}";
pub const SORT_ASCENDING: &str = "\u{E444}";
pub const SORT_DESCENDING: &str = "\u{E446}";
pub const SQUARE: &str = "\u{E45E}";
pub const SWAP: &str = "\u{E83C}";
pub const TABLE: &str = "\u{E476}";
pub const TABS: &str = "\u{E778}";
pub const TEXT_AA: &str = "\u{E6EE}";
pub const TEXT_ALIGN_JUSTIFY: &str = "\u{E482}";
pub const TEXT_ALIGN_LEFT: &str = "\u{E484}";
pub const TEXT_ALIGN_RIGHT: &str = "\u{E486}";
pub const TRANSLATE: &str = "\u{E4A2}";
pub const TRASH: &str = "\u{E4A6}";
pub const WARNING: &str = "\u{E4E0}";
pub const WARNING_CIRCLE: &str = "\u{E4E2}";
pub const WARNING_OCTAGON: &str = "\u{E4E4}";
pub const X: &str = "\u{E4F6}";
pub const X_SQUARE: &str = "\u{E4FA}";

#[cfg(test)]
mod tests {
    use super::{FONT_NAME, GEAR, Variant, add_to_fonts, font_family, font_id};

    #[test]
    fn icon_font_is_isolated_from_interface_font_fallbacks() {
        let mut fonts = egui::FontDefinitions::default();
        let proportional_before = fonts.families[&egui::FontFamily::Proportional].clone();

        add_to_fonts(&mut fonts, Variant::Regular);

        assert_eq!(
            fonts.families[&egui::FontFamily::Proportional],
            proportional_before
        );
        assert_eq!(fonts.families[&font_family()], [FONT_NAME]);
    }

    #[test]
    fn dedicated_family_renders_phosphor_icons() {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        add_to_fonts(&mut fonts, Variant::Regular);
        ctx.set_fonts(fonts);

        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.fonts_mut(|fonts| {
                assert!(fonts.has_glyph(&font_id(16.0), GEAR.chars().next().unwrap()));
            });
        });
        output.textures_delta.clear();
    }
}
