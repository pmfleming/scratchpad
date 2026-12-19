use super::shared::{
    attach_tab_list_background_context_menu, collect_slot_entries, slot_cell_context,
};
use super::{DuplicateNameCounts, apply_tab_drag_feedback};
use crate::app::app_state::ScratchpadApp;
use crate::app::commands::{AppCommand, WorkspaceCommand};
use crate::app::services::settings_store::NewTabButton;
use crate::app::shortcut_keymap::ShortcutAction;
use crate::app::shortcut_tooltips;
use crate::app::theme::{
    BUTTON_SIZE, TAB_BUTTON_WIDTH, action_hover_bg, tab_list_scroll_style, text_primary,
};
use crate::app::ui::tab_drag::{self, TabDropAxis, TabDropZone};
use crate::app::ui::tab_strip::{
    TabStripOutcome, maybe_auto_scroll_vertical_tab_list as auto_scroll_vertical_tab_list,
};
use crate::app::ui::transition;
use crate::app::ui::widget_ids;
use eframe::egui::{self, Sense};

pub(super) fn show_vertical_tab_region(
    ui: &mut egui::Ui,
    app: &mut ScratchpadApp,
    duplicate_name_counts: &DuplicateNameCounts,
) -> TabStripOutcome {
    let mut outcome = TabStripOutcome::default();

    widget_ids::feature_scope(ui, "tab_strip_vertical", |ui| {
        tab_drag::sync_drag_state(ui);
        if super::super::actions::show_vertical_primary_actions(ui, app) {
            ui.add_space(8.0);
        }
        let drop_zones =
            show_vertical_tab_entries_with_new_tab(ui, app, duplicate_name_counts, &mut outcome);
        apply_tab_drag_feedback(ui, app, duplicate_name_counts, &drop_zones, &mut outcome);
    });
    outcome
}

/// Between the list and the New Tab button.
const NEW_TAB_GAP: f32 = 8.0;

/// The tab list's height in `available`, with room for a New Tab button below it.
fn list_height(available: f32, button: NewTabButton) -> f32 {
    if button == NewTabButton::End {
        (available - BUTTON_SIZE.y - NEW_TAB_GAP).max(0.0)
    } else {
        available.max(0.0)
    }
}

fn show_vertical_tab_entries_with_new_tab(
    ui: &mut egui::Ui,
    app: &mut ScratchpadApp,
    duplicate_name_counts: &DuplicateNameCounts,
    outcome: &mut TabStripOutcome,
) -> Vec<TabDropZone> {
    let button = app.state.app_settings.new_tab_button();
    let mut new_tab = false;
    if button == NewTabButton::Start {
        new_tab = vertical_new_tab_action(ui);
        ui.add_space(NEW_TAB_GAP);
    }
    let scroll_height = list_height(ui.available_height(), button);
    let output = ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), scroll_height),
        egui::Layout::top_down(egui::Align::Min),
        |ui| show_scrolling_vertical_tab_list(ui, app, duplicate_name_counts, outcome),
    );
    let drop_zones = output.inner.into_iter().collect::<Vec<_>>();
    let entries = drop_zones
        .iter()
        .flat_map(|zone| zone.entries.iter())
        .copied()
        .collect::<Vec<_>>();
    attach_tab_list_background_context_menu(
        ui,
        output.response.rect,
        app,
        &entries,
        "vertical_tab_list_background_context",
    );

    if button == NewTabButton::End {
        ui.add_space(NEW_TAB_GAP);
        new_tab = vertical_new_tab_action(ui);
    }
    // After the tabs are collected, so their slots stay this frame's.
    if new_tab {
        crate::app::commands::handle_command(app, AppCommand::Workspace(WorkspaceCommand::NewTab));
    }
    drop_zones
}

/// True when clicked.
fn vertical_new_tab_action(ui: &mut egui::Ui) -> bool {
    let width = ui.available_width().max(BUTTON_SIZE.x);
    vertical_new_tab_button(ui, width)
        .on_hover_text(shortcut_tooltips::action(
            ui.ctx(),
            ShortcutAction::NewTab,
            "New Tab",
        ))
        .clicked()
}

fn vertical_new_tab_button(ui: &mut egui::Ui, width: f32) -> egui::Response {
    let response = widget_ids::allocate_exact_interact(
        ui,
        egui::vec2(width, BUTTON_SIZE.y),
        widget_ids::surface_role("vertical_new_tab", widget_ids::WidgetRole::ActionButton),
        Sense::click(),
        "vertical_new_tab",
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "New Tab"));
    let hovered = response.hovered() && !transition::suppress_interactive_chrome(ui.ctx());
    let fill = if hovered {
        action_hover_bg(ui)
    } else {
        egui::Color32::TRANSPARENT
    };

    ui.painter().rect_filled(response.rect, 0.0, fill);
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            0.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }
    let color = text_primary(ui);
    let text_font = egui::TextStyle::Button.resolve(ui.style());
    let mut label = egui::text::LayoutJob::default();
    label.append(
        egui_phosphor::PLUS,
        0.0,
        egui::TextFormat {
            font_id: egui_phosphor::font_id(text_font.size),
            color,
            ..Default::default()
        },
    );
    label.append(
        " New tab",
        0.0,
        egui::TextFormat {
            font_id: text_font,
            color,
            ..Default::default()
        },
    );
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(label));
    ui.painter()
        .galley(response.rect.center() - galley.size() * 0.5, galley, color);

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn show_scrolling_vertical_tab_list(
    ui: &mut egui::Ui,
    app: &mut ScratchpadApp,
    duplicate_name_counts: &DuplicateNameCounts,
    outcome: &mut TabStripOutcome,
) -> Option<TabDropZone> {
    let scroll_area_id = widget_ids::scroll_id(ui, "vertical_tab_list");
    let output = ui
        .scope(|ui| {
            ui.spacing_mut().scroll = tab_list_scroll_style();
            widget_ids::scroll_area(ui, egui::ScrollArea::vertical(), scroll_area_id)
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    collect_vertical_tab_entries(ui, app, duplicate_name_counts, outcome)
                })
        })
        .inner;
    maybe_auto_scroll_vertical_entries(ui, app, output.id, output.inner_rect, &output.state);
    let entries = output.inner;

    (!entries.is_empty()).then_some(TabDropZone {
        axis: TabDropAxis::Vertical,
        entries,
    })
}

fn collect_vertical_tab_entries(
    ui: &mut egui::Ui,
    app: &mut ScratchpadApp,
    duplicate_name_counts: &DuplicateNameCounts,
    outcome: &mut TabStripOutcome,
) -> Vec<crate::app::ui::tab_drag::TabRectEntry> {
    let context = slot_cell_context(
        ui,
        app,
        duplicate_name_counts,
        ui.available_width().max(TAB_BUTTON_WIDTH),
        4.0,
        TabDropAxis::Vertical,
    );
    collect_slot_entries(ui, app, &context, outcome)
}

fn maybe_auto_scroll_vertical_entries(
    ui: &mut egui::Ui,
    app: &ScratchpadApp,
    scroll_area_id: egui::Id,
    viewport_rect: egui::Rect,
    scroll_state: &egui::scroll_area::State,
) {
    auto_scroll_vertical_tab_list(
        ui,
        scroll_area_id,
        viewport_rect,
        estimated_vertical_tab_list_height(ui, app, 4.0),
        scroll_state,
    );
}

fn estimated_vertical_tab_list_height(ui: &egui::Ui, app: &ScratchpadApp, spacing: f32) -> f32 {
    let tab_count = crate::app::app_state::workspace::total_tab_slots(app);
    if tab_count > 0 {
        (tab_count as f32
            * crate::app::chrome::tab_row_height(ui.ctx(), app.state.app_settings.font_size()))
            + ((tab_count.saturating_sub(1)) as f32 * spacing)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::{BUTTON_SIZE, NEW_TAB_GAP, NewTabButton, list_height};

    #[test]
    fn the_list_leaves_room_below_it_only_for_a_trailing_button() {
        for (button, available, expected) in [
            (
                NewTabButton::End,
                400.0,
                400.0 - BUTTON_SIZE.y - NEW_TAB_GAP,
            ),
            (NewTabButton::End, 10.0, 0.0),
            // A leading button is drawn before the list measures what is left.
            (NewTabButton::Start, 400.0, 400.0),
            (NewTabButton::Hidden, 400.0, 400.0),
        ] {
            assert_eq!(
                list_height(available, button),
                expected,
                "{button:?} in {available}"
            );
        }
    }
}
