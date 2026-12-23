//! The Closed scope, driven with the keyboard and the mouse.
use super::accessibility_tests::settle_search;
use crate::app::app_state::SearchScope;
use crate::app::app_state::test_support::{
    Painted, app_ui_harness, buffer, close_tab, note, test_app, wait_for_background_io,
};
use crate::app::domain::WorkspaceTab;
use crate::app::services::session_manager::persist_session_now;
use eframe::egui;
use egui_kittest::{Harness, kittest::Queryable};
use std::time::{Duration, Instant};

type App = crate::app::app_state::ScratchpadApp;

fn settle(harness: &mut Harness<'static, App>) {
    let started = Instant::now();
    loop {
        harness.run_steps(1);
        let runtime = &harness.state().state.search_state.runtime;
        if !runtime.searching && !runtime.dirty {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.run_steps(3);
}

fn says(harness: &Harness<'static, App>, text: &str) -> bool {
    let painted = Painted::of(&harness.output().shapes);
    let mut texts = painted.texts.iter();
    texts.any(|(_, shape)| shape.galley.text().contains(text))
}

#[test]
fn closed_documents_are_searched_and_opened_from_the_keyboard() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    let closed = note("shopping", "bread\na needle\nanother needle\n");
    let tabs = vec![
        WorkspaceTab::new(closed),
        WorkspaceTab::new(note("open.txt", "nothing")),
    ];
    app.tab_manager.set_tabs(tabs, 0);
    persist_session_now(&mut app).unwrap();
    close_tab(&mut app, 0);
    settle_search(&mut app, "needle");
    let mut harness = app_ui_harness(app);
    harness.run_steps(3);
    harness.key_press_modifiers(egui::Modifiers::ALT, egui::Key::Num5);
    harness.run_steps(2);
    let scope = harness.state().state.search_state.scope();
    assert_eq!(scope, SearchScope::ClosedDocuments);
    settle(&mut harness);
    assert!(says(&harness, "2 matches in 1 of 1 closed document"));
    assert!(says(&harness, "shopping · closed "));

    // Closing the tab before gave the editor focus.
    harness
        .get_by_role_and_label(egui::Role::TextInput, "Find")
        .focus();
    harness.run_steps(2);
    harness.key_press(egui::Key::ArrowDown);
    harness.run_steps(3);
    harness.key_press(egui::Key::ArrowDown);
    harness.run_steps(3);
    let active = harness.state().state.search_state.closed.active;
    assert_eq!(active, Some(1), "Down enters the list and moves in it");
    assert_eq!(harness.state().tab_manager.tabs.len(), 1, "opens nothing");
    harness.key_press(egui::Key::Enter);
    harness.run_steps(2);
    wait_for_background_io(harness.state_mut());
    harness.run_steps(3);
    assert_eq!(buffer(harness.state()).name, "shopping");
    let tab = harness.state().tab_manager.active_tab().unwrap();
    let cursor = tab.layout.active_view().unwrap().cursor_range.unwrap();
    assert_eq!(cursor.sorted_indices(), (23, 29));
}

#[test]
fn replace_says_why_it_is_not_offered() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    app.open_search_and_replace();
    app.set_search_scope(SearchScope::ClosedDocuments);
    let mut harness = app_ui_harness(app);
    harness.run_steps(3);
    assert!(says(&harness, "Open a match first."));
    assert!(says(&harness, "Type to search the documents you closed."));
    let replace_all = harness.query_by_label("Replace all included matches");
    assert!(replace_all.is_none());
}
