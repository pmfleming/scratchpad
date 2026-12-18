use super::activate_slot;
use super::menu_ui::{WIDTH as TAB_CONTEXT_MENU_WIDTH, menu_button, menu_value_button};
use crate::app::app_state::{ScratchpadApp, StatusDomain, StatusSeverity, frame};
use crate::app::platform_file;
use eframe::egui;
use egui_phosphor::{COPY, FOLDER_OPEN, MARKDOWN_LOGO, TRANSLATE};
use std::path::Path;

pub(super) fn render_location_actions(
    ui: &mut egui::Ui,
    app: &mut ScratchpadApp,
    slot_index: usize,
    encoding_enabled: bool,
    copy_path_enabled: bool,
    reveal_enabled: bool,
    path: Option<&Path>,
) {
    let encoding = slot_encoding(app, slot_index);
    if menu_value_button(
        ui,
        TAB_CONTEXT_MENU_WIDTH,
        "Encoding",
        Some(TRANSLATE),
        encoding.as_deref(),
        encoding_enabled,
    ) {
        activate_slot(app, slot_index);
        frame::open_encoding_dialog(app);
        ui.close();
    }
    render_markdown_toggle(ui, app, slot_index, encoding_enabled);
    if menu_button(
        ui,
        TAB_CONTEXT_MENU_WIDTH,
        "Copy path",
        Some(COPY),
        copy_path_enabled,
    ) {
        if let Some(path) = path {
            ui.copy_text(path.display().to_string());
        }
        ui.close();
    }
    if menu_button(
        ui,
        TAB_CONTEXT_MENU_WIDTH,
        platform_file::reveal_file_label(),
        Some(FOLDER_OPEN),
        reveal_enabled,
    ) {
        if let Some(path) = path
            && let Err(error) = platform_file::reveal_file(path)
        {
            app.state.status.set_status_with_detail(
                StatusSeverity::Warning,
                StatusDomain::File,
                platform_file::reveal_file_error_message(),
                error.to_string(),
            );
        }
        ui.close();
    }
}

/// "Markdown", with its On/Off state, for the tab's active file (the file
/// "Encoding" acts on). A cold tab is activated first, which hydrates it.
fn render_markdown_toggle(
    ui: &mut egui::Ui,
    app: &mut ScratchpadApp,
    slot_index: usize,
    enabled: bool,
) {
    let markdown = slot_markdown(app, slot_index);
    let state = if markdown.unwrap_or(false) {
        "On"
    } else {
        "Off"
    };
    if menu_value_button(
        ui,
        TAB_CONTEXT_MENU_WIDTH,
        "Markdown",
        Some(MARKDOWN_LOGO),
        Some(state),
        enabled && markdown.is_some(),
    ) {
        activate_slot(app, slot_index);
        toggle_slot_markdown(app, slot_index);
        ui.close();
    }
}

/// Switches Markdown for the active file of the tab in `slot_index`.
fn toggle_slot_markdown(app: &mut ScratchpadApp, slot_index: usize) {
    if let Some(index) =
        crate::app::app_state::workspace::display_tabs::workspace_index_for_slot(app, slot_index)
    {
        app.toggle_tab_markdown(index);
    }
}

/// Whether Markdown is on for the active file of the tab in `slot_index`, if
/// it is a document.
fn slot_markdown(app: &ScratchpadApp, slot_index: usize) -> Option<bool> {
    let index =
        crate::app::app_state::workspace::display_tabs::workspace_index_for_slot(app, slot_index)?;
    Some(
        app.tab_manager
            .tabs
            .as_slice()
            .get(index)?
            .active_buffer()
            .markdown,
    )
}

/// The encoding label of the tab in `slot_index`, if it is a document.
fn slot_encoding(app: &ScratchpadApp, slot_index: usize) -> Option<String> {
    let index =
        crate::app::app_state::workspace::display_tabs::workspace_index_for_slot(app, slot_index)?;
    Some(
        app.tab_manager
            .tabs
            .as_slice()
            .get(index)?
            .active_buffer()
            .format
            .encoding_label(),
    )
}
