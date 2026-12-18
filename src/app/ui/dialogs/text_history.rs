//! A file's History and scrubber share the document's explicit Now and selected route.
mod footer;
mod list;
mod panel;
mod presentation;
mod recent;
mod scrubber;
mod selection;
pub(super) use crate::app::theme as style;
#[cfg(test)]
mod tests;
mod timeline;
mod tree_list;

use crate::app::{
    app_state::{
        ScratchpadApp,
        workspace::{self, mutation},
    },
    domain::{BufferState, buffer::TextHistoryEvent},
};
use eframe::egui;
pub(crate) use scrubber::history_scrubbing;

#[derive(Clone, Default)]
struct HistoryUi {
    opened: bool,
    all_files: bool,
    pending_file: Option<String>,
    open_error: bool,
    selected: Option<u64>,
    search: String,
    forget: Option<u64>,
    picker_index: usize,
    file_picked: bool,
    restore_focus: bool,
}
fn state_key() -> egui::Id {
    egui::Id::unique("history.tree.ui")
}
fn focus_id() -> egui::Id {
    egui::Id::unique("history.tree.focus")
}
fn rect_key() -> egui::Id {
    egui::Id::unique("history.tree.rect")
}
fn active_buffer(app: &ScratchpadApp) -> Option<u64> {
    app.tab_manager
        .active_tab()
        .map(|tab| tab.active_buffer().id)
}
fn close(ctx: &egui::Context, app: &mut ScratchpadApp) {
    app.state.dialogs.text_history.close();
    ctx.data_mut(|d| {
        let state = d.get_temp_mut_or_default::<HistoryUi>(state_key());
        state.opened = false;
        state.forget = None;
        state.restore_focus = false;
        state.search.clear();
    });
    egui::Popup::close_id(ctx, recent::picker_id());
    workspace::request_focus_for_active_view(app);
}

fn navigate(ctx: &egui::Context, app: &mut ScratchpadApp, buffer: u64, node: u64) -> bool {
    let focused = ctx.memory(|m| m.has_focus(focus_id()) || m.has_focus(scrubber::focus_id()));
    let result = mutation::navigate_text_history(app, buffer, node, true);
    if focused {
        keep_focus_from_editor(app);
    }
    if result && let Some(tab) = app.tab_manager.active_tab() {
        let buffer = tab.active_buffer();
        let offset = tab
            .layout
            .active_view()
            .and_then(|view| view.cursor_range)
            .map_or(0, |selection| selection.primary.index);
        crate::app::ui::editor_content::native_editor::history_feedback::mark(ctx, buffer, offset);
    }
    ctx.request_repaint();
    result
}

/// Modals, menus and pending prompts keep History and the scrubbers from reading keys.
pub(super) fn keys_belong_elsewhere(ctx: &egui::Context, app: &ScratchpadApp) -> bool {
    app.state.dialogs.any_modal_open()
        || egui::Popup::is_any_open(ctx)
        || workspace::pending_action(app).is_some()
}

/// Drops the editor's pending focus request so History or the scrubber keeps focus.
fn keep_focus_from_editor(app: &mut ScratchpadApp) {
    if let Some(view) = app
        .tab_manager
        .active_tab()
        .and_then(|t| t.layout.active_view())
        .map(|v| v.id)
    {
        workspace::consume_focus_request(app, view);
    }
}

fn history_ui(ctx: &egui::Context) -> Option<HistoryUi> {
    ctx.data(|d| d.get_temp::<HistoryUi>(state_key()))
}

/// Whether History's rail (true) or the scrubber (false) has focus and may read keys.
fn key_owner(ctx: &egui::Context, app: &ScratchpadApp) -> Option<bool> {
    let focused = |id| ctx.memory(|m| m.has_focus(id));
    if keys_belong_elsewhere(ctx, app) {
        None
    } else if app.state.dialogs.text_history.is_open() && focused(focus_id()) {
        Some(true)
    } else {
        (app.state.dialogs.history_scrubber.is_open() && focused(scrubber::focus_id()))
            .then_some(false)
    }
}

pub(crate) fn handle_text_history_navigation(ctx: &egui::Context, app: &mut ScratchpadApp) {
    let Some(rail) = key_owner(ctx, app) else {
        return;
    };
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        if rail {
            close(ctx, app);
        } else {
            scrubber::close(ctx, app);
        }
        return;
    }
    let timeline = rail && history_ui(ctx).is_some_and(|s| s.all_files);
    if timeline && let Some(action) = timeline::keyboard(ctx, app) {
        timeline::apply(ctx, app, action);
        return;
    }
    if resume_editor_input(ctx, app) || timeline {
        return;
    }
    // History follows its chosen file; the scrubber always follows the active one.
    let selected = rail
        .then(|| history_ui(ctx).and_then(|s| s.selected))
        .flatten();
    let Some(id) = selected.or_else(|| active_buffer(app)) else {
        return;
    };
    let target = app
        .tab_manager
        .buffer_by_id(id)
        .and_then(|buffer| keyboard_target(ctx, buffer));
    if let Some(target) = target {
        navigate(ctx, app, id, target);
    }
}

/// Where the arrow, Home and End keys pressed this frame move Now along the route.
fn keyboard_target(ctx: &egui::Context, buffer: &BufferState) -> Option<u64> {
    let document = buffer.document();
    let route = document.history_route();
    let mut position = document.operation_undo_depth();
    let mut changed = false;
    ctx.input_mut(|i| {
        for (key, target) in [
            (egui::Key::ArrowLeft, position.saturating_sub(1)),
            (egui::Key::ArrowDown, position.saturating_sub(1)),
            (egui::Key::ArrowRight, (position + 1).min(route.len())),
            (egui::Key::ArrowUp, (position + 1).min(route.len())),
            (egui::Key::Home, 0),
            (egui::Key::End, route.len()),
        ] {
            if i.consume_key(egui::Modifiers::NONE, key) {
                position = target;
                changed = true;
            }
        }
    });
    changed.then(|| position.checked_sub(1).map_or(0, |i| route[i]))
}

pub(crate) fn dismiss_text_history(ctx: &egui::Context, app: &mut ScratchpadApp) {
    if keys_belong_elsewhere(ctx, app) {
        return;
    }
    if (app.state.dialogs.text_history.is_open() || app.state.dialogs.history_scrubber.is_open())
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        if app.state.dialogs.text_history.is_open() {
            close(ctx, app);
        } else {
            scrubber::close(ctx, app);
        }
    }
}

pub(crate) fn show_text_history_window(ctx: &egui::Context, app: &mut ScratchpadApp) {
    let active = active_buffer(app);
    for buffer in app
        .tab_manager
        .tabs
        .as_mut_slice()
        .iter_mut()
        .flat_map(|tab| tab.buffers_mut())
    {
        let event = buffer.take_text_history_event();
        if Some(buffer.id) != active {
            continue;
        }
        match event {
            Some(TextHistoryEvent::Replay) if !app.state.dialogs.text_history.is_open() => {
                app.state.dialogs.zoom_scrubber = None;
                app.state.dialogs.history_scrubber.open();
            }
            Some(TextHistoryEvent::Edit) => app.state.dialogs.history_scrubber.close(),
            _ => {}
        }
    }
    if app.state.dialogs.text_history.is_open() {
        show_history(ctx, app);
    } else {
        ctx.data_mut(|d| d.get_temp_mut_or_default::<HistoryUi>(state_key()).opened = false);
    }
    if !app.state.dialogs.text_history.is_open() {
        scrubber::show(ctx, app);
    }
}

/// What the History panel asked for this frame, applied once the panel is drawn.
#[derive(Default)]
struct PanelOutcome {
    navigate: Option<(u64, u64)>,
    timeline: Option<timeline::Action>,
    forgotten: Option<u64>,
    reopen: Option<selection::ArchivedFile>,
}

fn show_history(ctx: &egui::Context, app: &mut ScratchpadApp) {
    let (mut state, old_selected, first) = prepare_history_state(ctx, app);
    let mut outcome = PanelOutcome::default();
    let should_close = panel::show(ctx, app, &mut state, |ui, app, state| {
        outcome = panel_contents(ui, app, state, first);
    });
    let picked = state.file_picked || old_selected != state.selected;
    let activate = (outcome.navigate.is_none() && picked && !first)
        .then_some(state.selected)
        .flatten();
    ctx.data_mut(|d| d.insert_temp(state_key(), state));
    if let Some(id) = activate {
        selection::activate(ctx, app, id);
    }
    if let Some(action) = outcome.timeline {
        timeline::apply(ctx, app, action);
    }
    if let Some((buffer, node)) = outcome.navigate {
        navigate(ctx, app, buffer, node);
    }
    if let Some(id) = outcome.forgotten {
        mutation::clear_text_history(app, &[id]);
    }
    if let Some(file) = outcome.reopen {
        selection::reopen(ctx, app, file);
    }
    if should_close {
        close(ctx, app);
    } else if ctx.memory(|m| m.has_focus(focus_id())) {
        keep_focus_from_editor(app);
    }
}

/// Notices, the file picker or search, the footer, then the timeline or one file's list.
fn panel_contents(
    ui: &mut egui::Ui,
    app: &ScratchpadApp,
    state: &mut HistoryUi,
    first: bool,
) -> PanelOutcome {
    let mut outcome = PanelOutcome::default();
    if state.open_error {
        ui.colored_label(
            ui.visuals().error_fg_color,
            "Could not open that history target. Details are in status history.",
        );
    }
    if state.pending_file.is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Opening document…");
        });
    }
    if state.all_files {
        recent::search(ui, state);
    } else {
        outcome.reopen = recent::picker(ui, app, state);
    }
    footer::validate(app, state);
    outcome.forgotten = footer::panel(ui, app, state);
    let height = ui.available_height().max(30.0);
    let acted = if state.all_files {
        outcome.timeline = timeline::show(ui, app, state, height);
        outcome.timeline.is_some()
    } else {
        let list = list::show(ui, app, state, height);
        outcome.navigate = list.navigate;
        list.focus
    };
    let focus = acted || std::mem::take(&mut state.restore_focus);
    history_focus(ui, app, focus, first);
    outcome
}

fn prepare_history_state(
    ctx: &egui::Context,
    app: &ScratchpadApp,
) -> (HistoryUi, Option<u64>, bool) {
    let mut state = ctx.data_mut(|d| d.get_temp_mut_or_default::<HistoryUi>(state_key()).clone());
    state.file_picked = false;
    let old_selected = state.selected;
    let first = !state.opened;
    if first {
        state.forget = None;
        state.restore_focus = false;
        state.search.clear();
    }
    state.opened = true;
    if let Some(target) = &state.pending_file {
        if let Some(buffer) = app
            .tab_manager
            .tabs
            .as_slice()
            .iter()
            .enumerate()
            .filter(|(i, _)| !app.tab_manager.cold_session_tabs().contains_key(i))
            .flat_map(|(_, tab)| tab.buffers())
            .find(|b| b.temp_id == *target)
        {
            state.selected = Some(buffer.id);
            state.pending_file = None;
            state.restore_focus = true;
        } else if !app.state.background_io.has_pending_retained_open(target) {
            state.pending_file = None;
            state.open_error = true;
        }
    }
    if first
        || !app.tab_manager.tabs.as_slice().iter().any(|tab| {
            state
                .selected
                .is_some_and(|id| tab.buffer_by_id(id).is_some())
        })
    {
        state.selected = active_buffer(app);
    }
    (state, old_selected, first)
}

fn history_focus(ui: &egui::Ui, app: &ScratchpadApp, focus: bool, first: bool) {
    let response = crate::app::ui::widget_ids::interact(
        ui,
        ui.min_rect(),
        focus_id(),
        egui::Sense::focusable_noninteractive(),
        "history-focus",
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListBox, true, "File history"));
    if focus || (first && !app.state.search_state.open() && !app.state.dialogs.any_modal_open()) {
        response.request_focus();
    }
    if response.has_focus() {
        style::lock_navigation_focus(ui.ctx(), focus_id());
    }
}

pub(super) fn editor_input_requested(ctx: &egui::Context) -> bool {
    ctx.input(|i| {
        i.events.iter().any(|event| match event {
            egui::Event::Text(text)
            | egui::Event::Paste(text)
            | egui::Event::Ime(
                egui::ImeEvent::Preedit { text, .. } | egui::ImeEvent::Commit(text),
            ) => !text.is_empty(),
            egui::Event::Cut => true,
            egui::Event::Key {
                key,
                modifiers,
                pressed: true,
                ..
            } => {
                matches!(
                    key,
                    egui::Key::Backspace | egui::Key::Delete | egui::Key::Enter
                ) || (matches!(key, egui::Key::Z | egui::Key::Y) && modifiers.command)
            }
            _ => false,
        })
    })
}

fn resume_editor_input(ctx: &egui::Context, app: &mut ScratchpadApp) -> bool {
    let resume = editor_input_requested(ctx);
    if resume {
        ctx.memory_mut(|m| {
            m.surrender_focus(focus_id());
            m.surrender_focus(scrubber::focus_id());
        });
        workspace::request_focus_for_active_view(app);
    }
    resume
}
