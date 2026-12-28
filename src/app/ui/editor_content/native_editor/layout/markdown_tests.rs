//! Function 1 (heading colour) through the editor's layout path, and checks
//! 6 (headings part) and the geometry half of check 1 with Markdown on.
use super::{
    Arc, BufferState, EditorViewState, TextEditOptions, TextPin, build_editor_galley,
    editor_row_height, egui, viewport_text_slice, warm_nearby_layout_slices,
};
use crate::app::domain::markdown::{DocumentFences, FenceIndexStatus, FenceScanBatch};
use crate::app::domain::{MarkdownStyle, TextDocument};
use crate::app::services::chunk_store::ImportContext;
use crate::app::services::session_store::SessionStore;
use crate::app::ui::editor_content::native_editor::{EditorHighlightStyle, MarkdownLayout};
use std::cell::RefCell;
use std::fmt::Write as _;

const HEADING: egui::Color32 = egui::Color32::from_rgb(0x68, 0x9a, 0xe8);
const TEXT: egui::Color32 = egui::Color32::WHITE;
const BACKGROUND: egui::Color32 = egui::Color32::from_rgb(0x15, 0x18, 0x1d);
const SAMPLE: &str = "# Title\nprose under it\n## Sub\n```\n# not a heading\n```\n   ### three spaces\n    #### indented code\n#nospace\n~~~\n## fenced\n~~~\n###### six\n";

fn metrics_guard() -> crate::app::capacity_metrics::MetricsTestGuard {
    crate::app::capacity_metrics::markdown_work_guard()
}

/// Runs the fence scan of `fences` on this thread; `steps` limits it.
fn scan(fences: &mut DocumentFences, document: &TextDocument, step_bytes: usize, steps: usize) {
    let mut job = fences.index_mut().begin_scan(1, document.snapshot());
    for _ in 0..steps {
        let step = job.step(step_bytes);
        if let Some(batch) = step.batch {
            fences.index_mut().apply_batch(batch);
        }
        if step.finished {
            return;
        }
    }
}

fn scanned(buffer: &mut BufferState) -> RefCell<DocumentFences> {
    let mut fences = DocumentFences::start(buffer.document_mut());
    scan(&mut fences, buffer.document(), 1 << 20, usize::MAX);
    assert_eq!(fences.index().status(), FenceIndexStatus::Complete);
    RefCell::new(fences)
}

fn store_buffer(root: &std::path::Path, text: &str) -> (BufferState, SessionStore) {
    let path = root.join("doc.md");
    std::fs::write(&path, text).unwrap();
    let session = SessionStore::new(root.join("session"));
    let store = session.chunk_store_handle().unwrap();
    let context = ImportContext {
        store: Some(store.clone()),
        ..Default::default()
    };
    let (document, _) = TextDocument::import_utf8_file(&path, 0, &context).unwrap();
    session.flush_text_chunks().unwrap();
    store.set_limits(0, 0);
    let mut buffer = BufferState::new("doc.md".into(), String::new(), Some(path));
    *buffer.document_mut() = document;
    (buffer, session)
}

fn options<'a>(
    font: &'a egui::FontId,
    word_wrap: bool,
    fences: Option<&'a RefCell<DocumentFences>>,
) -> TextEditOptions<'a> {
    let mut options = TextEditOptions::new(
        false,
        word_wrap,
        font,
        TEXT,
        EditorHighlightStyle::new(egui::Color32::YELLOW, egui::Color32::BLACK),
    );
    options.markdown = fences.map(|fences| MarkdownLayout {
        style: MarkdownStyle::from_palette(TEXT, BACKGROUND, HEADING),
        fences,
    });
    options
}

/// One frame; its texture changes are discarded, as no renderer takes them.
fn run_frame(ctx: &egui::Context, run: impl FnMut(&mut egui::Ui)) {
    ctx.run_ui(egui::RawInput::default(), run)
        .drop_without_applying_deltas();
}

fn row_height(font: &egui::FontId) -> f32 {
    let mut height = 0.0;
    run_frame(&egui::Context::default(), |ui| {
        height = super::editor_row_height(ui, font);
    });
    height
}

fn viewport(top: f32, width: f32) -> egui::Rect {
    egui::Rect::from_min_size(egui::pos2(0.0, top), egui::vec2(width, 400.0))
}

fn galley(
    buffer: &BufferState,
    view: &mut EditorViewState,
    options: TextEditOptions<'_>,
    viewport: egui::Rect,
) -> Arc<egui::Galley> {
    let ctx = egui::Context::default();
    let mut galley = None;
    run_frame(&ctx, |ui| {
        galley = Some(
            build_editor_galley(ui, buffer, view, options, Some(viewport))
                .unwrap()
                .galley,
        );
    });
    galley.unwrap()
}

/// The text of every section drawn in the heading colour, one per line.
fn coloured(galley: &egui::Galley) -> Vec<String> {
    let job = &galley.job;
    job.sections
        .iter()
        .filter(|section| section.format.color == HEADING)
        .map(|section| job.text[section.byte_range.start.0..section.byte_range.end.0].to_owned())
        .collect()
}

#[test]
fn headings_outside_fences_take_the_heading_colour() {
    let _metrics = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let owned = BufferState::new("a.md".into(), SAMPLE.into(), None);
    let (stored, _session) = store_buffer(root.path(), SAMPLE);
    for mut buffer in [owned, stored] {
        let fences = scanned(&mut buffer);
        let font = egui::FontId::monospace(16.0);
        let mut view = EditorViewState::new(buffer.id);
        let galley = galley(
            &buffer,
            &mut view,
            options(&font, false, Some(&fences)),
            viewport(0.0, 800.0),
        );
        assert_eq!(
            coloured(&galley),
            ["# Title", "## Sub", "   ### three spaces", "###### six"]
        );
        let background = galley.job.sections.iter().map(|s| s.format.background);
        assert!(
            background
                .into_iter()
                .all(|b| b == egui::Color32::TRANSPARENT)
        );
    }
}

#[test]
fn markdown_off_colours_nothing_and_matches_the_plain_layout() {
    let _metrics = metrics_guard();
    let mut buffer = BufferState::new("a.md".into(), SAMPLE.into(), None);
    let font = egui::FontId::monospace(16.0);
    let off = galley(
        &buffer,
        &mut EditorViewState::new(buffer.id),
        options(&font, false, None),
        viewport(0.0, 800.0),
    );
    assert_eq!(off.job.sections.len(), 1);
    assert!(coloured(&off).is_empty());
    // An index that has not scanned yet knows nothing: plain text.
    let fences = RefCell::new(DocumentFences::start(buffer.document_mut()));
    let unknown = galley(
        &buffer,
        &mut EditorViewState::new(buffer.id),
        options(&font, false, Some(&fences)),
        viewport(0.0, 800.0),
    );
    assert_eq!(unknown.job.sections, off.job.sections);
}

#[test]
fn a_heading_inside_a_fence_opened_thousands_of_lines_earlier_is_not_coloured() {
    let _metrics = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let mut text = String::from("# Top\n```\n");
    for line in 0..6_000 {
        let _ = writeln!(text, "code line {line}");
    }
    text.push_str("# inside the fence\n```\n# after the fence\n");
    let owned = BufferState::new("a.md".into(), text.clone(), None);
    let (stored, _session) = store_buffer(root.path(), &text);
    for mut buffer in [owned, stored] {
        let fences = scanned(&mut buffer);
        let font = egui::FontId::monospace(16.0);
        let row = row_height(&font);
        let top = (buffer.line_count() as f32 - 10.0) * row;
        let galley = galley(
            &buffer,
            &mut EditorViewState::new(buffer.id),
            options(&font, false, Some(&fences)),
            viewport(top, 800.0),
        );
        assert!(galley.job.text.contains("# inside the fence"));
        assert_eq!(coloured(&galley), ["# after the fence"]);
    }
}

#[test]
fn lines_past_the_scan_frontier_stay_plain() {
    let _metrics = metrics_guard();
    let text = "# one\n".repeat(400);
    let mut buffer = BufferState::new("a.md".into(), text, None);
    let mut fences = DocumentFences::start(buffer.document_mut());
    // A scan that has reached line 10 so far.
    let job = fences.index_mut().begin_scan(1, buffer.document_snapshot());
    assert!(
        fences
            .index_mut()
            .apply_batch(FenceScanBatch::plain_progress(job.id(), 0, 10))
    );
    let frontier = fences.index().frontier();
    assert_eq!(frontier, 10);
    let fences = RefCell::new(fences);
    let font = egui::FontId::monospace(16.0);
    let galley = galley(
        &buffer,
        &mut EditorViewState::new(buffer.id),
        options(&font, false, Some(&fences)),
        viewport(0.0, 800.0),
    );
    assert_eq!(coloured(&galley).len(), frontier);
}

#[test]
fn an_unreadable_store_document_with_markdown_on_reports_a_fault_without_panicking() {
    let _metrics = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let (mut buffer, _session) = store_buffer(root.path(), SAMPLE);
    buffer
        .document()
        .piece_tree()
        .inject_read_failure_for_test();
    let mut fences = DocumentFences::start(buffer.document_mut());
    scan(&mut fences, buffer.document(), 1 << 20, usize::MAX);
    assert_eq!(fences.index().status(), FenceIndexStatus::ReadFailed);
    let fences = RefCell::new(fences);
    let font = egui::FontId::monospace(16.0);
    let mut view = EditorViewState::new(buffer.id);
    let ctx = egui::Context::default();
    run_frame(&ctx, |ui| {
        let options = options(&font, false, Some(&fences));
        assert!(build_editor_galley(ui, &buffer, &mut view, options, None).is_err());
        let outcome = crate::app::ui::editor_content::render_editor_text_edit(
            ui,
            &mut buffer,
            &mut view,
            options,
            None,
        );
        assert!(!outcome.changed);
    });
}

#[test]
fn selection_and_search_win_over_the_heading_colour() {
    let _metrics = metrics_guard();
    let mut buffer = BufferState::new("a.md".into(), "# Title here\nplain\n".into(), None);
    let fences = scanned(&mut buffer);
    buffer.active_selection = Some(2..7);
    let font = egui::FontId::monospace(16.0);
    let galley = galley(
        &buffer,
        &mut EditorViewState::new(buffer.id),
        options(&font, false, Some(&fences)),
        viewport(0.0, 800.0),
    );
    let job = &galley.job;
    let by_text: Vec<_> = job
        .sections
        .iter()
        .map(|s| {
            (
                &job.text[s.byte_range.start.0..s.byte_range.end.0],
                s.format.color,
            )
        })
        .collect();
    assert_eq!(by_text[0], ("# ", HEADING));
    assert_eq!(
        by_text[1],
        ("Title", egui::Color32::BLACK),
        "selection wins"
    );
    assert_eq!(by_text[2], (" here", HEADING));
}

/// Colour must not move a glyph: the same rows, glyph positions and caret
/// rectangles with Markdown on and off, wrapped and not.
#[test]
fn heading_colour_changes_no_geometry() {
    let _metrics = metrics_guard();
    let text = "# A heading long enough to wrap across several rows of a narrow pane\nprose AV Wa To\n## Kerning AVAT\n### é 東京 🦀 heading\n";
    let mut buffer = BufferState::new("a.md".into(), text.into(), None);
    let fences = scanned(&mut buffer);
    let font = egui::FontId::proportional(17.0);
    for word_wrap in [true, false] {
        let layout = |fences| {
            galley(
                &buffer,
                &mut EditorViewState::new(buffer.id),
                options(&font, word_wrap, fences),
                viewport(0.0, 180.0),
            )
        };
        let (off, on) = (layout(None), layout(Some(&fences)));
        assert!(!coloured(&on).is_empty());
        assert_eq!(off.rows.len(), on.rows.len(), "wrapping");
        for (off_row, on_row) in off.rows.iter().zip(&on.rows) {
            assert_eq!(off_row.pos, on_row.pos);
            assert_eq!(off_row.rect(), on_row.rect());
            let glyphs = |row: &egui::epaint::text::PlacedRow| -> Vec<_> {
                row.glyphs
                    .iter()
                    .map(|g| (g.chr, g.pos, g.advance_width))
                    .collect()
            };
            assert_eq!(glyphs(off_row), glyphs(on_row));
        }
        for index in 0..=text.chars().count() {
            let cursor = egui::text::CCursor::new(index);
            assert_eq!(
                off.pos_from_cursor(cursor),
                on.pos_from_cursor(cursor),
                "{index}"
            );
        }
    }
}

/// The slices warmed around the view use the key and galley the main path
/// would build, so scrolling onto them is a cache hit with the same colours.
#[test]
fn warmed_slices_match_the_main_path() {
    let _metrics = metrics_guard();
    let mut text = String::new();
    for line in 0..600 {
        text.push_str(if line % 7 == 0 {
            "## heading\n"
        } else {
            "body text\n"
        });
    }
    let mut buffer = BufferState::new("a.md".into(), text, None);
    let fences = scanned(&mut buffer);
    let font = egui::FontId::monospace(16.0);
    let options = options(&font, false, Some(&fences));
    let row = row_height(&font);
    let center = viewport(200.0 * row, 800.0);
    let ctx = egui::Context::default();
    let mut warmed = EditorViewState::new(buffer.id);
    run_frame(&ctx, |ui| {
        let visible = super::super::interactions::viewport_line_capacity(center, row).unwrap();
        warm_around(ui, &buffer, &mut warmed, options, center, None);
        let below = viewport(center.min.y + visible as f32 * row, 800.0);
        let entries = warmed.layout_cache.len();
        assert_eq!(entries, 2);
        let from_cache = build_editor_galley(ui, &buffer, &mut warmed, options, Some(below))
            .unwrap()
            .galley;
        assert_eq!(warmed.layout_cache.len(), entries, "a cache hit");
        let mut fresh = EditorViewState::new(buffer.id);
        let built = build_editor_galley(ui, &buffer, &mut fresh, options, Some(below))
            .unwrap()
            .galley;
        assert_eq!(from_cache.job.sections, built.job.sections);
        assert!(!coloured(&built).is_empty());
    });
}

/// The frame's own edit reaches the fence index before the slice is laid out
/// again: typing a fence above a heading uncolours it in that same frame.
#[test]
fn typing_a_fence_above_a_heading_uncolours_it_in_the_same_frame() {
    let _metrics = metrics_guard();
    let mut buffer = BufferState::new("a.md".into(), "# Title\nbody\n## Next\n".into(), None);
    let fences = scanned(&mut buffer);
    let font = egui::FontId::monospace(16.0);
    let mut view = EditorViewState::new(buffer.id);
    view.cursor_range = Some(crate::app::domain::CursorRange::one(
        crate::app::domain::CharCursor::new(0),
    ));
    let ctx = egui::Context::default();
    let mut frame = |events: Vec<egui::Event>, buffer: &mut BufferState| {
        let mut options = options(&font, false, Some(&fences));
        options.request_focus = true;
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            crate::app::ui::editor_content::render_editor_text_edit(
                ui,
                buffer,
                &mut view,
                options,
                Some(viewport(0.0, 600.0)),
            );
        })
        .drop_without_applying_deltas();
        view.layout_cache.newest().cloned().unwrap()
    };
    assert_eq!(
        coloured(&frame(Vec::new(), &mut buffer)),
        ["# Title", "## Next"]
    );
    let enter = egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::default(),
    };
    let typed = frame(vec![egui::Event::Text("```".into()), enter], &mut buffer);
    assert!(
        typed.job.text.starts_with("```\n# Title"),
        "{}",
        typed.job.text
    );
    assert!(coloured(&typed).is_empty(), "{:?}", coloured(&typed));
}

/// Warms the slices beside the one a frame shows at `viewport`, or, with a
/// caret to reveal, the one it shows around that line.
fn warm_around(
    ui: &mut egui::Ui,
    buffer: &BufferState,
    view: &mut EditorViewState,
    options: TextEditOptions<'_>,
    viewport: egui::Rect,
    caret: Option<usize>,
) {
    let row = editor_row_height(ui, options.editor_font_id);
    let shown = viewport_text_slice(
        buffer,
        viewport,
        row,
        caret,
        None,
        options,
        &mut TextPin::default(),
    )
    .unwrap();
    let widths = (f32::INFINITY, super::text_pane(ui, viewport));
    warm_nearby_layout_slices(ui, buffer, view, options, viewport, widths, &shown);
}

/// The viewport a far jump leaves is not worth preparing.
#[test]
fn a_far_jump_warms_no_slice_beside_the_viewport_it_leaves() {
    let _metrics = metrics_guard();
    let buffer = BufferState::new("a.txt".into(), "body text\n".repeat(1_000), None);
    let font = egui::FontId::monospace(16.0);
    let options = options(&font, false, None);
    let row = row_height(&font);
    let ctx = egui::Context::default();
    for (caret, warmed_slices) in [(None, 2), (Some(490), 2), (Some(0), 0), (Some(900), 0)] {
        let mut view = EditorViewState::new(buffer.id);
        run_frame(&ctx, |ui| {
            let at = viewport(500.0 * row, 400.0);
            warm_around(ui, &buffer, &mut view, options, at, caret);
        });
        assert_eq!(view.layout_cache.len(), warmed_slices, "caret {caret:?}");
    }
}

/// A slice holding a grid table is not warmed: its first layout (cell
/// widths, a parted galley) is the costly one, and building one above and
/// one below the frame's own slice could overrun the frame. Such a slice
/// is laid out when it is shown; a slice of plain text is still warmed.
#[test]
fn slices_holding_a_grid_table_are_not_warmed() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let mut text = String::new();
    for block in 0..80 {
        if block < 30 {
            let _ = write!(text, "| t{block} | v |\n|---|---|\n| a | b |\n\n");
        } else {
            text.push_str("body text\nbody text\nbody text\n\n");
        }
    }
    let mut buffer = BufferState::new("a.md".into(), text, None);
    let fences = scanned(&mut buffer);
    let font = egui::FontId::monospace(16.0);
    let options = options(&font, false, Some(&fences));
    let row = row_height(&font);
    let ctx = egui::Context::default();
    // Tables above and below; tables above and prose below; prose.
    for (top_line, warmed_slices) in [(40.0, 0), (140.0, 1), (200.0, 2)] {
        let mut view = EditorViewState::new(buffer.id);
        let before = crate::app::capacity_metrics::capacity_metrics_snapshot();
        run_frame(&ctx, |ui| {
            let at = viewport(top_line * row, 400.0);
            warm_around(ui, &buffer, &mut view, options, at, None);
        });
        let after = crate::app::capacity_metrics::capacity_metrics_snapshot();
        assert_eq!(view.layout_cache.len(), warmed_slices, "line {top_line}");
        assert_eq!(
            after.markdown_cell_width_measurement_count,
            before.markdown_cell_width_measurement_count,
            "no cell measured for a warmed slice"
        );
    }
}

/// A fence opened far above the view: its lines are plain while the scan
/// has not reached them, and code once it has, in the same view (the fence
/// states are part of the layout's key).
#[test]
fn a_fence_opened_above_the_view_restyles_it_once_the_scan_reaches_it() {
    let _metrics = metrics_guard();
    let mut text = "prose\n".repeat(20) + "```\n";
    for line in 0..3_000 {
        let _ = writeln!(text, "code line {line}");
    }
    let mut buffer = BufferState::new("a.md".into(), text, None);
    let mut fences = DocumentFences::start(buffer.document_mut());
    // A scan that has reached line 10 so far, above the fence.
    let job = fences.index_mut().begin_scan(1, buffer.document_snapshot());
    let progress = FenceScanBatch::plain_progress(job.id(), 0, 10);
    assert!(fences.index_mut().apply_batch(progress));
    let fences = RefCell::new(fences);
    let font = egui::FontId::monospace(16.0);
    let code = MarkdownStyle::from_palette(TEXT, BACKGROUND, HEADING).code_color;
    let top = 2_500.0 * row_height(&font);
    let mut view = EditorViewState::new(buffer.id);
    let mut code_lines = |fences: &RefCell<DocumentFences>| {
        let galley = galley(
            &buffer,
            &mut view,
            options(&font, false, Some(fences)),
            viewport(top, 800.0),
        );
        let job = &galley.job;
        let coloured = job.sections.iter().filter(|s| s.format.color == code);
        coloured
            .map(|s| {
                job.text[s.byte_range.start.0..s.byte_range.end.0]
                    .lines()
                    .count()
            })
            .sum::<usize>()
    };
    assert_eq!(code_lines(&fences), 0, "unknown lines are plain");
    scan(
        &mut fences.borrow_mut(),
        buffer.document(),
        1 << 20,
        usize::MAX,
    );
    assert!(code_lines(&fences) > 20, "known lines are code");
}
