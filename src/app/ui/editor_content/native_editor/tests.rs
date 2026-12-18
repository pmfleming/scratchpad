use super::{
    CharCursor, CursorRange, cut_selected_text, editor_focus_lock_filter, publish_active_selection,
    render_editor_text_edit, request_cursor_reveal_after_input, selected_text,
    should_rebuild_galley_after_input, sync_ime_output_focus,
};
use crate::app::domain::{BufferState, CursorRevealMode, EditorViewState};
use crate::app::ui::editor_content::native_editor::{EditorHighlightStyle, TextEditOptions};
use eframe::egui;

#[test]
fn editor_keeps_tab_and_pins_only_bounded_synchronous_input() {
    use super::editing::InputRead;
    use crate::app::domain::{PieceSource, buffer::BULK_TEXT_BYTES};
    use egui::{Event, ImeEvent};
    assert!(editor_focus_lock_filter().tab);
    let key = |pressed| Event::Key {
        key: egui::Key::Tab,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    // Whether `events` are pinned on `buffer` for synchronous input.
    let pinned = |events: &[Event], buffer: &BufferState, cursor: &CursorRange| {
        InputRead::from_events(events)
            .pin(buffer, cursor)
            .map(|pin| pin.is_some())
    };
    let buffer = BufferState::new("input".into(), "λ\nline".into(), None);
    let cursor = CursorRange::two(0, 2);
    let preedit = ImeEvent::Preedit {
        text: "λ".into(),
        active_range_chars: None,
    };
    for (event, pin) in [
        (Event::Text("λ".into()), true),
        (Event::Paste("small".into()), true),
        (Event::Copy, true),
        (Event::Cut, true),
        (key(true), true),
        (key(false), false),
        (Event::PointerGone, false),
        (Event::Ime(ImeEvent::Commit("λ".into())), true),
        (Event::Ime(preedit), false),
        (Event::Paste("x".repeat(BULK_TEXT_BYTES)), false),
    ] {
        let label = format!("{event:?}");
        assert_eq!(pinned(&[event], &buffer, &cursor).unwrap(), pin, "{label}");
    }
    let quarter = BULK_TEXT_BYTES / 4;
    for (text, cursor) in [
        ("x".repeat(quarter), CursorRange::two(0, quarter)),
        (
            "x".repeat(80_000),
            CursorRange::one(CharCursor::new(79_000)),
        ),
        ("x\n".repeat(300), CursorRange::two(0, 599)),
    ] {
        let buffer = BufferState::new("large".into(), text, None);
        assert!(
            !pinned(&[key(true)], &buffer, &cursor).unwrap(),
            "{cursor:?}"
        );
    }
    let mut pending = buffer.clone();
    let insert = vec![(0..0, "pending".into())];
    assert!(pending.queue_text_preparation(insert, cursor, None, PieceSource::Paste, None));
    assert!(
        !pinned(&[Event::Copy], &pending, &cursor).unwrap(),
        "pending"
    );
    buffer
        .document()
        .piece_tree()
        .inject_read_failure_for_test();
    assert!(
        pinned(&[Event::Copy], &buffer, &cursor).is_err(),
        "failed read"
    );
    assert!(!pinned(&[], &buffer, &cursor).unwrap(), "no events");
}

#[test]
fn cursor_only_input_rebuilds_the_galley_only_when_leaving_the_slice() {
    // The existing slice covers chars 0..100.
    for (before, after, rebuild) in [(5, 5, false), (5, 50, false), (5, 500, true)] {
        let before = Some(CursorRange::one(CharCursor::new(before)));
        let after = Some(CursorRange::one(CharCursor::new(after)));
        assert_eq!(
            should_rebuild_galley_after_input(false, None, None, before, after, 0, 100),
            rebuild,
            "{before:?} -> {after:?}"
        );
    }
}

#[test]
fn publishing_active_selection_reports_shared_selection_changes() {
    let mut buffer = BufferState::new("sample.txt".to_owned(), "hello world".to_owned(), None);
    let mut view = EditorViewState::new(buffer.id);
    view.cursor_range = Some(CursorRange::two(0, 5));

    assert!(publish_active_selection(&mut buffer, &view, true));
    assert_eq!(buffer.active_selection, Some(0..5));
    assert!(!publish_active_selection(&mut buffer, &view, true));

    view.cursor_range = Some(CursorRange::one(CharCursor::new(7)));
    assert!(!publish_active_selection(&mut buffer, &view, false));
    assert_eq!(buffer.active_selection, Some(0..5));
    assert!(publish_active_selection(&mut buffer, &view, true));
    assert_eq!(buffer.active_selection, None);
}

#[test]
fn selection_copy_returns_document_controls_not_display_glyphs() {
    let text = "a\u{200E}\n\tb";
    let buffer = BufferState::new("sample.txt".to_owned(), text.to_owned(), None);
    let selection = CursorRange::two(0, buffer.current_file_length().chars);

    let copied = selected_text(&buffer, selection).unwrap();

    assert_eq!(copied, text);
    assert!(!copied.contains('\u{F003}'));
    assert!(!copied.contains('\u{240A}'));
    assert!(!copied.contains('\u{2409}'));
}

#[test]
fn cut_returns_document_controls_not_display_glyphs() {
    let mut buffer = BufferState::new("sample.txt".to_owned(), "a\u{200E}\n\tb".to_owned(), None);
    let selection = CursorRange::two(1, 4);

    let (_, cut) = cut_selected_text(&mut buffer, selection).unwrap();

    assert_eq!(cut, "\u{200E}\n\t");
    assert_eq!(buffer.text(), "ab");
}

#[test]
fn undo_after_control_char_edit_restores_document_text() {
    let mut buffer = BufferState::new("sample.txt".to_owned(), "ab".to_owned(), None);
    let previous = CursorRange::one(CharCursor::new(1));
    let next = CursorRange::one(CharCursor::new(2));

    buffer
        .replace_char_ranges_with_undo(&[(1..1, "\u{200E}".to_owned())], previous, next)
        .unwrap();
    assert_eq!(buffer.text(), "a\u{200E}b");

    let undo_selection = buffer.undo_last_text_operation().unwrap();

    assert_eq!(buffer.text(), "ab");
    assert_eq!(undo_selection, previous);
}

#[test]
fn cursor_reveal_after_input_follows_edit_kind_and_drag_state() {
    use CursorRevealMode::{KeepHorizontalVisible as Sideways, KeepVisible};
    // (text, previous cursor, new cursor, word wrap, edited, dragging, expected)
    for (text, previous, current, word_wrap, changed, dragging, expected) in [
        // Same-line edits only need horizontal reveal unless lines wrap.
        ("alpha beta", 1, 2, false, true, false, Some(Sideways)),
        ("alpha beta", 1, 2, true, true, false, Some(KeepVisible)),
        // Edits that move to another line and plain cursor moves reveal fully.
        ("alpha\nbeta", 4, 7, false, true, false, Some(KeepVisible)),
        ("alpha\nbeta", 1, 3, false, false, false, Some(KeepVisible)),
        ("alpha", 1, 1, false, true, false, None),
        // A selection drag clears any pending reveal.
        ("alpha", 1, 2, false, true, true, None),
    ] {
        let buffer = BufferState::new("sample.txt".to_owned(), text.to_owned(), None);
        let mut view = EditorViewState::new(buffer.id);
        if dragging {
            view.request_cursor_reveal(CursorRevealMode::Center);
        }
        view.cursor_range = Some(CursorRange::one(CharCursor::new(current)));
        let previous = Some(CursorRange::one(CharCursor::new(previous)));

        request_cursor_reveal_after_input(
            &buffer,
            &mut view,
            previous,
            Some(0),
            word_wrap,
            changed,
            dragging,
        );

        assert_eq!(view.cursor_reveal_mode(), expected, "{text:?} {previous:?}");
    }
}

#[test]
fn losing_focus_clears_ime_state() {
    let mut view = EditorViewState::new(1);
    view.ime_preedit = Some(crate::app::domain::ImePreeditState::new(
        "kana".to_owned(),
        Some(0..4),
    ));
    assert!(view.mark_ime_output(eframe::egui::Rect::EVERYTHING, eframe::egui::Rect::ZERO));

    sync_ime_output_focus(&mut view, false);

    assert_eq!(view.ime_preedit, None);
    assert!(view.mark_ime_output(eframe::egui::Rect::EVERYTHING, eframe::egui::Rect::ZERO));
}

#[test]
fn consecutive_vertical_keys_restore_visual_column_after_short_line() {
    let text = "abcdefghij\nx\nabcdefghij";
    let mut buffer = BufferState::new("sample.txt".to_owned(), text.to_owned(), None);
    let mut view = EditorViewState::new(buffer.id);
    view.cursor_range = Some(CursorRange::one(CharCursor::new(8)));
    let font_id = egui::FontId::monospace(18.0);
    let ctx = egui::Context::default();

    render_editor_key(&ctx, &mut buffer, &mut view, &font_id, egui::Key::ArrowDown);
    assert_eq!(view.cursor_range.unwrap().primary.index, 12);
    assert!(view.cursor_horizontal_goal().is_some());

    render_editor_key(&ctx, &mut buffer, &mut view, &font_id, egui::Key::ArrowDown);
    assert_eq!(view.cursor_range.unwrap().primary.index, 21);
}

#[test]
fn home_and_end_move_to_line_boundaries() {
    let text = "first\nαβγδε\r\nlast";
    let mut buffer = BufferState::new("sample.txt".to_owned(), text.to_owned(), None);
    let mut view = EditorViewState::new(buffer.id);
    view.cursor_range = Some(CursorRange::one(CharCursor::new(8)));
    let font = egui::FontId::monospace(18.0);
    let ctx = egui::Context::default();

    let one = |index| CursorRange::one(CharCursor::new(index));
    let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
    let (home, end) = (Some(egui::Key::Home), Some(egui::Key::End));
    // Establish focus once; subsequent keys must work without requesting it again.
    for (key, modifiers, expected) in [
        (None, none, one(8)),
        (home, none, one(6)),
        (end, shift, CursorRange::two(6, 11)),
        (home, none, one(6)),
        (end, none, one(11)),
    ] {
        let event = |key| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        };
        let events = key.into_iter().map(event).collect();
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let outcome = render_editor_text_edit(
                ui,
                &mut buffer,
                &mut view,
                test_options(&font, key.is_none(), false),
                None,
            );
            assert!(outcome.focused);
            assert!(!outcome.changed);
        });
        output.textures_delta.clear();
        assert_eq!(view.cursor_range, Some(expected));
        assert_eq!(buffer.text(), text);
    }
}

#[test]
fn edited_frame_publishes_current_snapshot_and_consumes_reveal() {
    let mut buffer = BufferState::new("sample.txt".to_owned(), "abc".to_owned(), None);
    let mut view = EditorViewState::new(buffer.id);
    view.cursor_range = Some(CursorRange::one(CharCursor::new(1)));
    let ctx = egui::Context::default();
    let font = egui::FontId::monospace(18.0);
    render_editor_key(&ctx, &mut buffer, &mut view, &font, egui::Key::Enter);

    assert_eq!(
        buffer.text(),
        format!("a{}bc", buffer.document().preferred_line_ending_str())
    );
    assert!(view.latest_display_snapshot.is_some());
    assert_eq!(
        view.latest_display_snapshot_revision,
        Some(buffer.document_revision())
    );
    assert_eq!(view.cursor_reveal_mode(), None);
}

#[test]
fn wrapped_layout_rebuilds_when_viewport_width_changes() {
    let mut buffer = BufferState::new(
        "sample.txt".to_owned(),
        "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda".to_owned(),
        None,
    );
    let mut view = EditorViewState::new(buffer.id);
    let font_id = egui::FontId::monospace(18.0);
    let ctx = egui::Context::default();

    let wide_rows = render_wrapped_width(&ctx, &mut buffer, &mut view, &font_id, 360.0);
    let narrow_rows = render_wrapped_width(&ctx, &mut buffer, &mut view, &font_id, 120.0);

    assert!(
        narrow_rows > wide_rows,
        "wrapped layout should gain rows after narrowing: wide={wide_rows}, narrow={narrow_rows}"
    );
}

#[test]
fn middle_press_pastes_only_into_the_target_split_at_the_pointer() {
    let ctx = egui::Context::default();
    let font = egui::FontId::monospace(18.0);
    let mut buffers = [
        BufferState::new("left".to_owned(), "left".to_owned(), None),
        BufferState::new("right".to_owned(), "right".to_owned(), None),
    ];
    let mut views = buffers
        .each_ref()
        .map(|buffer| EditorViewState::new(buffer.id));
    views[1].cursor_range = Some(CursorRange::two(1, 3));
    let mut rects = [egui::Rect::NOTHING; 2];
    for frame in 0..3 {
        let pos = rects[1].left_top() + egui::vec2(1.0, 10.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 200.0),
            )),
            events: if frame == 2 {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Middle,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::Paste("@".to_owned()),
                ]
            } else {
                Vec::new()
            },
            ..egui::RawInput::default()
        };
        ctx.run_ui(input, |ui| {
            ui.columns(2, |columns| {
                for index in 0..2 {
                    let outcome = render_editor_text_edit(
                        &mut columns[index],
                        &mut buffers[index],
                        &mut views[index],
                        test_options(&font, frame == 0 && index == 0, false),
                        None,
                    );
                    rects[index] = outcome.response.rect;
                }
            });
        })
        .drop_without_applying_deltas();
    }
    assert_eq!(buffers[0].text(), "left");
    assert_eq!(buffers[1].text(), "@right");
    assert!(views[1].editor_has_focus);
    assert!(!views[0].editor_has_focus);
}

#[test]
fn image_only_paste_does_not_change_plain_text_or_revision() {
    let ctx = egui::Context::default();
    let mut buffer = BufferState::new("text".to_owned(), "plain text".to_owned(), None);
    let mut view = EditorViewState::new(buffer.id);
    let revision = buffer.document_revision();
    let dirty = buffer.is_dirty;
    let font = egui::FontId::monospace(18.0);
    let input = egui::RawInput {
        events: vec![egui::Event::PasteImage(std::sync::Arc::new(
            egui::ColorImage::filled([1, 1], egui::Color32::RED),
        ))],
        ..egui::RawInput::default()
    };
    ctx.run_ui(input, |ui| {
        let outcome = render_editor_text_edit(
            ui,
            &mut buffer,
            &mut view,
            test_options(&font, true, false),
            None,
        );
        assert!(!outcome.changed);
    })
    .drop_without_applying_deltas();
    assert_eq!(buffer.text(), "plain text");
    assert_eq!(buffer.document_revision(), revision);
    assert_eq!(buffer.is_dirty, dirty);
}

fn test_options(
    font_id: &egui::FontId,
    request_focus: bool,
    word_wrap: bool,
) -> TextEditOptions<'_> {
    TextEditOptions::new(
        request_focus,
        word_wrap,
        font_id,
        egui::Color32::WHITE,
        EditorHighlightStyle::new(egui::Color32::YELLOW, egui::Color32::BLACK),
    )
}

fn render_editor_key(
    ctx: &egui::Context,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    font_id: &egui::FontId,
    key: egui::Key,
) {
    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 420.0));
    let input = egui::RawInput {
        events: vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::default(),
        }],
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        ui.set_min_size(viewport.size());
        ui.set_width(viewport.width());
        render_editor_text_edit(
            ui,
            buffer,
            view,
            test_options(font_id, true, false),
            Some(viewport),
        );
    });
    output.textures_delta.clear();
}

fn render_wrapped_width(
    ctx: &egui::Context,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    font_id: &egui::FontId,
    width: f32,
) -> u32 {
    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 420.0));
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.set_min_size(viewport.size());
        ui.set_width(width);
        render_editor_text_edit(
            ui,
            buffer,
            view,
            test_options(font_id, false, true),
            Some(viewport),
        );
    });
    output.textures_delta.clear();

    view.latest_display_snapshot
        .as_ref()
        .expect("wrapped render should publish a display snapshot")
        .row_count()
}
