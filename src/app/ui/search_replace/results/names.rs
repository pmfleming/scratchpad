//! Rows for files whose name matched, listed before the text matches. A
//! name row is no match: it has no line, inclusion dot or replacement.
use super::super::result_model::match_count_label;
use super::super::state::{SearchStripActions, SearchStripState};
use super::{
    DOT_Y, ICON_X, RAIL_X, ROW_HEIGHT, TITLE_SIZE, TITLE_X, append, editor_font, hit_format,
    paint_texts, row_response,
};
use crate::app::app_state::SearchResultGroup;
use crate::app::theme;
use crate::app::ui::widget_ids;
use eframe::egui;
use std::ops::Range;

/// What a row of the results list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Row {
    /// A name hit, by its index.
    Name(usize),
    /// A text match, by its index.
    Text(usize),
}

impl SearchStripState {
    /// The content of list row `row`: the name hits come first.
    pub(super) fn row(&self, row: usize) -> Row {
        let names = self.names.len();
        if row < names {
            Row::Name(row)
        } else {
            Row::Text(row - names)
        }
    }

    /// The highlighted row: the chosen name hit, else the active match's.
    pub(super) fn active_row(&self) -> Option<usize> {
        self.names
            .active
            .or_else(|| Some(self.active_match_index? + self.names.len()))
    }
}

pub(super) fn show_name_row(
    ui: &mut egui::Ui,
    state: &SearchStripState,
    hit_index: usize,
    actions: &mut SearchStripActions,
) {
    let rect = widget_ids::allocate_exact_rect(ui, egui::vec2(ui.available_width(), ROW_HEIGHT));
    let Some((hit, group)) = state
        .names
        .hits
        .get(hit_index)
        .and_then(|hit| Some((hit, state.result_groups.get(hit.group)?)))
    else {
        return;
    };
    let active = state.names.active == Some(hit_index);
    let response = row_response(ui, rect, ("search.results.name", hit_index));
    let (label, subtitle) = name_row_texts(group);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, active, &label)
    });
    theme::row_fill(ui, rect, active, response.hovered());
    paint_name_marks(ui, rect, active);
    let title = name_title(ui, &group.buffer_label, &hit.range);
    paint_texts(ui, rect, TITLE_X, ["Name", &subtitle], title);
    if response.on_hover_text(&group.buffer_label).clicked() {
        actions.selected_name_hit = Some(hit_index);
    }
}

/// A name row's accessible label and its subtitle: how many text matches
/// the file has, and its tab when that is named differently.
fn name_row_texts(group: &SearchResultGroup) -> (String, String) {
    let detail = match group.total_match_count {
        0 => "no text matches".to_owned(),
        count => match_count_label(count),
    };
    let label = format!("File name · {} · {detail}", group.buffer_label);
    let subtitle = if group.tab_label == group.buffer_label {
        detail
    } else {
        format!("Tab: {} · {detail}", group.tab_label)
    };
    (label, subtitle)
}

/// The rail's dot (the current row's when `active`) and the file icon.
fn paint_name_marks(ui: &egui::Ui, rect: egui::Rect, active: bool) {
    let dot = if active {
        theme::RailDot::Current
    } else {
        theme::RailDot::Filled
    };
    theme::rail(ui, rect, rect.left() + RAIL_X, rect.top() + DOT_Y, dot);
    let icon =
        egui::Rect::from_min_size(rect.min + egui::vec2(ICON_X, 0.0), egui::vec2(20.0, 25.0));
    theme::text(ui, icon, egui_phosphor::FILE, 14.0, theme::text_muted(ui));
}

/// `name` with the characters `chars` drawn as a hit.
fn name_title(ui: &egui::Ui, name: &str, chars: &Range<usize>) -> egui::text::LayoutJob {
    let byte = |char_index| {
        name.char_indices()
            .nth(char_index)
            .map_or(name.len(), |(index, _)| index)
    };
    let (start, end) = (byte(chars.start), byte(chars.end));
    let plain = egui::TextFormat::simple(editor_font(TITLE_SIZE), theme::text_primary(ui));
    let mut job = egui::text::LayoutJob::default();
    append(&mut job, &name[..start], plain.clone());
    append(&mut job, &name[start..end], hit_format(ui, &plain));
    append(&mut job, &name[end..], plain);
    job
}
