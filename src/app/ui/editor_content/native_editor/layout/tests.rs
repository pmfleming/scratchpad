use super::{
    LineWindow, TextPin, cursor_line_for_viewport_slice, display_text_slice, editor_interaction_id,
    preview_text_slice, viewport_text_slice,
};
use crate::app::domain::{
    BufferState, CursorRevealMode, EditorViewState, SearchReplacementPreview,
    SearchReplacementPreviewEntry,
};
use crate::app::ui::editor_content::native_editor::{
    CharCursor, CursorRange, EditorHighlightStyle, TextEditOptions,
};
use eframe::egui;

#[test]
fn editor_interaction_id_is_stable_per_view() {
    assert_eq!(editor_interaction_id(7), editor_interaction_id(7));
    assert_ne!(editor_interaction_id(7), editor_interaction_id(8));
}

#[test]
fn viewport_slice_ignores_offscreen_cursor_without_pending_reveal() {
    let buffer = BufferState::new("sample.txt".to_owned(), numbered_lines(200), None);
    let mut view = view_with_cursor_at_line(&buffer, 120);

    assert_eq!(
        cursor_line_for_viewport_slice(&buffer, &view, &mut TextPin::default()).unwrap(),
        None
    );
    view.request_cursor_reveal(CursorRevealMode::KeepVisible);
    assert_eq!(
        cursor_line_for_viewport_slice(&buffer, &view, &mut TextPin::default()).unwrap(),
        Some(120)
    );
}

/// A view of 40 lines from line 1,000 of a document of 10,000 lines.
fn window_of_forty_lines(markdown: bool) -> LineWindow {
    let viewport = egui::Rect::from_min_size(egui::pos2(0.0, 20_000.0), egui::vec2(800.0, 800.0));
    LineWindow::of_viewport(viewport, 20.0, 10_000, markdown)
}

#[test]
fn a_slice_holds_the_viewport_and_a_caret_near_it_or_only_a_caret_far_away() {
    // The caret's line, then the slice's first and last line and whether the
    // slice still holds the viewport.
    let cases = [
        (None, 976, 1064, true),
        (Some(1_020), 976, 1064, true),
        (Some(976), 976, 1064, true),
        (Some(1_064), 976, 1064, true),
        // An arrow key, Page Up and a little more keep the viewport.
        (Some(975), 951, 1064, true),
        (Some(960), 936, 1064, true),
        (Some(936), 912, 1064, true),
        // Farther away, on either side: only around the caret.
        (Some(935), 911, 959, false),
        (Some(0), 0, 24, false),
        (Some(1_065), 1_041, 1_089, false),
        // In the last viewport: from where every view there starts.
        (Some(9_999), 9_936, 9_999, false),
        (Some(9_961), 9_936, 9_985, false),
        (Some(9_959), 9_935, 9_983, false),
        // Not a line of the document.
        (Some(10_000), 976, 1064, true),
    ];
    for (caret, first, last, covers) in cases {
        let lines = window_of_forty_lines(false).slice_lines(caret, 10_000);
        assert_eq!(
            (lines.first, lines.last, lines.covers_viewport),
            (first, last, covers),
            "caret on line {caret:?}"
        );
    }
}

#[test]
fn a_markdown_slice_has_more_lines_below() {
    let plain = window_of_forty_lines(false);
    let mut markdown = window_of_forty_lines(true);
    assert_eq!((plain.below, markdown.below), (24, 24));
    markdown.below = 60;
    let last = |caret| markdown.slice_lines(caret, 10_000).last;
    assert_eq!(
        [last(None), last(Some(970)), last(Some(0))],
        [1_100, 1_100, 24]
    );
    // 60 visible lines: half of them and one more, for hidden rows.
    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 1_200.0));
    assert_eq!(
        LineWindow::of_viewport(viewport, 20.0, 10_000, true).below,
        31
    );
}

#[test]
fn a_slice_at_the_end_of_a_short_document_holds_its_viewport() {
    let window = LineWindow {
        top: 0,
        visible: 40,
        above: 24,
        below: 24,
    };
    let lines = window.slice_lines(None, 3);
    assert_eq!(
        (lines.first, lines.last, lines.covers_viewport),
        (0, 2, true)
    );
}

#[test]
fn a_far_caret_holds_only_the_text_around_it_in_memory() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("source");
    std::fs::write(
        &path,
        "one line of a long file, forty bytes long\n".repeat(200_000),
    )
    .unwrap();
    let (document, _) = crate::app::domain::TextDocument::import_utf8_file(
        &path,
        0,
        &crate::app::services::chunk_store::ImportContext::default(),
    )
    .unwrap();
    let mut buffer = BufferState::new("source".into(), String::new(), Some(path));
    *buffer.document_mut() = document;
    let font = egui::FontId::monospace(18.0);
    let highlight = EditorHighlightStyle::new(egui::Color32::YELLOW, egui::Color32::BLACK);
    for word_wrap in [false, true] {
        for (top, caret) in [(150_000, 0), (0, 150_000)] {
            let viewport = egui::Rect::from_min_size(
                egui::pos2(0.0, top as f32 * 20.0),
                egui::vec2(800.0, 800.0),
            );
            let options =
                TextEditOptions::new(false, word_wrap, &font, egui::Color32::WHITE, highlight);
            let slice = viewport_text_slice(
                &buffer,
                viewport,
                20.0,
                Some(caret),
                None,
                options,
                &mut TextPin::default(),
            )
            .unwrap();
            assert!(slice.end_line - slice.start_line <= 49, "caret {caret}");
            assert!(slice.pin.held_bodies() <= 2, "caret {caret}");
        }
    }
}

type CursorPairs = &'static [(usize, usize)];
type Replacements = Vec<(std::ops::Range<usize>, &'static str)>;

fn assert_cursor_maps(
    map: &super::DisplayTextMap,
    doc_to_display: CursorPairs,
    display_to_doc: CursorPairs,
    case: &str,
) {
    for &(doc, display) in doc_to_display {
        assert_eq!(map.doc_to_display_cursor(doc), display, "{case}: doc {doc}");
    }
    for &(display, doc) in display_to_doc {
        assert_eq!(
            map.display_to_doc_cursor(display),
            doc,
            "{case}: display {display}"
        );
    }
}

#[test]
fn visible_controls_use_glyphs_and_map_cursors_to_document_chars() {
    let cases: [(&str, &str, CursorPairs, CursorPairs); 5] = [
        // A newline marker plus row break is a single document char.
        (
            "a\nb",
            "a\u{240A}\nb",
            &[(1, 1), (2, 3)],
            &[(1, 1), (2, 1), (3, 2)],
        ),
        // A bare CR still breaks the display row.
        ("a\rb", "a\u{240D}\nb", &[(1, 1), (2, 3)], &[(2, 1), (3, 2)]),
        // CRLF pins each line-ending char.
        (
            "a\r\nb",
            "a\u{240D}\u{240A}\nb",
            &[(1, 1), (2, 2), (3, 4)],
            &[(2, 2), (3, 2), (4, 3)],
        ),
        // Unicode format controls use private-use glyphs.
        (
            "a\u{200E}b",
            "a\u{F003}b",
            &[(1, 1), (2, 2)],
            &[(1, 1), (2, 2)],
        ),
        // C0 and DEL controls use control pictures.
        (
            "\u{0000}\u{001B}\u{007F}",
            "\u{2400}\u{241B}\u{2421}",
            &[],
            &[],
        ),
    ];
    for (text, expected, doc_to_display, display_to_doc) in cases {
        let display = display_text_slice(text, true);
        assert_eq!(display.text, expected, "{text:?}");
        let map = display.map.as_ref().unwrap();
        assert_cursor_maps(map, doc_to_display, display_to_doc, text);
    }
    let map = display_text_slice("a\u{200E}b", true).map.unwrap();
    assert_eq!(map.doc_range_to_display(1..2), Some(1..2));
    assert!(display_text_slice("a\nb", false).map.is_none());
}

#[test]
fn preview_text_slice_projects_replacements_without_changing_original_coordinates() {
    // (slice text, slice start, replacements, projected text, doc->display, display->doc)
    let cases: [(&str, usize, Replacements, &str, CursorPairs, CursorPairs); 7] = [
        (
            "foo foo baz",
            0,
            vec![(4..7, "barley")],
            "foo barley baz",
            &[(4, 4), (7, 10)],
            &[(10, 7)],
        ),
        (
            "foo foo baz",
            0,
            vec![(4..7, "")],
            "foo  baz",
            &[(4, 4), (7, 4)],
            &[],
        ),
        (
            "fooqux!",
            0,
            vec![(0..3, "bar"), (3..6, "bazooka")],
            "barbazooka!",
            &[(0, 0), (3, 3), (6, 10)],
            &[(10, 6)],
        ),
        (
            "foo foo",
            0,
            vec![(4..7, "barley")],
            "foo barley",
            &[(7, 10)],
            &[(10, 7)],
        ),
        ("foo foo", 0, vec![(4..7, "")], "foo ", &[(7, 4)], &[]),
        // Overlapping replacements keep the first.
        (
            "abcdef",
            0,
            vec![(0..3, "X"), (1..4, "Y")],
            "Xdef",
            &[(3, 1)],
            &[],
        ),
        // Document ranges are relative to the slice start.
        (
            "foo baz",
            10,
            vec![(14..17, "quxx")],
            "foo quxx",
            &[(7, 8)],
            &[(8, 7)],
        ),
    ];
    for (text, slice_start, entries, expected, doc_to_display, display_to_doc) in cases {
        let preview = replacement_preview(entries);
        let slice_range = slice_start..slice_start + text.chars().count();
        let slice = preview_text_slice(text, slice_range, Some(&preview));
        assert_eq!(slice.text, expected);
        let map = slice.map.as_ref().expect("preview map");
        assert_cursor_maps(map, doc_to_display, display_to_doc, expected);
    }

    let replaced = preview_text_slice(
        "foo foo baz",
        0..11,
        Some(&replacement_preview(vec![(4..7, "barley")])),
    );
    assert_eq!(
        replaced.map.unwrap().doc_range_to_display(4..7),
        Some(4..10)
    );
    let deleted = preview_text_slice(
        "foo foo baz",
        0..11,
        Some(&replacement_preview(vec![(4..7, "")])),
    );
    assert_eq!(deleted.map.unwrap().doc_range_to_display(4..7), None);
}

#[test]
fn preview_text_slice_ignores_replacement_outside_slice() {
    let preview = replacement_preview(vec![(10..13, "BAR")]);
    let slice = preview_text_slice("01234", 0..5, Some(&preview));

    assert_eq!(slice.text, "01234");
    assert!(slice.map.is_none());
    assert!(preview_text_slice("01234", 0..5, None).map.is_none());
}

fn view_with_cursor_at_line(buffer: &BufferState, line: usize) -> EditorViewState {
    let mut view = EditorViewState::new(buffer.id);
    view.cursor_range = Some(CursorRange::one(CharCursor::new(
        buffer.document().piece_tree().line_info(line).start_char,
    )));
    view
}

fn replacement_preview(entries: Replacements) -> SearchReplacementPreview {
    SearchReplacementPreview::new(
        entries
            .into_iter()
            .map(|(range, replacement)| SearchReplacementPreviewEntry {
                range,
                replacement: replacement.to_owned(),
            })
            .collect(),
    )
}

fn numbered_lines(count: usize) -> String {
    (0..count)
        .map(|index| format!("line {index}"))
        .collect::<Vec<_>>()
        .join("\n")
}
