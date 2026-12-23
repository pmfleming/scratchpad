//! "Close" in the editor's context menu: what it says and does with one
//! pane, with several, and with a file shown twice.
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::{app_ui_harness, note, split_tab, test_app};
use crate::app::domain::{PaneClosing, SplitAxis, ViewId, WorkspaceTab};
use eframe::egui;
use egui_kittest::{Harness, kittest::Queryable};

/// One file in one pane, a file in each of two panes, and a third pane
/// showing the second file again.
fn tabs() -> [(WorkspaceTab, PaneClosing, &'static str); 3] {
    let single = WorkspaceTab::new(note("one.txt", "one"));
    let (two, _) = split_tab(note("one.txt", "one"), note("two.txt", "two"));
    let mut shown_twice = two.clone();
    shown_twice.split_active_view(SplitAxis::Vertical).unwrap();
    [
        (single, PaneClosing::File, "Close one.txt"),
        (two, PaneClosing::PaneAndFile, "Close pane and two.txt"),
        (
            shown_twice,
            PaneClosing::Pane,
            "Close pane (two.txt stays open in another pane)",
        ),
    ]
}

fn pane_center(harness: &Harness<'_, ScratchpadApp>, view: ViewId) -> egui::Pos2 {
    let tab = harness.state().tab_manager.active_tab().unwrap();
    let metrics = tab.layout.view(view).unwrap().scroll.metrics();
    metrics.viewport_rect.center()
}

fn right_click(harness: &mut Harness<'_, ScratchpadApp>, at: egui::Pos2) {
    harness.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    harness.run_steps(3);
}

#[test]
fn close_names_what_goes_and_closes_just_that() {
    for (tab, closing, said) in tabs() {
        let root = tempfile::tempdir().unwrap();
        let mut app = test_app(root.path());
        let view = tab.layout.active_view_id();
        let panes = tab.layout.leaf_count();
        assert_eq!(tab.pane_closing(view), Some(closing));
        let mut tabs = vec![tab, WorkspaceTab::new(note("other.txt", ""))];
        for buffer in tabs.iter_mut().flat_map(|tab| tab.buffers_mut()) {
            buffer.is_dirty = false;
        }
        app.tab_manager.set_tabs(tabs, 0);
        let mut harness = app_ui_harness(app);
        let at = pane_center(&harness, view);
        right_click(&mut harness, at);
        // The row ends in its whole label, whatever its shortcut is.
        let painted = harness.output().shapes.iter().any(|clipped| {
            matches!(&clipped.shape, egui::Shape::Text(text)
                if text.galley.text() == "Close" && !text.galley.elided)
        });
        assert!(painted, "{said}: the label in full");
        let row = |node: &egui_kittest::Node<'_>| node.rect().width() > 100.0;
        let rows = harness.get_all_by_role_and_label(egui::Role::Button, said);
        rows.into_iter().find(row).expect(said).click();
        harness.run_steps(3);
        let app = harness.state_mut();
        assert!(app.wait_for_background_io_idle_timeout(std::time::Duration::from_secs(5)));
        harness.run_steps(3);
        let tabs = harness.state().tab_manager.tabs.as_slice();
        if closing == PaneClosing::File {
            assert_eq!(tabs.len(), 1, "{said}: the tab went");
            assert_eq!(tabs[0].active_buffer().name, "other.txt");
        } else {
            assert_eq!(tabs.len(), 2, "{said}: the tab stays");
            assert_eq!(tabs[0].layout.leaf_count(), panes - 1, "{said}");
            let open = tabs[0].buffers().any(|buffer| buffer.name == "two.txt");
            assert_eq!(open, closing == PaneClosing::Pane, "{said}");
        }
    }
}

#[test]
fn split_and_zoom_buttons_share_their_size_and_fit_the_menu() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    let tab = WorkspaceTab::new(note("one.txt", "one"));
    let view = tab.layout.active_view_id();
    app.tab_manager.set_tabs(vec![tab], 0);
    let mut harness = app_ui_harness(app);
    let at = pane_center(&harness, view);
    right_click(&mut harness, at);
    let rect = |label| {
        harness
            .get_by_role_and_label(egui::Role::Button, label)
            .rect()
    };
    let zoom = rect("Zoom in");
    let split = ["Split Left", "Split Right", "Split Up", "Split Down"].map(rect);
    for (index, button) in split.iter().enumerate() {
        assert_eq!(button.size(), zoom.size(), "button {index}");
        assert_eq!(button.center().y, split[0].center().y, "one row");
    }
    assert!(split.is_sorted_by(|a, b| a.right() <= b.left()));
    assert_eq!(split[3].right(), rect("Reset zoom").right());
    harness.get_by_label("Split Down").click();
    harness.run_steps(3);
    let tab = harness.state().tab_manager.active_tab().unwrap();
    assert_eq!(tab.layout.leaf_count(), 2);
}
