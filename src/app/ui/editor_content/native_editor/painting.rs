use super::layout::{DisplayTextMap, caret_x, cell_rect, editor_row_height, paint_grid};
use super::tall_selection::line_rects;
use super::types::CharCursor;
use crate::app::domain::{
    CaretAnimationState, CursorRevealMode, EditorViewState, ImePreeditState, PartedLayout,
    SearchReplacementPreview,
};
use crate::app::services::settings_store::TabDisplayMode;
use crate::app::ui::editor_content::native_editor::CursorRange;
use crate::app::ui::editor_content::native_editor::TextEditOptions;
use crate::app::ui::scrolling::{ScrollAlign, ScrollIntent};
use eframe::egui;
use std::ops::Range;
use std::sync::Arc;

const CURSOR_REVEAL_MARGIN_PX: f32 = 24.0;
const PREVIEW_MAX_CHARS: usize = 80;

pub(super) struct EditorFrame<'a> {
    pub(super) buffer: &'a crate::app::domain::BufferState,
    pub(super) galley: &'a Arc<egui::Galley>,
    pub(super) galley_pos: egui::Pos2,
    pub(super) rect: egui::Rect,
    pub(super) options: TextEditOptions<'a>,
    pub(super) focused: bool,
    pub(super) char_offset_base: usize,
    pub(super) slice_chars: usize,
    pub(super) display_map: Option<&'a DisplayTextMap>,
    pub(super) tab_offsets: &'a [usize],
    pub(super) active_selection: Option<&'a Range<usize>>,
    pub(super) cursor_range: Option<CursorRange>,
    pub(super) cursor_reveal_mode: Option<CursorRevealMode>,
    pub(super) animate_cursor_transition: bool,
    pub(super) snap_cursor_animation: bool,
    pub(super) caret_animation: &'a mut CaretAnimationState,
    pub(super) ime_preedit: Option<&'a ImePreeditState>,
    pub(super) replacement_preview: Option<&'a SearchReplacementPreview>,
    /// The table geometry of a galley joined from parts.
    pub(super) tables: Option<&'a PartedLayout>,
    /// The document lines of a slice laid out with Markdown styles.
    pub(super) markdown_lines: Option<Range<usize>>,
    /// The document line of the galley's first row.
    pub(super) first_line: usize,
    /// Where the band under fenced code lay on the galley last painted.
    pub(super) code_band: &'a mut crate::app::domain::CodeBandRows,
}

/// The laid-out text slice shared by every overlay painted on top of it.
#[derive(Clone, Copy)]
struct SlicePaintContext<'a> {
    ui: &'a egui::Ui,
    galley: &'a Arc<egui::Galley>,
    galley_pos: egui::Pos2,
    rect: egui::Rect,
    options: TextEditOptions<'a>,
    char_offset_base: usize,
    slice_chars: usize,
    display_map: Option<&'a DisplayTextMap>,
    tables: Option<&'a PartedLayout>,
}

impl SlicePaintContext<'_> {
    fn slice_end(&self) -> usize {
        self.char_offset_base.saturating_add(self.slice_chars)
    }

    /// Galley cursor index for a slice-local document char offset.
    fn display_cursor(&self, doc_local: usize) -> usize {
        self.display_map
            .map_or(doc_local, |map| map.doc_to_display_cursor(doc_local))
    }

    /// Galley cursor range for the part of a document range inside this slice.
    fn local_display_range(&self, range: &Range<usize>) -> Range<usize> {
        let slice_start = self.char_offset_base;
        let doc_local_start = range.start.max(slice_start).saturating_sub(slice_start);
        let doc_local_end = range.end.min(self.slice_end()).saturating_sub(slice_start);
        self.display_cursor(doc_local_start)..self.display_cursor(doc_local_end)
    }

    fn cursor_pos(&self, index: usize) -> egui::Rect {
        self.galley
            .pos_from_cursor(CharCursor::new(index).to_egui_ccursor())
    }

    fn overlay_painter(&self) -> egui::Painter {
        self.ui.painter_at(self.rect.expand(1.0))
    }

    fn highlight_fill(&self) -> egui::Color32 {
        self.options
            .highlight_style
            .active_background(self.ui.visuals().dark_mode)
    }

    /// Galley x of a caret at `index` when `index` is a table cell's end.
    fn cell_end_x(&self, index: usize) -> Option<f32> {
        let (_, x) = caret_x(self.tables?, self.galley, index)?;
        Some(x)
    }
}

struct CursorPaintContext<'a> {
    ui: &'a mut egui::Ui,
    focused: bool,
    editor_rect: egui::Rect,
    cursor_rect_screen: egui::Rect,
    /// What a reveal brings into view, in scroll-content coordinates (see
    /// [`reveal_target`]).
    cursor_rect_content: egui::Rect,
    logical_cursor: CharCursor,
    reveal_mode: Option<CursorRevealMode>,
    /// Word wrap is on: only a wide grid table scrolls sideways, and a
    /// reveal that fits at the line start returns the view there.
    word_wrap: bool,
    animate_transition: bool,
    force_snap: bool,
    animation: &'a mut CaretAnimationState,
}

#[derive(Default)]
pub(super) struct CursorPaintOutcome {
    pub(super) reveal_attempted: bool,
    pub(super) reveal_intent: Option<ScrollIntent>,
    pub(super) ime_geometry: Option<(egui::Rect, egui::Rect)>,
}

pub(super) fn paint_editor(ui: &mut egui::Ui, mut request: EditorFrame<'_>) -> CursorPaintOutcome {
    paint_tablines(ui, request.rect, request.options);
    super::history_feedback::paint(ui, &request);
    super::code_band::paint(ui, &mut request);
    super::change_strip::paint(ui, &request);
    let slice = SlicePaintContext {
        ui,
        galley: request.galley,
        galley_pos: request.galley_pos,
        rect: request.rect,
        options: request.options,
        char_offset_base: request.char_offset_base,
        slice_chars: request.slice_chars,
        display_map: request.display_map,
        tables: request.tables,
    };
    paint_contiguous_selection_background(slice, request.active_selection);
    paint_galley(
        ui,
        request.galley,
        request.galley_pos,
        request.options.text_color,
    );
    if let Some(tables) = request.tables {
        paint_table_grid(slice, tables);
    }
    paint_tab_markers(slice, request.tab_offsets);
    paint_replacement_previews(slice, request.replacement_preview);
    if request.focused {
        paint_ime_preedit(slice, request.ime_preedit, request.cursor_range.as_ref());
    }

    // History owns keyboard focus while its target still needs to be revealed.
    // Layout already follows that target, so skipping the scroll can leave the
    // visible viewport outside the rendered text slice.
    if !request.focused && request.cursor_reveal_mode.is_none() {
        request.caret_animation.reset();
        return CursorPaintOutcome::default();
    }

    if let Some(cursor_range) = &request.cursor_range {
        let galley_local_cursor_rect = cursor_rect_for_galley(
            ui,
            request.galley,
            request.options,
            request.tables,
            local_cursor_for_slice(
                cursor_range.primary,
                request.char_offset_base,
                request.slice_chars,
                request.display_map,
            ),
        );
        let cursor_rect = galley_local_cursor_rect
            .translate(galley_screen_offset(request.galley, request.galley_pos).to_vec2());
        return paint_cursor_effects(CursorPaintContext {
            ui,
            focused: request.focused,
            editor_rect: request.rect,
            cursor_rect_screen: cursor_rect,
            cursor_rect_content: reveal_target(
                cursor_rect,
                request.rect,
                request.options.content_x_offset,
            ),
            logical_cursor: cursor_range.primary,
            reveal_mode: request.cursor_reveal_mode,
            word_wrap: request.options.word_wrap,
            animate_transition: request.animate_cursor_transition,
            force_snap: request.snap_cursor_animation || request.ime_preedit.is_some(),
            animation: request.caret_animation,
        });
    }

    request.caret_animation.reset();
    CursorPaintOutcome::default()
}

fn paint_tablines(ui: &egui::Ui, editor_rect: egui::Rect, options: TextEditOptions<'_>) {
    if options.tab_display != TabDisplayMode::Tablines {
        return;
    }

    let clip_rect = ui.clip_rect().intersect(editor_rect);
    if !clip_rect.is_positive() {
        return;
    }

    let space_width = ui.fonts_mut(|fonts| fonts.glyph_width(options.editor_font_id, ' '));
    let stop_width = space_width * f32::from(options.indentation_width);
    if !stop_width.is_finite() || stop_width <= 0.0 {
        return;
    }

    let origin_x = editor_rect.left();
    let first_level = (((clip_rect.left() - origin_x) / stop_width).ceil().max(1.0)) as usize;
    let pixels_per_point = ui.ctx().pixels_per_point().max(1.0);
    let base = options.text_color;
    let color = egui::Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 18);
    let stroke = egui::Stroke::new(1.0 / pixels_per_point, color);
    let painter = ui.painter_at(clip_rect);

    for level in first_level.. {
        let x = origin_x + level as f32 * stop_width;
        if x > clip_rect.right() {
            break;
        }
        let pixel_center_x = ((x * pixels_per_point).floor() + 0.5) / pixels_per_point;
        painter.line_segment(
            [
                egui::pos2(pixel_center_x, clip_rect.top()),
                egui::pos2(pixel_center_x, clip_rect.bottom()),
            ],
            stroke,
        );
    }
}

fn paint_tab_markers(context: SlicePaintContext<'_>, tab_offsets: &[usize]) {
    if tab_offsets.is_empty() {
        return;
    }

    let editor_rect = context.rect;
    let screen_offset = galley_screen_offset(context.galley, context.galley_pos).to_vec2();
    let painter = context.overlay_painter();
    let base = context.options.text_color;
    let color = egui::Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 110);
    let stroke = egui::Stroke::new(1.0, color);

    for &doc_offset in tab_offsets {
        let start_rect = context.cursor_pos(context.display_cursor(doc_offset));
        let end_rect = context.cursor_pos(context.display_cursor(doc_offset + 1));
        if (start_rect.center().y - end_rect.center().y).abs() > 1.0 {
            continue;
        }

        let left = start_rect.center().x.min(end_rect.center().x) + screen_offset.x;
        let right = start_rect.center().x.max(end_rect.center().x) + screen_offset.x;
        let y = start_rect.center().y + screen_offset.y;
        if right - left < 3.0 || y < editor_rect.top() || y > editor_rect.bottom() {
            continue;
        }

        let line_start = egui::pos2(left + 1.5, y);
        let tip = egui::pos2(right - 1.5, y);
        let head = ((right - left) * 0.18).clamp(2.0, 4.0);
        painter.line_segment([line_start, tip], stroke);
        painter.line_segment([tip - egui::vec2(head, head), tip], stroke);
        painter.line_segment([tip - egui::vec2(head, -head), tip], stroke);
    }
}

fn paint_ime_preedit(
    context: SlicePaintContext<'_>,
    ime_preedit: Option<&ImePreeditState>,
    cursor_range: Option<&CursorRange>,
) {
    let Some(preedit) = ime_preedit.filter(|preedit| !preedit.text.is_empty()) else {
        return;
    };
    let Some(cursor_range) = cursor_range else {
        return;
    };
    let cursor_rect = cursor_rect_for_galley(
        context.ui,
        context.galley,
        context.options,
        context.tables,
        local_cursor(
            cursor_range.primary,
            context.char_offset_base,
            context.display_map,
        ),
    )
    .translate(galley_screen_offset(context.galley, context.galley_pos).to_vec2());
    if !cursor_rect.intersects(context.rect) {
        return;
    }

    let font_id = context.options.editor_font_id.clone();
    let text_color = context.options.text_color;
    let galley = context
        .ui
        .fonts_mut(|fonts| fonts.layout_no_wrap(preedit.text.clone(), font_id.clone(), text_color));
    let (clip, painter) = ime_clip(context, cursor_range.primary);
    let origin = egui::pos2(cursor_rect.center().x, cursor_rect.min.y);
    let preedit_rect = egui::Rect::from_min_size(origin, galley.rect.size()).intersect(clip);
    if preedit_rect.width() <= 0.0 || preedit_rect.height() <= 0.0 {
        return;
    }

    painter.galley(origin, galley, text_color);
    let underline_y = (origin.y + preedit_rect.height()).min(clip.bottom());
    painter.line_segment(
        [
            egui::pos2(origin.x, underline_y),
            egui::pos2(preedit_rect.right(), underline_y),
        ],
        egui::Stroke::new(1.0, text_color),
    );

    if let Some(active_range) = active_ime_range(preedit.active_range_chars.clone(), &preedit.text)
    {
        let x = |chars| {
            origin.x
                + ime_prefix_width(
                    context.ui,
                    &preedit.text,
                    chars,
                    font_id.clone(),
                    text_color,
                )
        };
        let active_rect = egui::Rect::from_min_max(
            egui::pos2(x(active_range.start), preedit_rect.top()),
            egui::pos2(x(active_range.end), preedit_rect.bottom()),
        )
        .intersect(clip);
        paint_ime_active_range(context.ui, &painter, active_rect, underline_y);
    }
}

/// The thicker underline and the caret of the preedit's active part.
fn paint_ime_active_range(
    ui: &egui::Ui,
    painter: &egui::Painter,
    active_rect: egui::Rect,
    underline_y: f32,
) {
    if active_rect.width() > 0.0 {
        painter.line_segment(
            [
                egui::pos2(active_rect.left(), underline_y),
                egui::pos2(active_rect.right(), underline_y),
            ],
            egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
        );
        painter.line_segment(
            [active_rect.right_top(), active_rect.right_bottom()],
            ui.visuals().text_cursor.stroke,
        );
    }
}

/// Where an IME preedit may be painted: inside the table cell holding the
/// caret, or anywhere in the editor.
fn ime_clip(context: SlicePaintContext<'_>, cursor: CharCursor) -> (egui::Rect, egui::Painter) {
    let index = local_cursor(cursor, context.char_offset_base, context.display_map).index;
    let cell = context
        .tables
        .and_then(|tables| cell_rect(tables, context.galley, index))
        .map(|cell| {
            cell.translate(galley_screen_offset(context.galley, context.galley_pos).to_vec2())
                .intersect(context.rect)
        });
    match cell {
        Some(cell) => (cell, context.ui.painter_at(cell)),
        None => (context.rect, context.overlay_painter()),
    }
}

/// Grid lines over the tables of a galley joined from parts.
fn paint_table_grid(context: SlicePaintContext<'_>, tables: &PartedLayout) {
    let base = context.options.text_color;
    let color = egui::Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 72);
    paint_grid(
        tables,
        context.galley,
        &context.overlay_painter(),
        galley_screen_offset(context.galley, context.galley_pos).to_vec2(),
        color,
    );
}

fn active_ime_range(
    range: Option<std::ops::Range<usize>>,
    text: &str,
) -> Option<std::ops::Range<usize>> {
    let char_len = text.chars().count();
    let range = range?;
    let start = range.start.min(char_len);
    let end = range.end.min(char_len);
    (start < end).then_some(start..end)
}

fn ime_prefix_width(
    ui: &egui::Ui,
    text: &str,
    char_count: usize,
    font_id: egui::FontId,
    text_color: egui::Color32,
) -> f32 {
    if char_count == 0 {
        return 0.0;
    }
    let prefix = text.chars().take(char_count).collect::<String>();
    ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(prefix, font_id, text_color)
            .rect
            .width()
    })
}

fn cursor_rect_for_galley(
    ui: &egui::Ui,
    galley: &egui::Galley,
    options: TextEditOptions<'_>,
    tables: Option<&PartedLayout>,
    cursor: CharCursor,
) -> egui::Rect {
    // At a table cell's end the caret sits against the last content glyph,
    // not at the closing pipe across the gap.
    if let Some((row, x)) = tables.and_then(|tables| caret_x(tables, galley, cursor.index))
        && let Some(placed) = galley.rows.get(row)
    {
        return egui::Rect::from_min_max(
            egui::pos2(x, placed.min_y()),
            egui::pos2(x, placed.max_y()),
        )
        .expand(1.5);
    }
    let row_height = editor_row_height(ui, options.editor_font_id)
        .max(options.editor_font_id.size)
        .max(1.0);
    let rect = if galley.rows.is_empty() {
        egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1.0, row_height))
    } else {
        super::hidden_rows::caret_rect(galley, cursor.to_egui_ccursor())
    };

    if !rect.is_finite() || rect.height() >= row_height * 0.5 {
        return rect.expand(1.5);
    }

    egui::Rect::from_min_size(
        egui::pos2(rect.center().x, rect.min.y),
        egui::vec2(1.0, row_height),
    )
    .expand(1.5)
}

fn paint_contiguous_selection_background(
    context: SlicePaintContext<'_>,
    active_selection: Option<&Range<usize>>,
) {
    let Some(selection) = active_selection.filter(|range| range.start < range.end) else {
        return;
    };
    let local = context.local_display_range(selection);
    if local.is_empty() {
        return;
    }

    let fill = context.highlight_fill();
    let painter = context.overlay_painter();
    let tall = context.tables.filter(|tables| tables.has_tall_lines());
    if let Some(tables) = tall {
        paint_tall_selection(context, tables, &local, &painter, fill);
    }
    let mut row_start = 0usize;
    for (index, row) in context.galley.rows.iter().enumerate() {
        let row_end = row_start.saturating_add(row.char_count_including_newline().into());
        if tall.is_some_and(|tables| tables.tall_line_of_row(index).is_some()) {
            row_start = row_end;
            continue;
        }
        if let Some(rect) = selection_row_rect(context, row, row_start..row_end, &local) {
            painter.rect_filled(rect, egui::CornerRadius::ZERO, fill);
        }
        row_start = row_end;
    }
}

/// The selection's background in the table lines of several rows.
fn paint_tall_selection(
    context: SlicePaintContext<'_>,
    tables: &PartedLayout,
    selection: &Range<usize>,
    painter: &egui::Painter,
    fill: egui::Color32,
) {
    let offset = galley_screen_offset(context.galley, context.galley_pos).to_vec2();
    let right = context.rect.right() - offset.x;
    let mut rects = Vec::new();
    for line in &tables.tall_lines {
        line_rects(tables, context.galley, line, selection, right, &mut rects);
    }
    for rect in rects {
        painter.rect_filled(rect.translate(offset), egui::CornerRadius::ZERO, fill);
    }
}

/// Screen rect of the part of `selection` (galley chars) on one galley row.
/// Selections continuing past the row's end extend to the editor's right edge.
fn selection_row_rect(
    context: SlicePaintContext<'_>,
    row: &egui::epaint::text::PlacedRow,
    row_chars: Range<usize>,
    selection: &Range<usize>,
) -> Option<egui::Rect> {
    if selection.start >= row_chars.end || selection.end <= row_chars.start {
        return None;
    }
    let row_text_chars = usize::from(row.char_count_excluding_newline());
    let column_x = |index: usize| {
        let column = index.saturating_sub(row_chars.start).min(row_text_chars);
        row_screen_x(
            context.galley,
            context.galley_pos,
            row.pos.x,
            row.x_offset(egui::text::CharIndex(column)),
        )
    };
    let reaches_line_end =
        row.ends_with_newline && selection.end > row_chars.start + row_text_chars;
    let covers_whole_row = selection.start <= row_chars.start && selection.end >= row_chars.end;
    let ends_on_row = selection.end <= row_chars.start + row_text_chars;
    let left = column_x(selection.start);
    let right = if reaches_line_end || covers_whole_row {
        context.rect.right()
    } else if ends_on_row && let Some(x) = context.cell_end_x(selection.end) {
        // An in-cell selection ends at the last content glyph.
        row_screen_x(context.galley, context.galley_pos, 0.0, x)
    } else {
        column_x(selection.end)
    };
    let rect = egui::Rect::from_min_max(
        egui::pos2(left.min(right), context.galley_pos.y + row.min_y()),
        egui::pos2(left.max(right), context.galley_pos.y + row.max_y()),
    )
    .intersect(context.rect.expand(1.0));
    (rect.width() > 0.0 && rect.height() > 0.0).then_some(rect)
}

fn row_screen_x(galley: &egui::Galley, galley_pos: egui::Pos2, row_x: f32, column_x: f32) -> f32 {
    galley_pos.x + column_x + row_x - galley.rect.left()
}

fn paint_replacement_previews(
    context: SlicePaintContext<'_>,
    preview: Option<&SearchReplacementPreview>,
) {
    let Some(preview) = preview else {
        return;
    };
    let slice_range = context.char_offset_base..context.slice_end();
    for entry in visible_preview_entries(preview, &slice_range) {
        if !slice_range.contains(&entry.range.start) {
            continue;
        }
        paint_replacement_preview(context, &entry.range, &entry.replacement);
    }
}

fn visible_preview_entries<'a>(
    preview: &'a SearchReplacementPreview,
    slice_range: &Range<usize>,
) -> impl Iterator<Item = &'a crate::app::domain::SearchReplacementPreviewEntry> {
    let start_index = preview
        .entries()
        .partition_point(|entry| entry.range.end <= slice_range.start);
    let end_index = preview
        .entries()
        .partition_point(|entry| entry.range.start < slice_range.end);
    preview.entries()[start_index..end_index].iter()
}

fn paint_replacement_preview(
    context: SlicePaintContext<'_>,
    range: &Range<usize>,
    replacement: &str,
) {
    let local = context.local_display_range(range);
    if local.start > local.end {
        return;
    }

    let start_pos = context.cursor_pos(local.start);
    let end_pos = context.cursor_pos(local.end);
    let row_height = editor_row_height(context.ui, context.options.editor_font_id);
    let replacement_label = preview_label(replacement);
    let label_width = context.ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(
                replacement_label.clone(),
                context.options.editor_font_id.clone(),
                context.options.highlight_style.text_color(),
            )
            .rect
            .width()
    });
    let preview_rect = replacement_preview_rect(
        galley_screen_offset(context.galley, context.galley_pos),
        start_pos,
        end_pos,
        row_height,
        label_width,
        context.rect.expand(1.0),
    );
    if preview_rect.width() <= 0.0 || preview_rect.height() <= 0.0 {
        return;
    }

    let painter = context.overlay_painter();
    let fill = context.highlight_fill();
    let stroke = egui::Stroke::new(
        1.0,
        context
            .options
            .highlight_style
            .text_color()
            .gamma_multiply(0.75),
    );
    painter.rect(
        preview_rect,
        egui::CornerRadius::same(3),
        fill,
        stroke,
        egui::StrokeKind::Inside,
    );
    if !replacement_label.is_empty() {
        painter.text(
            preview_rect.left_center() + egui::vec2(4.0, 0.0),
            egui::Align2::LEFT_CENTER,
            replacement_label,
            context.options.editor_font_id.clone(),
            context.options.highlight_style.text_color(),
        );
    }
}

fn replacement_preview_rect(
    galley_pos: egui::Pos2,
    start_pos: egui::Rect,
    end_pos: egui::Rect,
    row_height: f32,
    label_width: f32,
    clip_rect: egui::Rect,
) -> egui::Rect {
    let top = start_pos.min.y.min(end_pos.min.y);
    let left = start_pos.min.x.min(end_pos.min.x);
    let match_right = start_pos.min.x.max(end_pos.min.x);
    let label_right = left + label_width.max(8.0) + 8.0;
    egui::Rect::from_min_max(
        galley_pos + egui::vec2(left, top),
        galley_pos + egui::vec2(match_right.max(label_right), top + row_height.max(1.0)),
    )
    .intersect(clip_rect)
}

fn preview_label(replacement: &str) -> String {
    let flattened = replacement.replace(['\r', '\n'], " ");
    let mut label = flattened
        .chars()
        .take(PREVIEW_MAX_CHARS)
        .collect::<String>();
    if flattened.chars().count() > PREVIEW_MAX_CHARS {
        label.push_str("...");
    }
    label
}

pub(super) fn local_cursor(
    cursor: CharCursor,
    char_offset_base: usize,
    display_map: Option<&DisplayTextMap>,
) -> CharCursor {
    let doc_local = cursor.index.saturating_sub(char_offset_base);
    CharCursor {
        index: display_map.map_or(doc_local, |map| map.doc_to_display_cursor(doc_local)),
        prefer_next_row: cursor.prefer_next_row,
    }
}

fn local_cursor_for_slice(
    cursor: CharCursor,
    char_offset_base: usize,
    slice_chars: usize,
    display_map: Option<&DisplayTextMap>,
) -> CharCursor {
    let doc_local = cursor
        .index
        .saturating_sub(char_offset_base)
        .min(slice_chars);
    CharCursor {
        index: display_map.map_or(doc_local, |map| {
            map.doc_to_display_cursor(doc_local).min(map.display_len())
        }),
        prefer_next_row: cursor.prefer_next_row,
    }
}

pub(super) fn paint_galley(
    ui: &egui::Ui,
    galley: &Arc<egui::Galley>,
    galley_pos: egui::Pos2,
    text_color: egui::Color32,
) {
    let offset = galley_screen_offset(galley, galley_pos);
    ui.painter().galley(offset, galley.clone(), text_color);
}

pub(super) fn galley_screen_offset(galley: &egui::Galley, galley_pos: egui::Pos2) -> egui::Pos2 {
    galley_pos - egui::vec2(galley.rect.left(), 0.0)
}

fn paint_cursor_effects(context: CursorPaintContext<'_>) -> CursorPaintOutcome {
    if context.focused {
        let now = context.ui.input(|input| input.time);
        let animation = context.animation.update(
            context.logical_cursor,
            context.cursor_rect_screen,
            now,
            context.animate_transition,
            context.force_snap,
        );
        paint_cursor(context.ui, context.editor_rect, animation.rect);
        if animation.active {
            context.ui.ctx().request_repaint();
        }
    } else {
        context.animation.reset();
    }
    let reveal_intent = context.reveal_mode.map(|mode| {
        let align_y = match mode {
            CursorRevealMode::KeepVisible => {
                Some(ScrollAlign::NearestWithMargin(CURSOR_REVEAL_MARGIN_PX))
            }
            CursorRevealMode::KeepHorizontalVisible => None,
            CursorRevealMode::Center => Some(ScrollAlign::Center),
        };
        let reveal_rect = egui::Rect::from_min_max(
            egui::pos2(
                context.cursor_rect_content.left(),
                context.cursor_rect_content.center().y,
            ),
            egui::pos2(
                context.cursor_rect_content.right(),
                context.cursor_rect_content.center().y,
            ),
        );
        ScrollIntent::Reveal {
            rect: reveal_rect,
            align_y,
            align_x: Some(if context.word_wrap {
                ScrollAlign::NearestOrStart(0.0)
            } else {
                ScrollAlign::NearestWithMargin(0.0)
            }),
        }
    });
    CursorPaintOutcome {
        reveal_attempted: context.reveal_mode.is_some(),
        reveal_intent,
        ime_geometry: context
            .focused
            .then_some((context.editor_rect, context.cursor_rect_screen)),
    }
}

/// The caret's reveal target in scroll-content coordinates, from its screen
/// rect. The editor `rect` spans the whole document, so its top is the
/// content's top (the slice galley sits `start_line` rows down inside it,
/// so galley-local coordinates are not content coordinates). Horizontally
/// the editor starts `content_x_offset` into the content, after the gutter.
/// The target runs from the caret's x inside the editor to its right edge
/// in content coordinates: scrolling right stops with the caret inside the
/// pane, and scrolling left leaves the gutter's width of room before the
/// caret, so at a line's start the line numbers are in view.
fn reveal_target(cursor_rect: egui::Rect, rect: egui::Rect, content_x_offset: f32) -> egui::Rect {
    let mut target = cursor_rect.translate(-rect.min.to_vec2());
    target.max.x += content_x_offset.max(0.0);
    target
}

fn paint_cursor(ui: &egui::Ui, rect: egui::Rect, cursor_rect: egui::Rect) {
    let painter = ui.painter_at(rect.expand(1.0));
    let stroke = ui.visuals().text_cursor.stroke;
    painter.line_segment(
        [cursor_rect.center_top(), cursor_rect.center_bottom()],
        (stroke.width, stroke.color),
    );
}

pub(super) fn publish_ime_output(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    cursor_rect: egui::Rect,
    view: &mut EditorViewState,
) {
    let to_global = ui
        .ctx()
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or_default();
    let visible_rect = rect.intersect(ui.clip_rect());
    if !visible_rect.is_finite() || visible_rect.width() <= 0.0 || visible_rect.height() <= 0.0 {
        return;
    }
    let rect = to_global * visible_rect;
    let cursor_rect = to_global * cursor_rect;
    if !view.mark_ime_output(rect, cursor_rect) {
        return;
    }

    ui.output_mut(|output| {
        output.ime = Some(egui::output::IMEOutput {
            purpose: egui::IMEPurpose::Normal,
            rect,
            cursor_rect,
            should_interrupt_composition: false,
        });
    });
}

pub(super) fn consume_cursor_reveal(view: &mut EditorViewState, reveal_attempted: bool) {
    if view.cursor_reveal_mode().is_none() || reveal_attempted {
        view.clear_cursor_reveal();
    }
}

#[cfg(test)]
mod tests {
    use super::replacement_preview_rect;
    use eframe::egui;
    use std::assert_matches;

    #[test]
    fn unfocused_reveal_scrolls_without_painting_a_caret_or_publishing_ime() {
        for focused in [false, true] {
            let ctx = egui::Context::default();
            let mut animation = super::CaretAnimationState::default();
            let mut outcome = None;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                outcome = Some(super::paint_cursor_effects(super::CursorPaintContext {
                    ui,
                    focused,
                    editor_rect: egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 800.0),
                    ),
                    cursor_rect_screen: egui::Rect::from_min_size(
                        egui::pos2(20.0, 600.0),
                        egui::vec2(1.0, 16.0),
                    ),
                    cursor_rect_content: egui::Rect::from_min_size(
                        egui::pos2(20.0, 600.0),
                        egui::vec2(1.0, 16.0),
                    ),
                    logical_cursor: super::CharCursor::new(100),
                    reveal_mode: Some(super::CursorRevealMode::Center),
                    word_wrap: false,
                    animate_transition: false,
                    force_snap: true,
                    animation: &mut animation,
                }));
            });
            let outcome = outcome.unwrap();
            assert!(outcome.reveal_attempted);
            assert_matches!(
                outcome.reveal_intent,
                Some(super::ScrollIntent::Reveal {
                    align_y: Some(super::ScrollAlign::Center),
                    ..
                })
            );
            assert_eq!(outcome.ime_geometry.is_some(), focused);
            assert_eq!(
                output
                    .shapes
                    .iter()
                    .any(|s| matches!(s.shape, egui::Shape::LineSegment { .. })),
                focused
            );
            output.textures_delta.clear();
        }
    }

    #[test]
    fn replacement_preview_rect_covers_the_match_and_fits_the_label() {
        let caret_at = |x| egui::Rect::from_min_size(egui::pos2(x, 7.0), egui::vec2(1.0, 16.0));
        let clip = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 200.0));
        // (case, galley position, match end x, label width, expected min, expected max)
        for (case, galley_pos, end_x, label_width, min, max) in [
            (
                "a shorter label still covers the original match",
                egui::pos2(10.0, 20.0),
                40.0,
                8.0,
                egui::pos2(15.0, 27.0),
                egui::pos2(50.0, 43.0),
            ),
            (
                "a longer label widens the rect",
                egui::pos2(0.0, 0.0),
                15.0,
                40.0,
                egui::pos2(5.0, 7.0),
                egui::pos2(53.0, 23.0),
            ),
        ] {
            let rect = replacement_preview_rect(
                galley_pos,
                caret_at(5.0),
                caret_at(end_x),
                16.0,
                label_width,
                clip,
            );

            assert_eq!(rect.min, min, "{case}");
            assert_eq!(rect.max, max, "{case}");
        }
    }
}
