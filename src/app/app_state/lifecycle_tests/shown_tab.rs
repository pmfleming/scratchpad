//! A tab that is selected while the store does not deliver its text: the window
//! goes on, and what the user does meanwhile is kept for the text.
use super::{BufferState, ScratchpadApp, SessionStore, WorkspaceTab};
use crate::app::app_state::PendingBackgroundAction;
use crate::app::app_state::test_support::{
    Painted, app_ui_harness, logic, note, partly_loaded_app, split_tab, wait_for_background_io,
};
use crate::app::commands::{AppCommand, WorkspaceCommand, handle_command};
use crate::app::domain::{CursorRange, SplitAxis};
use crate::app::services::background_io::BackgroundIoResult;
use eframe::egui;
use egui_kittest::Harness;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

/// A window with a loaded tab in front of those a test gives it, whose store
/// is busy until it is released.
struct Window {
    _root: tempfile::TempDir,
    store: SessionStore,
    busy: Option<Sender<()>>,
    harness: Harness<'static, ScratchpadApp>,
}

impl Window {
    fn new(unloaded: impl IntoIterator<Item = WorkspaceTab>) -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut tabs = vec![WorkspaceTab::new(note("front", "in front"))];
        tabs.extend(unloaded);
        let mut app = partly_loaded_app(root.path(), tabs, 1);
        app.state.background_io.shown_tab_patience = Duration::ZERO;
        let store = app.state.persistence.session_store.clone();
        let mut window = Self {
            _root: root,
            harness: app_ui_harness(app),
            store,
            busy: None,
        };
        window.frames(2);
        window.busy = Some(window.store.hold_writer_for_test());
        window
    }

    fn notes(texts: &[&str]) -> Self {
        Self::new(texts.iter().map(|text| WorkspaceTab::new(note(text, text))))
    }

    /// Whole frames, as the window runs them.
    fn frames(&mut self, count: usize) {
        let ctx = self.harness.ctx.clone();
        for _ in 0..count {
            let _ = logic(self.app(), &ctx, &egui::RawInput::default());
            self.harness.run_steps(1);
        }
    }

    fn app(&mut self) -> &mut ScratchpadApp {
        self.harness.state_mut()
    }

    fn run(&mut self, command: WorkspaceCommand) {
        handle_command(self.app(), AppCommand::Workspace(command));
    }

    fn select(&mut self, index: usize) {
        self.run(WorkspaceCommand::ActivateTab { index });
        self.frames(2);
    }

    fn type_text(&mut self, text: &str) {
        self.harness.event(egui::Event::Text(text.into()));
        self.frames(1);
    }

    fn says_loading(&self) -> bool {
        let painted = Painted::of(&self.harness.output().shapes);
        painted.text("Loading text…").is_some()
    }

    fn tab(&self, index: usize) -> &WorkspaceTab {
        &self.harness.state().tab_manager.tabs[index]
    }

    fn text(&self, index: usize) -> String {
        self.tab(index).active_buffer().text()
    }

    fn is_unloaded(&self, index: usize) -> bool {
        let tabs = &self.harness.state().tab_manager;
        tabs.cold_session_tabs().contains_key(&index)
    }

    /// Lets the store go on and runs frames until `done`.
    #[track_caller]
    fn deliver_until(&mut self, done: impl Fn(&Self) -> bool) {
        self.busy = None;
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(Instant::now() < deadline, "the text did not come");
            std::thread::sleep(Duration::from_millis(2));
            self.frames(1);
        }
    }

    /// The request for the text of the tab that is shown, and no other.
    fn request(&mut self) -> u64 {
        let pending = &self.app().state.background_io.pending_background_actions;
        let mut shown = pending.iter().filter(|(_, action)| {
            matches!(action, PendingBackgroundAction::HydrateSessionTab(tab) if !tab.progressive)
        });
        let (id, _) = shown.next().unwrap();
        assert!(shown.next().is_none(), "asked for twice");
        *id
    }
}

#[test]
fn the_window_goes_on_while_the_text_of_a_selected_tab_is_loaded() {
    let mut window = Window::notes(&["one", "two"]);
    window.select(1);
    assert!(window.is_unloaded(1) && window.says_loading());
    // Away and back again asks for nothing more.
    window.select(0);
    assert!(!window.says_loading());
    window.select(1);
    window.request();

    window.type_text("a");
    window.type_text("b");
    assert_eq!(window.text(1), "", "the stand-in takes no text");
    window.deliver_until(|window| window.text(1) == "abone");
    window.frames(2);
    assert!(!window.says_loading() && !window.is_unloaded(1));
    assert!(window.tab(1).active_buffer().is_dirty);
    window.type_text("c");
    assert_eq!(window.text(1), "abcone");
    assert!(window.is_unloaded(2), "the others were not asked for");
}

#[test]
fn a_text_that_is_there_soon_is_shown_without_a_frame_without_it() {
    let mut window = Window::notes(&["one"]);
    window.busy = None;
    window.app().state.background_io.shown_tab_patience = Duration::from_secs(20);
    window.run(WorkspaceCommand::ActivateTab { index: 1 });
    assert_eq!(window.text(1), "one");
    let background = &window.app().state.background_io;
    assert!(!background.has_pending_session_hydration());
}

#[test]
fn input_goes_to_the_text_when_the_tab_is_left_before_it_is_loaded() {
    let mut window = Window::notes(&["one"]);
    window.select(1);
    window.type_text("a");
    window.select(0);
    window.deliver_until(|window| !window.is_unloaded(1));
    assert_eq!(window.text(1), "one", "typed text waits for its view");
    window.select(1);
    assert_eq!(window.text(1), "aone");
    assert_eq!(window.text(0), "in front");
}

#[test]
fn a_text_that_cannot_be_read_is_reported_and_takes_no_input() {
    let mut window = Window::notes(&["one"]);
    let (answers, rx) = channel();
    window.app().state.background_io.rx = rx;
    window.select(1);
    window.type_text("lost");
    let failed = BackgroundIoResult::SessionTabHydrated {
        request_id: window.request(),
        tab_index: 1,
        result: Err("damaged".into()),
    };
    answers.send(failed).unwrap();
    window.frames(2);
    assert!(window.app().state.status.current.is_some());
    assert!(window.is_unloaded(1) && !window.says_loading());
    window.type_text("lost");
    let view = window.tab(1).layout.active_view().unwrap();
    assert!(view.deferred_editor_events.is_empty(), "nothing waits");

    // It is asked for again when it is selected again.
    window.busy = None;
    window.app().state.background_io.shown_tab_patience = Duration::from_secs(20);
    window.select(0);
    window.select(1);
    assert_eq!(window.text(1), "one");
}

#[test]
fn a_view_chosen_before_the_text_is_there_stays_the_active_one() {
    let (tab, second) = split_tab(note("one", "one"), note("two", "two"));
    let views = tab.layout.views().iter().map(|view| view.id);
    let other = views.into_iter().find(|&view| view != second).unwrap();
    let mut window = Window::new([tab]);
    window.select(1);
    window.run(WorkspaceCommand::ActivateView { view_id: other });
    window.frames(2);
    window.type_text("a");
    window.deliver_until(|window| !window.is_unloaded(1));
    window.frames(2);
    assert_eq!(window.tab(1).layout.active_view_id(), other);
    assert_eq!(window.text(1), "aone");
}

#[test]
fn a_change_to_the_layout_is_made_to_the_loaded_tab() {
    let mut window = Window::notes(&["one"]);
    window.select(1);
    window.busy = None;
    window.run(WorkspaceCommand::SplitActiveView {
        axis: SplitAxis::Vertical,
        new_view_first: false,
        ratio: 0.5,
    });
    assert_eq!(window.text(1), "one");
    wait_for_background_io(window.app());
    window.frames(2);
    assert_eq!(window.tab(1).layout.leaf_count(), 2);
}

#[test]
fn a_tab_is_shown_at_its_caret_after_its_stand_in() {
    let shown = |delayed: bool| {
        let lines: Vec<_> = (0..4000).map(|line| format!("line {line}")).collect();
        let mut tab = WorkspaceTab::new(note("long", &lines.join("\n")));
        tab.layout.views_mut()[0].cursor_range = Some(CursorRange::two(30_000, 30_000));
        let mut window = Window::new([tab]);
        if delayed {
            window.select(1);
            assert!(window.says_loading());
        }
        window.busy = None;
        window.deliver_until(|window| !delayed || !window.is_unloaded(1));
        window.app().state.background_io.shown_tab_patience = Duration::from_secs(20);
        window.select(1);
        window.frames(4);
        let painted = Painted::of(&window.harness.output().shapes);
        let shown = painted.text("line ").unwrap();
        (shown.pos, shown.galley.text().to_owned())
    };
    let at_once = shown(false);
    assert!(!at_once.1.starts_with("line 0\n"), "{}", at_once.1);
    assert_eq!(shown(true), at_once);
}

#[test]
fn closing_a_tab_does_not_wait_for_the_text_of_the_next() {
    let mut window = Window::notes(&["one"]);
    window.busy = None;
    // The close itself is saved first.
    let store = window.store.clone();
    let tabs = &mut window.app().tab_manager;
    assert_eq!(tabs.active_tab_index, 0);
    let busy = store.hold_writer_for_test();
    crate::app::app_state::workspace::lifecycle::close_tabs_internal(window.app(), &[0]);
    window.frames(2);
    assert!(window.is_unloaded(0) && window.says_loading());
    drop(busy);
    window.deliver_until(|window| window.text(0) == "one");
}

/// The tabs that load one after another go on beside the one that is shown.
#[test]
fn the_other_tabs_load_while_the_selected_one_is_on_its_way() {
    let mut window = Window::notes(&["one", "two", "three"]);
    window.select(2);
    window.app().queue_next_progressive_session_hydration();
    window.request();
    window.deliver_until(|window| (1..4).all(|index| !window.is_unloaded(index)));
    let texts: Vec<_> = (1..4).map(|index| window.text(index)).collect();
    assert_eq!(texts, ["one", "two", "three"]);
}

#[test]
fn a_markdown_text_is_indexed_when_it_is_there() {
    let _guard = crate::app::capacity_metrics::markdown_work_guard();
    let mut buffer = BufferState::new("notes.md".into(), "```\ncode\n```\n".into(), None);
    buffer.markdown = true;
    let id = buffer.id;
    let mut window = Window::new([WorkspaceTab::new(buffer)]);
    window.select(1);
    let fences = &window.app().state.background_io.markdown_fences;
    assert!(!fences.contains(id), "its text is not there");
    window.deliver_until(|window| !window.is_unloaded(1));
    window.frames(3);
    let fences = &window.app().state.background_io.markdown_fences;
    assert!(fences.contains(id));
}
