// Preserve the editor API while the shared values are owned by the domain.
use crate::app::domain::MarkdownStyle;
pub use crate::app::domain::buffer::{OperationRecord, TextDocumentEditOperation as EditOperation};
use crate::app::domain::markdown::DocumentFences;
pub use crate::app::domain::{CharCursor, CursorRange};
use crate::app::services::settings_store::{IndentationStyle, TabDisplayMode};
use eframe::egui;
use std::cell::RefCell;
use std::ops::Range;
use std::sync::Arc;

pub(crate) type LayouterFn = Box<dyn FnMut(&egui::Ui, &str, f32) -> Arc<egui::Galley>>;

#[derive(Clone, Copy)]
pub struct EditorHighlightStyle {
    pub(super) background: egui::Color32,
    pub(super) text: egui::Color32,
}

impl EditorHighlightStyle {
    #[must_use]
    pub fn new(background: egui::Color32, text: egui::Color32) -> Self {
        Self { background, text }
    }

    pub(super) fn passive_background(self) -> egui::Color32 {
        self.background
    }

    pub(super) fn active_background(self, dark_mode: bool) -> egui::Color32 {
        if dark_mode {
            blend_colors(self.background, egui::Color32::BLACK, 0.18)
        } else {
            blend_colors(self.background, egui::Color32::BLACK, 0.28)
        }
    }

    pub(super) fn text_color(self) -> egui::Color32 {
        self.text
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TextEditOptions<'a> {
    pub(crate) request_focus: bool,
    pub(crate) word_wrap: bool,
    pub(crate) right_to_left_reading_order: bool,
    pub(crate) editor_font_id: &'a egui::FontId,
    pub(crate) text_color: egui::Color32,
    pub(crate) highlight_style: EditorHighlightStyle,
    pub(crate) warm_layout_cache: bool,
    pub(crate) indentation_style: IndentationStyle,
    pub(crate) indentation_width: u8,
    pub(crate) tab_display: TabDisplayMode,
    /// `None` with Markdown off, which skips every Markdown code path.
    pub(crate) markdown: Option<MarkdownLayout<'a>>,
    /// Where the lines that differ from the disk file are found; `None`
    /// with the setting off, which skips the change strip.
    pub(crate) line_changes: Option<&'a crate::app::app_state::save_deltas::SaveDeltaJobs>,
    /// Where the editor starts inside the scroll content: the width of the
    /// line-number gutter and padding before it. Scroll offsets count from
    /// the content's edge, so caret reveals add it.
    pub(crate) content_x_offset: f32,
}

/// Markdown display of one view for one frame.
#[derive(Clone, Copy)]
pub(crate) struct MarkdownLayout<'a> {
    pub(crate) style: MarkdownStyle,
    /// The document's fence index, lent by the app for this frame. The editor
    /// catches it up with the frame's own edits before laying out again, and
    /// reads only the states of the lines it lays out.
    pub(crate) fences: &'a RefCell<DocumentFences>,
}

impl<'a> TextEditOptions<'a> {
    #[must_use]
    pub(crate) fn new(
        request_focus: bool,
        word_wrap: bool,
        editor_font_id: &'a egui::FontId,
        text_color: egui::Color32,
        highlight_style: EditorHighlightStyle,
    ) -> Self {
        Self {
            request_focus,
            word_wrap,
            right_to_left_reading_order: false,
            editor_font_id,
            text_color,
            highlight_style,
            warm_layout_cache: true,
            indentation_style: IndentationStyle::default(),
            indentation_width: 4,
            tab_display: TabDisplayMode::default(),
            markdown: None,
            line_changes: None,
            content_x_offset: 0.0,
        }
    }

    #[must_use]
    pub(crate) fn with_indentation(
        mut self,
        indentation_style: IndentationStyle,
        indentation_width: u8,
        tab_display: TabDisplayMode,
    ) -> Self {
        self.indentation_style = indentation_style;
        self.indentation_width = indentation_width.clamp(1, 16);
        self.tab_display = tab_display;
        self
    }

    #[must_use]
    pub(crate) fn with_layout_cache_warming(mut self, enabled: bool) -> Self {
        self.warm_layout_cache = enabled;
        self
    }
}

impl CharCursor {
    pub(super) fn to_egui_ccursor(self) -> egui::text::CCursor {
        egui::text::CCursor {
            index: egui::text::CharIndex(self.index),
            prefer_next_row: self.prefer_next_row,
        }
    }
}

pub(super) fn selection_char_range(cursor_range: &CursorRange) -> Option<Range<usize>> {
    (!cursor_range.is_empty()).then(|| cursor_range.as_sorted_char_range())
}

pub(super) fn blend_colors(
    left: egui::Color32,
    right: egui::Color32,
    right_weight: f32,
) -> egui::Color32 {
    let right_weight = right_weight.clamp(0.0, 1.0);
    let left_weight = 1.0 - right_weight;
    let channel = |left: u8, right: u8| {
        ((f32::from(left) * left_weight) + (f32::from(right) * right_weight)).round() as u8
    };
    egui::Color32::from_rgb(
        channel(left.r(), right.r()),
        channel(left.g(), right.g()),
        channel(left.b(), right.b()),
    )
}

#[cfg(test)]
mod tests {
    use super::{CharCursor, CursorRange, selection_char_range};

    #[test]
    fn domain_selections_keep_direction() {
        for (a, b, expected) in [(2, 9, 2..9), (9, 2, 2..9), (0, 0, 0..0)] {
            let selection = CursorRange {
                primary: CharCursor {
                    index: a,
                    prefer_next_row: true,
                },
                secondary: CharCursor::new(b),
            };
            assert_eq!(selection.as_sorted_char_range(), expected);
            assert_eq!(selection.is_empty(), a == b);
            assert_eq!(
                selection_char_range(&selection),
                (a != b).then_some(expected)
            );
        }
    }
}
