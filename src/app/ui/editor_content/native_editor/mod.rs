mod change_strip;
mod characters;
mod code_band;
mod cursor;
mod editing;
mod hidden_rows;
mod highlighting;
pub(crate) mod history_feedback;
mod interactions;
mod layout;
#[cfg(test)]
mod markdown_off_goldens;
mod painting;
mod primary_selection;
mod table_input;
#[cfg(test)]
mod table_tests;
mod tall_lines;
mod tall_selection;
#[cfg(test)]
mod tests;
mod types;
mod word_boundary;

pub use highlighting::build_layouter;
pub(crate) use layout::{LineWindow, editor_row_height};
pub use types::{CharCursor, CursorRange, EditOperation, EditorHighlightStyle, OperationRecord};
pub(crate) use types::{MarkdownLayout, StillRows, StillView, TextEditOptions};

use crate::app::domain::buffer::TextPin;
use crate::app::domain::{BufferState, CursorRevealMode, EditorViewState};
use crate::app::services::chunk_store::SHOWN_AFTER;
use crate::app::ui::scrolling::{Axis, DisplaySnapshot, ScrollIntent};
use eframe::egui;
pub(crate) use interactions::column_drag::holds_column;
use interactions::{
    KeyboardInputRequest, MouseInteractionRequest, column_drag, handle_keyboard_events,
    handle_mouse_interaction, links, page_jump_rows, queue_input, sync_view_cursor_before_render,
};
use layout::{
    allocate_editor_rect, build_editor_galley, editor_viewport_height, is_awaited,
    total_editor_content_height, widen_editor_rect, wider_than_pane,
};
use painting::{
    CursorPaintOutcome, EditorFrame, consume_cursor_reveal, galley_screen_offset, paint_editor,
    publish_ime_output,
};
use std::sync::Arc;
pub(crate) use table_input::{
    MenuTableEdit, MenuTableOutcome, apply_table_command, can_make_table, make_plain_text_at_caret,
    make_table_at_caret, shown_table_at_caret, table_commands_at_caret, table_edit_from_menu,
};

fn editor_focus_lock_filter() -> egui::EventFilter {
    egui::EventFilter {
        horizontal_arrows: true,
        vertical_arrows: true,
        tab: true,
        escape: false,
    }
}

pub(crate) struct EditorWidgetOutcome {
    pub(crate) changed: bool,
    pub(crate) focused: bool,
    pub(crate) response: egui::Response,
    /// With word wrap on, a grid table in the slice made the editor wider
    /// than the pane.
    pub(crate) wider_than_pane: bool,
}

// ---------------------------------------------------------------------------
// Public rendering entry points
// ---------------------------------------------------------------------------

/// Forgets the cached text widths grid table columns are aligned with, so
/// the next layout measures again (first-display measurement).
pub(crate) fn forget_table_widths() {
    layout::forget_table_widths();
}

/// The id of the editor widget of view `view_id`, for tests that read its
/// response.
#[cfg(test)]
pub(crate) fn editor_widget_id(view_id: crate::app::domain::ViewId) -> egui::Id {
    layout::editor_interaction_id(view_id)
}

pub(crate) fn render_editor_text_edit(
    ui: &mut egui::Ui,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    options: TextEditOptions<'_>,
    viewport: Option<egui::Rect>,
) -> EditorWidgetOutcome {
    if let Some(fault) = buffer.document().piece_tree().read_fault() {
        return render_storage_fault(ui, &fault);
    }
    match render_editor_frame(ui, buffer, view, options, viewport) {
        Ok(outcome) => outcome,
        Err(error) if is_awaited(&error) => {
            render_awaited_text(ui, buffer, view, options, viewport)
        }
        Err(error) => render_storage_fault(ui, &error.to_string()),
    }
}

/// The ordered phases of one editor frame: lay out the visible slice, apply
/// input, re-lay out if input changed what is highlighted, then paint.
fn render_editor_frame(
    ui: &mut egui::Ui,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    options: TextEditOptions<'_>,
    viewport: Option<egui::Rect>,
) -> std::io::Result<EditorWidgetOutcome> {
    view.resolve_anchored_ranges(buffer);
    let total_chars = buffer.current_file_length().chars;
    let mut galley_context = layout_slice(ui, buffer, view, options, viewport)?;
    if let Some(fault) = buffer.document().piece_tree().read_fault() {
        return Err(std::io::Error::other(fault));
    }
    let (_input_pin, input_waits) = pin_input(ui, buffer, view)?;

    let row_height = editor_row_height(ui, options.editor_font_id);
    let viewport_height = editor_viewport_height(ui, viewport);
    let total_content_height = total_editor_content_height(
        buffer.line_count().max(1),
        row_height,
        &galley_context,
        viewport_height,
    );
    let (mut rect, response) = allocate_editor_rect(
        ui,
        &galley_context,
        view.id,
        options,
        total_content_height,
        viewport,
    );
    describe_editor(ui, &response, buffer);
    change_strip::describe_caret_line(ui, &response, buffer, view, options);
    request_editor_focus(ui, &response, options.request_focus);

    // The pre-input galley bakes the active cursor selection into its text
    // formats. If input changes the document or selection, rebuild before
    // paint so highlighted text color does not lag by a frame.
    let pre_active_selection = buffer.active_selection.clone();
    let pre_cursor_range = view.cursor_range;
    let input = process_editor_input(
        ui,
        buffer,
        view,
        EditorInputRequest {
            response: &response,
            galley: &galley_context.galley,
            rect,
            galley_pos: galley_context.origin(rect, row_height),
            options,
            viewport,
            row_height,
            total_chars,
            char_offset_base: galley_context.char_offset_base,
            slice_chars: galley_context.slice_chars,
            display_map: galley_context.display_map.as_ref(),
            tables: galley_context.tables.as_deref(),
            input_waits,
        },
    );

    show_preparing_text(ui, buffer);
    if input.columns_changed
        || should_rebuild_galley_after_input(
            input.changed,
            pre_active_selection.as_ref(),
            buffer.active_selection.as_ref(),
            pre_cursor_range,
            view.cursor_range,
            galley_context.char_offset_base,
            galley_context.slice_chars,
        )
    {
        galley_context = match layout_slice(ui, buffer, view, options, viewport) {
            // The input moved the caret to text that is not there yet.
            Err(error) if is_awaited(&error) => return Ok(unpainted(view, &input, response)),
            laid_out => laid_out?,
        };
        rect = widen_editor_rect(ui, rect, &galley_context, options, viewport);
        request_repaint_if_wrapped_content_height_changed(WrappedContentHeightRepaint {
            ui,
            changed: input.changed,
            rows_wrap: rows_may_wrap(options),
            previous_content_height: total_content_height,
            line_count: buffer.line_count().max(1),
            row_height,
            context: &galley_context,
            viewport_height,
        });
    }

    paint_editor_frame(
        ui,
        buffer,
        view,
        &galley_context,
        PaintFrameRequest {
            rect,
            row_height,
            options,
            input: &input,
            viewport_height,
        },
    );
    view.editor_has_focus = input.focused;

    Ok(EditorWidgetOutcome {
        changed: input.changed,
        focused: input.focused,
        response,
        wider_than_pane: wider_than_pane(ui, &galley_context, options, viewport),
    })
}

/// Keeps the text that this frame's input is about in memory, and says whether
/// the input has to wait for it.
fn pin_input(
    ui: &egui::Ui,
    buffer: &BufferState,
    view: &EditorViewState,
) -> std::io::Result<(Option<TextPin>, bool)> {
    let queued = &view.deferred_editor_events;
    let read =
        ui.input(|input| editing::InputRead::from_events(queued.iter().chain(&input.events)));
    match read.pin(buffer, &view.cursor_range.unwrap_or_default()) {
        Err(error) if is_awaited(&error) => Ok((None, true)),
        pinned => Ok((pinned?, false)),
    }
}

/// The end of a frame that applied `input` but has no text to paint.
fn unpainted(
    view: &mut EditorViewState,
    input: &EditorInputOutcome,
    response: egui::Response,
) -> EditorWidgetOutcome {
    view.editor_has_focus = input.focused;
    sync_ime_output_focus(view, input.focused);
    EditorWidgetOutcome {
        changed: input.changed,
        focused: input.focused,
        response,
        wider_than_pane: view.wrapped_canvas_wide,
    }
}

fn describe_editor(ui: &egui::Ui, response: &egui::Response, buffer: &BufferState) {
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::MultilineTextInput,
            !buffer.awaits_text() && ui.is_enabled(),
            format!("Editor: {}", buffer.name),
        )
    });
}

/// A frame of a view whose text the disk has not delivered yet: the editor
/// keeps its place and its focus, and input waits for the text. The status
/// bar says what the disk is asked for.
fn render_awaited_text(
    ui: &mut egui::Ui,
    buffer: &BufferState,
    view: &mut EditorViewState,
    options: TextEditOptions<'_>,
    viewport: Option<egui::Rect>,
) -> EditorWidgetOutcome {
    let response = layout::allocate_awaited_rect(ui, buffer, view, options, viewport);
    describe_editor(ui, &response, buffer);
    if response.clicked() || response.secondary_clicked() || response.middle_clicked() {
        response.request_focus();
    }
    request_editor_focus(ui, &response, options.request_focus);
    let focused = takes_keyboard(ui, &response, options);
    if focused && (buffer.text_is_coming || !buffer.awaits_text()) {
        queue_input(ui, view);
    }
    view.editor_has_focus = focused;
    sync_ime_output_focus(view, focused);
    // The text wakes the window; this is for a read that ends unnoticed.
    ui.ctx().request_repaint_after(SHOWN_AFTER);
    EditorWidgetOutcome {
        changed: false,
        focused,
        response,
        wider_than_pane: view.wrapped_canvas_wide,
    }
}

fn show_preparing_text(ui: &mut egui::Ui, buffer: &BufferState) {
    if buffer.text_is_coming {
        // The text wakes the window.
        ui.label("Loading text…");
    }
    if buffer.is_preparing_text() {
        ui.label("Preparing text…");
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(16));
    }
}

/// Lays out the visible slice. With Markdown on, the view's fence index is
/// first brought up to date with the document's edits, including those this
/// frame's input just made, so the slice is classified against the fence
/// states of the text it shows (O(1) when nothing changed).
fn layout_slice(
    ui: &mut egui::Ui,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    options: TextEditOptions<'_>,
    viewport: Option<egui::Rect>,
) -> std::io::Result<layout::EditorGalleyContext> {
    let Some(markdown) = options.markdown else {
        return build_editor_galley(ui, buffer, view, options, viewport);
    };
    if let Ok(mut fences) = markdown.fences.try_borrow_mut() {
        fences.catch_up(buffer.document_mut());
    }
    let context = build_editor_galley(ui, buffer, view, options, viewport)?;
    if let Some(parts) = &context.tables {
        hidden_rows::settle_caret(buffer, view, parts, context.char_offset_base);
    }
    view.drawn_grids = context
        .tables
        .as_ref()
        .map(|parts| (buffer.document_revision(), Arc::clone(parts)));
    view.layout_cache
        .note_visible_lines(context.visible.clone());
    Ok(context)
}

struct PaintFrameRequest<'a> {
    rect: egui::Rect,
    row_height: f32,
    options: TextEditOptions<'a>,
    input: &'a EditorInputOutcome,
    viewport_height: f32,
}

/// Paint the laid-out slice, then publish what painting learned: the cursor
/// reveal intent, IME geometry and the display snapshot for scrolling.
fn paint_editor_frame(
    ui: &mut egui::Ui,
    buffer: &BufferState,
    view: &mut EditorViewState,
    galley_context: &layout::EditorGalleyContext,
    request: PaintFrameRequest<'_>,
) {
    let PaintFrameRequest {
        rect,
        row_height,
        options,
        input,
        viewport_height,
    } = request;
    let paint_outcome = if ui.is_rect_visible(rect) {
        paint_editor(
            ui,
            EditorFrame {
                buffer,
                galley: &galley_context.galley,
                galley_pos: galley_context.origin(rect, row_height),
                rect,
                options,
                focused: input.focused,
                char_offset_base: galley_context.char_offset_base,
                slice_chars: galley_context.slice_chars,
                display_map: galley_context.display_map.as_ref(),
                tab_offsets: &galley_context.tab_offsets,
                active_selection: buffer.active_selection.as_ref(),
                cursor_range: view.cursor_range,
                cursor_reveal_mode: view.cursor_reveal_mode(),
                animate_cursor_transition: input.animate_cursor_transition,
                snap_cursor_animation: input.snap_cursor_animation,
                caret_animation: &mut view.caret_animation,
                ime_preedit: view.ime_preedit.as_ref(),
                replacement_preview: view.search_replacement_preview.as_ref(),
                tables: galley_context.tables.as_deref(),
                markdown_lines: galley_context.markdown_lines.clone(),
                first_line: galley_context.logical_line_base,
                code_band: view.layout_cache.code_band(),
            },
        )
    } else {
        CursorPaintOutcome::default()
    };
    if let Some(intent) = paint_outcome.reveal_intent {
        if !galley_context.covers_viewport {
            // The caret jumped away from the lines on screen, so this pass
            // has no text for them. Its scroll applies to the next pass,
            // which is drawn instead of this one.
            ui.ctx().request_discard("caret revealed far away");
        }
        reveal(view, galley_context, intent, row_height, viewport_height);
    }
    if let Some((rect, cursor_rect)) = paint_outcome.ime_geometry {
        publish_ime_output(ui, rect, cursor_rect, view);
    }
    consume_cursor_reveal(view, paint_outcome.reveal_attempted);
    sync_ime_output_focus(view, input.focused);

    store_latest_snapshot(view, galley_context, row_height, buffer, viewport_height);
}

/// Asks for the scroll that `intent`, a reveal, takes. Past table lines of
/// several rows that is another distance than the one on screen.
fn reveal(
    view: &mut EditorViewState,
    context: &layout::EditorGalleyContext,
    intent: ScrollIntent,
    row_height: f32,
    viewport_height: f32,
) {
    let ScrollIntent::Reveal {
        rect,
        align_y: Some(align_y),
        align_x,
    } = intent
    else {
        view.request_intent(intent);
        return;
    };
    let Some(parts) = context.tall_tables() else {
        view.request_intent(intent);
        return;
    };
    let distance = align_y.distance(rect.y_range(), viewport_height, context.view_top());
    if distance != 0.0 {
        view.request_intent(ScrollIntent::ScrollbarTo {
            axis: Axis::Y,
            offset_pixels: context.scrolled_by(parts, distance, row_height),
        });
    }
    view.request_intent(ScrollIntent::Reveal {
        rect,
        align_y: None,
        align_x,
    });
}

struct EditorInputOutcome {
    focused: bool,
    changed: bool,
    animate_cursor_transition: bool,
    snap_cursor_animation: bool,
    /// Columns of a table are shown with other widths now.
    columns_changed: bool,
}

struct EditorInputRequest<'a> {
    response: &'a egui::Response,
    galley: &'a egui::Galley,
    rect: egui::Rect,
    galley_pos: egui::Pos2,
    options: TextEditOptions<'a>,
    viewport: Option<egui::Rect>,
    row_height: f32,
    total_chars: usize,
    char_offset_base: usize,
    slice_chars: usize,
    display_map: Option<&'a layout::DisplayTextMap>,
    tables: Option<&'a crate::app::domain::PartedLayout>,
    /// The text the keyboard input is about is not there yet.
    input_waits: bool,
}

fn process_editor_input(
    ui: &mut egui::Ui,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    request: EditorInputRequest<'_>,
) -> EditorInputOutcome {
    let prev_cursor = view.cursor_range;
    let prev_cursor_line = prev_cursor.and_then(|cursor| primary_line_index(buffer, cursor));
    let editor_was_focused = view.editor_has_focus;
    let columns_changed = handle_pointer(ui, buffer, view, &request);
    let cursor_after_mouse = view.cursor_range;
    let suppress_cursor_reveal = request.response.dragged_by(egui::PointerButton::Primary);
    let (pointer_interacted, focused) = pointer_and_focus(ui, &request);
    sync_view_cursor_before_render(view, focused);
    let changed = handle_focused_keyboard_input(ui, buffer, view, &request, focused);
    request_cursor_reveal_after_input(
        buffer,
        view,
        prev_cursor,
        prev_cursor_line,
        rows_may_wrap(request.options),
        changed,
        suppress_cursor_reveal,
    );
    if publish_active_selection(buffer, view, focused) {
        ui.ctx().request_repaint();
    }
    view.sync_cursor_anchors_from_ranges(buffer);
    primary_selection::publish(ui, request.response.id, buffer, view, focused);

    let animate_cursor_transition = editor_was_focused
        && focused
        && !changed
        && cursor_after_mouse == prev_cursor
        && view.cursor_range != prev_cursor;
    EditorInputOutcome {
        focused,
        changed,
        animate_cursor_transition,
        snap_cursor_animation: changed
            || pointer_interacted
            || snaps_on_focus(&request, view, editor_was_focused),
        columns_changed,
    }
}

/// Lets the pointer resize a table's column, open a link, or else act on
/// the text;
/// whether a column's width changed.
fn handle_pointer(
    ui: &mut egui::Ui,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    request: &EditorInputRequest<'_>,
) -> bool {
    let column_drag = column_drag::handle(
        ui,
        &column_drag::ColumnDragRequest {
            response: request.response,
            galley: request.galley,
            offset: galley_screen_offset(request.galley, request.galley_pos),
            options: request.options,
            tables: request.tables,
            revision: buffer.document_revision(),
            pane_width: layout::viewport_width(ui, request.viewport),
        },
    );
    let on_link = !column_drag.on_line
        && !column_drag.taken
        && links::handle(
            ui,
            buffer,
            &links::LinkRequest {
                response: request.response,
                galley: request.galley,
                offset: galley_screen_offset(request.galley, request.galley_pos),
                options: request.options,
                char_offset_base: request.char_offset_base,
                display_map: request.display_map,
                tables: request.tables,
            },
        );
    if !column_drag.taken && !on_link {
        handle_mouse_interaction(
            ui,
            view,
            MouseInteractionRequest {
                response: request.response,
                galley: request.galley,
                rect: request.rect,
                galley_pos: request.galley_pos,
                piece_tree: buffer.document().piece_tree(),
                char_offset_base: request.char_offset_base,
                display_map: request.display_map,
                tables: request.tables,
            },
        );
    }
    if column_drag.on_line {
        ui.set_cursor_icon(egui::CursorIcon::ResizeColumn);
    }
    if column_drag.changed {
        ui.ctx().request_repaint();
    }
    column_drag.changed
}

/// Whether the pointer acted on the editor this frame, and whether the
/// editor takes this frame's keyboard input.
fn pointer_and_focus(ui: &egui::Ui, request: &EditorInputRequest<'_>) -> (bool, bool) {
    let response = request.response;
    let pointer_interacted = response.clicked()
        || response.secondary_clicked()
        || response.middle_clicked()
        || response.dragged();
    let focused = takes_keyboard(ui, response, request.options);
    (pointer_interacted, focused)
}

fn takes_keyboard(ui: &egui::Ui, response: &egui::Response, options: TextEditOptions<'_>) -> bool {
    // egui-winit emits PRIMARY paste on middle-button press. Suppress keyboard
    // delivery to the old focused split even if it is rendered before the target.
    let middle_pressed =
        ui.input(|input| input.pointer.button_pressed(egui::PointerButton::Middle));
    if middle_pressed {
        response.contains_pointer()
    } else {
        response.has_focus() || response.gained_focus() || options.request_focus
    }
}

/// Whether focus arriving, or an IME preedit, makes the caret jump rather
/// than glide.
fn snaps_on_focus(
    request: &EditorInputRequest<'_>,
    view: &EditorViewState,
    editor_was_focused: bool,
) -> bool {
    !editor_was_focused
        || request.response.gained_focus()
        || request.options.request_focus
        || view.ime_preedit.is_some()
}

fn request_cursor_reveal_after_input(
    buffer: &BufferState,
    view: &mut EditorViewState,
    prev_cursor: Option<CursorRange>,
    prev_cursor_line: Option<usize>,
    rows_wrap: bool,
    changed: bool,
    suppress_reveal: bool,
) {
    if suppress_reveal {
        view.clear_cursor_reveal();
        return;
    }

    if view.cursor_range == prev_cursor {
        return;
    }

    if rows_wrap
        || !changed
        || edit_moved_primary_cursor_to_new_line(buffer, view.cursor_range, prev_cursor_line)
    {
        view.request_cursor_reveal(CursorRevealMode::KeepVisible);
    } else {
        view.request_cursor_reveal(CursorRevealMode::KeepHorizontalVisible);
    }
}

/// Whether typing can move the caret to another row of its line: with word
/// wrap, or in a table wrapped or resized without it.
fn rows_may_wrap(options: TextEditOptions<'_>) -> bool {
    let shown = |markdown: MarkdownLayout<'_>| {
        let fences = markdown.fences.try_borrow();
        fences.is_ok_and(|fences| !fences.views().is_empty())
    };
    options.word_wrap || options.markdown.is_some_and(shown)
}

fn edit_moved_primary_cursor_to_new_line(
    buffer: &BufferState,
    cursor: Option<CursorRange>,
    prev_cursor_line: Option<usize>,
) -> bool {
    let Some(prev_line) = prev_cursor_line else {
        return true;
    };
    primary_line_index(buffer, cursor.unwrap_or_default()).is_none_or(|line| line != prev_line)
}

fn primary_line_index(buffer: &BufferState, cursor: CursorRange) -> Option<usize> {
    if cursor.primary.index > buffer.current_file_length().chars {
        return None;
    }
    let tree = buffer.document().piece_tree();
    tree.shown_line_index(cursor.primary.index)
}

fn handle_focused_keyboard_input(
    ui: &mut egui::Ui,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    request: &EditorInputRequest<'_>,
    focused: bool,
) -> bool {
    if focused && buffer.text_is_coming {
        queue_input(ui, view);
    }
    if buffer.awaits_text() {
        return false;
    }
    if focused && request.input_waits {
        queue_input(ui, view);
        ui.ctx().request_repaint_after(SHOWN_AFTER);
        return false;
    }
    focused
        && handle_keyboard_events(
            ui,
            buffer,
            view,
            KeyboardInputRequest {
                galley: request.galley,
                page_jump_rows: page_jump_rows(request.viewport, request.row_height),
                total_chars: request.total_chars,
                char_offset_base: request.char_offset_base,
                slice_chars: request.slice_chars,
                display_map: request.display_map,
                indentation_style: request.options.indentation_style,
                indentation_width: request.options.indentation_width,
                fences: request.options.markdown.map(|markdown| markdown.fences),
                drawn: request.tables,
            },
        )
}

#[must_use]
pub(crate) fn select_all_cursor(total_chars: usize) -> CursorRange {
    CursorRange::two(0, total_chars)
}

#[must_use]
pub(crate) fn selected_text(buffer: &BufferState, cursor: CursorRange) -> Option<String> {
    let range = types::selection_char_range(&cursor)?;
    buffer.document().piece_tree().try_extract_range(range).ok()
}

pub(crate) fn cut_selected_text(
    buffer: &mut BufferState,
    cursor: CursorRange,
) -> Option<(CursorRange, String)> {
    (!buffer.awaits_text() && !cursor.is_empty())
        .then(|| editing::apply_cut(buffer, &cursor))
        .flatten()
}

pub(crate) fn delete_selected_text(
    buffer: &mut BufferState,
    cursor: CursorRange,
) -> Option<CursorRange> {
    (!buffer.awaits_text() && !cursor.is_empty())
        .then(|| editing::apply_delete_selection(buffer, &cursor))
        .flatten()
}

fn store_latest_snapshot(
    view: &mut EditorViewState,
    context: &layout::EditorGalleyContext,
    row_height: f32,
    buffer: &BufferState,
    viewport_height: f32,
) {
    let tall = context.tall_tables();
    let snapshot = DisplaySnapshot::from_galley(
        &context.galley,
        row_height,
        context.char_offset_base,
        (context.logical_line_base, context.first_document_row()),
        context.top_offset,
        tall.map_or(&[], |parts| &parts.tall_lines),
    );
    view.latest_display_snapshot = Some(match tall {
        None => snapshot,
        Some(_) => snapshot.measured(
            context.end_offset(buffer.line_count().max(1), row_height, viewport_height),
            context.measured_height(row_height),
        ),
    });
    view.latest_display_snapshot_revision = Some(buffer.document_revision());
}

pub(super) fn sync_ime_output_focus(view: &mut EditorViewState, focused: bool) {
    if !focused {
        view.clear_ime_output();
        view.ime_preedit = None;
    }
}

fn request_editor_focus(ui: &mut egui::Ui, response: &egui::Response, request_focus: bool) {
    if request_focus {
        response.request_focus();
    }
    if response.has_focus() {
        ui.memory_mut(|mem| {
            mem.set_focus_lock_filter(response.id, editor_focus_lock_filter());
        });
    }
}

fn publish_active_selection(
    buffer: &mut BufferState,
    view: &EditorViewState,
    focused: bool,
) -> bool {
    if !focused {
        return false;
    }
    let selection = view
        .cursor_range
        .as_ref()
        .and_then(types::selection_char_range);
    let changed = buffer.active_selection != selection;
    buffer.active_selection = selection;
    changed
}

fn should_rebuild_galley_after_input(
    changed: bool,
    pre_active_selection: Option<&std::ops::Range<usize>>,
    post_active_selection: Option<&std::ops::Range<usize>>,
    pre_cursor_range: Option<CursorRange>,
    post_cursor_range: Option<CursorRange>,
    char_offset_base: usize,
    slice_chars: usize,
) -> bool {
    changed
        || pre_active_selection != post_active_selection
        || (pre_cursor_range != post_cursor_range
            && !cursor_primary_in_slice(post_cursor_range, char_offset_base, slice_chars))
}

struct WrappedContentHeightRepaint<'a> {
    ui: &'a egui::Ui,
    changed: bool,
    rows_wrap: bool,
    previous_content_height: f32,
    line_count: usize,
    row_height: f32,
    context: &'a layout::EditorGalleyContext,
    viewport_height: f32,
}

fn request_repaint_if_wrapped_content_height_changed(input: WrappedContentHeightRepaint<'_>) {
    if !input.changed || !input.rows_wrap {
        return;
    }

    let next_content_height = total_editor_content_height(
        input.line_count,
        input.row_height,
        input.context,
        input.viewport_height,
    );
    if (next_content_height - input.previous_content_height).abs() >= 1.0 {
        input.ui.ctx().request_repaint();
    }
}

fn cursor_primary_in_slice(
    cursor_range: Option<CursorRange>,
    char_offset_base: usize,
    slice_chars: usize,
) -> bool {
    let Some(cursor_range) = cursor_range else {
        return true;
    };
    let slice_end = char_offset_base.saturating_add(slice_chars);
    (char_offset_base..=slice_end).contains(&cursor_range.primary.index)
}

// Fault presentation is editor chrome. It never becomes document text or an
// editable placeholder, and a failed preflight never reaches input handling.
fn render_storage_fault(ui: &mut egui::Ui, cause: &str) -> EditorWidgetOutcome {
    let response = ui.colored_label(
        ui.visuals().error_fg_color,
        format!("Text unavailable. This document is read-only. {cause}"),
    );
    EditorWidgetOutcome {
        changed: false,
        focused: false,
        response,
        wider_than_pane: false,
    }
}
