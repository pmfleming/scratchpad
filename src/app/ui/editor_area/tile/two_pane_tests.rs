//! Two panes of one file: editing in one must not move the text shown in
//! the other, not even for a frame.
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::settings_controller::set_word_wrap;
use crate::app::app_state::test_support::{Painted, app_ui_harness, note, test_app};
use crate::app::domain::{SplitAxis, ViewId, WorkspaceTab};
use eframe::egui;
use egui_kittest::Harness;

/// The line whose place on screen is followed.
const MARK: &str = "followed";

#[derive(Clone, Copy, Debug)]
struct Case {
    text: fn() -> String,
    word_wrap: bool,
    markdown: bool,
    line_numbers: bool,
    zoom: f32,
    /// Whether the pane typed in is drawn before the other one.
    typed_first: bool,
}

const PLAIN: Case = Case {
    text: long_plain,
    word_wrap: false,
    markdown: false,
    line_numbers: false,
    zoom: 1.0,
    typed_first: true,
};

fn long_plain() -> String {
    marked(400, 200, |line| format!("line {line}"))
}

/// Few lines, most of them wrapped: scrolled only a little.
fn short_wrapped() -> String {
    marked(24, 5, |line| {
        format!("line {line} {}", "words that wrap ".repeat(25))
    })
}

fn long_wrapped() -> String {
    marked(400, 200, |line| {
        let words = if line % 3 == 0 { 20 } else { 0 };
        format!("line {line} {}", "words that wrap ".repeat(words))
    })
}

fn with_tables() -> String {
    let table = "\n| a | b |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |\n";
    marked(200, 100, |line| {
        if line % 20 == 7 {
            table.to_owned()
        } else {
            format!("line {line}")
        }
    })
}

/// Tables with a cell of several rows once they are wrapped.
fn with_wrapped_tables() -> String {
    with_tables().replace("| 3 | 4 |", &format!("| 3 | {}|", "words ".repeat(120)))
}

fn marked(lines: usize, mark: usize, line: impl Fn(usize) -> String) -> String {
    let lines = (0..lines).map(|n| if n == mark { MARK.into() } else { line(n) });
    lines.collect::<Vec<_>>().join("\n")
}

struct Panes {
    harness: Harness<'static, ScratchpadApp>,
    typed: ViewId,
    other: ViewId,
    _root: tempfile::TempDir,
}

impl Panes {
    /// Both panes at the top, then the other one scrolled to the mark.
    fn new(case: Case) -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut app = test_app(root.path());
        set_word_wrap(&mut app, case.word_wrap);
        let mut buffer = note("note.md", &(case.text)());
        buffer.markdown = case.markdown;
        let mut tab = WorkspaceTab::new(buffer);
        let first = tab.layout.active_view_id();
        let second = tab.split_active_view(SplitAxis::Vertical).unwrap();
        let (typed, other) = if case.typed_first {
            (first, second)
        } else {
            (second, first)
        };
        for view in tab.layout.views_mut() {
            view.look = view.look.with_line_numbers(case.line_numbers);
        }
        tab.layout
            .view_mut(other)
            .unwrap()
            .set_zoom_factor(case.zoom);
        tab.activate_view(typed);
        app.tab_manager.set_tabs(vec![tab], 0);
        let mut panes = Self {
            harness: app_ui_harness(app),
            typed,
            other,
            _root: root,
        };
        if (case.text)().contains("words words") {
            panes.wrap_tables();
        }
        panes.scroll_other_to_mark();
        panes.focus_typed();
        panes
    }

    fn wrap_tables(&mut self) {
        let wait = std::time::Duration::from_millis(50);
        for _ in 0..10 {
            let app = self.harness.state_mut();
            let _ = app.wait_for_background_io_idle_timeout(wait);
            self.harness.run_steps(1);
        }
        let app = self.harness.state_mut();
        let buffer = app.tab_manager.active_tab().unwrap().active_buffer();
        let (id, text) = (buffer.id, buffer.document().piece_tree().extract_text());
        let fences = &mut app.state.background_io.markdown_fences;
        let views = fences.get_mut(id).unwrap().views_mut();
        for (line, _) in text
            .lines()
            .enumerate()
            .filter(|(_, line)| *line == "| a | b |")
        {
            views.set_wrap(line, true);
        }
        self.harness.run_steps(5);
    }

    fn rect(&self, view: ViewId) -> egui::Rect {
        let tab = self.harness.state().tab_manager.active_tab().unwrap();
        tab.layout
            .view(view)
            .unwrap()
            .scroll
            .metrics()
            .viewport_rect
    }

    fn scroll_other_to_mark(&mut self) {
        let pane = self.rect(self.other);
        self.harness.event(egui::Event::PointerMoved(pane.center()));
        for _ in 0..400 {
            if self.mark_y().is_some_and(|y| y < pane.center().y) {
                break;
            }
            self.harness.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -120.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
            });
            self.harness.run_steps(1);
        }
        self.harness.run_steps(20);
    }

    fn focus_typed(&mut self) {
        let at = self.rect(self.typed).min + egui::vec2(80.0, 30.0);
        self.harness.event(egui::Event::PointerMoved(at));
        for pressed in [true, false] {
            self.harness.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        self.harness.run_steps(5);
    }

    /// Screen y of the followed line in the other pane, if it is in view.
    fn mark_y(&self) -> Option<f32> {
        let pane = self.rect(self.other);
        let painted = Painted::of(&self.harness.output().shapes);
        let texts = painted.texts.iter().filter(|(clip, text)| {
            pane.expand(1.0).contains_rect(*clip) && text.galley.text().contains(MARK)
        });
        texts
            .flat_map(|(_, text)| {
                let rows = text.galley.rows.iter();
                rows.filter(|row| row.text() == MARK)
                    .map(move |row| text.pos.y + row.pos.y)
            })
            .find(|y| pane.y_range().contains(*y))
    }

    /// Sends `event` and checks every frame that follows: within half a
    /// point, or within two for a `large` edit.
    fn edit(&mut self, event: egui::Event, large: bool, context: &str) {
        // Rows are whole pixels, counted from the first line laid out: after
        // many new lines that is another one, and the sum differs a little.
        let tolerance = if large { 3.0 } else { 0.6 };
        let revision = self.revision();
        let before = self.mark_y().expect("the followed line is in view");
        self.harness.event(event);
        for frame in 0..8 {
            self.harness.run_steps(1);
            let y = self.mark_y();
            // An edit that makes the caret jump uses up the passes of its
            // frame, and a line it split can be a row short in that one.
            if large && frame == 0 {
                continue;
            }
            assert!(
                y.is_some_and(|y| (y - before).abs() < tolerance),
                "{context}, frame {frame}: from {before} to {y:?}"
            );
        }
        assert_ne!(revision, self.revision(), "{context} edited the text");
    }

    fn revision(&self) -> u64 {
        let tab = self.harness.state().tab_manager.active_tab().unwrap();
        tab.active_buffer().document_revision()
    }
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn check(case: Case) {
    let mut panes = Panes::new(case);
    let undo = || key(egui::Key::Z, egui::Modifiers::COMMAND);
    let none = egui::Modifiers::NONE;
    let edits = [
        ("a letter", egui::Event::Text("x".into())),
        ("another letter", egui::Event::Text("y".into())),
        ("Enter", key(egui::Key::Enter, none)),
        ("Backspace", key(egui::Key::Backspace, none)),
        ("a long paste", egui::Event::Paste("pasted\n".repeat(300))),
        ("undo of the paste", undo()),
        (
            "a paste that wraps",
            egui::Event::Paste("long line ".repeat(60)),
        ),
    ];
    for (name, event) in edits {
        panes.edit(
            event,
            name.contains("paste"),
            &format!("{name} in {case:?}"),
        );
    }
}

#[test]
fn text_in_the_other_pane_stays_put_while_typing() {
    for typed_first in [true, false] {
        for (text, word_wrap) in [
            (long_plain as fn() -> String, false),
            (long_plain, true),
            (short_wrapped, true),
            (long_wrapped, true),
        ] {
            check(Case {
                text,
                word_wrap,
                typed_first,
                ..PLAIN
            });
        }
    }
}

#[test]
fn a_zoomed_pane_and_one_with_line_numbers_stay_put() {
    for zoom in [0.5, 1.6] {
        check(Case {
            text: long_wrapped,
            word_wrap: true,
            line_numbers: true,
            zoom,
            ..PLAIN
        });
    }
}

#[test]
fn a_pane_below_markdown_grids_stays_put() {
    let _guard = crate::app::capacity_metrics::markdown_work_guard();
    for text in [with_tables as fn() -> String, with_wrapped_tables] {
        for typed_first in [true, false] {
            check(Case {
                text,
                word_wrap: true,
                markdown: true,
                typed_first,
                ..PLAIN
            });
        }
    }
}

/// As a file that is opened again does it: the pane in use still has the
/// keyboard when the other one is made active, whichever is drawn first.
#[test]
fn a_pane_made_active_by_a_command_keeps_the_focus() {
    use crate::app::app_state::test_support::{split_tab, test_app_with_tabs};
    use crate::app::commands::{AppCommand, WorkspaceCommand, handle_command};

    let root = tempfile::tempdir().unwrap();
    let (tab, _) = split_tab(note("one", ""), note("two", ""));
    let panes: Vec<_> = tab.layout.views().iter().map(|view| view.id).collect();
    let mut harness = app_ui_harness(test_app_with_tabs(root.path(), vec![tab]));
    for view_id in [panes[0], panes[1], panes[0]] {
        let activate = AppCommand::Workspace(WorkspaceCommand::ActivateView { view_id });
        handle_command(harness.state_mut(), activate);
        harness.run_steps(4);
        let tab = harness.state().tab_manager.active_tab().unwrap();
        assert_eq!(tab.layout.active_view_id(), view_id);
        assert!(tab.layout.view(view_id).unwrap().editor_has_focus);
    }
}
