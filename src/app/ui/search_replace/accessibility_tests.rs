use super::show_search_strip;
use crate::app::{
    app_state::{
        ScratchpadApp,
        test_support::{
            FieldShot, apply_test_theme, assert_search_field_shots, field_looks, test_app,
            ui_harness,
        },
    },
    commands::{AppCommand, SearchCommand},
    domain::{BufferState, WorkspaceTab},
    ui::widget_ids,
};
use eframe::egui;
use egui_kittest::{Harness, kittest::Queryable};
use std::time::{Duration, Instant};

/// The search window, polling the search worker each frame, past first-frame layout.
pub(super) fn harness(size: egui::Vec2, app: ScratchpadApp) -> Harness<'static, ScratchpadApp> {
    ui_harness(size, app, |ui, app| {
        app.poll_search();
        show_search_strip(ui, app);
    })
}

#[test]
fn redesigned_fields_and_actions_are_named_and_replace_can_collapse() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    app.open_search_and_replace();
    let mut harness = harness(egui::vec2(1100.0, 1000.0), app);
    harness.get_by_role_and_label(egui::Role::TextInput, "Find");
    harness.get_by_role_and_label(egui::Role::TextInput, "Replace with");
    harness.get_by_role_and_label(egui::Role::Button, "Replace all included matches");
    harness
        .get_by_role_and_label(egui::Role::Button, "Hide replace")
        .click();
    harness.run_steps(3);
    assert!(
        harness
            .query_by_role_and_label(egui::Role::TextInput, "Replace with")
            .is_none()
    );
}

fn window_rect(harness: &Harness<'static, ScratchpadApp>) -> egui::Rect {
    let layer = widget_ids::area_layer_id(egui::Order::Foreground, "search_window");
    harness
        .ctx
        .memory(|m| m.area_rect(layer.id))
        .expect("search window is shown")
}

fn drag(harness: &mut Harness<'static, ScratchpadApp>, from: egui::Pos2, to: egui::Pos2) {
    for event in [
        egui::Event::PointerMoved(from),
        egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ] {
        harness.event(event);
        harness.step();
    }
    for step in 1..=8 {
        harness.event(egui::Event::PointerMoved(from.lerp(to, step as f32 / 8.0)));
        harness.step();
    }
    harness.event(egui::Event::PointerButton {
        pos: to,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.run_steps(3);
}

#[test]
fn resizing_cannot_wrap_or_overlap_the_header() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    app.open_search_and_replace();
    let mut harness = harness(egui::vec2(1100.0, 900.0), app);
    harness.run_steps(1);
    let before = window_rect(&harness);
    let corner = before.max - egui::vec2(3.0, 3.0);
    drag(
        &mut harness,
        corner,
        egui::pos2(before.left() + 40.0, corner.y),
    );
    let after = window_rect(&harness);
    assert!(
        after.width() < before.width(),
        "the corner drag should shrink the window"
    );

    let title = harness
        .get_by_role_and_label(egui::Role::Label, "Search")
        .rect();
    let mut previous_right = title.right();
    for scope in ["Selection", "File", "Tab", "All tabs", "Closed"] {
        let rect = harness.get_by_label(scope).rect();
        assert!(
            (rect.center().y - title.center().y).abs() < 4.0,
            "{scope} wrapped: {rect:?} vs title {title:?}"
        );
        assert!(
            rect.left() >= previous_right,
            "{scope} overlaps its neighbour"
        );
        assert!(rect.right() <= after.right(), "{scope} is clipped");
        previous_right = rect.right();
    }
}

pub(super) fn searched_app(root: &std::path::Path, lines: usize) -> ScratchpadApp {
    let mut app = test_app(root);
    let text = (0..lines)
        .map(|i| format!("line {i} has a needle"))
        .collect::<Vec<_>>()
        .join("\n");
    app.tab_manager.tabs.as_mut_slice()[0] =
        WorkspaceTab::new(BufferState::new("needles.txt".into(), text, None));
    settle_search(&mut app, "needle");
    app
}

/// Opens search for `query` and waits until its results are in.
pub(super) fn settle_search(app: &mut ScratchpadApp, query: &str) {
    for command in [
        SearchCommand::Open,
        SearchCommand::SetSearchQuery {
            query: query.into(),
        },
    ] {
        crate::app::commands::handle_command(app, AppCommand::Search(command));
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.state.search_state.runtime.searching || app.state.search_state.runtime.dirty {
        assert!(Instant::now() < deadline, "search did not settle");
        app.poll_search();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn find_focused(harness: &Harness<'static, ScratchpadApp>) -> bool {
    harness
        .get_by_role_and_label(egui::Role::TextInput, "Find")
        .is_focused()
}

fn list_focused(harness: &Harness<'static, ScratchpadApp>) -> bool {
    harness
        .get_by_role_and_label(egui::Role::ListBox, "Search results")
        .is_focused()
}

fn press(
    harness: &mut Harness<'static, ScratchpadApp>,
    modifiers: egui::Modifiers,
    key: egui::Key,
) {
    harness.key_press_modifiers(modifiers, key);
    harness.run_steps(3);
}

#[test]
fn arrows_move_between_find_and_the_results_list() {
    let root = tempfile::tempdir().unwrap();
    let mut harness = harness(egui::vec2(1100.0, 900.0), searched_app(root.path(), 5));
    assert!(find_focused(&harness));

    press(&mut harness, egui::Modifiers::NONE, egui::Key::ArrowDown);
    assert!(list_focused(&harness), "↓ in Find enters the results");
    let first = harness.state().search_active_match_index().unwrap();
    press(&mut harness, egui::Modifiers::NONE, egui::Key::ArrowDown);
    assert_eq!(harness.state().search_active_match_index(), Some(first + 1));
    assert!(list_focused(&harness), "moving keeps focus in the list");
    press(&mut harness, egui::Modifiers::NONE, egui::Key::End);
    assert_eq!(harness.state().search_active_match_index(), Some(4));
    press(&mut harness, egui::Modifiers::NONE, egui::Key::ArrowDown);
    assert_eq!(harness.state().search_active_match_index(), Some(4));
    press(&mut harness, egui::Modifiers::NONE, egui::Key::Home);
    assert_eq!(harness.state().search_active_match_index(), Some(0));
    press(&mut harness, egui::Modifiers::NONE, egui::Key::ArrowUp);
    assert!(find_focused(&harness), "↑ on the first row returns to Find");
}

#[test]
fn enter_in_the_results_list_goes_to_the_editor() {
    let root = tempfile::tempdir().unwrap();
    let mut harness = harness(egui::vec2(1100.0, 900.0), searched_app(root.path(), 5));
    press(&mut harness, egui::Modifiers::NONE, egui::Key::ArrowDown);
    press(&mut harness, egui::Modifiers::NONE, egui::Key::End);
    harness.state_mut().state.focus.clear();
    press(&mut harness, egui::Modifiers::NONE, egui::Key::Enter);
    let app = harness.state();
    let view = app
        .tab_manager
        .active_tab()
        .unwrap()
        .layout
        .active_view_id();
    assert_eq!(app.search_active_match_index(), Some(4));
    assert!(crate::app::app_state::workspace::should_focus_view(
        app, view
    ));
}

#[test]
fn alt_arrows_step_through_recent_searches_in_find() {
    use crate::app::app_state::search_state::recent::RecentSearch;
    let root = tempfile::tempdir().unwrap();
    let mut app = searched_app(root.path(), 5);
    app.state.search_state.recent = ["newest", "older"]
        .map(|query| RecentSearch {
            query: query.into(),
            regex: false,
            match_case: false,
            whole_word: false,
            ignore_accents: false,
        })
        .to_vec();
    let mut harness = harness(egui::vec2(1100.0, 900.0), app);
    press(&mut harness, egui::Modifiers::ALT, egui::Key::ArrowUp);
    assert_eq!(harness.state().state.search_state.query(), "newest");
    press(&mut harness, egui::Modifiers::ALT, egui::Key::ArrowUp);
    assert_eq!(harness.state().state.search_state.query(), "older");
    press(&mut harness, egui::Modifiers::ALT, egui::Key::ArrowDown);
    assert_eq!(harness.state().state.search_state.query(), "newest");
    assert!(find_focused(&harness));
}

#[test]
fn replace_all_review_replaces_the_footer_until_cancelled() {
    use crate::app::services::settings_store::ReviewThreshold;
    let root = tempfile::tempdir().unwrap();
    let mut app = searched_app(root.path(), 5);
    app.state.app_settings.search.review_matches_above = ReviewThreshold::Count(1);
    crate::app::app_state::search_state::api::set_search_replace_open(&mut app, true);
    let mut harness = harness(egui::vec2(1100.0, 900.0), app);
    harness.get_by_label("5 included");
    harness
        .get_by_role_and_label(egui::Role::Button, "Replace all included matches")
        .click();
    harness.run_steps(4);
    harness.get_by_label("Replace 5 matches in 1 file?");
    harness.get_by_role_and_label(egui::Role::Button, "Replace 5 in 1 file");
    assert!(harness.query_by_label_contains("Esc Close").is_none());

    harness
        .get_by_role_and_label(egui::Role::Button, "Cancel")
        .click();
    harness.run_steps(4);
    assert!(
        harness
            .query_by_label("Replace 5 matches in 1 file?")
            .is_none()
    );
    harness.get_by_label_contains("Esc Close");
    assert_eq!(harness.state().state.search_state.query(), "needle");
}

/// A query longer than the Find field.
const LONG_QUERY: &str =
    "a query far longer than the field it is typed into, so that the field scrolls it sideways";

/// The Find field's rect (min x, min y, width, height) at each scale, on one
/// line and on several. Beside it are five buttons.
const FIND_FIELDS: [((f32, bool), [f32; 4]); 4] = [
    ((1.0, false), [645.0, 123.21875, 213.9375, 20.4375]),
    ((1.0, true), [645.0, 119.4375, 213.9375, 61.3125]),
    ((1.5, false), [302.34375, 51.34375, 213.9375, 20.65625]),
    ((1.5, true), [302.34375, 47.65625, 213.9375, 61.3125]),
];

/// The Find field shows a magnifying glass at its start, empty, with a
/// query, with one longer than the field and with one on several lines (at
/// the start of the first), in both themes and at two scales; the Replace
/// field shows none; the Find field keeps its size and place.
#[test]
fn the_find_field_shows_a_magnifying_glass_before_its_hint_and_its_query() {
    let mut shots = Vec::new();
    for (scale, dark, query, shown) in field_looks(&[
        ("", "Find"),
        ("needle", "needle"),
        (LONG_QUERY, LONG_QUERY),
        ("first line\nsecond line", "first line"),
    ]) {
        let root = tempfile::tempdir().unwrap();
        let mut app = test_app(root.path());
        app.open_search_and_replace();
        app.set_search_query(query);
        let mut harness = harness(egui::vec2(1100.0, 900.0), app);
        harness.ctx.set_pixels_per_point(scale);
        apply_test_theme(&harness.ctx, dark);
        harness.run_steps(3);
        let lines = query.contains('\n');
        let role = if lines {
            egui::Role::MultilineTextInput
        } else {
            egui::Role::TextInput
        };
        let field = harness.get_by_role_and_label(role, "Find").rect();
        let background = harness.ctx.global_style().visuals.extreme_bg_color;
        let context = format!("{query:?} at x{scale}, dark {dark}");
        let shot = FieldShot::of(&harness, (scale, lines), context, field, shown, background);
        let icons = shot.painted.texts.iter();
        let icons = icons.filter(|(_, text)| text.galley.text() == egui_phosphor::MAGNIFYING_GLASS);
        assert_eq!(icons.count(), 1, "{}: Replace has none", shot.context);
        shots.push(shot);
    }
    assert_search_field_shots(&shots, &FIND_FIELDS);
}

#[test]
fn alt_shortcuts_do_not_type_their_letter_into_the_field() {
    use crate::app::app_state::SearchScope;
    let root = tempfile::tempdir().unwrap();
    let mut harness = harness(egui::vec2(1100.0, 900.0), searched_app(root.path(), 5));
    assert!(find_focused(&harness));
    for (key, text) in [
        (egui::Key::Num4, "4"),
        (egui::Key::A, "a"),
        (egui::Key::R, "r"),
        // Without effect on a regex.
        (egui::Key::A, "a"),
    ] {
        // As a window reports it: the key and then its text, in one frame.
        harness.input_mut().events.extend([
            egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::ALT,
            },
            egui::Event::Text(text.into()),
        ]);
        harness.run_steps(2);
    }
    harness.event(egui::Event::Text("s4".into()));
    harness.run_steps(2);
    let search = &harness.state().state.search_state;
    assert_eq!(search.query(), "needles4", "only what was typed");
    assert_eq!(search.scope(), SearchScope::AllOpenTabs);
    assert!(search.ignore_accents());
    assert_eq!(
        search.mode(),
        crate::app::services::search::SearchMode::Regex
    );
}
