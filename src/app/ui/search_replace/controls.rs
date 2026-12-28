use super::state::{SearchStripActions, SearchStripState};
mod shortcuts;
use crate::app::app_state::{SearchFocusTarget, SearchStatus};
use crate::app::services::search::SearchMode;
use crate::app::theme;
use eframe::egui;
use egui_phosphor as icons;
use shortcuts::{
    TextInputKind, consume_search_strip_shortcuts, consume_text_input_keys, drop_shortcut_text,
};

const TOGGLE_TEXT_SIZE: f32 = 13.0;
const TOGGLE_ICON_SIZE: f32 = 15.0;

pub(super) fn show_search_controls(
    ui: &mut egui::Ui,
    state: &mut SearchStripState,
    actions: &mut SearchStripActions,
    find_id: egui::Id,
    replace_id: egui::Id,
) {
    drop_shortcut_text(ui);
    find_keys(ui, state, actions, find_id);
    let (caret_width, find) = ui
        .horizontal(|ui| {
            let caret = replace_caret(ui, state);
            (
                caret.rect.width() + ui.spacing().item_spacing.x,
                find_field(ui, state, actions, find_id),
            )
        })
        .inner;
    state.sync_focus(&find, SearchFocusTarget::FindInput);
    if find.has_focus() {
        consume_text_input_keys(ui, actions, TextInputKind::Find);
    }
    if let SearchStatus::InvalidQuery(error) = &state.progress.status {
        ui.horizontal(|ui| {
            ui.add_space(caret_width);
            ui.label(
                egui::RichText::new(error)
                    .monospace()
                    .size(11.0)
                    .color(ui.visuals().error_fg_color),
            );
        });
    }
    let mut replace_focused = false;
    if state.replace_open {
        let replace = ui
            .horizontal(|ui| {
                ui.add_space(caret_width);
                field(
                    ui,
                    "Replace with",
                    &mut state.replacement,
                    replace_id,
                    false,
                    false,
                    |ui| {
                        flag(
                            ui,
                            &mut state.preserve_case,
                            "AB",
                            "Preserve case (Alt+P): needle → thread, Needle → Thread, NEEDLE → THREAD",
                        );
                    },
                )
            })
            .inner;
        state.sync_focus(&replace, SearchFocusTarget::ReplaceInput);
        replace_focused = replace.has_focus();
        if replace_focused {
            consume_text_input_keys(ui, actions, TextInputKind::Replace);
        }
    }
    consume_search_strip_shortcuts(ui, state, actions, find.has_focus() || replace_focused);
}

fn replace_caret(ui: &mut egui::Ui, state: &mut SearchStripState) -> egui::Response {
    let (icon, label) = if state.replace_open {
        (icons::CARET_DOWN, "Hide replace")
    } else {
        (icons::CARET_RIGHT, "Show replace")
    };
    let response = theme::icon_button(ui, "search.replace_toggle", icon, label, true);
    if response.clicked() {
        state.replace_open = !state.replace_open;
    }
    response
}

/// A frameless toggle that shows its state with the selection fill, like History's tabs.
fn toggle(
    ui: &mut egui::Ui,
    value: &mut bool,
    text: egui::RichText,
    name: &str,
    tooltip: &str,
) -> egui::Response {
    let response = ui
        .selectable_label(*value, text)
        .accessible_name(name)
        .on_hover_text(tooltip);
    if response.clicked() {
        *value = !*value;
    }
    response
}

fn flag(ui: &mut egui::Ui, value: &mut bool, label: &str, tooltip: &str) {
    toggle(
        ui,
        value,
        egui::RichText::new(label)
            .monospace()
            .size(TOGGLE_TEXT_SIZE),
        tooltip.split('\n').next().unwrap_or(tooltip),
        tooltip,
    );
}

fn icon(glyph: &str) -> egui::RichText {
    egui::RichText::new(glyph).font(egui_phosphor::font_id(TOGGLE_ICON_SIZE))
}

/// A full-width flat input with its toggles inside the same frame, and a
/// magnifying glass at its start when its text is something to look for
/// (`looks_for`).
fn field(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    id: egui::Id,
    invalid: bool,
    looks_for: bool,
    controls: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let multi_id = id.with("multiline");
    let mut multiline =
        ui.data(|d| d.get_temp::<bool>(multi_id)).unwrap_or(false) || value.contains('\n');
    let stroke = if invalid {
        egui::Stroke::new(1.0, ui.visuals().error_fg_color)
    } else if ui.memory(|m| m.has_focus(id)) {
        ui.visuals().selection.stroke
    } else {
        ui.visuals().widgets.inactive.bg_stroke
    };
    let align = if multiline {
        egui::Align::Min
    } else {
        egui::Align::Center
    };
    let response = egui::Frame::NONE
        .fill(ui.visuals().extreme_bg_color)
        .stroke(stroke)
        .inner_margin(egui::Margin::symmetric(4, 2))
        .show(ui, |ui| {
            ui.with_layout(egui::Layout::right_to_left(align), |ui| {
                toggle(
                    ui,
                    &mut multiline,
                    icon(icons::ARROWS_OUT_LINE_VERTICAL),
                    &format!("Expand {label} to multiple lines"),
                    "Multiple lines; Ctrl+Shift+Enter inserts a newline",
                );
                controls(ui);
                ui.with_layout(egui::Layout::left_to_right(align), |ui| {
                    let edit = text_edit(ui, value, id, label, multiline, looks_for);
                    ui.add(edit).accessible_name(label)
                })
                .inner
            })
            .inner
        })
        .inner;
    ui.data_mut(|d| d.insert_temp(multi_id, multiline));
    response
}

/// The text edit of a field, on one line or several, with a magnifying glass
/// when its text is something to look for (`looks_for`).
fn text_edit<'t>(
    ui: &egui::Ui,
    value: &'t mut String,
    id: egui::Id,
    label: &str,
    multiline: bool,
    looks_for: bool,
) -> egui::TextEdit<'t> {
    let edit = if multiline {
        egui::TextEdit::multiline(value)
            .desired_rows(3)
            .return_key(egui::KeyboardShortcut::new(
                egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
                egui::Key::Enter,
            ))
    } else {
        egui::TextEdit::singleline(value)
    };
    let edit = edit
        .id(id)
        .desired_width(ui.available_width())
        .hint_text(label)
        .frame(egui::Frame::NONE);
    if looks_for {
        crate::app::ui::search_icon::with_search_icon(ui, edit, multiline)
    } else {
        edit
    }
}

fn find_field(
    ui: &mut egui::Ui,
    state: &mut SearchStripState,
    actions: &mut SearchStripActions,
    find_id: egui::Id,
) -> egui::Response {
    let invalid = matches!(state.progress.status, SearchStatus::InvalidQuery(_));
    // Right-to-left: the last control added sits nearest the text.
    field(ui, "Find", &mut state.query, find_id, invalid, true, |ui| {
        recent_menu(ui, &state.recent, actions);
        let mut regex = state.mode == SearchMode::Regex;
        flag(
            ui,
            &mut regex,
            ".*",
            &format!(
                "{}\nReplacement captures: $1, ${{name}}, $$",
                crate::app::shortcut_tooltips::SEARCH_MODE_REGEX
            ),
        );
        state.mode = if regex {
            SearchMode::Regex
        } else {
            SearchMode::PlainText
        };
        // A regex says itself what it finds.
        ui.add_enabled_ui(!regex, |ui| {
            flag(
                ui,
                &mut state.ignore_accents,
                "é",
                crate::app::shortcut_tooltips::SEARCH_IGNORE_ACCENTS,
            );
        });
        flag(
            ui,
            &mut state.whole_word,
            "W",
            crate::app::shortcut_tooltips::SEARCH_WHOLE_WORD,
        );
        flag(
            ui,
            &mut state.match_case,
            "Aa",
            crate::app::shortcut_tooltips::SEARCH_MATCH_CASE,
        );
    })
}

fn recent_menu(
    ui: &mut egui::Ui,
    recent: &[crate::app::app_state::search_state::recent::RecentSearch],
    actions: &mut SearchStripActions,
) {
    let button = theme::icon_button_with_hint(
        ui,
        "search.recent",
        icons::CLOCK_COUNTER_CLOCKWISE,
        "Recent searches",
        "Recent searches (Alt+↑ ↓ in Find)",
        true,
    );
    egui::Popup::menu(&button)
        .frame(egui::Frame::popup(ui.style()).corner_radius(egui::CornerRadius::ZERO))
        .show(|ui| {
            if recent.is_empty() {
                ui.label(egui::RichText::new("No recent searches").weak());
            }
            for (i, recent) in recent.iter().enumerate() {
                if ui.button(recent.query.replace('\n', "⏎")).clicked() {
                    actions.recent_index = Some(i);
                    ui.close();
                }
            }
        });
}

/// In a single-line Find field, Alt+↑ ↓ step through recent searches and ↓ enters the results.
fn find_keys(
    ui: &mut egui::Ui,
    state: &SearchStripState,
    actions: &mut SearchStripActions,
    find_id: egui::Id,
) {
    if !ui.memory(|m| m.has_focus(find_id)) || state.query.contains('\n') {
        return;
    }
    let consume = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
    // Alt first: an unmodified shortcut also matches Alt.
    let older = consume(egui::Modifiers::ALT, egui::Key::ArrowUp);
    let newer = consume(egui::Modifiers::ALT, egui::Key::ArrowDown);
    if !older && !newer && consume(egui::Modifiers::NONE, egui::Key::ArrowDown) {
        actions.focus_results = state.has_rows();
    }
    if (older || newer) && !state.recent.is_empty() {
        let history_id = find_id.with("recent_position");
        let current = ui.data(|d| d.get_temp::<usize>(history_id));
        let index = if older {
            current.map_or(0, |i| (i + 1).min(state.recent.len() - 1))
        } else {
            current.unwrap_or(1).saturating_sub(1)
        };
        ui.data_mut(|d| d.insert_temp(history_id, index));
        actions.recent_index = Some(index);
    }
}
