//! One editor with Markdown on or off on a fresh egui context, driven with
//! real egui events through `render_editor_text_edit`, as the goldens do.
use super::super::{CursorRange, EditorHighlightStyle, MarkdownLayout, TextEditOptions};
use crate::app::domain::markdown::{DocumentFences, FenceIndexStatus};
use crate::app::domain::{
    BufferState, EditorViewState, LineEndingStyle, MarkdownStyle, PartedLayout, TextDocument,
};
use crate::app::services::chunk_store::ImportContext;
use crate::app::services::session_store::SessionStore;
use crate::app::services::settings_store::IndentationStyle;
use crate::app::ui::scrolling::DisplaySnapshot;
use eframe::egui;
use std::cell::RefCell;
use std::sync::Arc;

pub(super) const SCALES: [f32; 4] = [1.0, 1.25, 1.5, 2.0];
pub(super) const HEADING: egui::Color32 = egui::Color32::from_rgb(0x68, 0x9a, 0xe8);
pub(super) const BACKGROUND: egui::Color32 = egui::Color32::from_rgb(0x15, 0x18, 0x1d);
pub(super) fn selection_style() -> EditorHighlightStyle {
    EditorHighlightStyle::new(egui::Color32::YELLOW, egui::Color32::BLACK)
}
const SCREEN: egui::Vec2 = egui::vec2(1200.0, 900.0);

/// Tests that switch Markdown on record into the global Markdown counters:
/// hold this so the Markdown-off zero-work assertions never see the work.
pub(super) fn metrics_guard() -> crate::app::capacity_metrics::MetricsTestGuard {
    crate::app::capacity_metrics::markdown_work_guard()
}

pub(super) struct Ed {
    pub(super) ctx: egui::Context,
    pub(super) buffer: BufferState,
    pub(super) view: EditorViewState,
    /// `None` with Markdown off.
    pub(super) fences: Option<RefCell<DocumentFences>>,
    pub(super) font: egui::FontId,
    /// How much larger than unzoomed `font` is.
    pub(super) zoom: f32,
    pub(super) viewport: egui::Vec2,
    pub(super) word_wrap: bool,
    pub(super) right_to_left: bool,
    /// Spaces a Tab takes; `None`: a tab character.
    pub(super) spaces: Option<u8>,
    /// The first line of the viewport.
    pub(super) top_line: usize,
    /// Rows scrolled past `top_line` (a fraction of a row).
    pub(super) top_rows: f32,
    /// Where the change strip finds its runs; `None` paints no strip.
    pub(super) line_changes: Option<crate::app::app_state::save_deltas::SaveDeltaJobs>,
    /// Frames run so far: the input clock, at 60 frames a second.
    frames: u32,
    _store: Option<(SessionStore, tempfile::TempDir)>,
}

pub(super) struct Frame {
    pub(super) output: egui::FullOutput,
    pub(super) galley: Arc<egui::Galley>,
    /// Screen position of galley-local (0, 0).
    pub(super) origin: egui::Pos2,
    /// Whether the editor reported an edit, which marks the document as changed.
    pub(super) changed: bool,
}

impl Ed {
    pub(super) fn new(text: &str, markdown: bool) -> Self {
        let mut buffer = BufferState::new("table.md".to_owned(), text.to_owned(), None);
        if !text.contains('\r') {
            // New lines are the same on every system the tests run on.
            let document = buffer.document_mut();
            document.set_preferred_line_ending(LineEndingStyle::Lf);
        }
        Self::with_buffer(buffer, markdown, None)
    }

    /// A buffer bound to a chunk store whose cache is disabled, as a file
    /// opened from disk is.
    pub(super) fn stored(text: &str, markdown: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("table.md");
        std::fs::write(&path, text).unwrap();
        let session = SessionStore::new(root.path().join("session"));
        let store = session.chunk_store_handle().unwrap();
        let context = ImportContext {
            store: Some(store.clone()),
            ..Default::default()
        };
        let (mut document, _) = TextDocument::import_utf8_file(&path, 0, &context).unwrap();
        // An imported document starts on the platform's line ending; the
        // tests count offsets in `\n` text on every platform.
        document.set_preferred_line_ending(LineEndingStyle::Lf);
        session.flush_text_chunks().unwrap();
        store.set_limits(0, 0);
        let mut buffer = BufferState::new("table.md".into(), String::new(), Some(path));
        *buffer.document_mut() = document;
        assert!(buffer.document().piece_tree().store().is_some());
        Self::with_buffer(buffer, markdown, Some((session, root)))
    }

    fn with_buffer(
        buffer: BufferState,
        markdown: bool,
        store: Option<(SessionStore, tempfile::TempDir)>,
    ) -> Self {
        let view = EditorViewState::new(buffer.id);
        let mut ed = Self {
            ctx: egui::Context::default(),
            buffer,
            view,
            fences: None,
            font: egui::FontId::monospace(16.0),
            zoom: 1.0,
            viewport: egui::vec2(700.0, 800.0),
            word_wrap: true,
            right_to_left: false,
            spaces: None,
            top_line: 0,
            top_rows: 0.0,
            line_changes: None,
            frames: 0,
            _store: store,
        };
        ed.set_markdown(markdown);
        ed
    }

    /// Zooms the text as the app does.
    pub(super) fn zoom_to(&mut self, zoom: f32) {
        self.font.size *= zoom / self.zoom;
        self.zoom = zoom;
    }

    /// Switches Markdown on (a fence index scanned to the end) or off.
    pub(super) fn set_markdown(&mut self, on: bool) {
        self.fences = on.then(|| RefCell::new(scanned(&mut self.buffer)));
    }

    /// Keeps the tables with their headers on `lines` unwrapped under word
    /// wrap: as wide as their text.
    pub(super) fn keep_wide(&self, lines: impl IntoIterator<Item = usize>) {
        let mut fences = self.fences.as_ref().expect("Markdown on").borrow_mut();
        for line in lines {
            fences.views_mut().set_wrap(line, false);
        }
    }

    /// Noto Sans Display (the default "Standard" editor font, which kerns),
    /// Noto Sans CJK and the system colour emoji font as fallbacks.
    pub(super) fn with_proportional_font(mut self, size: f32) -> Self {
        let mut fonts = egui::FontDefinitions::default();
        let mut family = Vec::new();
        for (name, bytes) in [
            (
                "display",
                &include_bytes!("../../../../../../fonts/NotoSansDisplay-Regular.ttf")[..],
            ),
            (
                "cjk",
                &include_bytes!("../../../../../../fonts/NotoSansCJKjp-Regular.otf")[..],
            ),
        ] {
            fonts.font_data.insert(
                name.to_owned(),
                Arc::new(egui::FontData::from_static(bytes)),
            );
            family.push(name.to_owned());
        }
        if let Some(bytes) = system_emoji_font() {
            fonts.font_data.insert(
                "emoji".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            family.push("emoji".to_owned());
        }
        fonts
            .families
            .insert(egui::FontFamily::Name("tables".into()), family);
        self.ctx.set_fonts(fonts);
        self.font = egui::FontId::new(size, egui::FontFamily::Name("tables".into()));
        self
    }

    pub(super) fn frame(&mut self, events: Vec<egui::Event>) -> Frame {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            events,
            time: Some(f64::from(self.frames) / 60.0),
            ..Default::default()
        };
        let Self {
            ctx,
            buffer,
            view,
            fences,
            font,
            zoom,
            word_wrap,
            right_to_left,
            spaces,
            viewport,
            top_line,
            top_rows,
            line_changes,
            ..
        } = self;
        self.frames += 1;
        let before = buffer.document().revision_key();
        let mut changed = false;
        let mut output = ctx.run_ui(input, |ui| {
            let row_height = super::super::editor_row_height(ui, font);
            let top = egui::pos2(0.0, (*top_line as f32 + *top_rows) * row_height);
            let viewport = egui::Rect::from_min_size(top, *viewport);
            ui.set_min_size(viewport.size());
            ui.set_width(viewport.width());
            let mut options = editor_options(font, fences.as_ref(), *word_wrap, *right_to_left);
            if let Some(width) = *spaces {
                options.indentation_style = IndentationStyle::Spaces;
                options.indentation_width = width;
            }
            options.line_changes = line_changes.as_ref();
            options.unzoomed_font_size = font.size / *zoom;
            let rendered =
                super::super::render_editor_text_edit(ui, buffer, view, options, Some(viewport));
            changed |= rendered.changed;
        });
        let edited = buffer.document().revision_key() != before;
        assert!(changed || !edited, "an edit was not reported");
        output.textures_delta.clear();
        let (galley, origin) = painted_galley(&output);
        Frame {
            output,
            galley,
            origin,
            changed,
        }
    }

    /// Two frames: the second shows the settled layout.
    pub(super) fn settle(&mut self) -> Frame {
        let _ = self.frame(Vec::new());
        self.frame(Vec::new())
    }

    /// Presses and releases `button` at screen `pos`, over two frames.
    pub(super) fn click_with(
        &mut self,
        pos: egui::Pos2,
        button: egui::PointerButton,
        modifiers: egui::Modifiers,
    ) -> Frame {
        let event = |pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        };
        let _ = self.frame(vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::PointerMoved(pos),
            event(true),
        ]);
        self.frame(vec![
            event(false),
            egui::Event::ModifiersChanged(egui::Modifiers::NONE),
        ])
    }

    pub(super) fn click(&mut self, pos: egui::Pos2) -> Frame {
        self.click_with(pos, egui::PointerButton::Primary, egui::Modifiers::NONE)
    }

    pub(super) fn cursor(&self) -> usize {
        self.view.cursor_range.unwrap().primary.index
    }

    pub(super) fn selection(&self) -> std::ops::Range<usize> {
        self.view.cursor_range.unwrap().as_sorted_char_range()
    }

    pub(super) fn set_cursor(&mut self, cursor: CursorRange) {
        self.view
            .set_cursor_range_anchored(&mut self.buffer, cursor);
    }

    pub(super) fn snapshot(&self) -> &DisplaySnapshot {
        self.view.latest_display_snapshot.as_ref().unwrap()
    }

    /// The parts of the layout drawn last; `None` for a plain layout.
    pub(super) fn parts(&self) -> Option<Arc<PartedLayout>> {
        self.view.layout_cache.newest_parts().cloned()
    }

    /// The document's text.
    pub(super) fn text(&self) -> String {
        self.buffer.document().piece_tree().extract_text()
    }

    /// One frame with `events`, then one settling frame.
    pub(super) fn send(&mut self, events: Vec<egui::Event>) -> Frame {
        let _ = self.frame(events);
        self.frame(Vec::new())
    }

    /// Presses each key (no modifiers), one frame each.
    pub(super) fn press(&mut self, keys: &[egui::Key]) {
        for key in keys {
            let _ = self.send(vec![key_event(*key, egui::Modifiers::NONE)]);
        }
    }

    pub(super) fn press_with(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        let _ = self.send(vec![key_event(key, modifiers)]);
    }

    pub(super) fn type_text(&mut self, text: &str) {
        let _ = self.send(vec![egui::Event::Text(text.to_owned())]);
    }

    pub(super) fn caret_at(&mut self, index: usize) {
        self.set_cursor(CursorRange::one(crate::app::domain::CharCursor::new(index)));
    }

    /// Selects from `anchor` to `caret`.
    pub(super) fn select(&mut self, anchor: usize, caret: usize) {
        self.set_cursor(CursorRange {
            primary: crate::app::domain::CharCursor::new(caret),
            secondary: crate::app::domain::CharCursor::new(anchor),
        });
    }

    /// Undo steps recorded so far.
    pub(super) fn undo_depth(&self) -> usize {
        self.buffer.document().operation_undo_depth()
    }
}

/// A key press.
/// A Markdown editor over `text`, settled, with a grid drawn.
pub(super) fn grid(text: &str) -> Ed {
    grid_in(text, false)
}

/// [`grid`] in right-to-left reading order when `right_to_left`.
pub(super) fn grid_in(text: &str, right_to_left: bool) -> Ed {
    let mut ed = Ed::new(text, true);
    ed.right_to_left = right_to_left;
    ed.settle();
    assert!(ed.parts().is_some(), "a grid");
    ed
}

pub(super) fn key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// Document char ranges of the cells (between the pipes) of line `line` of
/// `text`, which must be a strict table row.
pub(super) fn cells(text: &str, line: usize) -> Vec<std::ops::Range<usize>> {
    let start: usize = text
        .split('\n')
        .take(line)
        .map(|line| line.chars().count() + 1)
        .sum();
    let row = text.split('\n').nth(line).unwrap();
    crate::app::domain::markdown::GridRow::parse(row)
        .unwrap()
        .cells()
        .iter()
        .map(|cell| start + cell.chars.start..start + cell.chars.end)
        .collect()
}

/// Document char where line `line` of `text` starts.
pub(super) fn line_start(text: &str, line: usize) -> usize {
    text.split('\n')
        .take(line)
        .map(|line| line.chars().count() + 1)
        .sum()
}

fn editor_options<'a>(
    font: &'a egui::FontId,
    fences: Option<&'a RefCell<DocumentFences>>,
    word_wrap: bool,
    right_to_left: bool,
) -> TextEditOptions<'a> {
    let mut options = TextEditOptions::new(
        true,
        word_wrap,
        font,
        egui::Color32::WHITE,
        selection_style(),
    );
    options.right_to_left_reading_order = right_to_left;
    options.markdown = fences.map(|fences| MarkdownLayout {
        style: MarkdownStyle::from_palette(egui::Color32::WHITE, BACKGROUND, HEADING),
        fences,
    });
    options
}

fn scanned(buffer: &mut BufferState) -> DocumentFences {
    let mut fences = DocumentFences::start(buffer.document_mut());
    let mut job = fences
        .index_mut()
        .begin_scan(1, buffer.document().snapshot());
    loop {
        let step = job.step(1 << 20);
        if let Some(batch) = step.batch {
            fences.index_mut().apply_batch(batch);
        }
        if step.finished {
            break;
        }
    }
    assert_eq!(fences.index().status(), FenceIndexStatus::Complete);
    fences
}

fn system_emoji_font() -> Option<Vec<u8>> {
    let output = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", "emoji"])
        .output()
        .ok()?;
    std::fs::read(String::from_utf8(output.stdout).ok()?.trim()).ok()
}

/// Calls `f` with every shape of a frame that is not a list of shapes, and
/// its clip rectangle.
pub(super) fn for_each_shape(
    output: &egui::FullOutput,
    mut f: impl FnMut(&egui::Shape, egui::Rect),
) {
    fn visit(shape: &egui::Shape, clip: egui::Rect, f: &mut dyn FnMut(&egui::Shape, egui::Rect)) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| visit(shape, clip, f)),
            shape => f(shape, clip),
        }
    }
    for clipped in &output.shapes {
        visit(&clipped.shape, clipped.clip_rect, &mut f);
    }
}

/// Text shapes of a frame, with their clip rectangles.
pub(super) fn text_shapes(
    output: &egui::FullOutput,
) -> Vec<(egui::Rect, Arc<egui::epaint::TextShape>)> {
    let mut out = Vec::new();
    for_each_shape(output, |shape, clip| {
        if let egui::Shape::Text(text) = shape {
            out.push((clip, Arc::new(text.clone())));
        }
    });
    out
}

fn painted_galley(output: &egui::FullOutput) -> (Arc<egui::Galley>, egui::Pos2) {
    let shapes = text_shapes(output);
    let (_, text) = shapes.first().unwrap();
    (Arc::clone(&text.galley), text.pos)
}

/// Galley-local left edge and row middle of char `index`, and its row.
pub(super) fn glyph_left(galley: &egui::Galley, index: usize) -> (usize, f32, f32) {
    let layout = galley.layout_from_cursor(egui::text::CCursor::new(index));
    let row = &galley.rows[layout.row];
    (
        layout.row,
        row.pos.x + row.x_offset(layout.column),
        f32::midpoint(row.min_y(), row.max_y()),
    )
}

/// Galley-local right edge of the glyph of char `index`.
pub(super) fn glyph_right(galley: &egui::Galley, index: usize) -> f32 {
    let layout = galley.layout_from_cursor(egui::text::CCursor::new(index));
    let row = &galley.rows[layout.row];
    let glyph = &row.glyphs[layout.column.0];
    row.pos.x + glyph.pos.x + glyph.advance_width
}

/// The galley char index where each row starts.
pub(super) fn row_starts(galley: &egui::Galley) -> Vec<usize> {
    let mut starts = Vec::with_capacity(galley.rows.len());
    let mut start = 0;
    for row in &galley.rows {
        starts.push(start);
        start += usize::from(row.char_count_including_newline());
    }
    starts
}

/// Galley x of every unescaped pipe glyph of each row that starts with one.
pub(super) fn pipe_columns(galley: &egui::Galley) -> Vec<Vec<f32>> {
    galley
        .rows
        .iter()
        .filter(|row| row.glyphs.first().is_some_and(|glyph| glyph.chr == '|'))
        .map(|row| {
            let mut escaped = false;
            let mut xs = Vec::new();
            for glyph in &row.glyphs {
                if glyph.chr == '|' && !escaped {
                    xs.push(row.pos.x + glyph.pos.x);
                }
                escaped = glyph.chr == '\\' && !escaped;
            }
            xs
        })
        .collect()
}

/// The char index of the first `needle` in `text`.
pub(super) fn char_index(text: &str, needle: &str) -> usize {
    text[..text.find(needle).unwrap()].chars().count()
}

/// The line holding char `index` of `text`.
pub(super) fn line_of(text: &str, index: usize) -> usize {
    text.chars().take(index).filter(|ch| *ch == '\n').count()
}

/// The caret rectangle the editor publishes for IME, with the caret at
/// `index`, on screen.
pub(super) fn caret_rect(ed: &mut Ed, index: usize) -> egui::Rect {
    ed.caret_at(index);
    ed.view.clear_ime_output();
    let frame = ed.frame(Vec::new());
    frame.output.platform_output.ime.unwrap().cursor_rect
}

/// The selection rectangles of a frame, in either theme's fill.
pub(super) fn selection_rects(frame: &Frame) -> Vec<egui::Rect> {
    let fills = [true, false].map(|dark| selection_style().active_background(dark));
    let rects = frame
        .output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(rect) if fills.contains(&rect.fill) => Some(rect.rect),
            _ => None,
        });
    rects.collect()
}

/// Every scale in [`SCALES`] in each reading order (`true`: right to left).
pub(super) fn scales_and_directions() -> impl Iterator<Item = (f32, bool)> {
    SCALES
        .into_iter()
        .flat_map(|scale| [false, true].map(|right_to_left| (scale, right_to_left)))
}

/// A settled grid of `text` in the proportional fixture font at 18 points
/// (see [`Ed::with_proportional_font`]), at `scale`, right to left when
/// `right_to_left`.
pub(super) fn proportional_grid(text: &str, scale: f32, right_to_left: bool) -> (Ed, Frame) {
    let mut ed = Ed::new(text, true).with_proportional_font(18.0);
    ed.right_to_left = right_to_left;
    ed.ctx.set_pixels_per_point(scale);
    let frame = ed.settle();
    assert!(ed.parts().is_some(), "a grid");
    (ed, frame)
}
