use super::miniature::{Canvas, miniature_row};
use super::{
    ScratchpadApp, SettingsUi, TabListPosition, egui, tab_pictures,
    widgets::{dropdown, group_heading, inner_select_row, toggle_select_row},
};
use crate::app::{
    app_state::settings_controller as settings,
    services::settings_store::{NewTabButton, NewTabPlacement},
};

const DELAYS: [f32; 13] = [
    0.1, 0.3, 0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0,
];
pub(super) fn render_workspace(ui: &mut egui::Ui, app: &mut ScratchpadApp) {
    tab_position_row(ui, app);
    new_tab_button_row(ui, app);
    toggle_select_row(
        ui,
        "Auto-hide tabs",
        None,
        "settings.auto_hide",
        app.state.app_settings.auto_hide_tab_list(),
        |value| settings::set_auto_hide_tab_list(app, value),
    );
    if app.state.app_settings.auto_hide_tab_list()
        || super::search::is_highlighted(ui, "Hide after")
    {
        hide_delay_row(ui, app);
    }
    let ctx = ui.ctx().clone();
    toggle_select_row(
        ui,
        "Status bar",
        None,
        "settings.status_bar",
        app.state.app_settings.status_bar_visible(),
        |value| settings::defer_status_bar_visible(app, value, &ctx),
    );
    group_heading(ui, "Opening files");
    super::opening::render_opening(ui, app);
    new_tab_placement_row(ui, app);
    toggle_select_row(
        ui,
        "Show recent files",
        None,
        "settings.recent_files",
        app.state.app_settings.recent_files_enabled(),
        |value| settings::set_recent_files_enabled(app, value),
    );
    group_heading(ui, "Saving files");
    super::opening::render_saving(ui, app);
}

fn hide_delay_row(ui: &mut egui::Ui, app: &mut ScratchpadApp) {
    let mut delay = app.state.app_settings.tab_list_auto_hide_delay_seconds();
    inner_select_row(ui, "Hide after", None, |ui| {
        let width = 96.0 * SettingsUi::scale(ui).max(1.0);
        let label = |delay| format!("{delay}");
        if dropdown(ui, "Hide after", &mut delay, &DELAYS, label, width, "s") {
            settings::set_tab_list_auto_hide_delay_seconds(app, delay);
        }
    });
}

const NEW_FILE_ROW: &str = "Place new files";

/// Where the tab of a new or newly opened file goes.
fn new_tab_placement_row(ui: &mut egui::Ui, app: &mut ScratchpadApp) {
    let vertical = app.state.app_settings.tab_list_position().is_vertical();
    let selected = app.state.app_settings.new_tab_placement();
    let choices = [
        (NewTabPlacement::Start, "Start"),
        (NewTabPlacement::End, "End"),
        (NewTabPlacement::BeforeSelection, "Before"),
        (NewTabPlacement::AfterSelection, "After"),
    ];
    let paint = |painter: &egui::Painter, area, color, placement| {
        tab_pictures::new_file_place(painter, area, color, vertical, placement);
    };
    let clicked = miniature_row(ui, NEW_FILE_ROW, Canvas::Strip, selected, &choices, paint);
    if let Some(placement) = clicked {
        settings::set_new_tab_placement(app, placement);
    }
}

/// Each choice shows a small window with the tab list drawn on its side.
fn tab_position_row(ui: &mut egui::Ui, app: &mut ScratchpadApp) {
    let selected = app.state.app_settings.tab_list_position();
    let paint = |painter: &egui::Painter, window, color, position| {
        painter.rect_filled(tab_list_bar(window, position), 1.0, color);
    };
    if let Some(position) = miniature_row(
        ui,
        "Tabs",
        Canvas::Window,
        selected,
        &TabListPosition::CHOICES,
        paint,
    ) {
        settings::set_tab_list_position(app, position);
    }
}

/// Each choice shows the tab list with a plus at its start or end, or none;
/// the captions name the ends of that side.
fn new_tab_button_row(ui: &mut egui::Ui, app: &mut ScratchpadApp) {
    let vertical = app.state.app_settings.tab_list_position().is_vertical();
    let choices = NewTabButton::ALL.map(|button| (button, button.caption(vertical)));
    let paint = |painter: &egui::Painter, area, color, button| {
        tab_pictures::new_tab_button(painter, area, color, vertical, button);
    };
    let selected = app.state.app_settings.new_tab_button();
    let label = "New tab button";
    if let Some(button) = miniature_row(ui, label, Canvas::Strip, selected, &choices, paint) {
        settings::set_new_tab_button(app, button);
    }
}

/// The tab list's bar inside the miniature `window`, on `position`'s side.
fn tab_list_bar(window: egui::Rect, position: TabListPosition) -> egui::Rect {
    let (corner, size) = match position {
        TabListPosition::Top => (window.min + egui::vec2(3.0, 3.0), egui::vec2(22.0, 4.0)),
        TabListPosition::Bottom => (
            window.left_bottom() + egui::vec2(3.0, -7.0),
            egui::vec2(22.0, 4.0),
        ),
        TabListPosition::Left => (window.min + egui::vec2(3.0, 3.0), egui::vec2(5.0, 14.0)),
        TabListPosition::Right => (
            window.right_top() + egui::vec2(-8.0, 3.0),
            egui::vec2(5.0, 14.0),
        ),
    };
    egui::Rect::from_min_size(corner, size)
}
