use crate::app::app_state::{ScratchpadApp, frame};
use crate::app::commands::{AppCommand, DialogCommand, SettingsCommand};
use crate::app::shortcut_keymap::ShortcutAction;
use crate::app::shortcut_tooltips;
use crate::app::theme::text_primary;
use crate::app::ui::widget_ids;
use eframe::egui;

mod disk_wait;
mod model;

use model::{
    ActiveStatusDetails, LARGE_TABLE_LABEL, StatusBarItemKind, active_status_items,
    collect_active_status_details, left_truncated_text_for_width, status_bar_path_layout,
    status_path_min_width,
};

#[cfg(test)]
use model::{
    StatusBarItem, StatusBarPathLayout, artifact_icon, plain_text_icon_color, status_cursor_range,
};

const STATUS_ICON_CELL_SIZE: egui::Vec2 = egui::vec2(28.0, 22.0);
const STATUS_ICON_FONT_SIZE: f32 = 16.0;
const STATUS_PATH_MIN_WIDTH: f32 = 92.0;
const STATUS_SEPARATOR_VISUAL_WIDTH: f32 = 6.0;
const CONTROL_CHAR_ICON: &str = "¶";
const HIDDEN_CONTROL_CHAR_ICON: &str = egui_phosphor::TEXT_ALIGN_JUSTIFY;

#[derive(Default)]
struct StatusBarActions {
    toggle_line_numbers: bool,
    toggle_control_chars: bool,
    open_status_history: bool,
    open_text_history: bool,
    open_zoom_scrubber: bool,
    open_encoding_dialog: bool,
    open_settings: bool,
}

pub(crate) fn show_status_bar(ui: &mut egui::Ui, app: &mut ScratchpadApp) {
    app.queue_active_buffer_encoding_compliance_refresh();

    egui::Panel::bottom("status").show(ui, |ui| {
        widget_ids::feature_scope(ui, "status_bar", |ui| {
            ui.horizontal(|ui| {
                let mut actions = StatusBarActions::default();
                render_status_contents(ui, app, &mut actions);
                apply_status_actions(app, actions);
            });
        });
    });
}

/// Settings show their file path; editors show the active document's details.
fn render_status_contents(ui: &mut egui::Ui, app: &ScratchpadApp, actions: &mut StatusBarActions) {
    if crate::app::app_state::settings_state::showing_settings(app) {
        let path = crate::app::app_state::settings_state::settings_path(app);
        render_settings_status(ui, app, path.display().to_string(), actions);
    } else if let Some(details) = collect_active_status_details(app, ui.visuals().dark_mode) {
        render_active_status(ui, app, &details, actions);
    } else {
        show_status_history_button(ui, app, actions);
        show_storage_health(ui, app, actions);
        disk_wait::show(ui, app);
    }
}

fn render_active_status(
    ui: &mut egui::Ui,
    app: &ScratchpadApp,
    details: &ActiveStatusDetails,
    actions: &mut StatusBarActions,
) {
    show_status_history_button(ui, app, actions);
    show_storage_health(ui, app, actions);
    disk_wait::show(ui, app);
    ui.separator();

    let path_min_width = status_path_min_width(ui, app);
    let items = active_status_items(ui, details);
    let layout = status_bar_path_layout(ui.available_width(), path_min_width, &items);

    show_copyable_path_sized(
        ui,
        &format!("Path: {}", details.path_label),
        layout.path_width,
    );
    for item in &items[layout.visible_start..] {
        render_status_item(ui, item.kind, details, actions);
    }
}

fn render_settings_status(
    ui: &mut egui::Ui,
    app: &ScratchpadApp,
    path_label: String,
    actions: &mut StatusBarActions,
) {
    show_status_history_button(ui, app, actions);
    show_storage_health(ui, app, actions);
    disk_wait::show(ui, app);
    ui.separator();
    ui.label("Settings");
    ui.separator();

    let path_min_width = status_path_min_width(ui, app);
    let layout = status_bar_path_layout(ui.available_width(), path_min_width, &[]);
    show_copyable_path_sized(ui, &path_label, layout.path_width);
}

fn show_storage_health(ui: &mut egui::Ui, app: &ScratchpadApp, actions: &mut StatusBarActions) {
    let Some(warning) = &app.state.persistence.storage.warning else {
        return;
    };
    ui.separator();
    let color = if warning.red {
        egui::Color32::from_rgb(220, 64, 64)
    } else {
        status_attention_color(ui.visuals().dark_mode)
    };
    let action_width = if warning.unavailable { 120. } else { 0. };
    let width = (ui.available_width() - action_width).clamp(0., 360.);
    let response =
        widget_ids::surface_response(ui, "storage_health", widget_ids::WidgetRole::Label, |ui| {
            ui.add_sized(
                [width, 22.],
                egui::Label::new(egui::RichText::new(&warning.message).color(color))
                    .truncate()
                    .sense(egui::Sense::click()),
            )
        })
        .on_hover_text(format!("{}\n{}", warning.message, warning.detail));
    if response.clicked() {
        actions.open_status_history = true;
    }
    if warning.unavailable && ui.small_button("Start new session").clicked() {
        actions.open_status_history = true;
    }
}

fn show_copyable_path_sized(ui: &mut egui::Ui, label: &str, width: f32) {
    let width = width.max(0.0);
    let display_label = left_truncated_text_for_width(ui, label, width);
    let response = widget_ids::allocate_exact_interact(
        ui,
        egui::vec2(width, 22.0),
        widget_ids::surface_child("status_path", "copyable_path"),
        egui::Sense::click(),
        "copyable_path",
    )
    .on_hover_text(format!(
        "{label}\n{} (Double Click also copies)",
        shortcut_tooltips::action(
            ui.ctx(),
            ShortcutAction::CopyActivePath,
            "Copy Active File Path",
        )
    ));
    paint_left_aligned_status_text(ui, response.rect, &display_label);
    if response.double_clicked() {
        let copied = label.trim_prefix("Path: ");
        ui.copy_text(copied.to_owned());
    }
}

fn paint_left_aligned_status_text(ui: &egui::Ui, rect: egui::Rect, text: &str) {
    let font_id = egui::TextStyle::Button.resolve(ui.style());
    let color = text_primary(ui);
    let galley = ui.fonts_mut(|fonts| fonts.layout_no_wrap(text.to_owned(), font_id, color));
    let pos = egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
    ui.painter().with_clip_rect(rect).galley(pos, galley, color);
}

fn show_line_count(ui: &mut egui::Ui, count_label: &str, actions: &mut StatusBarActions) {
    let line_count_response =
        widget_ids::surface_response(ui, "status_line_count", "line_count_label", |ui| {
            ui.label(count_label)
        })
        .on_hover_text(format!(
            "{}\nDouble-click also toggles line numbers",
            shortcut_tooltips::action(
                ui.ctx(),
                ShortcutAction::ToggleLineNumbers,
                "Toggle Line Numbers",
            )
        ));
    if line_count_response.double_clicked() {
        actions.toggle_line_numbers = true;
    }
}

fn show_encoding(ui: &mut egui::Ui, encoding: &str, highlight: bool) -> egui::Response {
    ui.separator();
    widget_ids::surface_response(ui, "status_encoding", "encoding_label", |ui| {
        ui.add(
            egui::Label::new(status_format_text(ui, encoding, highlight))
                .sense(egui::Sense::click()),
        )
    })
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .on_hover_text(shortcut_tooltips::action(
        ui.ctx(),
        ShortcutAction::OpenEncodingDialog,
        "Encoding",
    ))
}

fn show_status_segment(ui: &mut egui::Ui, label: Option<&str>) {
    let Some(label) = label else {
        return;
    };
    ui.separator();
    widget_ids::surface_response(
        ui,
        ("status_segment", label),
        widget_ids::WidgetRole::Label,
        |ui| ui.label(label),
    );
}

fn show_line_endings(ui: &mut egui::Ui, line_endings_label: &str, highlight: bool) {
    ui.separator();
    widget_ids::surface_response(
        ui,
        "status_line_endings",
        widget_ids::WidgetRole::Label,
        |ui| {
            ui.label(status_format_text(
                ui,
                &format!("EOL: {line_endings_label}"),
                highlight,
            ))
        },
    );
}

fn status_format_text(ui: &egui::Ui, label: &str, highlight: bool) -> egui::RichText {
    let mut text = egui::RichText::new(label);
    if highlight {
        text = text.color(status_attention_color(ui.visuals().dark_mode));
    }
    text
}

fn status_attention_color(dark_mode: bool) -> egui::Color32 {
    if dark_mode {
        egui::Color32::from_rgb(245, 210, 92)
    } else {
        egui::Color32::from_rgb(154, 101, 0)
    }
}

fn show_settings_button(ui: &mut egui::Ui, actions: &mut StatusBarActions) {
    ui.separator();
    let response = status_bar_icon_button(ui, "status_settings", egui_phosphor::GEAR)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(shortcut_tooltips::action(
            ui.ctx(),
            ShortcutAction::OpenSettings,
            "Settings",
        ));
    if response.clicked() {
        actions.open_settings = true;
    }
}

fn show_text_history_button(ui: &mut egui::Ui, actions: &mut StatusBarActions) {
    ui.separator();
    let response = status_bar_icon_button(
        ui,
        "status_text_history",
        egui_phosphor::CLOCK_COUNTER_CLOCKWISE,
    )
    .accessible_name("History")
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .on_hover_text(shortcut_tooltips::action(
        ui.ctx(),
        ShortcutAction::OpenTextHistory,
        "History",
    ));
    if response.clicked() {
        actions.open_text_history = true;
    }
}

fn show_status_history_button(
    ui: &mut egui::Ui,
    app: &ScratchpadApp,
    actions: &mut StatusBarActions,
) {
    // Red until the Status panel has shown the error.
    let has_errors = app.state.status.has_unseen_errors();
    let color = if has_errors {
        egui::Color32::from_rgb(220, 64, 64)
    } else {
        status_icon_color(ui)
    };
    let tooltip = shortcut_tooltips::action(
        ui.ctx(),
        ShortcutAction::OpenStatusHistory,
        if has_errors {
            "Status has new errors"
        } else {
            "Status"
        },
    );
    let response = fixed_status_icon_cell(
        ui,
        "status_message_history",
        egui_phosphor::BRACKETS_SQUARE,
        egui_phosphor::font_id(STATUS_ICON_FONT_SIZE),
        color,
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .on_hover_text(tooltip);
    if response.clicked() {
        actions.open_status_history = true;
    }
}

fn status_bar_icon_button(
    ui: &mut egui::Ui,
    surface_key: &'static str,
    icon: &str,
) -> egui::Response {
    fixed_status_icon_cell(
        ui,
        surface_key,
        icon,
        egui_phosphor::font_id(STATUS_ICON_FONT_SIZE),
        status_icon_color(ui),
    )
}

fn show_control_char_toggle(
    ui: &mut egui::Ui,
    details: &ActiveStatusDetails,
    actions: &mut StatusBarActions,
) {
    ui.separator();
    let control_chars = &details.control_chars;
    let interactive = control_chars.is_available || control_chars.icon == CONTROL_CHAR_ICON;
    let icon_font = if control_chars.icon == HIDDEN_CONTROL_CHAR_ICON {
        egui_phosphor::font_id(STATUS_ICON_FONT_SIZE)
    } else {
        egui::FontId::proportional(STATUS_ICON_FONT_SIZE)
    };
    let button_response = fixed_status_icon_cell(
        ui,
        "status_control_chars",
        control_chars.icon,
        icon_font,
        control_chars.icon_color,
    );
    if button_response.hovered() {
        let tooltip = if interactive {
            control_chars.icon_tooltip
        } else {
            "Control characters"
        };
        button_response.clone().on_hover_text(format!(
            "{}\n{}",
            shortcut_tooltips::action(
                ui.ctx(),
                ShortcutAction::ToggleControlChars,
                "Control Chars",
            ),
            tooltip
        ));
    }
    if interactive && button_response.clicked() {
        actions.toggle_control_chars = true;
    }
}

fn fixed_status_icon_cell(
    ui: &mut egui::Ui,
    surface_key: &'static str,
    icon: &str,
    font_id: egui::FontId,
    color: egui::Color32,
) -> egui::Response {
    widget_ids::surface_response(ui, surface_key, widget_ids::WidgetRole::IconButton, |ui| {
        ui.add_sized(
            STATUS_ICON_CELL_SIZE,
            egui::Label::new(egui::RichText::new(icon).font(font_id).color(color))
                .sense(egui::Sense::click()),
        )
    })
}

fn status_icon_color(ui: &egui::Ui) -> egui::Color32 {
    text_primary(ui)
}

fn show_disk_state(ui: &mut egui::Ui, details: &ActiveStatusDetails) {
    ui.separator();
    widget_ids::surface_response(
        ui,
        "status_disk_state",
        widget_ids::WidgetRole::Label,
        |ui| ui.label(egui::RichText::new(&details.disk.label).color(details.disk.color)),
    );
}

fn show_non_compliant_warning(ui: &mut egui::Ui, details: &ActiveStatusDetails) {
    if details.has_non_compliant_characters {
        ui.separator();
        widget_ids::surface_response(
            ui,
            "status_non_compliant_warning",
            widget_ids::WidgetRole::Label,
            |ui| {
                ui.label(egui::RichText::new("Non compliant characters").color(egui::Color32::RED))
            },
        );
    }
}

fn show_large_table_warning(ui: &mut egui::Ui, details: &ActiveStatusDetails) {
    let Some(text) = &details.large_table else {
        return;
    };
    ui.separator();
    widget_ids::surface_response(
        ui,
        "status_large_table",
        widget_ids::WidgetRole::Label,
        |ui| ui.label(status_format_text(ui, LARGE_TABLE_LABEL, true)),
    )
    .on_hover_text(text);
}

fn apply_status_actions(app: &mut ScratchpadApp, actions: StatusBarActions) {
    if actions.toggle_line_numbers
        && let Some(tab) = app.tab_manager.active_tab_mut()
    {
        let next_visible = !tab.layout.line_numbers_visible();
        tab.layout.set_line_numbers_visible(next_visible);
        app.tab_manager.mark_session_dirty();
    }

    if actions.toggle_control_chars
        && let Some(tab) = app.tab_manager.active_tab_mut()
    {
        let buffer = tab.active_buffer_mut();
        buffer.show_control_chars = !buffer.show_control_chars;
        app.tab_manager.mark_session_dirty();
    }

    if actions.open_zoom_scrubber {
        crate::app::ui::dialogs::zoom_scrubber::open(app);
        crate::app::app_state::workspace::request_focus_for_active_view(app);
    }

    if actions.open_encoding_dialog {
        frame::open_encoding_dialog(app);
    }

    if actions.open_text_history {
        crate::app::commands::handle_command(
            app,
            AppCommand::Dialog(DialogCommand::OpenTextHistory),
        );
    }

    if actions.open_status_history {
        app.state.dialogs.status_history.open();
    }

    if actions.open_settings {
        crate::app::commands::handle_command(
            app,
            AppCommand::Settings(SettingsCommand::OpenSettings),
        );
    }
}

fn render_status_item(
    ui: &mut egui::Ui,
    kind: StatusBarItemKind,
    details: &ActiveStatusDetails,
    actions: &mut StatusBarActions,
) {
    match kind {
        StatusBarItemKind::LineCount => show_line_count(ui, &details.count_label, actions),
        StatusBarItemKind::Cursor => show_status_segment(ui, details.cursor_label.as_deref()),
        StatusBarItemKind::Selection => show_status_segment(ui, details.selection_label.as_deref()),
        StatusBarItemKind::Words => show_status_segment(ui, details.words_label.as_deref()),
        StatusBarItemKind::DiskState => show_disk_state(ui, details),
        StatusBarItemKind::Encoding => {
            if show_encoding(ui, &details.encoding.label, details.encoding.is_non_default).clicked()
            {
                actions.open_encoding_dialog = true;
            }
        }
        StatusBarItemKind::LineEndings => show_line_endings(
            ui,
            &details.line_endings.label,
            details.line_endings.is_non_default,
        ),
        StatusBarItemKind::Zoom => {
            ui.separator();
            let response = widget_ids::surface_response(
                ui,
                "status_zoom",
                widget_ids::WidgetRole::Label,
                |ui| ui.add(egui::Label::new(&details.zoom_label).sense(egui::Sense::click())),
            )
            .on_hover_text(format!(
                "Click to adjust zoom for this pane\n{}",
                shortcut_tooltips::action(ui.ctx(), ShortcutAction::ResetZoom, "Reset zoom",)
            ))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                actions.open_zoom_scrubber = true;
            }
        }
        StatusBarItemKind::ControlChars => show_control_char_toggle(ui, details, actions),
        StatusBarItemKind::TextHistory => show_text_history_button(ui, actions),
        StatusBarItemKind::Settings => show_settings_button(ui, actions),
        StatusBarItemKind::NonCompliant => show_non_compliant_warning(ui, details),
        StatusBarItemKind::LargeTable => show_large_table_warning(ui, details),
    }
}

#[cfg(test)]
mod tests;
