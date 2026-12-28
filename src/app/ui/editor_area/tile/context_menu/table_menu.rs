//! "Table": the row and column commands, offered only when the menu is open
//! with the caret in a Markdown grid table (a right-click puts it in the
//! cell under the pointer first). A command that is not possible there
//! (deleting the header row or the only column, or growing the table past a
//! grid table's caps) is shown disabled.
//!
//! Then how the table is shown, which is no edit: wrapped to the view or not,
//! and the widths set by dragging column lines, back to automatic.
//!
//! The last row, "Make this plain text", is for a table the user does not
//! want one: on other lines with a pipe the menu offers its opposite, "Make
//! this a table", disabled where they cannot become a grid.
use super::widgets::{EDITOR_CONTEXT_MENU_WIDTH, menu_action_button, set_menu_width, submenu_row};
use crate::app::app_state::{
    ScratchpadApp,
    workspace::{
        self,
        editing::{self as workspace_editing, TableShown, TableShownChange},
    },
};
use crate::app::domain::markdown::{TableCommand, TableCommandSet};
use eframe::egui;
use egui_phosphor::{
    COLUMNS, COLUMNS_PLUS_LEFT, COLUMNS_PLUS_RIGHT, ROWS, ROWS_PLUS_BOTTOM, ROWS_PLUS_TOP, TABLE,
    TEXT_ALIGN_JUSTIFY, TEXT_ALIGN_LEFT,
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
/// caret is in a grid table or its lines hold a pipe; nothing otherwise
/// (with Markdown off that is decided by one flag check).
pub(super) fn render_table_menu(ui: &mut egui::Ui, app: &mut ScratchpadApp) {
    if let Some(commands) = workspace_editing::table_commands_in_active_view(app) {
        submenu_row(ui, "Table", TABLE, |ui| {
            render_table_menu_contents(ui, app, commands);
        });
    } else if let Some(shown) = workspace_editing::table_shown_in_active_view(app) {
        // Right-to-left, too wide for a grid until it is wrapped.
        submenu_row(ui, "Table", TABLE, |ui| {
            set_menu_width(ui, EDITOR_CONTEXT_MENU_WIDTH);
            render_shown(ui, app, shown);
        });
    } else if let Some(possible) = workspace_editing::can_make_table_in_active_view(app) {
        submenu_row(ui, "Table", TABLE, |ui| {
            render_make_table(ui, app, possible);
        });
    } else {
        return;
    }
    ui.separator();
}

fn render_make_table(ui: &mut egui::Ui, app: &mut ScratchpadApp, possible: bool) {
    set_menu_width(ui, EDITOR_CONTEXT_MENU_WIDTH);
    if menu_action_button(ui, "Make this a table", Some(TABLE), possible) {
        workspace_editing::make_table_in_active_view(app);
        workspace::request_focus_for_active_view(app);
        ui.close();
    }
}

fn render_make_plain_text(ui: &mut egui::Ui, app: &mut ScratchpadApp) {
    if menu_action_button(ui, "Make this plain text", Some(TEXT_ALIGN_LEFT), true) {
        workspace_editing::make_plain_text_in_active_view(app);
        workspace::request_focus_for_active_view(app);
        ui.close();
    }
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
            workspace::request_focus_for_active_view(app);
            ui.close();
        }
    }
    ui.separator();
    if let Some(shown) = workspace_editing::table_shown_in_active_view(app) {
        render_shown(ui, app, shown);
        ui.separator();
    }
    render_make_plain_text(ui, app);
}

/// How the table is shown: these change no text.
fn render_shown(ui: &mut egui::Ui, app: &mut ScratchpadApp, shown: TableShown) {
    let wrap = if shown.wraps {
        "Stop wrapping table"
    } else {
        "Wrap table to view"
    };
    let items = [
        (
            wrap,
            TEXT_ALIGN_JUSTIFY,
            true,
            TableShownChange::Wrap(!shown.wraps),
        ),
        (
            "Reset column width",
            COLUMNS,
            shown.column_set,
            TableShownChange::ResetColumn,
        ),
        (
            "Reset all column widths",
            TABLE,
            shown.any_set,
            TableShownChange::ResetColumns,
        ),
    ];
    for (label, icon, enabled, change) in items {
        if menu_action_button(ui, label, Some(icon), enabled) {
            workspace_editing::show_table_in_active_view(app, change);
            workspace::request_focus_for_active_view(app);
            ui.close();
        }
    }
}

#[cfg(test)]
mod tests;
