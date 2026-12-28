use super::super::{CharCursor, CursorRange, characters, hidden_rows, word_boundary};
use super::MouseInteractionRequest;
use crate::app::domain::{EditorViewState, PartedLayout};
use crate::app::ui::editor_content::native_editor::layout::{CellHit, DisplayTextMap, hit_test};
use crate::app::ui::editor_content::native_editor::painting::galley_screen_offset;
use eframe::egui;

const MULTI_CLICK_MAX_DELAY: f64 = 0.4;
const MULTI_CLICK_MAX_DISTANCE: f32 = 4.0;

#[derive(Clone, Default)]
struct ClickState {
    last_click_time: f64,
    last_click_pos: egui::Pos2,
    click_count: u32,
    was_primary_pointer_down: bool,
}

#[derive(Clone, Copy)]
struct MouseInteractionContext<'a> {
    response: &'a egui::Response,
    galley: &'a egui::Galley,
    rect: egui::Rect,
    galley_pos: egui::Pos2,
    piece_tree: &'a crate::app::domain::buffer::PieceTreeLite,
    char_offset_base: usize,
    display_map: Option<&'a DisplayTextMap>,
    tables: Option<&'a PartedLayout>,
}

#[derive(Clone, Copy)]
struct ClickSelectionContext<'a> {
    piece_tree: &'a crate::app::domain::buffer::PieceTreeLite,
    galley: &'a egui::Galley,
    char_offset_base: usize,
    display_map: Option<&'a DisplayTextMap>,
    tables: Option<&'a PartedLayout>,
}

#[derive(Clone)]
struct PointerSelection {
    cursor_at_pointer: egui::text::CCursor,
    char_cursor: CharCursor,
    click_count: u32,
    /// The document char range of the table cell under the pointer, if any.
    cell: Option<std::ops::Range<usize>>,
}

pub(super) fn handle_mouse_interaction(
    ui: &mut egui::Ui,
    view: &mut EditorViewState,
    request: MouseInteractionRequest<'_>,
) {
    let context = MouseInteractionContext {
        response: request.response,
        galley: request.galley,
        rect: request.rect,
        galley_pos: request.galley_pos,
        piece_tree: request.piece_tree,
        char_offset_base: request.char_offset_base,
        display_map: request.display_map,
        tables: request.tables,
    };
    update_hover_cursor(ui, context.rect);

    if crate::app::ui::tile_header::split::split_drag_active_for_context(ui.ctx()) {
        let click_id = context.response.id.with("click_state");
        let mut click_state = load_click_state(ui, click_id);
        click_state.was_primary_pointer_down = false;
        store_click_state(ui, click_id, click_state);
        return;
    }

    let Some((pointer_pos, selection)) = pointer_selection(ui, context) else {
        return;
    };
    let selection_context = ClickSelectionContext {
        piece_tree: context.piece_tree,
        galley: context.galley,
        char_offset_base: context.char_offset_base,
        display_map: context.display_map,
        tables: context.tables,
    };
    let click_id = context.response.id.with("click_state");
    let mut click_state = load_click_state(ui, click_id);

    if middle_pressed_over(ui, context.response) {
        // Paste arrives on press, not release. Move the caret before keyboard
        // input is processed, and never replace the old selection on this click.
        view.cursor_range = Some(CursorRange::one(selection.char_cursor));
        view.pending_cursor_range = None;
        view.clear_cursor_horizontal_goal();
        click_state.was_primary_pointer_down = false;
        store_click_state(ui, click_id, click_state);
        context.response.request_focus();
        return;
    }

    if context.response.secondary_clicked() {
        handle_secondary_click(view, selection.char_cursor);
        click_state.was_primary_pointer_down = false;
        store_click_state(ui, click_id, click_state);
        context.response.request_focus();
        return;
    }

    if should_ignore_secondary_pointer(ui, context.response, context.rect) {
        click_state.was_primary_pointer_down = false;
        store_click_state(ui, click_id, click_state);
        return;
    }

    let primary_pointer_down = is_primary_pointer_down(ui, context.response);
    handle_primary_pointer(
        ui,
        view,
        PrimaryPointerContext {
            response: context.response,
            selection_context,
            pointer_pos,
            primary_pointer_down,
        },
        selection,
        &mut click_state,
    );

    click_state.was_primary_pointer_down = primary_pointer_down;
    store_click_state(ui, click_id, click_state);

    if primary_pointer_down {
        context.response.request_focus();
    }
}

fn handle_secondary_click(view: &mut EditorViewState, char_cursor: CharCursor) {
    if !cursor_inside_existing_selection(view.cursor_range, char_cursor.index) {
        view.cursor_range = Some(CursorRange::one(char_cursor));
        view.clear_cursor_horizontal_goal();
    }
}

fn cursor_inside_existing_selection(cursor_range: Option<CursorRange>, index: usize) -> bool {
    let Some(cursor_range) = cursor_range.filter(|range| !range.is_empty()) else {
        return false;
    };
    let (start, end) = cursor_range.sorted_indices();
    (start..end).contains(&index)
}

fn extend_selection_to_cursor(view: &mut EditorViewState, char_cursor: CharCursor) {
    if let Some(existing) = &view.cursor_range {
        view.cursor_range = Some(CursorRange {
            primary: char_cursor,
            secondary: existing.secondary,
        });
        view.clear_cursor_horizontal_goal();
    }
}

fn update_click_count(ui: &egui::Ui, pointer_pos: egui::Pos2, click_state: &mut ClickState) {
    let now = ui.input(|input| input.time);
    let is_repeat = (now - click_state.last_click_time) < MULTI_CLICK_MAX_DELAY
        && (pointer_pos - click_state.last_click_pos).length() < MULTI_CLICK_MAX_DISTANCE;

    click_state.click_count = if is_repeat {
        click_state.click_count + 1
    } else {
        1
    };
    click_state.last_click_time = now;
    click_state.last_click_pos = pointer_pos;
}

fn apply_click_selection(
    ui: &egui::Ui,
    view: &mut EditorViewState,
    context: ClickSelectionContext<'_>,
    selection: PointerSelection,
) {
    // Past the end of a line there is no word to select; a cell's rows are
    // not the line's.
    let wrapped = tall_line(context, selection.cursor_at_pointer).is_some();
    let click_count = if wrapped {
        selection.click_count
    } else {
        normalize_click_count(
            context.galley,
            selection.cursor_at_pointer,
            selection.click_count,
        )
    };

    view.cursor_range = Some(match click_count {
        2 => word_selection(context, &selection),
        n if n >= 3 => line_selection_range(context, selection.cursor_at_pointer),
        _ => cursor_range_after_click(ui, view.cursor_range, selection.char_cursor),
    });
    view.clear_cursor_horizontal_goal();
}

/// The word around the pointer; inside a table cell, never past its pipes.
fn word_selection(context: ClickSelectionContext<'_>, selection: &PointerSelection) -> CursorRange {
    let index = selection.char_cursor.index;
    let start = word_boundary::word_start(context.piece_tree, index);
    let end = word_boundary::word_end(context.piece_tree, index);
    match &selection.cell {
        Some(cell) => CursorRange::two(
            start.max(cell.start).min(index),
            end.min(cell.end).max(index),
        ),
        None => CursorRange::two(start, end),
    }
}

fn line_selection_range(
    context: ClickSelectionContext<'_>,
    cursor_at_pointer: egui::text::CCursor,
) -> CursorRange {
    if let Some(line) = tall_line(context, cursor_at_pointer) {
        let base = context.char_offset_base;
        return CursorRange::two(base + line.start, base + line.end);
    }
    let row_start = context.galley.cursor_begin_of_row(&cursor_at_pointer);
    let row_end = context.galley.cursor_end_of_row(&cursor_at_pointer);
    CursorRange {
        primary: char_cursor_with_offset(row_end, context.char_offset_base, context.display_map),
        secondary: char_cursor_with_offset(
            row_start,
            context.char_offset_base,
            context.display_map,
        ),
    }
}

/// The galley chars of the table line of several rows holding `cursor`.
fn tall_line(
    context: ClickSelectionContext<'_>,
    cursor: egui::text::CCursor,
) -> Option<std::ops::Range<usize>> {
    let tables = context.tables.filter(|tables| tables.has_tall_lines())?;
    let table = tables.table_of_char(cursor.index.0)?;
    let row = table.row_of_char(cursor.index.0)?;
    let rows = context.galley.rows.get(table.galley_rows(row))?;
    let chars: usize = rows.iter().map(|row| row.glyphs.len()).sum();
    let start = *table.row_starts.get(row)?;
    (rows.len() > 1).then_some(start..start + chars)
}

pub(super) fn cursor_range_after_click(
    ui: &egui::Ui,
    current: Option<CursorRange>,
    clicked_cursor: CharCursor,
) -> CursorRange {
    let shift_pressed = ui.input(|input| input.modifiers.shift);
    let Some(existing) = current.filter(|_| shift_pressed) else {
        return CursorRange::one(clicked_cursor);
    };

    CursorRange {
        primary: clicked_cursor,
        secondary: existing.secondary,
    }
}

fn normalize_click_count(
    galley: &egui::Galley,
    cursor_at_pointer: egui::text::CCursor,
    click_count: u32,
) -> u32 {
    let row_end = galley.cursor_end_of_row(&cursor_at_pointer);
    if cursor_at_pointer.index == row_end.index {
        1
    } else {
        click_count
    }
}

fn pointer_selection(
    ui: &egui::Ui,
    context: MouseInteractionContext<'_>,
) -> Option<(egui::Pos2, PointerSelection)> {
    let pointer_pos = tracked_pointer_pos(
        context.response.interact_pointer_pos().or_else(|| {
            ui.input(|input| input.pointer.latest_pos())
                .filter(|_| middle_pressed_over(ui, context.response))
        }),
        ui.input(|input| input.pointer.latest_pos()),
        context.response.dragged_by(egui::PointerButton::Primary),
    )?;
    let local = pointer_pos - galley_screen_offset(context.galley, context.galley_pos);
    // In a table row the cell under the pointer is resolved first: the gap
    // before a pipe has no cursor stop of its own.
    let hit = context
        .tables
        .and_then(|tables| hit_test(tables, context.galley, local));
    let cursor_at_pointer = hit.as_ref().map_or_else(
        || hidden_rows::cursor_at(context.galley, local, context.tables),
        CellHit::cursor,
    );
    let mut char_cursor = char_cursor_with_offset(
        cursor_at_pointer,
        context.char_offset_base,
        context.display_map,
    );
    char_cursor.index = characters::boundary_at(context.piece_tree, char_cursor.index);
    let cell = hit.map(|hit| {
        context.char_offset_base + hit.cell.start..context.char_offset_base + hit.cell.end
    });

    Some((
        pointer_pos,
        PointerSelection {
            cursor_at_pointer,
            char_cursor,
            click_count: 1,
            cell,
        },
    ))
}

fn middle_pressed_over(ui: &egui::Ui, response: &egui::Response) -> bool {
    response.contains_pointer()
        && ui.input(|input| input.pointer.button_pressed(egui::PointerButton::Middle))
}

fn tracked_pointer_pos(
    interact_pointer_pos: Option<egui::Pos2>,
    latest_pointer_pos: Option<egui::Pos2>,
    is_dragged: bool,
) -> Option<egui::Pos2> {
    interact_pointer_pos.or_else(|| latest_pointer_pos.filter(|_| is_dragged))
}

fn char_cursor_with_offset(
    cursor: egui::text::CCursor,
    char_offset_base: usize,
    display_map: Option<&DisplayTextMap>,
) -> CharCursor {
    let cursor_index = usize::from(cursor.index);
    let local_index =
        display_map.map_or(cursor_index, |map| map.display_to_doc_cursor(cursor_index));
    CharCursor {
        index: char_offset_base + local_index,
        prefer_next_row: cursor.prefer_next_row,
    }
}

struct PrimaryPointerContext<'a> {
    response: &'a egui::Response,
    selection_context: ClickSelectionContext<'a>,
    pointer_pos: egui::Pos2,
    primary_pointer_down: bool,
}

fn handle_primary_pointer(
    ui: &egui::Ui,
    view: &mut EditorViewState,
    context: PrimaryPointerContext<'_>,
    mut selection: PointerSelection,
    click_state: &mut ClickState,
) {
    if !context.primary_pointer_down {
        return;
    }

    if context.response.dragged() {
        extend_selection_to_cursor(view, selection.char_cursor);
        return;
    }

    if click_state.was_primary_pointer_down {
        return;
    }

    update_click_count(ui, context.pointer_pos, click_state);
    selection.click_count = click_state.click_count;
    apply_click_selection(ui, view, context.selection_context, selection);
}

fn update_hover_cursor(ui: &mut egui::Ui, rect: egui::Rect) {
    if ui.input(|input| {
        input
            .pointer
            .hover_pos()
            .is_some_and(|pos| rect.contains(pos))
    }) {
        ui.output_mut(|output| output.mutable_text_under_cursor = true);
        ui.set_cursor_icon(egui::CursorIcon::Text);
    }
}

fn load_click_state(ui: &mut egui::Ui, click_id: egui::Id) -> ClickState {
    ui.data_mut(|data| data.get_temp(click_id))
        .unwrap_or_default()
}

fn store_click_state(ui: &mut egui::Ui, click_id: egui::Id, click_state: ClickState) {
    ui.data_mut(|data| data.insert_temp(click_id, click_state));
}

fn should_ignore_secondary_pointer(
    ui: &egui::Ui,
    response: &egui::Response,
    rect: egui::Rect,
) -> bool {
    response.secondary_clicked()
        || (ui.input(|input| {
            input
                .pointer
                .latest_pos()
                .is_some_and(|pos| rect.contains(pos))
        }) && ui.input(|input| input.pointer.button_down(egui::PointerButton::Secondary)))
}

fn is_primary_pointer_down(ui: &egui::Ui, response: &egui::Response) -> bool {
    primary_pointer_tracking_active(
        ui.input(|input| input.pointer.button_down(egui::PointerButton::Primary)),
        response.interact_pointer_pos().is_some(),
        response.dragged_by(egui::PointerButton::Primary),
    )
}

fn primary_pointer_tracking_active(
    primary_button_down: bool,
    contains_pointer: bool,
    is_dragged: bool,
) -> bool {
    primary_button_down && (contains_pointer || is_dragged)
}

#[cfg(test)]
mod tests {
    use super::{CursorRange, cursor_inside_existing_selection, egui, tracked_pointer_pos};

    #[test]
    fn secondary_click_inside_selection_preserves_selection() {
        let selection = CursorRange::two(2, 5);

        assert!(cursor_inside_existing_selection(Some(selection), 3));
    }

    #[test]
    fn secondary_click_at_selection_end_moves_caret() {
        let selection = CursorRange::two(2, 5);

        assert!(!cursor_inside_existing_selection(Some(selection), 5));
    }

    #[test]
    fn pointer_tracking_requires_owned_interaction_before_drag() {
        assert_eq!(
            tracked_pointer_pos(None, Some(egui::pos2(12.0, 24.0)), false),
            None
        );
    }

    #[test]
    fn pointer_tracking_uses_latest_position_during_drag() {
        assert_eq!(
            tracked_pointer_pos(None, Some(egui::pos2(12.0, 24.0)), true),
            Some(egui::pos2(12.0, 24.0))
        );
    }
}
