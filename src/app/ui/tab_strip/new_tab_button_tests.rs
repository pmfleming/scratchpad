//! Where the New Tab button is drawn, and the space the tab list keeps for it.
use super::HeaderLayout;
use crate::app::app_state::frame::estimated_tab_strip_width;
use crate::app::app_state::test_support::{app_ui_harness, named_tabs, test_app_with_tabs};
use crate::app::app_state::{ScratchpadApp, workspace};
use crate::app::services::settings_store::{NewTabButton, TabListPosition};
use crate::app::theme::BUTTON_SIZE;
use eframe::egui;
use egui_kittest::{Harness, kittest::Queryable};

const NAMES: [&str; 3] = ["alpha", "beta", "gamma"];

fn app(root: &std::path::Path, position: TabListPosition, button: NewTabButton) -> ScratchpadApp {
    let mut app = test_app_with_tabs(root, named_tabs(&NAMES));
    app.state.app_settings.workspace.tab_list_position = position;
    app.state.app_settings.workspace.new_tab_button = button;
    app
}

fn rect_of(harness: &Harness<'_, ScratchpadApp>, label: &str) -> egui::Rect {
    harness.get_by_role_and_label(egui::Role::Tab, label).rect()
}

fn tab_names(app: &ScratchpadApp) -> Vec<String> {
    app.tab_manager
        .tabs
        .as_slice()
        .iter()
        .map(|tab| tab.buffers.buffer.name.clone())
        .collect()
}

#[test]
fn header_layout_keeps_room_for_the_button_only_where_it_is_shown() {
    let spacing = 4.0;
    let root = tempfile::tempdir().unwrap();
    let probe = app(root.path(), TabListPosition::Top, NewTabButton::End);
    let tabs = estimated_tab_strip_width(&probe, spacing);
    let captions = HeaderLayout::measure(&probe, 2000.0, spacing, true).caption_controls_width;
    let captions = captions + if captions > 0.0 { 8.0 } else { 0.0 };
    let button = BUTTON_SIZE.x + spacing;
    // Room for the tabs, the overflow button and, by case, the New Tab button.
    for (case, remaining, overflow_unless_hidden, overflow_when_hidden) in [
        ("wide", captions + tabs + 2.0 * button + 40.0, false, false),
        (
            "fits only without the button",
            captions + tabs + button + 10.0,
            true,
            false,
        ),
        ("narrow", captions + tabs * 0.5, true, true),
    ] {
        for (shown, overflow) in [
            (NewTabButton::Start, overflow_unless_hidden),
            (NewTabButton::End, overflow_unless_hidden),
            (NewTabButton::Hidden, overflow_when_hidden),
        ] {
            let label = format!("{case}, {shown:?}");
            let app = app(root.path(), TabListPosition::Top, shown);
            let layout = HeaderLayout::measure(&app, remaining, spacing, true);
            let reserved = if shown == NewTabButton::Hidden {
                0.0
            } else {
                button
            };
            let overflow_button = if overflow { button } else { 0.0 };
            let viewport = remaining - captions - reserved - overflow_button;
            assert_eq!(layout.has_overflow, overflow, "{label}");
            assert_eq!(layout.visible_strip_width, tabs.min(viewport), "{label}");
            assert!(
                (layout.visible_strip_width + layout.drag_width - viewport).abs() < 1e-3,
                "{label}: {} + {} against {viewport}",
                layout.visible_strip_width,
                layout.drag_width
            );
        }
    }
}

#[test]
fn the_button_leads_or_follows_the_tabs_or_is_absent_on_every_side() {
    for position in [TabListPosition::Top, TabListPosition::Left] {
        for button in NewTabButton::ALL {
            let case = format!("{position:?}, {button:?}");
            let root = tempfile::tempdir().unwrap();
            let mut harness = app_ui_harness(app(root.path(), position, button));
            let buttons = harness
                .query_all_by_label_contains("New Tab")
                .collect::<Vec<_>>();
            if button == NewTabButton::Hidden {
                assert!(buttons.is_empty(), "{case}: no button in the tree");
                continue;
            }
            assert_eq!(buttons.len(), 1, "{case}");
            let plus = buttons[0].rect();
            let (first, last) = (rect_of(&harness, "alpha"), rect_of(&harness, "gamma"));
            let placed = match (position.is_vertical(), button) {
                (false, NewTabButton::Start) => plus.right() <= first.left(),
                (false, _) => plus.left() >= last.right(),
                (true, NewTabButton::Start) => plus.bottom() <= first.top(),
                (true, _) => plus.top() >= last.bottom(),
            };
            assert!(
                placed,
                "{case}: button {plus:?}, tabs {first:?} to {last:?}"
            );
            harness.get_by_label_contains("New Tab").click_accesskit();
            harness.run_steps(3);
            assert_eq!(
                harness.state().tab_manager.tabs.as_slice().len(),
                NAMES.len() + 1,
                "{case}: one click, one tab"
            );
        }
    }
}

fn pointer(harness: &mut Harness<'_, ScratchpadApp>, pos: egui::Pos2, pressed: Option<bool>) {
    harness.event(egui::Event::PointerMoved(pos));
    if let Some(pressed) = pressed {
        harness.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    harness.run_steps(1);
}

#[test]
fn a_tab_dragged_to_the_front_lands_first_after_a_leading_button() {
    for button in [NewTabButton::Start, NewTabButton::End] {
        let root = tempfile::tempdir().unwrap();
        let mut harness = app_ui_harness(app(root.path(), TabListPosition::Top, button));
        let (from, first) = (rect_of(&harness, "gamma"), rect_of(&harness, "alpha"));
        let target = egui::pos2(first.left() + 2.0, first.center().y);
        pointer(&mut harness, from.center(), Some(true));
        for step in 1..=6 {
            let t = step as f32 / 6.0;
            pointer(&mut harness, from.center().lerp(target, t), None);
        }
        pointer(&mut harness, target, Some(false));
        harness.run_steps(2);
        assert_eq!(
            tab_names(harness.state()),
            ["gamma", "alpha", "beta"],
            "{button:?}"
        );
        assert_eq!(workspace::total_tab_slots(harness.state()), NAMES.len() + 1);
    }
}
