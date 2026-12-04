//! Check 1 of the Markdown plan, "identical when off". For fixed texts this
//! pins what the editor does today, through `render_editor_text_edit` and real
//! egui events: (a) the painted galley's `LayoutJob` sections, (b) its rows,
//! (c) caret rectangles for a set of offsets, and (d) the bytes and cursor
//! after each step of a scripted edit sequence. Owned and store-bound buffers
//! must produce the same record, and no Markdown work may be counted.
//!
//! The records live in `goldens/markdown_off/`. If a deliberate editor change
//! that is not Markdown alters them, regenerate and review the diff:
//! `SCRATCHPAD_BLESS_GOLDENS=1 nix develop -c cargo test --lib markdown_off_goldens`.
use super::{CharCursor, CursorRange, EditorHighlightStyle, TextEditOptions};
use crate::app::domain::{BufferState, EditorViewState, SearchHighlightState};
use crate::app::services::session_store::SessionStore;
use eframe::egui;
use std::fmt::Write as _;
use std::sync::Arc;

const SCREEN: egui::Vec2 = egui::vec2(800.0, 600.0);
const VIEWPORT: egui::Vec2 = egui::vec2(360.0, 420.0);
const CARET_STRIDE: usize = 23;

struct Fixture {
    name: &'static str,
    text: &'static str,
    golden: &'static str,
}

const FIXTURES: &[Fixture] = &[
    Fixture {
        name: "prose",
        text: "Plain text with ordinary sentences that run long enough to wrap in a narrow pane.\n\
               A second paragraph, shorter.\n\nAfter a blank line, a final sentence without a newline",
        golden: include_str!("goldens/markdown_off/prose.txt"),
    },
    Fixture {
        name: "headings",
        text: "# Title\n\nBody text under the title.\n## Section two\n   ### Indented three\n\
               #NoSpace\n####### seven hashes\n\\# escaped\ntext # not a heading\n#\n",
        golden: include_str!("goldens/markdown_off/headings.txt"),
    },
    Fixture {
        name: "pipe_table",
        text: "| Name | Value |\n|------|:-----:|\n| alpha | 1 |\n| beta \\| gamma | 2 |\n\
               no | outer pipes\n| ragged |\n",
        golden: include_str!("goldens/markdown_off/pipe_table.txt"),
    },
    Fixture {
        name: "fenced_code",
        text: "Intro\n```rust\nfn main() {}\n| a | b |\n# not a heading\n```\n~~~~\n```\nstill code\n~~~~\nafter\n",
        golden: include_str!("goldens/markdown_off/fenced_code.txt"),
    },
    Fixture {
        name: "crlf",
        text: "first line\r\n# heading\r\n| a | b |\r\n|---|---|\r\n\r\nlast line without ending",
        golden: include_str!("goldens/markdown_off/crlf.txt"),
    },
    Fixture {
        name: "non_ascii",
        text: "café naïve façade\nΑλφα βήτα γάμμα\n東京 タワー\n| ü | 東 |\n# Überschrift\nemoji 🙂 end\n",
        golden: include_str!("goldens/markdown_off/non_ascii.txt"),
    },
    Fixture {
        name: "long_wrapped",
        text: "This single logical line is deliberately long so that the editor has to wrap it across many display rows at the narrow test width, with words of different lengths, punctuation, and a pipe | in the middle to see what happens there.\n\
               unbrokenrunofcharacterswithnospacesthatcannotwrapatawordboundaryandmustbreakanywhereinsteadofatspaces\n\
               \tindented by a tab and then long enough to wrap again across the narrow pane width\n",
        golden: include_str!("goldens/markdown_off/long_wrapped.txt"),
    },
];

#[derive(Clone, Copy)]
enum Step {
    Text(&'static str),
    Key(egui::Key, egui::Modifiers),
    Paste(&'static str),
}

const NONE: egui::Modifiers = egui::Modifiers::NONE;
const EDIT_SCRIPT: &[(&str, Step)] = &[
    ("type", Step::Text("ab")),
    ("tab", Step::Key(egui::Key::Tab, NONE)),
    ("enter", Step::Key(egui::Key::Enter, NONE)),
    ("type", Step::Text("x|y")),
    ("backspace", Step::Key(egui::Key::Backspace, NONE)),
    ("delete", Step::Key(egui::Key::Delete, NONE)),
    (
        "word_backspace",
        Step::Key(egui::Key::Backspace, egui::Modifiers::CTRL),
    ),
    (
        "word_delete",
        Step::Key(egui::Key::Delete, egui::Modifiers::CTRL),
    ),
    ("paste", Step::Paste("pasted\n| p | q |\n# hash")),
    ("home", Step::Key(egui::Key::Home, NONE)),
    (
        "shift_end",
        Step::Key(egui::Key::End, egui::Modifiers::SHIFT),
    ),
    ("type_over_selection", Step::Text("Z")),
    (
        "shift_tab",
        Step::Key(egui::Key::Tab, egui::Modifiers::SHIFT),
    ),
    ("enter", Step::Key(egui::Key::Enter, NONE)),
    ("backspace", Step::Key(egui::Key::Backspace, NONE)),
];

/// One editor on a fresh egui context, as the existing editor tests build it.
struct Editor {
    ctx: egui::Context,
    buffer: BufferState,
    view: EditorViewState,
    font: egui::FontId,
    // Keeps a store-bound buffer's chunk store alive for the test.
    _store: Option<(tempfile::TempDir, SessionStore)>,
}

impl Editor {
    fn new(text: &str, store_bound: bool) -> Self {
        let mut buffer = BufferState::new("golden.txt".to_owned(), text.to_owned(), None);
        let store = store_bound.then(|| {
            let root = tempfile::tempdir().unwrap();
            let store = SessionStore::new(root.path().to_owned());
            let handle = store.chunk_store_handle().unwrap();
            handle.set_limits(0, 0);
            buffer.document_mut().bind_store(handle).unwrap();
            assert!(buffer.document().piece_tree().store().is_some());
            (root, store)
        });
        let view = EditorViewState::new(buffer.id);
        Self {
            ctx: egui::Context::default(),
            buffer,
            view,
            font: egui::FontId::monospace(18.0),
            _store: store,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        let Self {
            ctx,
            buffer,
            view,
            font,
            ..
        } = self;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            events,
            ..Default::default()
        };
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, VIEWPORT);
        let mut output = ctx.run_ui(input, |ui| {
            ui.set_min_size(viewport.size());
            ui.set_width(viewport.width());
            let options = TextEditOptions::new(
                true,
                true,
                font,
                egui::Color32::WHITE,
                EditorHighlightStyle::new(egui::Color32::YELLOW, egui::Color32::BLACK),
            );
            super::render_editor_text_edit(ui, buffer, view, options, Some(viewport));
        });
        output.textures_delta.clear();
        output
    }
}

fn record(fixture: &Fixture, store_bound: bool) -> String {
    let mut out = String::new();
    let mut editor = Editor::new(fixture.text, store_bound);
    let _ = writeln!(out, "== layout, no cursor or highlights");
    let output = editor.frame(Vec::new());
    describe_galley(&mut out, &painted_galley(&output));

    let mut editor = Editor::new(fixture.text, store_bound);
    let chars = fixture.text.chars().count();
    editor.view.cursor_range = Some(CursorRange::two(chars / 4, chars / 2));
    editor.view.search_highlights = SearchHighlightState {
        ranges: vec![
            1..3,
            chars / 3..chars / 3 + 4,
            chars.saturating_sub(3)..chars,
        ],
        active_range_index: Some(1),
    };
    let _ = writeln!(out, "== layout, selection and search highlights");
    let _ = editor.frame(Vec::new());
    let output = editor.frame(Vec::new());
    describe_galley(&mut out, &painted_galley(&output));

    let _ = writeln!(out, "== carets");
    record_carets(&mut out, fixture.text, store_bound);
    for start in edit_starts(fixture.text) {
        let _ = writeln!(out, "== edit script from {start}");
        record_edit_script(&mut out, fixture.text, store_bound, start);
    }
    out
}

fn painted_galley(output: &egui::FullOutput) -> Arc<egui::Galley> {
    fn visit(shape: &egui::Shape, galleys: &mut Vec<Arc<egui::Galley>>) {
        match shape {
            egui::Shape::Text(text) => galleys.push(text.galley.clone()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| visit(shape, galleys)),
            _ => {}
        }
    }
    let mut galleys = Vec::new();
    for clipped in &output.shapes {
        visit(&clipped.shape, &mut galleys);
    }
    assert_eq!(galleys.len(), 1, "the editor paints one galley");
    galleys.remove(0)
}

fn describe_galley(out: &mut String, galley: &egui::Galley) {
    let job = &galley.job;
    let _ = writeln!(out, "text: {:?}", job.text);
    let _ = writeln!(
        out,
        "wrap: max_width={:.2} max_rows={} break_anywhere={}",
        job.wrap.max_width, job.wrap.max_rows, job.wrap.break_anywhere
    );
    let _ = writeln!(
        out,
        "job: first_row_min_height={:.2} break_on_newline={} halign={:?} justify={} round_output_to_gui={}",
        job.first_row_min_height,
        job.break_on_newline,
        job.halign,
        job.justify,
        job.round_output_to_gui
    );
    for (index, section) in job.sections.iter().enumerate() {
        let format = &section.format;
        let _ = writeln!(
            out,
            "section {index}: bytes={:?} leading_space={:.2} font={:?} color={:?} background={:?} \
             italics={} underline={:?} strikethrough={:?} valign={:?} line_height={:?} \
             extra_letter_spacing={:.2} expand_bg={:.2}",
            section.byte_range,
            section.leading_space,
            format.font_id,
            format.color,
            format.background,
            format.italics,
            format.underline,
            format.strikethrough,
            format.valign,
            format.line_height,
            format.extra_letter_spacing,
            format.expand_bg
        );
    }
    let _ = writeln!(
        out,
        "rows: {} rect={:?}",
        galley.rows.len(),
        rounded_rect(galley.rect)
    );
    let mut char_start = 0;
    for (index, row) in galley.rows.iter().enumerate() {
        let chars = row.row.glyphs.len();
        let _ = writeln!(
            out,
            "row {index}: chars={char_start}..{} newline={} pos=({:.2}, {:.2}) size=({:.2}, {:.2})",
            char_start + chars,
            row.ends_with_newline,
            row.pos.x,
            row.pos.y,
            row.row.size.x,
            row.row.size.y
        );
        char_start += chars + usize::from(row.ends_with_newline);
    }
}

fn rounded_rect(rect: egui::Rect) -> [String; 4] {
    [rect.min.x, rect.min.y, rect.max.x, rect.max.y].map(|value| format!("{value:.2}"))
}

/// Line starts and ends, the text's end, and every `CARET_STRIDE`th offset.
fn caret_offsets(text: &str) -> Vec<usize> {
    let chars: Vec<char> = text.chars().collect();
    let mut offsets: Vec<usize> = (0..=chars.len()).step_by(CARET_STRIDE).collect();
    offsets.push(chars.len());
    for (index, ch) in chars.iter().enumerate() {
        if *ch == '\n' {
            let line_end = if index > 0 && chars[index - 1] == '\r' {
                index - 1
            } else {
                index
            };
            offsets.extend([line_end, index + 1]);
        }
    }
    offsets.sort_unstable();
    offsets.dedup();
    offsets
}

fn record_carets(out: &mut String, text: &str, store_bound: bool) {
    let mut editor = Editor::new(text, store_bound);
    let _ = editor.frame(Vec::new());
    for offset in caret_offsets(text) {
        // Anchored, as the editor itself places carets; a bare assignment is
        // replaced by the previous anchor on the next frame.
        let Editor { buffer, view, .. } = &mut editor;
        view.set_cursor_range_anchored(buffer, CursorRange::one(CharCursor::new(offset)));
        view.clear_ime_output();
        let output = editor.frame(Vec::new());
        let ime = output
            .platform_output
            .ime
            .expect("a focused editor publishes its caret");
        let _ = writeln!(out, "caret {offset}: {:?}", rounded_rect(ime.cursor_rect));
    }
}

/// The end of the first line and the middle of the second.
fn edit_starts(text: &str) -> [usize; 2] {
    let lines: Vec<&str> = text.split('\n').collect();
    let first_end = lines[0].trim_end_matches('\r').chars().count();
    let second_start = lines[0].chars().count() + 1;
    let second_len = lines.get(1).map_or(0, |line| line.chars().count());
    [first_end, second_start + second_len / 2]
}

fn record_edit_script(out: &mut String, text: &str, store_bound: bool, start: usize) {
    let mut editor = Editor::new(text, store_bound);
    editor.view.cursor_range = Some(CursorRange::one(CharCursor::new(start)));
    let _ = editor.frame(Vec::new());
    for (index, (name, step)) in EDIT_SCRIPT.iter().enumerate() {
        let event = match *step {
            Step::Text(text) => egui::Event::Text(text.to_owned()),
            Step::Paste(text) => egui::Event::Paste(text.to_owned()),
            Step::Key(key, modifiers) => egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers,
            },
        };
        let _ = editor.frame(vec![event]);
        let cursor = editor.view.cursor_range.expect("cursor after edit");
        let _ = writeln!(
            out,
            "step {index} {name}: cursor={}..{} bytes={:?}",
            cursor.secondary.index,
            cursor.primary.index,
            editor.buffer.text()
        );
    }
}

fn golden_path(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/app/ui/editor_content/native_editor/goldens/markdown_off")
        .join(format!("{name}.txt"))
}

#[test]
fn markdown_off_editor_output_matches_the_recorded_goldens() {
    let _guard = crate::app::capacity_metrics::CAPACITY_METRICS_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = crate::app::capacity_metrics::capacity_metrics_snapshot();
    let bless = std::env::var_os("SCRATCHPAD_BLESS_GOLDENS").is_some();
    for fixture in FIXTURES {
        let owned = record(fixture, false);
        let store_bound = record(fixture, true);
        assert_eq!(
            owned, store_bound,
            "{}: store-bound output differs from owned",
            fixture.name
        );
        if bless {
            std::fs::write(golden_path(fixture.name), &owned).unwrap();
            continue;
        }
        assert!(
            owned == fixture.golden,
            "{}: Markdown-off editor output changed. Actual record:\n{owned}",
            fixture.name
        );
    }
    let after = crate::app::capacity_metrics::capacity_metrics_snapshot();
    crate::profile::assert_no_markdown_work(&before, &after, "markdown-off goldens");
}
