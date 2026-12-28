use super::characters;
use super::tall_lines::TallGalley;
use super::types::{CharCursor, CursorRange};
use super::word_boundary;
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::ui::editor_content::native_editor::layout::DisplayTextMap;
use eframe::egui;

fn is_wordwise_movement(modifiers: &egui::Modifiers) -> bool {
    modifiers.alt || modifiers.ctrl
}

fn collapsed_selection_target(
    cursor: &CursorRange,
    key: egui::Key,
    modifiers: &egui::Modifiers,
) -> Option<usize> {
    if cursor.is_empty()
        || (key != egui::Key::ArrowLeft && key != egui::Key::ArrowRight)
        || is_wordwise_movement(modifiers)
        || modifiers.command
    {
        return None;
    }

    let (start, end) = cursor.sorted_indices();
    Some(if key == egui::Key::ArrowLeft {
        start
    } else {
        end
    })
}

fn finalize_cursor_movement(
    cursor: &CursorRange,
    key: egui::Key,
    modifiers: &egui::Modifiers,
    new_primary: CharCursor,
) -> CursorRange {
    if modifiers.shift {
        return CursorRange {
            primary: new_primary,
            secondary: cursor.secondary,
        };
    }

    if let Some(index) = collapsed_selection_target(cursor, key, modifiers) {
        return CursorRange::one(CharCursor::new(index));
    }

    CursorRange::one(new_primary)
}

fn move_by_page_rows(
    galley: &egui::Galley,
    cursor: egui::text::CCursor,
    page_jump_rows: usize,
    downward: bool,
    preferred_cursor_x: Option<f32>,
) -> (egui::text::CCursor, Option<f32>) {
    let mut cursor = cursor;
    let mut horizontal_goal = preferred_cursor_x;
    for _ in 0..page_jump_rows.max(1) {
        let (next_cursor, next_horizontal_goal) = if downward {
            galley.cursor_down_one_row(&cursor, horizontal_goal)
        } else {
            galley.cursor_up_one_row(&cursor, horizontal_goal)
        };
        cursor = next_cursor;
        horizontal_goal = next_horizontal_goal.or(horizontal_goal);
    }
    (cursor, horizontal_goal)
}

pub(super) struct CursorMovementRequest<'a> {
    pub(super) cursor: &'a CursorRange,
    pub(super) key: egui::Key,
    pub(super) modifiers: &'a egui::Modifiers,
    pub(super) galley: &'a egui::Galley,
    pub(super) page_jump_rows: usize,
    pub(super) total_chars: usize,
    pub(super) piece_tree: &'a PieceTreeLite,
    pub(super) char_offset_base: usize,
    pub(super) slice_chars: usize,
    pub(super) display_map: Option<&'a DisplayTextMap>,
    pub(super) preferred_cursor_x: Option<f32>,
    /// The galley's tables, when some lines of them have several rows.
    pub(super) tall: Option<TallGalley<'a>>,
}

pub(super) struct CursorMovementResult {
    pub(super) cursor: CursorRange,
    pub(super) preferred_cursor_x: Option<f32>,
}

struct HorizontalMovementContext<'a> {
    current_index: usize,
    char_offset_base: usize,
    slice_chars: usize,
    key: egui::Key,
    modifiers: &'a egui::Modifiers,
    galley: &'a egui::Galley,
    egui_cursor: &'a egui::text::CCursor,
    piece_tree: &'a PieceTreeLite,
    display_map: Option<&'a DisplayTextMap>,
}

pub(super) fn apply_cursor_movement(
    request: CursorMovementRequest<'_>,
) -> Option<CursorMovementResult> {
    let doc_local_cursor = request
        .cursor
        .primary
        .index
        .saturating_sub(request.char_offset_base)
        .min(request.slice_chars);
    let local_cursor = CharCursor {
        index: request.display_map.map_or(doc_local_cursor, |map| {
            map.doc_to_display_cursor(doc_local_cursor)
        }),
        prefer_next_row: request.cursor.primary.prefer_next_row,
    };
    let egui_cursor = request.galley.clamp_cursor(&local_cursor.to_egui_ccursor());
    let horizontal_context = HorizontalMovementContext {
        current_index: request.cursor.primary.index,
        char_offset_base: request.char_offset_base,
        slice_chars: request.slice_chars,
        key: request.key,
        modifiers: request.modifiers,
        galley: request.galley,
        egui_cursor: &egui_cursor,
        piece_tree: request.piece_tree,
        display_map: request.display_map,
    };

    let (new_primary, preferred_cursor_x) =
        if let Some(target) = horizontal_movement_target(horizontal_context) {
            (clamped(&request, target), None)
        } else if let Some(moved) = row_movement_target(&request, egui_cursor) {
            moved
        } else if let Some(target) = full_document_movement_target(
            request.cursor.primary.index,
            request.key,
            request.modifiers,
            request.page_jump_rows,
            request.total_chars,
            request.piece_tree,
        ) {
            (
                target,
                horizontal_goal_for_document_movement(
                    request.key,
                    request.galley,
                    egui_cursor,
                    request.preferred_cursor_x,
                ),
            )
        } else if let Some((target, horizontal_goal)) = page_movement_target(
            request.key,
            request.galley,
            egui_cursor,
            request.page_jump_rows,
            request.preferred_cursor_x,
        ) {
            (clamped(&request, target), horizontal_goal)
        } else {
            return None;
        };

    Some(CursorMovementResult {
        cursor: finalize_cursor_movement(
            request.cursor,
            request.key,
            request.modifiers,
            new_primary,
        ),
        preferred_cursor_x,
    })
}

/// Up and Down by the rows on screen, with the x to keep to.
fn row_movement_target(
    request: &CursorMovementRequest<'_>,
    cursor: egui::text::CCursor,
) -> Option<(CharCursor, Option<f32>)> {
    if let Some(tall) = request.tall {
        return tall_movement_target(tall, request, cursor);
    }
    let (target, horizontal_goal) = visual_row_movement_target(
        request.key,
        request.modifiers,
        request.galley,
        &cursor,
        request.preferred_cursor_x,
    )?;
    Some((clamped(request, target), horizontal_goal))
}

/// Up, Down and the page keys in a galley with table lines of several rows:
/// by the rows on screen, and by lines past the galley's. `None` for another
/// key, or when no row is left in the galley.
fn tall_movement_target(
    tall: TallGalley<'_>,
    request: &CursorMovementRequest<'_>,
    cursor: egui::text::CCursor,
) -> Option<(CharCursor, Option<f32>)> {
    let down = matches!(request.key, egui::Key::ArrowDown | egui::Key::PageDown);
    match request.key {
        egui::Key::ArrowUp | egui::Key::ArrowDown if !request.modifiers.command => {
            let (to, goal) = tall.step(cursor, down, request.preferred_cursor_x)?;
            Some((clamped(request, to), goal))
        }
        egui::Key::PageUp | egui::Key::PageDown => {
            Some(tall_page_target(tall, request, cursor, down))
        }
        _ => None,
    }
}

/// A page down (up, unless `down`) on screen.
fn tall_page_target(
    tall: TallGalley<'_>,
    request: &CursorMovementRequest<'_>,
    cursor: egui::text::CCursor,
    down: bool,
) -> (CharCursor, Option<f32>) {
    let rows = request.galley.rows.iter().map(|row| row.rect().height());
    let row_height = rows.fold(1.0, f32::max);
    let sign = if down { 1 } else { -1 };
    let distance = request.page_jump_rows.max(1) as f32 * row_height * sign as f32;
    let (to, left, x) = tall.page(cursor, distance, request.preferred_cursor_x);
    let to = clamped(request, to);
    let lines = match (left / row_height).round() as isize {
        // The rest of its line is past the galley.
        0 if to.index == request.cursor.primary.index => sign,
        lines => lines,
    };
    let (chars, tree) = (request.total_chars, request.piece_tree);
    let beyond = logical_line_movement_target(to.index, lines, chars, tree);
    (beyond.unwrap_or(to), Some(x))
}

/// `cursor` in the document, never inside a character.
fn clamped(request: &CursorMovementRequest<'_>, cursor: egui::text::CCursor) -> CharCursor {
    let cursor = clamp_char_cursor(
        request.galley,
        request.total_chars,
        cursor,
        request.char_offset_base,
        request.display_map,
    );
    CharCursor {
        index: characters::boundary_at(request.piece_tree, cursor.index),
        ..cursor
    }
}

fn horizontal_goal_for_document_movement(
    key: egui::Key,
    galley: &egui::Galley,
    cursor: egui::text::CCursor,
    preferred_cursor_x: Option<f32>,
) -> Option<f32> {
    match key {
        egui::Key::ArrowUp | egui::Key::ArrowDown | egui::Key::PageUp | egui::Key::PageDown => {
            preferred_cursor_x.or_else(|| Some(galley.pos_from_cursor(cursor).center().x))
        }
        _ => None,
    }
}

fn horizontal_movement_target(
    context: HorizontalMovementContext<'_>,
) -> Option<egui::text::CCursor> {
    let wordwise = is_wordwise_movement(context.modifiers);
    let index = context.current_index;
    let word_boundary = match (context.key, wordwise) {
        (egui::Key::ArrowLeft, false) => {
            let (galley, cursor) = (context.galley, context.egui_cursor);
            let previous = characters::previous(context.piece_tree, index);
            return Some(if previous + 1 >= index {
                galley.cursor_left_one_character(cursor)
            } else {
                past_character(&context, previous)
            });
        }
        (egui::Key::ArrowRight, false) => {
            let (galley, cursor) = (context.galley, context.egui_cursor);
            let next = characters::next(context.piece_tree, index);
            return Some(if next <= index + 1 {
                galley.cursor_right_one_character(cursor)
            } else {
                past_character(&context, next)
            });
        }
        (egui::Key::ArrowLeft, true) => {
            word_boundary::find_word_boundary_left(context.piece_tree, context.current_index)
        }
        (egui::Key::ArrowRight, true) => {
            word_boundary::find_word_boundary_right(context.piece_tree, context.current_index)
        }
        _ => return None,
    };
    Some(local_cursor_for_document_index(
        word_boundary,
        context.char_offset_base,
        context.slice_chars,
        context.display_map,
    ))
}

/// The caret after a step over a character of several chars, on the row that
/// a step over one char prefers.
fn past_character(context: &HorizontalMovementContext<'_>, index: usize) -> egui::text::CCursor {
    egui::text::CCursor {
        prefer_next_row: true,
        ..local_cursor_for_document_index(
            index,
            context.char_offset_base,
            context.slice_chars,
            context.display_map,
        )
    }
}

fn visual_row_movement_target(
    key: egui::Key,
    modifiers: &egui::Modifiers,
    galley: &egui::Galley,
    egui_cursor: &egui::text::CCursor,
    preferred_cursor_x: Option<f32>,
) -> Option<(egui::text::CCursor, Option<f32>)> {
    if modifiers.command {
        return None;
    }

    let row = galley.layout_from_cursor(*egui_cursor).row;
    match key {
        egui::Key::ArrowUp if row > 0 => {
            Some(galley.cursor_up_one_row(egui_cursor, preferred_cursor_x))
        }
        egui::Key::ArrowDown if row + 1 < galley.rows.len() => {
            Some(galley.cursor_down_one_row(egui_cursor, preferred_cursor_x))
        }
        _ => None,
    }
}

fn local_cursor_for_document_index(
    index: usize,
    char_offset_base: usize,
    slice_chars: usize,
    display_map: Option<&DisplayTextMap>,
) -> egui::text::CCursor {
    let local = index.saturating_sub(char_offset_base).min(slice_chars);
    egui::text::CCursor::new(display_map.map_or(local, |map| map.doc_to_display_cursor(local)))
}

fn full_document_movement_target(
    current_index: usize,
    key: egui::Key,
    modifiers: &egui::Modifiers,
    page_jump_rows: usize,
    total_chars: usize,
    piece_tree: &PieceTreeLite,
) -> Option<CharCursor> {
    match key {
        egui::Key::ArrowUp | egui::Key::ArrowDown if modifiers.command => None,
        egui::Key::ArrowUp => {
            logical_line_movement_target(current_index, -1, total_chars, piece_tree)
        }
        egui::Key::ArrowDown => {
            logical_line_movement_target(current_index, 1, total_chars, piece_tree)
        }
        egui::Key::Home if modifiers.command => Some(CharCursor::new(0)),
        egui::Key::Home => Some(CharCursor::new(current_line_start(
            current_index,
            piece_tree,
        ))),
        egui::Key::End if modifiers.command => Some(CharCursor::new(total_chars)),
        egui::Key::End => Some(CharCursor::new(current_line_content_end(
            current_index,
            total_chars,
            piece_tree,
        ))),
        egui::Key::PageUp => logical_line_movement_target(
            current_index,
            -(page_jump_rows.max(1) as isize),
            total_chars,
            piece_tree,
        ),
        egui::Key::PageDown => logical_line_movement_target(
            current_index,
            page_jump_rows.max(1) as isize,
            total_chars,
            piece_tree,
        ),
        _ => None,
    }
}

fn logical_line_movement_target(
    current_index: usize,
    line_delta: isize,
    total_chars: usize,
    piece_tree: &PieceTreeLite,
) -> Option<CharCursor> {
    if line_delta == 0 {
        return None;
    }

    let current_line = piece_tree.line_index_at_offset(current_index.min(total_chars));
    let target_line = current_line
        .saturating_add_signed(line_delta)
        .min(piece_tree.metrics().newlines);
    if target_line == current_line {
        return None;
    }

    let current_start = piece_tree.line_info(current_line).start_char;
    let target_info = piece_tree.line_info(target_line);
    let target_end = line_content_end(target_info.start_char, target_info.char_len, piece_tree);
    let column = current_index.saturating_sub(current_start);
    Some(CharCursor::new(
        target_info
            .start_char
            .saturating_add(column)
            .min(target_end)
            .min(total_chars),
    ))
}

fn current_line_start(current_index: usize, piece_tree: &PieceTreeLite) -> usize {
    piece_tree
        .line_info(piece_tree.line_index_at_offset(current_index))
        .start_char
}

fn current_line_content_end(
    current_index: usize,
    total_chars: usize,
    piece_tree: &PieceTreeLite,
) -> usize {
    let line_info = piece_tree.line_info(piece_tree.line_index_at_offset(current_index));
    line_content_end(line_info.start_char, line_info.char_len, piece_tree).min(total_chars)
}

fn line_content_end(start_char: usize, char_len: usize, piece_tree: &PieceTreeLite) -> usize {
    let mut end = start_char
        .saturating_add(char_len)
        .min(piece_tree.len_chars());
    if end > start_char && piece_tree.char_at(end - 1) == Some('\n') {
        end -= 1;
    }
    if end > start_char && piece_tree.char_at(end - 1) == Some('\r') {
        end -= 1;
    }
    end
}

fn page_movement_target(
    key: egui::Key,
    galley: &egui::Galley,
    egui_cursor: egui::text::CCursor,
    page_jump_rows: usize,
    preferred_cursor_x: Option<f32>,
) -> Option<(egui::text::CCursor, Option<f32>)> {
    match key {
        egui::Key::PageUp => Some(move_by_page_rows(
            galley,
            egui_cursor,
            page_jump_rows,
            false,
            preferred_cursor_x,
        )),
        egui::Key::PageDown => Some(move_by_page_rows(
            galley,
            egui_cursor,
            page_jump_rows,
            true,
            preferred_cursor_x,
        )),
        _ => None,
    }
}

fn clamp_char_cursor(
    galley: &egui::Galley,
    total_chars: usize,
    cursor: egui::text::CCursor,
    char_offset_base: usize,
    display_map: Option<&DisplayTextMap>,
) -> CharCursor {
    let clamped = galley.clamp_cursor(&cursor);
    let clamped_index = usize::from(clamped.index);
    let local_index = display_map.map_or(clamped_index, |map| {
        map.display_to_doc_cursor(clamped_index)
    });
    CharCursor {
        index: char_offset_base
            .saturating_add(local_index)
            .min(total_chars),
        prefer_next_row: clamped.prefer_next_row,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CharCursor, CursorMovementRequest, CursorRange, PieceTreeLite, apply_cursor_movement, egui,
        finalize_cursor_movement, full_document_movement_target, logical_line_movement_target,
    };

    fn tree(text: &str) -> PieceTreeLite {
        PieceTreeLite::from_string(text.to_owned())
    }

    fn wrapped_galley(
        ctx: &egui::Context,
        text: &str,
        wrap_width: f32,
    ) -> std::sync::Arc<egui::Galley> {
        let font_id = egui::FontId::monospace(14.0);
        let mut galley = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let job = egui::text::LayoutJob::simple(
                text.to_owned(),
                font_id.clone(),
                egui::Color32::WHITE,
                wrap_width,
            );
            galley = Some(ui.fonts_mut(|fonts| fonts.layout_job(job)));
        });
        output.textures_delta.clear();
        galley.expect("test galley should be created")
    }

    fn move_in_galley(
        tree: &PieceTreeLite,
        galley: &egui::Galley,
        cursor: CursorRange,
        key: egui::Key,
        preferred_cursor_x: Option<f32>,
    ) -> super::CursorMovementResult {
        apply_cursor_movement(CursorMovementRequest {
            cursor: &cursor,
            key,
            modifiers: &egui::Modifiers::default(),
            galley,
            page_jump_rows: 1,
            total_chars: tree.len_chars(),
            piece_tree: tree,
            char_offset_base: 0,
            slice_chars: tree.len_chars(),
            display_map: None,
            preferred_cursor_x,
            tall: None,
        })
        .expect("cursor should move")
    }

    fn row_start(galley: &egui::Galley, row: usize) -> usize {
        galley
            .rows
            .iter()
            .take(row)
            .map(|row| usize::from(row.char_count_including_newline()))
            .sum()
    }

    #[test]
    fn vertical_movement_restores_visual_column_after_short_line() {
        let text = "abcdefghij\nx\nabcdefghij";
        let tree = tree(text);
        let ctx = egui::Context::default();
        let galley = wrapped_galley(&ctx, text, f32::INFINITY);
        let original_column = 8;

        let onto_short_line = move_in_galley(
            &tree,
            &galley,
            CursorRange::one(CharCursor::new(original_column)),
            egui::Key::ArrowDown,
            None,
        );
        assert_eq!(
            onto_short_line.cursor.primary.index,
            row_start(&galley, 1) + 1
        );
        assert!(onto_short_line.preferred_cursor_x.is_some());

        let back_to_long_line = move_in_galley(
            &tree,
            &galley,
            onto_short_line.cursor,
            egui::Key::ArrowDown,
            onto_short_line.preferred_cursor_x,
        );
        assert_eq!(
            back_to_long_line.cursor.primary.index,
            row_start(&galley, 2) + original_column
        );
        assert_eq!(
            back_to_long_line.preferred_cursor_x,
            onto_short_line.preferred_cursor_x
        );
    }

    #[test]
    fn horizontal_movement_clears_visual_column_goal() {
        let text = "abcdefghij\nx";
        let tree = tree(text);
        let ctx = egui::Context::default();
        let galley = wrapped_galley(&ctx, text, f32::INFINITY);
        let onto_short_line = move_in_galley(
            &tree,
            &galley,
            CursorRange::one(CharCursor::new(8)),
            egui::Key::ArrowDown,
            None,
        );

        let moved_left = move_in_galley(
            &tree,
            &galley,
            onto_short_line.cursor,
            egui::Key::ArrowLeft,
            onto_short_line.preferred_cursor_x,
        );

        assert_eq!(moved_left.preferred_cursor_x, None);
    }

    fn first_continuation_row_after(galley: &egui::Galley, offset: usize) -> usize {
        (1..galley.rows.len())
            .find(|row| row_start(galley, *row) > offset)
            .expect("test text should have a wrapped continuation row after the requested offset")
    }

    #[test]
    fn arrow_down_moves_by_document_line() {
        let tree = tree("alpha\nb\ncharlie\n");
        // (case, caret, lines down, expected caret)
        for (case, from, lines, expected) in [
            ("past visible slice boundaries", 1, 2, 9),
            ("clamped to a shorter target line", 4, 1, 7),
        ] {
            let target =
                logical_line_movement_target(from, lines, tree.len_chars(), &tree).unwrap();

            assert_eq!(target.index, expected, "{case}");
        }
    }

    #[test]
    fn arrow_up_moves_one_wrapped_display_row_before_logical_line_fallback() {
        let text = "short\nalpha beta gamma delta epsilon zeta eta theta iota";
        let tree = tree(text);
        let ctx = egui::Context::default();
        let galley = wrapped_galley(&ctx, text, 96.0);
        let wrapped_line_start = tree.line_info(1).start_char;
        let second_wrapped_row = first_continuation_row_after(&galley, wrapped_line_start);
        let cursor_index = row_start(&galley, second_wrapped_row) + 2;

        let target = apply_cursor_movement(CursorMovementRequest {
            cursor: &CursorRange::one(CharCursor::new(cursor_index)),
            key: egui::Key::ArrowUp,
            modifiers: &egui::Modifiers::default(),
            galley: &galley,
            page_jump_rows: 1,
            total_chars: tree.len_chars(),
            piece_tree: &tree,
            char_offset_base: 0,
            slice_chars: tree.len_chars(),
            display_map: None,
            preferred_cursor_x: None,
            tall: None,
        })
        .unwrap();

        assert!(
            target.cursor.primary.index >= wrapped_line_start,
            "up arrow should stay within the wrapped logical line instead of jumping to the previous logical line"
        );
        assert!(target.cursor.primary.index < cursor_index);
    }

    #[test]
    fn document_navigation_respects_lines_endings_edges_and_character_indices() {
        use egui::{Key, Modifiers};
        let lines = "one\ntwo\nthree\nfour\nfive\n";
        for (text, current, key, modifiers, page, expected) in [
            (lines, 1, Key::PageDown, Modifiers::NONE, 3, Some(15)),
            (lines, 20, Key::PageUp, Modifiers::NONE, 3, Some(5)),
            ("alpha\r\nbeta\n", 1, Key::End, Modifiers::NONE, 1, Some(5)),
            ("one\ntwo", 4, Key::Home, Modifiers::COMMAND, 1, Some(0)),
            ("one\ntwo", 1, Key::End, Modifiers::COMMAND, 1, Some(7)),
            ("λ\r\n🦀x", 0, Key::End, Modifiers::NONE, 1, Some(1)),
            ("", 0, Key::End, Modifiers::NONE, 1, Some(0)),
            (lines, 1, Key::F1, Modifiers::NONE, 1, None),
        ] {
            let tree = tree(text);
            let target = full_document_movement_target(
                current,
                key,
                &modifiers,
                page,
                tree.len_chars(),
                &tree,
            );
            assert_eq!(
                target.map(|target| target.index),
                expected,
                "{text:?} {key:?}"
            );
        }
    }

    #[test]
    fn horizontal_selection_collapse_does_not_override_shift_or_word_navigation() {
        use egui::{Key, Modifiers};
        let cursor = CursorRange::two(2, 8);
        for (key, modifiers, moved, primary, secondary) in [
            (Key::ArrowLeft, Modifiers::NONE, 7, 2, 2),
            (Key::ArrowRight, Modifiers::NONE, 3, 8, 8),
            (Key::ArrowRight, Modifiers::SHIFT, 9, 9, 2),
            (Key::ArrowLeft, Modifiers::CTRL, 0, 0, 0),
            (Key::ArrowRight, Modifiers::ALT, 10, 10, 10),
            (Key::ArrowLeft, Modifiers::COMMAND, 0, 0, 0),
        ] {
            let next = finalize_cursor_movement(&cursor, key, &modifiers, CharCursor::new(moved));
            assert_eq!(
                next,
                CursorRange {
                    primary: CharCursor::new(primary),
                    secondary: CharCursor::new(secondary)
                }
            );
        }
    }
}
