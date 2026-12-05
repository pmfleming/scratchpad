//! "Table": the row and column commands, offered only when the menu is open
//! with the caret in a Markdown grid table (a right-click puts it in the
//! cell under the pointer first). A command that is not possible there
//! (deleting the header row or the only column, or growing the table past a
//! grid table's caps) is shown disabled.
use super::widgets::{EDITOR_CONTEXT_MENU_WIDTH, menu_action_button, set_menu_width, submenu_row};
use crate::app::app_state::{
    ScratchpadApp,
    workspace::{accessors as workspace_accessors, editing as workspace_editing},
};
use crate::app::domain::markdown::{TableCommand, TableCommandSet};
use eframe::egui;
use egui_phosphor::regular::{
    COLUMNS, COLUMNS_PLUS_LEFT, COLUMNS_PLUS_RIGHT, ROWS, ROWS_PLUS_BOTTOM, ROWS_PLUS_TOP, TABLE,
};

/// The submenu's rows, in order; `None` is a separator.
const TABLE_MENU_ITEMS: [Option<(&str, &str, TableCommand)>; 7] = [
    Some((
        "Insert row above",
        ROWS_PLUS_TOP,
        TableCommand::InsertRowAbove,
    )),
    Some((
        "Insert row below",
        ROWS_PLUS_BOTTOM,
        TableCommand::InsertRowBelow,
    )),
    Some((
        "Insert column left",
        COLUMNS_PLUS_LEFT,
        TableCommand::InsertColumnLeft,
    )),
    Some((
        "Insert column right",
        COLUMNS_PLUS_RIGHT,
        TableCommand::InsertColumnRight,
    )),
    None,
    Some(("Delete row", ROWS, TableCommand::DeleteRow)),
    Some(("Delete column", COLUMNS, TableCommand::DeleteColumn)),
];

/// The "Table" group and the separator after it, when the active view's
/// caret is in a grid table; nothing otherwise (with Markdown off that is
/// decided by one flag check).
pub(super) fn render_table_menu(ui: &mut egui::Ui, app: &mut ScratchpadApp) {
    let Some(commands) = workspace_editing::table_commands_in_active_view(app) else {
        return;
    };
    submenu_row(ui, "Table", TABLE, |ui| {
        render_table_menu_contents(ui, app, commands);
    });
    ui.separator();
}

fn render_table_menu_contents(
    ui: &mut egui::Ui,
    app: &mut ScratchpadApp,
    commands: TableCommandSet,
) {
    set_menu_width(ui, EDITOR_CONTEXT_MENU_WIDTH);
    for item in TABLE_MENU_ITEMS {
        let Some((label, icon, command)) = item else {
            ui.separator();
            continue;
        };
        if menu_action_button(ui, label, Some(icon), commands.contains(command)) {
            workspace_editing::apply_table_command_in_active_view(app, command);
            workspace_accessors::request_focus_for_active_view(app);
            ui.close();
        }
    }
}

#[cfg(test)]
mod tests;
