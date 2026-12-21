use super::miniature::miniature_row;
use super::{
    ScratchpadApp, SettingsUi, TabListPosition, egui,
    widgets::{dropdown, group_heading, inner_select_row, toggle_select_row},
};
use crate::app::{
    app_state::settings_controller as settings,
    services::settings_store::{NewTabButton, NewTabPlacement},
};

const DELAYS: [f32; 13] = [
    0.1, 0.3, 0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0,
];
const POSITIONS: [TabListPosition; 4] = [
    TabListPosition::Top,
    TabListPosition::Bottom,
    TabListPosition::Left,
    TabListPosition::Right,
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

fn new_tab_placement_row(ui: &mut egui::Ui, app: &mut ScratchpadApp) {
    let position = app.state.app_settings.tab_list_position();
    let selected = app.state.app_settings.new_tab_placement();
    let choices = [
        (NewTabPlacement::Start, "Start"),
        (NewTabPlacement::End, "End"),
        (NewTabPlacement::BeforeSelection, "Before"),
        (NewTabPlacement::AfterSelection, "After"),
    ];
    let paint = |painter: &egui::Painter, window, color, placement| {
        let bar = tab_list_bar(window, position);
        paint_placement(painter, bar, color, position.is_vertical(), placement);
    };
    if let Some(placement) = miniature_row(ui, "Place new tabs", selected, &choices, paint) {
        settings::set_new_tab_placement(app, placement);
    }
}

/// Insert a solid tab among three existing tabs. The middle existing tab
/// is active (outlined), with a short dash for each of its neighbours.
fn paint_placement(
    painter: &egui::Painter,
    bar: egui::Rect,
    color: egui::Color32,
    vertical: bool,
    placement: NewTabPlacement,
) {
    let (new, active) = match placement {
        NewTabPlacement::Start => (0, 2),
        NewTabPlacement::End => (3, 1),
        NewTabPlacement::BeforeSelection => (1, 2),
        NewTabPlacement::AfterSelection => (2, 1),
    };
    let (size, step) = if vertical {
        (egui::vec2(bar.width(), 3.0), egui::vec2(0.0, 4.0))
    } else {
        (egui::vec2(4.0, bar.height()), egui::vec2(6.0, 0.0))
    };
    let stroke = egui::Stroke::new(1.0, color);
    for index in 0..4 {
        let tab = egui::Rect::from_min_size(bar.min + step * index as f32, size);
        if index == new {
            painter.rect_filled(tab, 0.0, color);
        } else if index == active {
            painter.rect_stroke(tab, 0.0, stroke, egui::StrokeKind::Inside);
        } else {
            painter.hline(tab.x_range(), tab.center().y, stroke);
        }
    }
}

/// Each choice shows a small window with the tab list drawn on its side.
fn tab_position_row(ui: &mut egui::Ui, app: &mut ScratchpadApp) {
    let selected = app.state.app_settings.tab_list_position();
    let choices = POSITIONS.map(|position| (position, position.label()));
    let paint = |painter: &egui::Painter, window, color, position| {
        painter.rect_filled(tab_list_bar(window, position), 1.0, color);
    };
    if let Some(position) = miniature_row(ui, "Tabs", selected, &choices, paint) {
        settings::set_tab_list_position(app, position);
    }
}

/// Each choice shows the tab list on its current side with a small plus at
/// its start or end, or none; the captions name the ends of that side.
fn new_tab_button_row(ui: &mut egui::Ui, app: &mut ScratchpadApp) {
    let position = app.state.app_settings.tab_list_position();
    let vertical = position.is_vertical();
    let choices = NewTabButton::ALL.map(|button| (button, button.caption(vertical)));
    let paint = |painter: &egui::Painter, window, color, button| {
        let bar = tab_list_bar(window, position);
        if button == NewTabButton::Hidden {
            painter.rect_filled(bar, 1.0, color);
            return;
        }
        let (rest, plus) = plus_slot(bar, vertical, button == NewTabButton::Start);
        painter.rect_filled(rest, 1.0, color);
        let stroke = egui::Stroke::new(1.0, color);
        let half = PLUS_SLOT * 0.5 - 0.5;
        painter.hline((plus.x - half)..=(plus.x + half), plus.y, stroke);
        painter.vline(plus.x, (plus.y - half)..=(plus.y + half), stroke);
    };
    let selected = app.state.app_settings.new_tab_button();
    if let Some(button) = miniature_row(ui, "New tab button", selected, &choices, paint) {
        settings::set_new_tab_button(app, button);
    }
}

/// Length of the bar's end that holds the plus.
const PLUS_SLOT: f32 = 6.0;

/// The bar without its first or last `PLUS_SLOT`, and that slot's centre.
fn plus_slot(bar: egui::Rect, vertical: bool, start: bool) -> (egui::Rect, egui::Pos2) {
    let mut rest = bar;
    let centre = match (vertical, start) {
        (false, true) => {
            rest.min.x += PLUS_SLOT;
            egui::pos2(bar.min.x + PLUS_SLOT * 0.5, bar.center().y)
        }
        (false, false) => {
            rest.max.x -= PLUS_SLOT;
            egui::pos2(bar.max.x - PLUS_SLOT * 0.5, bar.center().y)
        }
        (true, true) => {
            rest.min.y += PLUS_SLOT;
            egui::pos2(bar.center().x, bar.min.y + PLUS_SLOT * 0.5)
        }
        (true, false) => {
            rest.max.y -= PLUS_SLOT;
            egui::pos2(bar.center().x, bar.max.y - PLUS_SLOT * 0.5)
        }
    };
    (rest, centre)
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
