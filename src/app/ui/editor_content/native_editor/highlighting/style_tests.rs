//! The code font is looked up only for a slice holding fenced code; any
//! other slice is laid out exactly as with it.
use super::{
    GalleyHighlights, HighlightLayoutStyle, MarkdownKind, MarkdownSpan, layout_job_with_highlights,
};
use crate::app::domain::markdown::DocumentFences;
use crate::app::domain::{BufferState, MarkdownStyle, SearchHighlightState};
use crate::app::ui::editor_content::native_editor::{
    EditorHighlightStyle, MarkdownLayout, TextEditOptions,
};
use eframe::egui;
use std::cell::RefCell;

fn span(chars: std::ops::Range<usize>, kind: MarkdownKind) -> MarkdownSpan {
    MarkdownSpan { chars, kind }
}

#[test]
fn a_slice_without_fenced_code_is_laid_out_as_with_the_code_font() {
    use MarkdownKind::{Heading, InlineCode, Italic, Marker, Strong};
    let fenced = [span(0..1, MarkdownKind::Code)];
    let mut buffer = BufferState::new("a.md".into(), String::new(), None);
    let fences = RefCell::new(DocumentFences::start(buffer.document_mut()));
    let font = egui::FontId::monospace(14.0);
    let mut options = TextEditOptions::new(
        false,
        true,
        &font,
        egui::Color32::WHITE,
        EditorHighlightStyle::new(egui::Color32::YELLOW, egui::Color32::BLACK),
    );
    options.markdown = Some(MarkdownLayout {
        style: MarkdownStyle::from_palette(
            egui::Color32::WHITE,
            egui::Color32::BLACK,
            egui::Color32::LIGHT_BLUE,
        ),
        fences: &fences,
    });
    let search = SearchHighlightState::default();
    for (case, text, spans) in [
        ("no span", "plain text", vec![]),
        ("a heading", "# h\nx", vec![span(0..3, Heading)]),
        (
            "emphasis and a code span",
            "a **b** _c_ `d`",
            vec![
                span(2..4, Marker),
                span(4..5, Strong),
                span(5..7, Marker),
                span(8..9, Marker),
                span(9..10, Italic),
                span(10..11, Marker),
                span(12..15, InlineCode),
                span(12..13, Marker),
                span(14..15, Marker),
            ],
        ),
    ] {
        egui::Context::default()
            .run_ui(egui::RawInput::default(), |ui| {
                let job = |style| {
                    let highlights = GalleyHighlights {
                        search: &search,
                        selection: Some(1..6),
                        markdown: &spans,
                    };
                    layout_job_with_highlights(text, highlights, style)
                };
                let lean = HighlightLayoutStyle::new(ui, options, 300.0, &spans);
                let full = HighlightLayoutStyle::new(ui, options, 300.0, &fenced);
                assert!(lean.code.is_none() && full.code.is_some(), "{case}");
                assert_eq!(job(lean), job(full), "{case}");
            })
            .drop_without_applying_deltas();
    }
}

#[test]
fn a_block_going_on_below_the_slice_ends_its_job_as_its_lines_end_further_up() {
    let mut buffer = BufferState::new("a.md".into(), String::new(), None);
    let fences = RefCell::new(DocumentFences::start(buffer.document_mut()));
    let font = egui::FontId::monospace(14.0);
    let mut options = TextEditOptions::new(
        false,
        true,
        &font,
        egui::Color32::WHITE,
        EditorHighlightStyle::new(egui::Color32::YELLOW, egui::Color32::BLACK),
    );
    options.markdown = Some(MarkdownLayout {
        style: MarkdownStyle::from_palette(
            egui::Color32::WHITE,
            egui::Color32::BLACK,
            egui::Color32::LIGHT_BLUE,
        ),
        fences: &fences,
    });
    let search = SearchHighlightState::default();
    let code = |chars| span(chars, MarkdownKind::Code);
    for (case, spans, line_break) in [
        ("the block ends with the slice", vec![code(2..5)], true),
        (
            "the block goes on below",
            vec![code(2..5), code(5..5)],
            false,
        ),
    ] {
        egui::Context::default()
            .run_ui(egui::RawInput::default(), |ui| {
                let highlights = GalleyHighlights {
                    search: &search,
                    selection: None,
                    markdown: &spans,
                };
                let style = HighlightLayoutStyle::new(ui, options, 300.0, &spans);
                let job = layout_job_with_highlights("x\na\nb", highlights, style);
                let last = job.sections.last().expect("sections");
                assert_eq!(
                    last.byte_range.is_empty(),
                    line_break,
                    "{case}: the empty section of a line break"
                );
            })
            .drop_without_applying_deltas();
    }
}
