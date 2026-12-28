//! The end of a file: a view scrolls until three blank rows are below the
//! last line, and no farther, however the lines wrap.
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::settings_controller::set_word_wrap;
use crate::app::app_state::test_support::{Painted, app_ui_harness, note, test_app};
use crate::app::capacity_metrics::{MetricsTestGuard, markdown_work_guard};
use crate::app::domain::{EditorViewState, WorkspaceTab};
use eframe::egui;
use egui_kittest::Harness;
use std::fmt::Write as _;

pub(super) const LAST: &str = "last line";

/// `lines` lines, of which those `wraps` picks take `words` times three
/// words, and then the last one.
fn text(lines: usize, words: usize, wraps: impl Fn(usize) -> bool) -> String {
    let mut text = String::new();
    for line in 0..lines {
        let words = if wraps(line) { words } else { 0 };
        let _ = writeln!(text, "line {line} {}", "words that wrap ".repeat(words));
    }
    text + LAST
}

/// Long lines that end some way before the end of the file.
fn wrapped_in_the_middle() -> String {
    text(84, 25, |line| (30..66).contains(&line) && line % 2 == 0)
}

fn texts() -> [(&'static str, String); 6] {
    let table = "| a | b |\n|---|---|\n| 1 | 2 |\n\n";
    let above = wrapped_in_the_middle().replace(LAST, "");
    let tables = format!("{above}\n{}{LAST}", table.repeat(12));
    [
        ("wrapped in the middle", wrapped_in_the_middle()),
        ("plain", text(200, 0, |_| false)),
        ("wrapped to the end", text(120, 25, |line| line % 3 == 0)),
        ("few lines, very long", text(12, 120, |_| true)),
        ("one very long line", text(150, 300, |line| line == 100)),
        ("tables", tables),
    ]
}

pub(super) struct Pane {
    pub(super) harness: Harness<'static, ScratchpadApp>,
    _root: tempfile::TempDir,
    /// Held where the text has tables: drawing those is counted.
    _metrics: Option<MetricsTestGuard>,
}

impl Pane {
    pub(super) fn new(text: &str, line_numbers: bool) -> Self {
        let markdown = text.contains("|---|");
        let metrics = markdown.then(markdown_work_guard);
        let root = tempfile::tempdir().unwrap();
        let mut app = test_app(root.path());
        set_word_wrap(&mut app, true);
        let mut buffer = note("note.md", text);
        buffer.markdown = markdown;
        let mut tab = WorkspaceTab::new(buffer);
        for view in tab.layout.views_mut() {
            view.look = view.look.with_line_numbers(line_numbers);
        }
        app.tab_manager.set_tabs(vec![tab], 0);
        let mut harness = app_ui_harness(app);
        harness.run_steps(5);
        Self {
            harness,
            _root: root,
            _metrics: metrics,
        }
    }

    pub(super) fn view(&self) -> &EditorViewState {
        let tab = self.harness.state().tab_manager.active_tab().unwrap();
        tab.layout.view(tab.layout.active_view_id()).unwrap()
    }

    pub(super) fn rect(&self) -> egui::Rect {
        self.view().scroll.metrics().viewport_rect
    }

    pub(super) fn row_height(&self) -> f32 {
        self.view().scroll.metrics().row_height
    }

    pub(super) fn frame(&mut self, event: egui::Event) {
        self.harness.event(event);
        self.harness.run_steps(1);
    }

    pub(super) fn point_at(&mut self, at: egui::Pos2) {
        self.frame(egui::Event::PointerMoved(at));
    }

    pub(super) fn button(&mut self, pos: egui::Pos2, pressed: bool) {
        self.frame(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }

    pub(super) fn wheel(&mut self, y: f32) {
        self.frame(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, y),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Trackpad,
        });
    }

    pub(super) fn key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        self.frame(egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        });
    }

    /// How far the bottom of the last line is above the pane's bottom, if
    /// the line is laid out; negative below the pane.
    pub(super) fn room_below(&self) -> Option<f32> {
        let painted = Painted::of(&self.harness.output().shapes);
        let rows = painted.texts.iter().flat_map(|(_, text)| {
            let rows = text.galley.rows.iter();
            rows.filter(|row| row.text() == LAST)
                .map(move |row| text.pos.y + row.rect().bottom())
        });
        let bottom = rows.max_by(f32::total_cmp)?;
        Some(self.rect().bottom() - bottom)
    }

    /// The room the end of the text may leave: three rows, the pane's
    /// padding, and less than a row for rounding.
    pub(super) fn most_room(&self) -> f32 {
        let gutter = self.harness.state().state.app_settings.editor_gutter();
        f32::from(gutter) + 4.0 * self.row_height()
    }

    pub(super) fn assert_not_past_the_end(&self, context: &str) {
        let room = self.room_below();
        assert!(
            room.is_none_or(|room| room <= self.most_room()),
            "{context}: {room:?} below the text"
        );
    }

    pub(super) fn assert_at_the_end(&self, context: &str) {
        self.assert_not_past_the_end(context);
        let room = self.room_below();
        assert!(
            room.is_some_and(|room| room >= -1.0),
            "{context}: the last line is cut off, {room:?}"
        );
    }

    /// Scrolled as far as it goes: three blank rows below the last line.
    pub(super) fn assert_scrolled_out(&self, context: &str) {
        self.assert_not_past_the_end(context);
        let room = self.room_below();
        let tail = 3.0 * self.row_height() - 1.0;
        assert!(
            room.is_some_and(|room| room >= tail),
            "{context}: less than three rows below the text, {room:?}"
        );
    }

    pub(super) fn assert_holds_still(&mut self, context: &str) {
        let offset = |pane: &Self| {
            let tab = pane.harness.state().tab_manager.active_tab().unwrap();
            let offset = pane
                .view()
                .editor_pixel_offset_resolved(tab.active_buffer());
            (offset.y, pane.room_below())
        };
        let (held, room) = offset(self);
        for frame in 0..4 {
            self.harness.run_steps(1);
            let (now, room_now) = offset(self);
            let text_moved = room.zip(room_now).map_or(0.0, |(a, b)| (a - b).abs());
            assert!(
                (now - held).abs() < 0.5 && text_moved < 0.5,
                "{context}, frame {frame}: from {held}, {room:?} to {now}, {room_now:?}"
            );
        }
    }

    pub(super) fn wheel_to_the_end(&mut self, step: f32, context: &str) {
        self.point_at(self.rect().center());
        let mut still = 0;
        for frame in 0..2_000 {
            let before = self.room_below();
            self.wheel(-step);
            self.assert_not_past_the_end(&format!("{context}, frame {frame}"));
            still = if before.is_some() && before == self.room_below() {
                still + 1
            } else {
                0
            };
            if still == 5 {
                return;
            }
        }
        panic!("{context}: the view does not come to rest");
    }
}

#[test]
fn the_wheel_stops_three_rows_below_the_last_line() {
    for (name, text) in texts() {
        for (step, line_numbers) in [(120.0, false), (900.0, true)] {
            let context = format!("{name}, {step} a frame");
            let mut pane = Pane::new(&text, line_numbers);
            pane.wheel_to_the_end(step, &context);
            pane.assert_scrolled_out(&context);
            // And again, having been farther up.
            for _ in 0..12 {
                pane.wheel(150.0);
            }
            pane.wheel_to_the_end(step, &context);
            pane.assert_scrolled_out(&context);
        }
    }
}

/// The pointer held still on the scrollbar, and then let go, the view keeps
/// its place at every position.
#[test]
fn a_scrollbar_dragged_to_the_bottom_holds_still_at_the_end() {
    for (name, text) in texts() {
        let mut pane = Pane::new(&text, false);
        let rect = pane.rect();
        let x = rect.right() + 3.0;
        let mut at = egui::pos2(x, rect.top() + 6.0);
        pane.point_at(at);
        pane.button(at, true);
        for step in 1..=40 {
            at.y = rect.top() + rect.height() * step as f32 / 40.0;
            pane.point_at(at);
            pane.harness.run_steps(4);
            pane.assert_holds_still(&format!("{name}, step {step}"));
            pane.assert_not_past_the_end(name);
            if step % 8 == 0 {
                pane.button(at, false);
                pane.assert_holds_still(&format!("{name}, let go at step {step}"));
                pane.button(at, true);
            }
        }
        pane.point_at(egui::pos2(x, rect.bottom() + 40.0));
        pane.harness.run_steps(4);
        pane.assert_scrolled_out(name);
    }
}

#[test]
fn deleted_text_leaves_no_room_to_scroll_into() {
    let mut pane = Pane::new(&text(400, 0, |_| false), false);
    let at = pane.rect().center();
    pane.point_at(at);
    pane.button(at, true);
    pane.button(at, false);
    pane.key(egui::Key::A, egui::Modifiers::COMMAND);
    let short = text(60, 0, |_| false);
    pane.frame(egui::Event::Paste(short));
    pane.harness.run_steps(5);
    pane.wheel_to_the_end(300.0, "after the paste");
    pane.assert_scrolled_out("after the paste");
}

/// New lines at the end move the line every slice there starts at.
#[test]
fn typing_at_the_end_keeps_the_view_at_the_end() {
    let mut pane = Pane::new(&wrapped_in_the_middle(), false);
    let at = pane.rect().center();
    pane.point_at(at);
    pane.button(at, true);
    pane.button(at, false);
    pane.key(egui::Key::End, egui::Modifiers::COMMAND);
    pane.harness.run_steps(5);
    pane.assert_at_the_end("Ctrl+End");
    for line in 0..30 {
        pane.key(egui::Key::Enter, egui::Modifiers::NONE);
        pane.frame(egui::Event::Text(LAST.into()));
        for frame in 0..4 {
            pane.assert_at_the_end(&format!("line {line}, frame {frame}"));
            pane.harness.run_steps(1);
        }
    }
}

#[test]
fn text_that_fits_the_pane_does_not_scroll() {
    let mut pane = Pane::new(&text(20, 0, |_| false), false);
    let before = pane.room_below();
    pane.point_at(pane.rect().center());
    for _ in 0..5 {
        pane.wheel(-300.0);
    }
    assert!(before.is_some());
    assert_eq!(before, pane.room_below());
}
