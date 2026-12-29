//! One muted status line above the results, like History's list header.
use super::result_model::{file_count_label, match_count_label, name_hit_label};
use super::results::closed;
use super::state::{SearchStripActions, SearchStripState};
use crate::app::{
    app_state::{
        ScratchpadApp, SearchFreshness, SearchScope, SearchScopeOrigin, SearchStatus,
        search_state::SEARCH_RESULT_LIMIT_MESSAGE,
    },
    shortcut_tooltips, theme,
    theme::text_muted,
    utils::pluralize,
};
use eframe::egui;
use egui_phosphor as icons;

const STATUS_TEXT_SIZE: f32 = 12.0;

pub(super) fn show(
    ui: &mut egui::Ui,
    app: &ScratchpadApp,
    state: &SearchStripState,
    actions: &mut SearchStripActions,
) {
    let limited = state.progress.status == SearchStatus::Error(SEARCH_RESULT_LIMIT_MESSAGE.into());
    let updating = state.progress.searching || state.progress.freshness == SearchFreshness::Stale;
    ui.horizontal(|ui| status_line(ui, app, state, (limited, updating), actions));
    if updating {
        progress_bar(ui, state);
    } else if let SearchStatus::Error(message) = &state.progress.status
        && !limited
    {
        ui.horizontal(|ui| error_line(ui, message, actions));
    }
}

/// The status at the left; the steps through the matches at the right, which
/// closed documents do not have.
fn status_line(
    ui: &mut egui::Ui,
    app: &ScratchpadApp,
    state: &SearchStripState,
    (limited, updating): (bool, bool),
    actions: &mut SearchStripActions,
) {
    // The result limit is signalled by colouring the status line, not a warning row.
    let color = if limited && !updating {
        ui.visuals().warn_fg_color
    } else {
        text_muted(ui)
    };
    let closed = state.scope == SearchScope::ClosedDocuments;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let text = if closed {
            closed::status_text(app, state)
        } else {
            navigation(ui, state, actions, color);
            status_text(app, state, limited, updating)
        };
        let text = egui::RichText::new(text);
        let label = egui::Label::new(text.size(STATUS_TEXT_SIZE).color(color)).truncate();
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            status_label(ui, label, (limited, updating && !closed), actions);
        });
    });
}

/// While searching, the status explains why Replace waits; at the result limit it
/// opens Search settings.
fn status_label(
    ui: &mut egui::Ui,
    label: egui::Label,
    (limited, updating): (bool, bool),
    actions: &mut SearchStripActions,
) {
    if updating {
        ui.add(label)
            .on_hover_text("Replace is available when the search finishes.");
    } else if limited {
        actions.settings_requested |= ui
            .add(label.sense(egui::Sense::click()))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(
                "Search result limit reached. Click to change the limit in Settings → Search.",
            )
            .clicked();
    } else {
        ui.add(label);
    }
}

fn progress_bar(ui: &mut egui::Ui, state: &SearchStripState) {
    let progress = &state.progress;
    let fraction = if progress.target_count > 0 {
        progress.scanned_targets as f32 / progress.target_count as f32
    } else {
        0.0
    };
    let bar = egui::ProgressBar::new(fraction).desired_height(3.0);
    ui.add(bar.corner_radius(0).animate(true));
}

fn error_line(ui: &mut egui::Ui, message: &str, actions: &mut SearchStripActions) {
    let warn = ui.visuals().warn_fg_color;
    let icon =
        egui::RichText::new(icons::WARNING).font(egui_phosphor::font_id(STATUS_TEXT_SIZE + 2.0));
    ui.label(icon.color(warn));
    let text = egui::RichText::new(message)
        .size(STATUS_TEXT_SIZE)
        .color(warn);
    ui.add(egui::Label::new(text).wrap());
    let settings = egui::RichText::new("Search settings").size(STATUS_TEXT_SIZE);
    actions.settings_requested |= ui.add(egui::Button::new(settings).frame(false)).clicked();
}

fn navigation(
    ui: &mut egui::Ui,
    state: &SearchStripState,
    actions: &mut SearchStripActions,
    color: egui::Color32,
) {
    let enabled = state.replace_availability.allows_actions();
    actions.next_requested |= theme::icon_button_with_hint(
        ui,
        "search.next",
        icons::ARROW_DOWN,
        "Next match",
        shortcut_tooltips::SEARCH_NEXT_MATCH,
        enabled,
    )
    .clicked();
    actions.previous_requested |= theme::icon_button_with_hint(
        ui,
        "search.previous",
        icons::ARROW_UP,
        "Previous match",
        shortcut_tooltips::SEARCH_PREVIOUS_MATCH,
        enabled,
    )
    .clicked();
    ui.label(
        egui::RichText::new(format!(
            "{} of {}",
            state.active_match_index.map_or(0, |i| i + 1),
            state.match_count
        ))
        .size(STATUS_TEXT_SIZE)
        .color(color),
    );
}

fn status_text(
    app: &ScratchpadApp,
    state: &SearchStripState,
    limited: bool,
    updating: bool,
) -> String {
    if updating {
        let progress = app.state.search_state.progress();
        return format!(
            "{} matches found · {} previews · updating…",
            progress.total_match_count, progress.displayed_match_count
        );
    }
    let count = if limited {
        format!("{}+ matches", state.match_count)
    } else {
        match_count_label(state.match_count)
    };
    let mut text = match (state.query.is_empty(), selected_place(app)) {
        // Before typing, only a captured selection is worth describing.
        (true, Some(place)) => format!("In {place}"),
        (true, None) => String::new(),
        (false, Some(place)) => format!("{count} in {place}"),
        (false, None) => {
            let text_files = state.result_groups.len() - state.names.name_only;
            format!("{count} in {}", file_count_label(text_files))
        }
    };
    if state.names.len() > 0 {
        text.push_str(" · ");
        text.push_str(&name_hit_label(state.names.len()));
    }
    let unread = app.tab_manager.cold_session_tabs().len();
    if state.scope == SearchScope::AllOpenTabs && !state.query.is_empty() && unread > 0 {
        text.push_str(" · ");
        text.push_str(&pluralize(unread, "tab"));
        text.push_str(" could not be read");
    }
    if app.state.search_state.scope_origin() == SearchScopeOrigin::SelectionDefault {
        text.push_str(" · selected text");
    }
    text
}

/// The lines and file of the selection the search is limited to, if any.
fn selected_place(app: &ScratchpadApp) -> Option<String> {
    let (index, buffer, _, range) = crate::app::app_state::search_state::selection::resolve(app)?;
    let b = app.tab_manager.tabs.as_slice()[index].buffer_by_id(buffer)?;
    let tree = b.document().piece_tree();
    let line = |offset| Some(tree.shown_line_index(offset)? + 1);
    Some(format!(
        "lines {}–{} of {}",
        line(range.start)?,
        line(range.end)?,
        b.name
    ))
}
