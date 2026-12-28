//! The "Table" group of the editor's context menu, through the whole app: a
//! right-click in a grid cell offers it and its commands edit the table;
//! with Markdown off, or outside a table, the menu is exactly as before and
//! Markdown off does no Markdown work.
use crate::app::app_state::test_support::buffer as active;
use crate::app::app_state::{
    ScratchpadApp,
    test_support::{app_ui_harness, test_app},
};
use crate::app::capacity_metrics::capacity_metrics_snapshot;
use crate::app::domain::markdown::FenceIndexStatus;
use crate::app::domain::{BufferState, WorkspaceTab};
use eframe::egui;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

const TEXT: &str = "| Name | Qty |\n|---|---|\n| a | 1 |\n| b | 2 |\n\nAfter the table.\n";

fn metrics_guard() -> crate::app::capacity_metrics::MetricsTestGuard {
    crate::app::capacity_metrics::markdown_work_guard()
}

/// The app with one tab holding [`TEXT`], Markdown on or off, its fence
/// index complete.
fn harness(root: &std::path::Path, markdown: bool) -> Harness<'static, ScratchpadApp> {
    harness_of(root, TEXT, markdown)
}

fn harness_of(
    root: &std::path::Path,
    text: &str,
    markdown: bool,
) -> Harness<'static, ScratchpadApp> {
    let mut app = test_app(root);
    let mut buffer = BufferState::new("table.md".into(), text.into(), None);
    buffer.markdown = markdown;
    app.tab_manager.set_tabs(vec![WorkspaceTab::new(buffer)], 0);
    let mut harness = app_ui_harness(app);
    if markdown {
        wait_for_index(&mut harness);
    }
    harness
}

fn wait_for_index(harness: &mut Harness<'_, ScratchpadApp>) {
    let started = std::time::Instant::now();
    while !index_complete(harness.state()) {
        assert!(started.elapsed().as_secs() < 20, "the fence index finished");
        let _ = harness
            .state_mut()
            .wait_for_background_io_idle_timeout(std::time::Duration::from_millis(50));
        harness.run();
    }
    harness.run();
}

fn index_complete(app: &ScratchpadApp) -> bool {
    let id = app.tab_manager.active_tab().unwrap().active_buffer().id;
    app.markdown_fence_index(id)
        .is_some_and(|index| index.status() == FenceIndexStatus::Complete)
}

fn text(harness: &Harness<'_, ScratchpadApp>) -> String {
    let tab = harness.state().tab_manager.active_tab().unwrap();
    tab.active_buffer().document().piece_tree().extract_text()
}

/// Right-clicks the editor in the row of text line `line` (a grid's hidden
/// delimiter line takes no row), a few points into it.
fn right_click_line(harness: &mut Harness<'_, ScratchpadApp>, line: usize) {
    let editor = harness.get_by_label("Editor: table.md").rect();
    let middle = {
        let tab = harness.state().tab_manager.active_tab().unwrap();
        let view = tab.layout.active_view().unwrap();
        let snapshot = view.latest_display_snapshot.as_ref().unwrap();
        let row = (0..snapshot.row_count())
            .map(crate::app::ui::scrolling::DisplayRow)
            .find(|row| snapshot.logical_line_for(*row) == Some(line as u32))
            .unwrap();
        snapshot.row_top(row).unwrap() + snapshot.row_height() * 0.5
    };
    let pos = editor.min + egui::vec2(12.0, middle);
    harness.hover_at(pos);
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    harness.run();
}

/// The labels of every button on screen, sorted.
fn button_labels(harness: &Harness<'_, ScratchpadApp>) -> Vec<String> {
    let mut labels: Vec<String> = harness
        .query_all_by_role(egui::Role::Button)
        .filter_map(|node| node.accesskit_node().label())
        .collect();
    labels.sort();
    labels
}

#[test]
fn a_right_click_in_a_grid_cell_offers_the_table_commands() {
    let _metrics = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let mut harness = harness(root.path(), true);
    right_click_line(&mut harness, 2);
    harness.get_by_label("Table").hover();
    harness.run();
    for label in [
        "Insert row above",
        "Insert row below",
        "Insert column left",
        "Insert column right",
        "Delete row",
        "Delete column",
    ] {
        harness.get_by_label(label);
    }
    harness.get_by_label("Insert row below").click();
    harness.run();
    assert_eq!(
        text(&harness),
        TEXT.replacen("| a | 1 |\n", "| a | 1 |\n|  |  |\n", 1)
    );
    assert!(harness.query_by_label("Undo").is_none(), "the menu closed");

    // On the header row, deleting the row is offered disabled.
    right_click_line(&mut harness, 0);
    harness.get_by_label("Table").hover();
    harness.run();
    assert!(
        harness
            .get_by_role_and_label(egui::Role::Button, "Delete row")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn the_menu_is_unchanged_with_markdown_off_and_outside_tables() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let root = tempfile::tempdir().unwrap();
    let mut off = harness(root.path(), false);
    let before = capacity_metrics_snapshot();
    right_click_line(&mut off, 2);
    off.run_steps(3);
    let after = capacity_metrics_snapshot();
    crate::profile::assert_no_markdown_work(&before, &after, "the menu with Markdown off");
    let off_labels = button_labels(&off);
    assert!(
        off_labels.iter().any(|label| label == "Undo"),
        "the menu is open"
    );
    assert!(!off_labels.iter().any(|label| label == "Table"));

    let root = tempfile::tempdir().unwrap();
    let mut outside = harness(root.path(), true);
    right_click_line(&mut outside, 5);
    assert_eq!(button_labels(&outside), off_labels, "outside the table");

    let root = tempfile::tempdir().unwrap();
    let mut inside = harness(root.path(), true);
    right_click_line(&mut inside, 3);
    let mut expected = off_labels;
    expected.push("Table".to_owned());
    expected.sort();
    assert_eq!(button_labels(&inside), expected, "in a cell: one more row");
}

/// Lines with pipes that are no grid: one item, that makes them one in one
/// undo step, disabled where they cannot be.
#[test]
fn lines_with_pipes_can_be_made_a_table() {
    let _metrics = metrics_guard();
    let before = "Kit.\n| Name | Qty\n|---|---|\n| a |\nAfter.\n\n    code | x\n";
    let after = "Kit.\n\n| Name | Qty |\n|---|---|\n| a |  |\n\nAfter.\n\n    code | x\n";
    let root = tempfile::tempdir().unwrap();
    let mut harness = harness_of(root.path(), before, true);
    let open_table_menu = |harness: &mut Harness<'_, ScratchpadApp>, line| {
        right_click_line(harness, line);
        harness.get_by_label("Table").hover();
        harness.run();
    };
    open_table_menu(&mut harness, 3);
    harness.get_by_label("Make this a table").click();
    harness.run();
    assert_eq!(text(&harness), after);
    assert!(harness.query_by_label("Undo").is_none(), "the menu closed");

    open_table_menu(&mut harness, 2);
    harness.get_by_label("Insert row below");
    assert!(harness.query_by_label("Make this a table").is_none());
    harness.get_by_label("Undo").click();
    harness.run();
    assert_eq!(text(&harness), before, "one undo step");

    // A grid can be made plain text, and that a table again.
    let mut harness = harness_of(root.path(), TEXT, true);
    open_table_menu(&mut harness, 2);
    harness.get_by_label("Make this plain text").click();
    harness.run();
    let plain = TEXT.replacen("|---", "\\|---", 1);
    assert_eq!(text(&harness), plain);
    wait_for_index(&mut harness);
    open_table_menu(&mut harness, 2);
    assert!(harness.query_by_label("Insert row below").is_none());
    harness.get_by_label("Make this a table").click();
    harness.run();
    assert_eq!(text(&harness), TEXT);

    let mut harness = harness_of(root.path(), "```\n| a |\n```\n", true);
    open_table_menu(&mut harness, 1);
    let item = harness.get_by_role_and_label(egui::Role::Button, "Make this a table");
    assert!(item.accesskit_node().is_disabled());
}

/// Text the menu inserts with the caret in a grid cell follows table rules
/// at any size: text too large to write on the UI thread is queued as cell
/// text (one line, pipes escaped), never as plain text.
#[test]
fn a_large_menu_insert_in_a_cell_is_queued_as_cell_text() {
    let _metrics = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let mut harness = harness(root.path(), true);
    {
        let tab = harness.state_mut().tab_manager.active_tab_mut().unwrap();
        let view_id = tab.layout.active_view_id;
        let (buffer, view) = tab.buffer_and_view_mut(view_id).unwrap();
        let caret = crate::app::domain::CursorRange::one(crate::app::domain::CharCursor::new(2));
        view.set_cursor_range_anchored(buffer, caret);
    }
    harness.run();
    let inserted = "x|y\n".repeat(crate::app::domain::buffer::BULK_TEXT_BYTES / 4 + 1);
    assert!(
        crate::app::app_state::workspace::editing::insert_text_in_active_view(
            harness.state_mut(),
            &inserted,
        )
    );
    let started = std::time::Instant::now();
    while active(harness.state()).is_preparing_text() {
        assert!(started.elapsed().as_secs() < 20, "the insert was prepared");
        let _ = harness
            .state_mut()
            .wait_for_background_io_idle_timeout(std::time::Duration::from_millis(50));
        harness.run();
    }
    let written = "x\\|y ".repeat(crate::app::domain::buffer::BULK_TEXT_BYTES / 4 + 1);
    assert_eq!(
        text(&harness),
        format!("| {written}Name | Qty |\n{}", &TEXT[15..])
    );
}

/// Wrapping a table and resetting its columns through the menu changes
/// neither the text nor its history, and the columns the table keeps keep
/// their widths when one is added or deleted.
#[test]
fn the_menu_changes_how_a_table_is_shown() {
    let _metrics = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let words = TEXT.replace("| b |", &format!("| {} |", "words ".repeat(80)));
    let mut harness = harness_of(root.path(), &words, true);
    let choose = |harness: &mut Harness<'_, ScratchpadApp>, label: &str| {
        right_click_line(harness, 2);
        harness.get_by_label("Table").hover();
        harness.run();
        harness.get_by_label(label).click();
        harness.run();
        assert!(harness.query_by_label("Undo").is_none(), "the menu closed");
    };
    let shown = |harness: &mut Harness<'_, ScratchpadApp>, columns: usize| {
        let id = active(harness.state()).id;
        let fences = &mut harness.state_mut().state.background_io.markdown_fences;
        let view = fences.get_mut(id).unwrap().views().get(0);
        (
            view.is_some_and(|view| view.wrap() == Some(true)),
            view.map_or_default(|view| view.widths(columns).to_vec()),
        )
    };
    let tall = |harness: &Harness<'_, ScratchpadApp>| {
        let tab = harness.state().tab_manager.active_tab().unwrap();
        let grids = tab.layout.active_view().unwrap().drawn_grids.as_ref();
        grids.unwrap().1.has_tall_lines()
    };
    assert!(tall(&harness), "word wrap wraps tables too");
    let depth = active(harness.state()).document().operation_undo_depth();
    choose(&mut harness, "Stop wrapping table");
    assert!(!tall(&harness));
    choose(&mut harness, "Wrap table to view");
    assert_eq!(shown(&mut harness, 2), (true, vec![]));
    assert!(tall(&harness));
    let id = active(harness.state()).id;
    let set = |harness: &mut Harness<'_, ScratchpadApp>| {
        let fences = &mut harness.state_mut().state.background_io.markdown_fences;
        let views = fences.get_mut(id).unwrap().views_mut();
        views.set_widths(0, 2, [(0, Some(0.2)), (1, Some(0.3))]);
        harness.run();
    };
    set(&mut harness);
    choose(&mut harness, "Reset column width");
    assert_eq!(shown(&mut harness, 2), (true, vec![None, Some(0.3)]));
    choose(&mut harness, "Reset all column widths");
    assert_eq!(shown(&mut harness, 2), (true, vec![]));
    choose(&mut harness, "Stop wrapping table");
    assert_eq!(shown(&mut harness, 2), (false, vec![]));
    assert!(!tall(&harness), "as it was");
    assert_eq!(text(&harness), words);
    assert_eq!(
        active(harness.state()).document().operation_undo_depth(),
        depth
    );
    assert!(!active(harness.state()).is_dirty);

    set(&mut harness);
    choose(&mut harness, "Insert column right");
    let inserted = vec![Some(0.2), None, Some(0.3)];
    assert_eq!(shown(&mut harness, 3), (false, inserted));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(text(&harness), words);
    assert_eq!(shown(&mut harness, 2), (false, vec![Some(0.2), Some(0.3)]));
    choose(&mut harness, "Delete column");
    assert_eq!(shown(&mut harness, 1), (false, vec![Some(0.3)]));
}
