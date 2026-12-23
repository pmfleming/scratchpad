//! Matches in closed documents. Moving through them only moves the highlight:
//! a row is a document to open, and Enter or a click opens it.
use super::super::result_model::{counted, match_count_label};
use super::super::state::{SearchStripActions, SearchStripState};
use super::{
    DOT_Y, ICON_X, RAIL_X, ROW_HEIGHT, TITLE_SIZE, append, editor_font, hit_format, list_focus_id,
    moved, paint_texts, row_response, show_list,
};
use crate::app::app_state::search_state::closed::{
    ClosedHit, ClosedSearch, LISTED_IN_ALL, waits_for_longer_query,
};
use crate::app::app_state::{ScratchpadApp, SearchFocusTarget, SearchStatus};
use crate::app::theme;
use crate::app::ui::dialogs::history_clock;
use crate::app::ui::widget_ids;
use eframe::egui;
use std::fmt::Write as _;

pub(super) fn show(
    ui: &mut egui::Ui,
    app: &ScratchpadApp,
    state: &mut SearchStripState,
    actions: &mut SearchStripActions,
) {
    let closed = &app.state.search_state.closed;
    let total = closed.hits.len();
    if total > 0 && ui.memory(|m| m.has_focus(list_focus_id())) {
        keyboard(ui, closed, actions);
    }
    let focus = show_list(ui, (total, closed.active), |ui, row| {
        show_row(ui, closed, row, actions);
    });
    state.sync_focus(&focus, SearchFocusTarget::Results);
}

fn keyboard(ui: &egui::Ui, closed: &ClosedSearch, actions: &mut SearchStripActions) {
    let consume = |key| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
    let last = closed.hits.len() - 1;
    for key in [
        egui::Key::ArrowDown,
        egui::Key::ArrowUp,
        egui::Key::Home,
        egui::Key::End,
    ] {
        if consume(key) {
            actions.closed_row = moved(key, closed.active, last);
            actions.focus_find = actions.closed_row.is_none();
        }
    }
    if consume(egui::Key::Enter) {
        actions.open_closed = Some(closed.active.unwrap_or(0));
    }
}

fn show_row(
    ui: &mut egui::Ui,
    closed: &ClosedSearch,
    index: usize,
    actions: &mut SearchStripActions,
) {
    let rect = widget_ids::allocate_exact_rect(ui, egui::vec2(ui.available_width(), ROW_HEIGHT));
    let Some(hit) = closed.hits.get(index) else {
        return;
    };
    let active = closed.active == Some(index);
    let response = row_response(ui, rect, ("search.results.closed", index));
    let subtitle = subtitle(hit);
    let label = format!("Line {} · {} · {subtitle}", hit.line_number, hit.preview);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, active, &label)
    });
    theme::row_fill(ui, rect, active, response.hovered());
    let dot = if active {
        theme::RailDot::Current
    } else {
        theme::RailDot::Filled
    };
    theme::rail(ui, rect, rect.left() + RAIL_X, rect.top() + DOT_Y, dot);
    let meta = format!("Ln {}", hit.line_number);
    paint_texts(ui, rect, ICON_X, [&meta, &subtitle], title(ui, hit));
    let document = &hit.document;
    let place = document
        .path
        .as_ref()
        .map_or_else(|| document.name.clone(), |path| path.display().to_string());
    if response
        .on_hover_text(format!("{place}\nOpens the document at this match."))
        .clicked()
    {
        actions.open_closed = Some(index);
    }
}

/// The document, when it was closed, and whether it has more matches.
fn subtitle(hit: &ClosedHit) -> String {
    let mut text = hit.document.name.clone();
    let closed_at = u64::try_from(hit.document.closed_at_unix_seconds).unwrap_or(0);
    let time = history_clock(closed_at);
    if !time.is_empty() {
        text.push_str(" · closed ");
        text.push_str(&time);
    }
    if hit.more_follow {
        text.push_str(" · more matches in this document");
    }
    text
}

fn title(ui: &egui::Ui, hit: &ClosedHit) -> egui::text::LayoutJob {
    let plain = egui::TextFormat::simple(editor_font(TITLE_SIZE), theme::text_primary(ui));
    let mut job = egui::text::LayoutJob::default();
    append(&mut job, &hit.preview[..hit.shown.start], plain.clone());
    append(
        &mut job,
        &hit.preview[hit.shown.clone()],
        hit_format(ui, &plain),
    );
    append(&mut job, &hit.preview[hit.shown.end..], plain);
    job
}

/// What the list says instead of rows, if it has none.
pub(super) fn empty_message(state: &SearchStripState, rows: usize) -> Option<&str> {
    if state.query.is_empty() {
        Some("Type to search the documents you closed.")
    } else if let Some(message) = state.progress.status.message() {
        Some(message)
    } else if rows > 0 {
        None
    } else if waits_for_longer_query(&state.query) {
        Some("Type at least two characters.")
    } else if state.progress.searching {
        Some("Searching\u{2026}")
    } else {
        Some("No matches in closed documents.")
    }
}

/// The status line: the matches so far, and how far the search has come.
pub(in super::super) fn status_text(app: &ScratchpadApp, state: &SearchStripState) -> String {
    let closed = &app.state.search_state.closed;
    if state.query.is_empty() || waits_for_longer_query(&state.query) {
        return String::new();
    }
    let matches = match_count_label(closed.hits.len());
    let documents = counted(closed.documents, "closed document", "closed documents");
    let mut text = match &state.progress.status {
        SearchStatus::Searching {
            scanned_targets, ..
        } => format!("{matches} · searched {scanned_targets} of {documents}…"),
        _ if closed.limit_reached => format!("First {LISTED_IN_ALL} matches"),
        _ => format!("{matches} in {} of {documents}", closed.with_matches),
    };
    if closed.unreadable > 0 {
        let _ = write!(text, " · {} could not be read", closed.unreadable);
    }
    text
}
