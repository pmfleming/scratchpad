//! File-name rows in the search window: listed first, named, reached with the
//! keys, and never counted or stepped to as matches.
use super::accessibility_tests::{harness, settle_search};
use super::results::list_focus_id;
use crate::app::app_state::test_support::{named_tabs, test_app_with_tabs};
use crate::app::app_state::{ScratchpadApp, SearchScope};
use crate::app::commands::{AppCommand, SearchCommand};
use crate::app::domain::{BufferState, WorkspaceTab};
use eframe::egui;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

/// Three tabs searched for "needle" in All tabs with file names included:
/// one matches by name and text, one by name only, one by text only.
pub(super) fn names_app(root: &std::path::Path) -> ScratchpadApp {
    let mut tabs = named_tabs(&["needle-notes.md"]);
    let text = "a needle\nb needle\nc needle".to_owned();
    tabs.insert(
        0,
        WorkspaceTab::new(BufferState::new("needles.txt".into(), text, None)),
    );
    let other = "one needle".to_owned();
    tabs.push(WorkspaceTab::new(BufferState::new(
        "other.txt".into(),
        other,
        None,
    )));
    let mut app = test_app_with_tabs(root, tabs);
    app.state.app_settings.search.include_file_names = true;
    settle_search(&mut app, "needle");
    let scope = SearchScope::AllOpenTabs;
    let command = AppCommand::Search(SearchCommand::SetSearchScope { scope });
    crate::app::commands::handle_command(&mut app, command);
    settle_search(&mut app, "needle");
    app
}

fn rows(harness: &Harness<'static, ScratchpadApp>) -> Vec<String> {
    harness
        .get_all_by_role(egui::Role::ListBoxOption)
        .map(|node| node.accesskit_node().label().unwrap_or_default())
        .collect()
}

#[test]
fn name_rows_lead_the_list_and_the_summary_counts_them_apart() {
    let root = tempfile::tempdir().unwrap();
    let harness = harness(egui::vec2(1100.0, 1000.0), names_app(root.path()));
    let rows = rows(&harness);
    assert_eq!(
        rows[..3],
        [
            "File name · needles.txt · 3 matches",
            "File name · needle-notes.md · no text matches",
            "Line 1 · a needle · needles.txt",
        ]
    );
    assert_eq!(rows.len(), 6, "two names, four matches: {rows:?}");
    harness.get_by_label_contains("4 matches in 2 files · 2 file names");
    assert_eq!(harness.state().search_match_count(), 4);
}

fn active(app: &ScratchpadApp) -> (Option<usize>, Option<usize>, usize) {
    let results = &app.state.search_state.results;
    let tab = app.tab_manager.active_tab_index;
    (results.names.active, results.active_match_index, tab)
}

#[test]
fn keys_walk_over_name_rows_and_matches_alike_but_next_match_skips_names() {
    let root = tempfile::tempdir().unwrap();
    let mut harness = harness(egui::vec2(1100.0, 1000.0), names_app(root.path()));
    harness.ctx.memory_mut(|m| m.request_focus(list_focus_id()));
    harness.run_steps(2);
    let before = text_tab_caret(harness.state());
    // (key, (name hit, text match, active tab))
    for (step, (key, expected)) in [
        // Settling made the first match active: row 2.
        (egui::Key::ArrowUp, (Some(1), None, 1)),
        (egui::Key::ArrowUp, (Some(0), None, 0)),
        (egui::Key::ArrowDown, (Some(1), None, 1)),
        (egui::Key::ArrowDown, (None, Some(0), 0)),
        (egui::Key::End, (None, Some(3), 2)),
        (egui::Key::Home, (Some(0), None, 0)),
    ]
    .into_iter()
    .enumerate()
    {
        harness.key_press(key);
        harness.run_steps(2);
        assert_eq!(active(harness.state()), expected, "step {step}: {key:?}");
    }
    assert_eq!(
        text_tab_caret(harness.state()),
        before,
        "a name row leaves the caret alone"
    );
    // (what, command, whether handled, then (name hit, text match, active tab))
    for (label, command, handled, expected) in [
        (
            "next goes to a match",
            SearchCommand::NextSearchMatch,
            true,
            (None, Some(0), 0),
        ),
        (
            "a name hit",
            SearchCommand::ActivateSearchNameHit { hit_index: 1 },
            true,
            (Some(1), None, 1),
        ),
        (
            "a name hit that is not there",
            SearchCommand::ActivateSearchNameHit { hit_index: 9 },
            false,
            (Some(1), None, 1),
        ),
    ] {
        let app = harness.state_mut();
        let result = crate::app::commands::handle_command(app, AppCommand::Search(command));
        assert_eq!(result, handled, "{label}: handled");
        assert_eq!(active(app), expected, "{label}");
    }
}

/// The caret of the tab that matches by name only.
fn text_tab_caret(app: &ScratchpadApp) -> Option<crate::app::domain::CursorRange> {
    let tab = &app.tab_manager.tabs.as_slice()[1];
    tab.layout.active_view().and_then(|view| view.cursor_range)
}

#[test]
fn clicking_a_name_row_shows_its_file() {
    let root = tempfile::tempdir().unwrap();
    let mut harness = harness(egui::vec2(1100.0, 1000.0), names_app(root.path()));
    harness
        .get_by_label("File name · needle-notes.md · no text matches")
        .click();
    harness.run_steps(3);
    assert_eq!(active(harness.state()), (Some(1), None, 1));
}
