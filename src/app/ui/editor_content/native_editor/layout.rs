use super::{StillRows, StillView, TextEditOptions, highlighting};
use crate::app::domain::buffer::{PieceTreeText, TextPin};
use crate::app::domain::{
    BufferState, EditorViewState, LayoutCacheKey, ParagraphGalleys, PartedLayout,
    SearchHighlightState, SearchReplacementPreview, ViewId,
};
use crate::app::services::settings_store::TabDisplayMode;
use crate::app::ui::editor_content::extent;
use crate::app::ui::widget_ids::{self, WidgetRole};
use eframe::egui;
use std::io;
use std::sync::Arc;

mod build;
mod display_text;
mod markdown;
mod table;
use build::{
    SliceGalley, SliceLayout, build_slice_layout, cached_layout, insert_layout, keep_layout,
    note_fonts, should_warm_nearby_slices,
};
pub(super) use display_text::DisplayTextMap;
use display_text::{
    compose_display_maps, display_search_highlights, display_selection_highlight,
    display_text_slice, preview_text_slice,
};
#[cfg(test)]
pub(super) use table::{
    COLD_CELLS_PER_FRAME, FORCED_ALLOWANCE, cold_cells_in_frame, estimated_cells_in_frame,
};
pub(super) use table::{
    CellHit, caret_x, cell_rect, hit_test, line_pieces, paint_grid, table_left,
};

/// Forgets the cached widths grid columns are measured with (first-display
/// measurement).
pub(super) fn forget_table_widths() {
    table::forget_widths();
}

pub(super) struct EditorGalleyContext {
    _pin: TextPin,
    pub(super) galley: Arc<egui::Galley>,
    pub(super) char_offset_base: usize,
    pub(super) logical_line_base: usize,
    pub(super) display_column_base: usize,
    pub(super) virtual_width: Option<f32>,
    pub(super) slice_chars: usize,
    pub(super) display_map: Option<DisplayTextMap>,
    pub(super) tab_offsets: Vec<usize>,
    /// The parts and table geometry of a galley joined from parts; `None`
    /// for a plain layout (always, with Markdown off).
    pub(super) tables: Option<Arc<PartedLayout>>,
    /// How many rows higher than its first line the galley is drawn (see
    /// [`super::StillView`]).
    raised: i64,
    rows: StillRows,
    /// How far below its first line's place the galley is drawn, for the
    /// hidden and wrapped rows of grids above the view (see
    /// `PartedLayout::rows_offset`): the first line in view stays where its
    /// line puts it.
    pub(super) top_offset: f32,
    /// Content y of the view's top when the slice was laid out.
    view_top: f32,
    /// The document lines of the slice when it was laid out with Markdown
    /// styles (Markdown on, not a long-line window).
    pub(super) markdown_lines: Option<std::ops::Range<usize>>,
    /// Whether the slice holds every line of the viewport it was laid out
    /// for. It does not when the caret jumped far away: the slice is then cut
    /// around the caret, and the viewport is still where it was.
    pub(super) covers_viewport: bool,
    /// Document lines of the viewport.
    pub(super) visible: std::ops::Range<usize>,
}

struct ViewportTextSlice<'a> {
    pin: TextPin,
    text: PieceTreeText<'a>,
    char_range: std::ops::Range<usize>,
    start_line: usize,
    /// Where its rows are drawn (see [`super::StillView`]).
    rows: StillRows,
    /// One past the last line of the slice.
    end_line: usize,
    display_column_base: usize,
    virtual_width: Option<f32>,
    /// Document lines of the viewport the slice was cut for.
    visible: std::ops::Range<usize>,
    covers_viewport: bool,
}

pub(super) fn build_editor_galley(
    ui: &mut egui::Ui,
    buffer: &BufferState,
    view: &mut EditorViewState,
    options: TextEditOptions<'_>,
    viewport: Option<egui::Rect>,
) -> io::Result<EditorGalleyContext> {
    let effective_viewport = viewport.unwrap_or_else(|| bounded_editor_viewport(ui));
    let row_height = editor_row_height(ui, options.editor_font_id);
    let slice = shown_text_slice(buffer, view, effective_viewport, row_height, options)?;
    let tab_offsets =
        if options.tab_display == TabDisplayMode::Character && !buffer.show_control_chars {
            slice
                .text
                .chars()
                .enumerate()
                .filter_map(|(offset, ch)| (ch == '\t').then_some(offset))
                .collect()
        } else {
            Vec::new()
        };
    let preview_slice = preview_text_slice(
        &slice.text,
        slice.char_range.clone(),
        view.search_replacement_preview.as_ref(),
    );
    let display_slice = display_text_slice(&preview_slice.text, buffer.show_control_chars);
    let display_map = compose_display_maps(preview_slice.map.as_ref(), display_slice.map.as_ref());
    let search_highlights = local_search_highlights(
        &view.search_highlights,
        slice.char_range.start,
        slice.char_range.end,
    );
    let selection_highlight = buffer
        .active_selection
        .clone()
        .and_then(|range| local_range(Some(range), slice.char_range.start, slice.char_range.end));
    let display_search_highlights =
        display_search_highlights(&search_highlights, display_map.as_ref());
    let wrap_width = editor_wrap_width(ui, options.word_wrap, Some(effective_viewport));
    let pane = text_pane(ui, effective_viewport);
    let layout = SliceDescriptor {
        slice: &slice,
        text: &display_slice.text,
        display_map: display_map.as_ref(),
        search: &display_search_highlights,
        selection: display_selection_highlight(selection_highlight, display_map.as_ref()),
        preview_signature: replacement_preview_signature(view.search_replacement_preview.as_ref()),
        show_control_chars: buffer.show_control_chars,
        wrap_width,
        pane_width: pane.width,
        markdown: slice.markdown_key(options, pane),
    };
    let cache_key = layout.cache_key(ui, buffer, options);
    let markdown_styled = layout.markdown.is_some();
    view.layout_cache
        .retain_revision(buffer.document_revision());
    note_fonts(ui, view);
    let cache_was_warm = !view.layout_cache.is_empty();
    let (galley, tables) = if let Some(cached) = cached_layout(ui, view, &cache_key) {
        cached
    } else {
        crate::app::capacity_metrics::record_layout_cache_miss();
        let built = layout.build_for_view(ui, buffer, options, view);
        if keep_layout(ui, view, cache_key, &built, display_slice.text.len())
            && should_warm_nearby_slices(options, cache_was_warm, buffer)
        {
            warm_nearby_layout_slices(
                ui,
                buffer,
                view,
                options,
                effective_viewport,
                (wrap_width, pane),
                &slice,
            );
        }
        built
    };
    Ok(slice
        .into_context(galley, tables, display_map, tab_offsets, markdown_styled)
        .with_text_in_place()
        .with_top_offset(effective_viewport.min.y.max(0.0), row_height))
}

/// The slice `view` shows. While some of its text is not there yet, the view
/// keeps what is.
fn shown_text_slice<'b>(
    buffer: &'b BufferState,
    view: &mut EditorViewState,
    viewport: egui::Rect,
    row_height: f32,
    options: TextEditOptions<'_>,
) -> io::Result<ViewportTextSlice<'b>> {
    // What was there for the last frame stays until this one has it, too.
    let _awaited = view.layout_cache.take_awaited_text();
    let mut held = TextPin::default();
    let slice = cursor_line_for_viewport_slice(buffer, view, &mut held).and_then(|cursor_line| {
        viewport_text_slice(
            buffer,
            viewport,
            row_height,
            cursor_line,
            cursor_offset_for_viewport_slice(view),
            options,
            &mut held,
        )
    });
    if slice.as_ref().is_err_and(is_awaited) {
        view.layout_cache.await_text(held);
    }
    slice
}

/// The disk has not delivered the text yet. It asks for a frame when it does.
fn text_awaited() -> io::Error {
    io::ErrorKind::WouldBlock.into()
}

/// Whether `error` only says that the text is not there yet.
pub(super) fn is_awaited(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::WouldBlock
}

/// `Err` until the text that `ready` looks for is there.
pub(super) fn ready_or_awaited(ready: bool) -> io::Result<()> {
    if ready { Ok(()) } else { Err(text_awaited()) }
}

impl ViewportTextSlice<'_> {
    fn into_context(
        self,
        galley: Arc<egui::Galley>,
        tables: Option<Arc<PartedLayout>>,
        display_map: Option<DisplayTextMap>,
        tab_offsets: Vec<usize>,
        markdown_styled: bool,
    ) -> EditorGalleyContext {
        let slice_chars = self.char_range.end.saturating_sub(self.char_range.start);
        EditorGalleyContext {
            _pin: self.pin,
            galley,
            char_offset_base: self.char_range.start,
            logical_line_base: self.start_line,
            display_column_base: self.display_column_base,
            virtual_width: self.virtual_width,
            slice_chars,
            display_map,
            tab_offsets,
            tables,
            raised: 0,
            rows: self.rows,
            top_offset: 0.0,
            view_top: 0.0,
            markdown_lines: markdown_styled.then_some(self.start_line..self.end_line),
            covers_viewport: self.covers_viewport,
            visible: self.visible,
        }
    }
}

/// A slice as laid out: what keys its cached layout and what a miss builds
/// it from. Warming has no preview, selection or display projection.
struct SliceDescriptor<'a> {
    slice: &'a ViewportTextSlice<'a>,
    /// The display text (the slice, possibly projected).
    text: &'a str,
    display_map: Option<&'a DisplayTextMap>,
    search: &'a SearchHighlightState,
    selection: Option<std::ops::Range<usize>>,
    preview_signature: u64,
    show_control_chars: bool,
    wrap_width: f32,
    pane_width: f32,
    markdown: Option<markdown::SliceKey>,
}

impl SliceDescriptor<'_> {
    fn cache_key(
        &self,
        ui: &egui::Ui,
        buffer: &BufferState,
        options: TextEditOptions<'_>,
    ) -> LayoutCacheKey {
        LayoutCacheKey {
            revision: buffer.document_revision(),
            char_range: self.slice.char_range.clone(),
            font_family: options.editor_font_id.family.clone(),
            font_size_bits: options.editor_font_id.size.to_bits(),
            wrap_width_bits: self.wrap_width.to_bits(),
            word_wrap: options.word_wrap,
            show_control_chars: self.show_control_chars,
            right_to_left_reading_order: options.right_to_left_reading_order,
            text_color: options.text_color,
            dark_mode: ui.visuals().dark_mode,
            selection_highlight: self.selection.clone(),
            search_highlights: self.search.clone(),
            replacement_preview_signature: self.preview_signature,
            markdown: self.markdown,
        }
    }

    /// The layout a cache miss builds for `view`, reusing the paragraphs of
    /// its last layout.
    fn build_for_view(
        &self,
        ui: &egui::Ui,
        buffer: &BufferState,
        options: TextEditOptions<'_>,
        view: &mut EditorViewState,
    ) -> SliceGalley {
        // The view lends its paragraphs to a layout that reads the view.
        let mut paragraphs = std::mem::take(view.layout_cache.paragraphs());
        let built = self.build(ui, buffer, options, Some(&*view), &mut paragraphs);
        *view.layout_cache.paragraphs() = paragraphs;
        built
    }

    /// The layout a cache miss builds, Markdown classified only here.
    fn build(
        &self,
        ui: &egui::Ui,
        buffer: &BufferState,
        options: TextEditOptions<'_>,
        view: Option<&EditorViewState>,
        paragraphs: &mut ParagraphGalleys,
    ) -> SliceGalley {
        let tables_eligible = !self.show_control_chars && self.display_map.is_none();
        let tables = build::slice_grid_tables(buffer, options, self.slice, tables_eligible);
        let markdown =
            self.slice
                .markdown_spans(options, self.markdown.as_ref(), self.display_map, &tables);
        build_slice_layout(
            ui,
            buffer,
            options,
            SliceLayout {
                slice: self.slice,
                text: self.text,
                highlights: highlighting::GalleyHighlights {
                    search: self.search,
                    selection: self.selection.clone(),
                    markdown: &markdown,
                },
                wrap_width: self.wrap_width,
                pane_width: self.pane_width,
                tables: &tables,
                view,
            },
            paragraphs,
        )
    }
}

fn replacement_preview_signature(preview: Option<&SearchReplacementPreview>) -> u64 {
    preview.map_or(0, SearchReplacementPreview::signature)
}

fn viewport_text_slice<'b>(
    buffer: &'b BufferState,
    viewport: egui::Rect,
    row_height: f32,
    cursor_line: Option<usize>,
    cursor_offset: Option<usize>,
    options: TextEditOptions<'_>,
    held: &mut TextPin,
) -> io::Result<ViewportTextSlice<'b>> {
    let line_count = buffer.line_count().max(1);
    let markdown = options.markdown.is_some();
    let mut window = LineWindow::of_viewport(viewport, row_height, line_count, markdown);
    let rows = window.stay(options.still, viewport.min.y, row_height);
    let SliceLines {
        first: start_line,
        last: end_line,
        covers_viewport,
    } = window.slice_lines(cursor_line, line_count);
    let rows = if start_line == window.first_line() {
        rows
    } else {
        StillRows::Raised(0)
    };
    let tree = buffer.document().piece_tree();
    ready_or_awaited(tree.lines_ready(start_line..end_line, held))?;
    let mut pin = tree.pin_lines(start_line..end_line)?;
    let start_char = tree.line_info(start_line).start_char;
    let end_info = tree.line_info(end_line);
    let end_char = (end_info.start_char + end_info.char_len).min(tree.len_chars());
    let mut char_range = start_char..end_char;
    let mut display_column_base = 0usize;
    let mut virtual_width = None;
    if let Some(window) = long_line_viewport_window(LongLineViewportRequest {
        start_line,
        end_line,
        line_start_char: start_char,
        line_end_char: end_char,
        viewport,
        row_height,
        cursor_offset,
        word_wrap: options.word_wrap,
    }) {
        display_column_base = window.display_column_base;
        virtual_width = Some(window.virtual_width);
        char_range = window.char_range;
    }
    ready_or_awaited(tree.range_ready(char_range.clone(), held))?;
    pin.extend(tree.pin_range(char_range.clone())?);
    let text = tree
        .borrow_range(char_range.clone())
        .unwrap_or_else(|| PieceTreeText::owned(tree.extract_range(char_range.clone())));
    Ok(ViewportTextSlice {
        pin,
        text,
        char_range,
        start_line,
        rows,
        end_line: end_line + 1,
        display_column_base,
        virtual_width,
        visible: window.top..window.top + window.visible,
        covers_viewport,
    })
}

/// The lines a viewport shows, and how many beside them a slice holds.
pub(crate) struct LineWindow {
    top: usize,
    pub(crate) visible: usize,
    pub(crate) above: usize,
    below: usize,
}

/// The first and last line of a slice.
struct SliceLines {
    first: usize,
    last: usize,
    /// Whether they include every line of the viewport.
    covers_viewport: bool,
}

impl LineWindow {
    /// The top is a line of the last viewport at most. Wrapped rows let a
    /// view scroll farther than the lines alone reach; from there on every
    /// slice starts at the same line, so the end of the text stays put
    /// while the view scrolls to it.
    pub(crate) fn of_viewport(
        viewport: egui::Rect,
        row_height: f32,
        line_count: usize,
        markdown: bool,
    ) -> Self {
        let top = if row_height > 0.0 {
            (viewport.min.y.max(0.0) / row_height).floor() as usize
        } else {
            0
        };
        let visible =
            super::interactions::viewport_line_capacity(viewport, row_height).unwrap_or(1);
        let overscan = visible.clamp(4, 24);
        Self {
            top: top.min(line_count.saturating_sub(visible)),
            visible,
            above: overscan,
            // A grid's hidden row takes no room (at most one line in three):
            // with Markdown on, enough lines below the view to fill it even
            // then.
            below: if markdown {
                overscan.max(visible / 2 + 1)
            } else {
                overscan
            },
        }
    }

    /// Makes this the lines of a view that stays where its text is, if it is
    /// `still` and at content y `y`. Returns where their rows are drawn.
    fn stay(&mut self, still: Option<StillView>, y: f32, row_height: f32) -> StillRows {
        let natural = StillRows::Raised(0);
        let Some((still, first)) = still.and_then(|still| Some((still, still.first_line?))) else {
            return natural;
        };
        if let StillRows::Under { line, below, .. } = still.rows {
            let scrolled = ((y - still.y) / row_height).abs().ceil() as usize;
            if scrolled > self.visible {
                return natural;
            }
            self.top = line;
            self.above = line.saturating_sub(first);
            self.below = below + scrolled;
            return still.rows;
        }
        // Scrolled on, but not past a line, the rows go with the pointer. The
        // first row of the text is at the very top.
        if first == self.first_line() && y > 0.0 {
            still.rows
        } else {
            natural
        }
    }

    /// The first line of a slice with no caret to reveal.
    pub(crate) fn first_line(&self) -> usize {
        self.top.saturating_sub(self.above)
    }

    /// The lines of the viewport, and those up to a caret to reveal less than
    /// about a view above it (an arrow key, Page Up). For a caret farther
    /// away, up or down, only the lines around it: the viewport is about to
    /// move there, and what lies between has no bound. For one in the last
    /// viewport those are the lines of every view there, or the rows would
    /// be elsewhere once the view has moved.
    fn slice_lines(&self, cursor_line: Option<usize>, line_count: usize) -> SliceLines {
        let last_line = line_count.saturating_sub(1);
        let view = SliceLines {
            first: self.first_line().min(last_line),
            last: (self.top + self.visible + self.below).min(last_line),
            covers_viewport: true,
        };
        let Some(cursor_line) = cursor_line.filter(|line| *line <= last_line) else {
            return view;
        };
        let above_cursor = cursor_line
            .min(line_count.saturating_sub(self.visible))
            .saturating_sub(self.above);
        if (view.first..=view.last).contains(&cursor_line) {
            view
        } else if cursor_line < view.first && cursor_line + self.visible + self.below >= self.top {
            SliceLines {
                first: above_cursor,
                ..view
            }
        } else {
            SliceLines {
                first: above_cursor,
                last: (cursor_line + self.above).min(last_line),
                covers_viewport: false,
            }
        }
    }
}

struct LongLineWindow {
    char_range: std::ops::Range<usize>,
    display_column_base: usize,
    virtual_width: f32,
}

struct LongLineViewportRequest {
    start_line: usize,
    end_line: usize,
    line_start_char: usize,
    line_end_char: usize,
    viewport: egui::Rect,
    row_height: f32,
    cursor_offset: Option<usize>,
    word_wrap: bool,
}

fn long_line_viewport_window(request: LongLineViewportRequest) -> Option<LongLineWindow> {
    let LongLineViewportRequest {
        start_line,
        end_line,
        line_start_char,
        line_end_char,
        viewport,
        row_height,
        cursor_offset,
        word_wrap,
    } = request;

    if word_wrap || start_line != end_line || row_height <= 0.0 {
        return None;
    }
    let line_chars = line_end_char.saturating_sub(line_start_char);
    let column_width = editor_column_width(row_height);
    let visible_columns = (viewport.width().max(column_width) / column_width)
        .ceil()
        .max(1.0) as usize;
    let overscan_columns = visible_columns.clamp(32, 256);
    let window_columns = visible_columns.saturating_add(overscan_columns * 2);
    if line_chars <= window_columns {
        return None;
    }

    let mut start_column = (viewport.min.x.max(0.0) / column_width).floor() as usize;
    start_column = start_column.saturating_sub(overscan_columns);
    if let Some(cursor_offset) =
        cursor_offset.filter(|offset| (*offset >= line_start_char) && (*offset <= line_end_char))
    {
        let cursor_column = cursor_offset.saturating_sub(line_start_char);
        if cursor_column < start_column {
            start_column = cursor_column.saturating_sub(overscan_columns);
        } else if cursor_column > start_column.saturating_add(window_columns) {
            start_column = cursor_column
                .saturating_sub(visible_columns)
                .saturating_sub(overscan_columns);
        }
    }
    start_column = start_column.min(line_chars.saturating_sub(window_columns));
    let end_column = start_column.saturating_add(window_columns).min(line_chars);

    Some(LongLineWindow {
        char_range: (line_start_char + start_column)..(line_start_char + end_column),
        display_column_base: start_column,
        virtual_width: (line_chars as f32 * column_width).ceil().max(1.0),
    })
}

/// The line of a caret to reveal. `Err` while its text is not there yet.
fn cursor_line_for_viewport_slice(
    buffer: &BufferState,
    view: &EditorViewState,
    held: &mut TextPin,
) -> io::Result<Option<usize>> {
    let caret = view
        .cursor_range
        .filter(|_| view.cursor_reveal_mode().is_some())
        .map(|cursor| cursor.primary.index)
        .filter(|caret| *caret <= buffer.current_file_length().chars);
    let Some(caret) = caret else {
        return Ok(None);
    };
    let tree = buffer.document().piece_tree();
    ready_or_awaited(tree.range_ready(caret..caret, held))?;
    Ok(tree.try_line_index_at_offset(caret).ok())
}

fn cursor_offset_for_viewport_slice(view: &EditorViewState) -> Option<usize> {
    view.cursor_reveal_mode()
        .and_then(|_| view.cursor_range.map(|cursor| cursor.primary.index))
}

fn warm_nearby_layout_slices(
    ui: &mut egui::Ui,
    buffer: &BufferState,
    view: &mut EditorViewState,
    options: TextEditOptions<'_>,
    viewport: egui::Rect,
    widths: (f32, markdown::TextPane),
    shown: &ViewportTextSlice<'_>,
) {
    let tree = buffer.document().piece_tree();
    if tree.store().is_some() {
        let range = &shown.char_range;
        let length = range.len().clamp(4096, 256 * 1024);
        tree.prefetch_range(
            range.start.saturating_sub(length)
                ..range.end.saturating_add(length).min(tree.len_chars()),
        );
        return;
    }
    if !shown.covers_viewport {
        // The view is about to leave this viewport.
        return;
    }
    let row_height = editor_row_height(ui, options.editor_font_id);
    let visible_lines =
        super::interactions::viewport_line_capacity(viewport, row_height).unwrap_or(1) as f32;
    if visible_lines < 1.0 || row_height <= 0.0 {
        return;
    }
    let shift = visible_lines * row_height;
    let at = |top: f32| egui::Rect::from_min_size(egui::pos2(viewport.min.x, top), viewport.size());
    for adjacent in [
        at((viewport.min.y - shift).max(0.0)),
        at(viewport.min.y + shift),
    ] {
        if crate::app::memory_budget::over_budget(crate::app::memory_budget::BudgetCategory::Layout)
        {
            break;
        }
        let held = &mut TextPin::default();
        let Ok(slice) =
            viewport_text_slice(buffer, adjacent, row_height, None, None, options, held)
        else {
            break;
        };
        warm_slice(ui, buffer, view, options, &slice, widths);
    }
}

/// Lays `slice` out as the main path would, parts and all, and caches it,
/// unless it is cached already or not worth laying out ahead.
fn warm_slice(
    ui: &egui::Ui,
    buffer: &BufferState,
    view: &mut EditorViewState,
    options: TextEditOptions<'_>,
    slice: &ViewportTextSlice<'_>,
    (wrap_width, pane): (f32, markdown::TextPane),
) {
    let search_highlights = local_search_highlights(
        &view.search_highlights,
        slice.char_range.start,
        slice.char_range.end,
    );
    let layout = SliceDescriptor {
        slice,
        text: &slice.text,
        display_map: None,
        search: &search_highlights,
        selection: None,
        preview_signature: 0,
        show_control_chars: false,
        wrap_width,
        pane_width: pane.width,
        markdown: slice.markdown_key(options, pane),
    };
    let cache_key = layout.cache_key(ui, buffer, options);
    if view.layout_cache.touch(&cache_key) || !build::may_warm(buffer, options, slice) {
        return;
    }
    let built = layout.build(ui, buffer, options, None, view.layout_cache.paragraphs());
    insert_layout(view, cache_key, &built, slice.text.len());
}

fn bounded_editor_viewport(ui: &egui::Ui) -> egui::Rect {
    egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(
            ui.available_width().max(1.0),
            ui.available_height().max(1.0),
        ),
    )
}

fn local_search_highlights(
    highlights: &SearchHighlightState,
    slice_start: usize,
    slice_end: usize,
) -> SearchHighlightState {
    let mut local = SearchHighlightState::default();
    let start_index = highlights
        .ranges
        .partition_point(|range| range.end <= slice_start);
    let end_index = highlights
        .ranges
        .partition_point(|range| range.start < slice_end);
    for (index, range) in highlights.ranges[start_index..end_index]
        .iter()
        .enumerate()
        .map(|(offset, range)| (start_index + offset, range))
    {
        if let Some(range) = local_range(Some(range.clone()), slice_start, slice_end) {
            if highlights.active_range_index == Some(index) {
                local.active_range_index = Some(local.ranges.len());
            }
            local.ranges.push(range);
        }
    }
    local
}

fn local_range(
    range: Option<std::ops::Range<usize>>,
    slice_start: usize,
    slice_end: usize,
) -> Option<std::ops::Range<usize>> {
    let range = range?;
    let start = range.start.max(slice_start);
    let end = range.end.min(slice_end);
    (start < end).then_some(start.saturating_sub(slice_start)..end.saturating_sub(slice_start))
}

pub(super) fn allocate_editor_rect(
    ui: &mut egui::Ui,
    context: &EditorGalleyContext,
    view_id: ViewId,
    options: TextEditOptions<'_>,
    total_content_height: f32,
    viewport: Option<egui::Rect>,
) -> (egui::Rect, egui::Response) {
    let width = editor_desired_width(ui, context, options.word_wrap, viewport);
    let rect = egui::Rect::from_min_size(
        ui.available_rect_before_wrap().min,
        editor_desired_size(ui, width, total_content_height),
    );
    let mut takes_pointer = rect;
    if let Some(x) = options.pointer_x {
        takes_pointer.min.x = rect.min.x.min(x.min);
        takes_pointer.max.x = rect.max.x.max(x.max);
    }
    let response = widget_ids::interact(
        ui,
        takes_pointer,
        editor_interaction_id(view_id),
        egui::Sense::click_and_drag(),
        "native_editor",
    );
    ui.advance_cursor_after_rect(rect);
    (rect, response)
}

/// The editor's place while its text is awaited: as large as it was last, or
/// the view would not stay where it is scrolled to.
pub(super) fn allocate_awaited_rect(
    ui: &mut egui::Ui,
    buffer: &BufferState,
    view: &EditorViewState,
    options: TextEditOptions<'_>,
    viewport: Option<egui::Rect>,
) -> egui::Response {
    let row_height = editor_row_height(ui, options.editor_font_id);
    let height = extent::content_height(
        buffer.line_count().max(1),
        row_height,
        0.0,
        editor_viewport_height(ui, viewport),
    );
    let last = view.scroll.extent();
    let mut width = viewport_width(ui, viewport);
    if !options.word_wrap || view.wrapped_canvas_wide {
        width = width.max(last.max_line_width);
    }
    widget_ids::allocate_exact_interact(
        ui,
        editor_desired_size(ui, width, height.max(last.height)),
        editor_interaction_id(view.id),
        egui::Sense::click_and_drag(),
        "native_editor",
    )
}

/// The editor rect for a layout rebuilt after input. `rect` was allocated
/// for the layout before input; when the new one is wider (typing at the
/// end of the widest line with word wrap off, or in a grid table wider
/// than the pane), the rect is widened and the `ui` expanded to include
/// it, so this frame's scroll extent, and with it the caret reveal, already
/// cover the new text.
pub(super) fn widen_editor_rect(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    context: &EditorGalleyContext,
    options: TextEditOptions<'_>,
    viewport: Option<egui::Rect>,
) -> egui::Rect {
    let width = editor_desired_width(ui, context, options.word_wrap, viewport);
    if width <= rect.width() {
        return rect;
    }
    let wider = egui::Rect::from_min_size(rect.min, egui::vec2(width, rect.height()));
    ui.expand_to_include_rect(wider);
    wider
}

/// With word wrap on, whether the slice's grid tables make the editor
/// wider than the pane (always false with Markdown off).
pub(super) fn wider_than_pane(
    ui: &egui::Ui,
    context: &EditorGalleyContext,
    options: TextEditOptions<'_>,
    viewport: Option<egui::Rect>,
) -> bool {
    options.word_wrap
        && context
            .tables
            .as_ref()
            .is_some_and(|parts| parts.table_width() > viewport_width(ui, viewport))
}

pub(super) fn editor_interaction_id(view_id: ViewId) -> egui::Id {
    widget_ids::surface_role(("native_editor", view_id), WidgetRole::TextEdit)
}

impl EditorGalleyContext {
    /// Screen position of this slice's galley inside the full-document `rect`.
    pub(super) fn origin(&self, rect: egui::Rect, row_height: f32) -> egui::Pos2 {
        rect.min
            + egui::vec2(
                self.display_column_base as f32 * editor_column_width(row_height),
                self.top(row_height),
            )
    }

    /// The document row its first row is drawn at.
    pub(super) fn first_document_row(&self) -> i64 {
        self.logical_line_base as i64 - self.raised
    }

    /// This context with its galley drawn as many rows higher as `rows` says.
    fn with_text_in_place(mut self) -> Self {
        let first_line = self.logical_line_base as i64;
        self.raised = match self.rows {
            StillRows::Raised(raised) => raised,
            StillRows::Under { top, at_row, .. } => self
                .scroll_row_of(top)
                .map_or(0, |row| first_line + row - at_row),
        };
        self
    }

    /// The scroll row that char `offset` of the document is in, counted from
    /// the first.
    fn scroll_row_of(&self, offset: usize) -> Option<i64> {
        let offset = offset.checked_sub(self.char_offset_base)?;
        let mut end = 0;
        let row = self.galley.rows.iter().position(|row| {
            end += usize::from(row.char_count_including_newline());
            end > offset
        });
        let row = row.or_else(|| {
            self.galley
                .rows
                .len()
                .checked_sub(1)
                .filter(|_| end == offset)
        })?;
        let tall = self
            .tables
            .as_deref()
            .map_or(&[][..], |parts| &parts.tall_lines);
        // A tall line is one row.
        let pieces = tall.iter().take_while(|tall| tall.rows.start < row);
        let pieces = pieces.map(|tall| tall.rows.end.min(row + 1) - tall.rows.start - 1);
        Some(row as i64 - pieces.sum::<usize>() as i64)
    }

    /// This context with its galley drawn below its first line by the hidden
    /// and wrapped rows of its grids above the view's top at content y `top`.
    fn with_top_offset(mut self, top: f32, row_height: f32) -> Self {
        self.view_top = top;
        if let Some(parts) = self.tables.as_deref() {
            // A row as laid out (rounded to pixels), as plain text gives it.
            let mut heights = self.galley.rows.iter().map(|row| row.rect().height());
            let laid = heights.find(|height| *height > 0.0).unwrap_or(row_height);
            let first_row = self.first_document_row();
            self.top_offset = parts.rows_offset(top, first_row, (row_height, laid));
        }
        self
    }

    /// The parts of a galley with table lines of several rows.
    pub(super) fn tall_tables(&self) -> Option<&PartedLayout> {
        self.tables
            .as_deref()
            .filter(|parts| parts.has_tall_lines())
    }

    /// The scroll offset that moves what is on screen by `distance` points
    /// (up when positive).
    pub(super) fn scrolled_by(&self, parts: &PartedLayout, distance: f32, row_height: f32) -> f32 {
        self.drawn_rows(parts, row_height)
            .travel(self.view_top, distance)
    }

    fn drawn_rows<'a>(&self, parts: &'a PartedLayout, row_height: f32) -> extent::DrawnRows<'a> {
        extent::DrawnRows {
            parts,
            first_row: self.first_document_row(),
            row_height,
        }
    }

    pub(super) fn view_top(&self) -> f32 {
        self.view_top
    }

    /// Content y down to which the text is laid out, in scrolling.
    pub(super) fn measured_height(&self, row_height: f32) -> f32 {
        let height = editor_content_height(&self.galley, row_height);
        match self.tall_tables() {
            None => extent::based_slice_height(self.top(row_height), height),
            Some(parts) => extent::based_slice_height(
                self.first_document_row() as f32 * row_height,
                parts.scrolled_height(height, row_height),
            ),
        }
    }

    /// The scroll offset the view ends at, when table lines of several rows
    /// decide it: those at the end of a text of `line_count` lines.
    pub(super) fn end_offset(
        &self,
        line_count: usize,
        row_height: f32,
        viewport_height: f32,
    ) -> Option<f32> {
        let parts = self.tall_tables()?;
        let lines = self.markdown_lines.as_ref()?;
        if lines.end < line_count || parts.may_grow {
            return None;
        }
        let bottom = self.top(row_height) + self.galley.rect.height();
        let below = bottom - (self.view_top + viewport_height);
        Some(
            self.drawn_rows(parts, row_height)
                .end_offset(self.view_top, below),
        )
    }

    /// Content y of the galley's top.
    pub(super) fn top(&self, row_height: f32) -> f32 {
        self.first_document_row() as f32 * row_height + self.top_offset
    }
}

fn editor_content_height(galley: &egui::Galley, row_height: f32) -> f32 {
    galley.rect.height().max(row_height).ceil().max(1.0)
}

pub(super) fn editor_viewport_height(ui: &egui::Ui, viewport: Option<egui::Rect>) -> f32 {
    viewport
        .map(|rect| rect.height())
        .filter(|height| height.is_finite() && *height > 0.0)
        .unwrap_or_else(|| ui.available_height().max(0.0))
}

pub(super) fn total_editor_content_height(
    line_count: usize,
    row_height: f32,
    context: &EditorGalleyContext,
    viewport_height: f32,
) -> f32 {
    if let Some(end) = context.end_offset(line_count, row_height, viewport_height) {
        return end + viewport_height;
    }
    extent::content_height(
        line_count,
        row_height,
        context.measured_height(row_height),
        viewport_height,
    )
}

fn text_pane(ui: &egui::Ui, viewport: egui::Rect) -> markdown::TextPane {
    markdown::TextPane {
        width: viewport_width(ui, Some(viewport)),
        pixels_per_point: ui.ctx().pixels_per_point(),
    }
}

fn editor_wrap_width(ui: &egui::Ui, word_wrap: bool, viewport: Option<egui::Rect>) -> f32 {
    if word_wrap {
        viewport_width(ui, viewport)
    } else {
        f32::INFINITY
    }
}

fn editor_desired_size(ui: &egui::Ui, desired_width: f32, desired_height: f32) -> egui::Vec2 {
    let visible_height = ui.available_height();
    egui::vec2(desired_width.max(1.0), desired_height.max(visible_height))
}

/// The editor's width: with word wrap on the pane's, or, when a grid table
/// in the slice is wider (it keeps its natural width), the table's, so the
/// canvas widens while ordinary text still wraps at the pane's width; with
/// word wrap off the slice's laid-out (or long-line window's) width.
fn editor_desired_width(
    ui: &egui::Ui,
    context: &EditorGalleyContext,
    word_wrap: bool,
    viewport: Option<egui::Rect>,
) -> f32 {
    if word_wrap {
        let pane = viewport_width(ui, viewport);
        match &context.tables {
            Some(parts) => pane.max(parts.table_width()),
            None => pane,
        }
    } else {
        context
            .virtual_width
            .unwrap_or(context.galley.rect.width())
            .max(1.0)
    }
}

/// Width of the text area.
pub(super) fn viewport_width(ui: &egui::Ui, viewport: Option<egui::Rect>) -> f32 {
    viewport
        .map(|rect| rect.width())
        .filter(|width| width.is_finite() && *width > 0.0)
        .unwrap_or_else(|| ui.available_width())
        .max(1.0)
}

/// Height of a row of text, on whole pixels as rows are laid out: however many
/// are above the view, scrolling counts what they take.
pub(crate) fn editor_row_height(ui: &egui::Ui, font_id: &egui::FontId) -> f32 {
    let height = ui.fonts_mut(|fonts| fonts.row_height(font_id));
    let pixels_per_point = ui.ctx().pixels_per_point();
    (height * pixels_per_point).round().max(1.0) / pixels_per_point
}

fn editor_column_width(row_height: f32) -> f32 {
    (row_height * 0.5).max(1.0)
}

#[cfg(test)]
mod cache_tests;
#[cfg(test)]
mod classify_tests;
#[cfg(test)]
mod markdown_tests;
#[cfg(test)]
mod tests;
