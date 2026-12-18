mod card;
mod track;
use super::{active_buffer, navigate};
use crate::app::{
    app_state::{ScratchpadApp, workspace},
    domain::{BufferState, buffer::HistoryToken},
    ui::dialogs::scrubber_chrome,
};
use eframe::egui;

const KEY_HINTS: &str = "← → Step   Home End Ends   Esc Close";

#[derive(Clone)]
struct Drag {
    buffer: u64,
    token: HistoryToken,
    cancelled: bool,
}
fn drag_key() -> egui::Id {
    egui::Id::unique("history.tree.drag")
}
pub(super) fn focus_id() -> egui::Id {
    egui::Id::unique("history.tree.scrubber")
}
pub(super) fn close(ctx: &egui::Context, app: &mut ScratchpadApp) {
    app.state.dialogs.history_scrubber.close();
    ctx.data_mut(|d| d.remove::<Drag>(drag_key()));
    workspace::request_focus_for_active_view(app);
}
pub(crate) fn history_scrubbing(ctx: &egui::Context, app: &ScratchpadApp) -> bool {
    app.state.dialogs.history_scrubber.is_open()
        && ctx.input(|i| i.pointer.any_down())
        && ctx
            .data(|d| d.get_temp::<Drag>(drag_key()))
            .is_some_and(|drag| {
                !drag.cancelled
                    && app.tab_manager.active_tab().is_some_and(|t| {
                        t.active_buffer().id == drag.buffer
                            && t.active_buffer().document().history_token() == drag.token
                    })
            })
}

pub(super) fn show(ctx: &egui::Context, app: &mut ScratchpadApp) {
    if !app.state.dialogs.history_scrubber.is_open() {
        ctx.data_mut(|d| d.remove::<Drag>(drag_key()));
        return;
    }
    let Some(id) = active_buffer(app) else {
        return;
    };
    let mut target = None;
    let mut open_history = false;
    let fill = app.state.app_settings.editor_background_color();
    scrubber_chrome::show_card(ctx, fill, "history_scrubber_window", "Scrubber", |ui| {
        let Some(tab) = app.tab_manager.active_tab() else {
            return;
        };
        let buffer = tab.active_buffer();
        open_history = card::header(ui, buffer);
        target = transport(ui, buffer);
        card::caption(ui, buffer);
        ui.label(egui::RichText::new(KEY_HINTS).size(11.0).weak());
    });
    if let Some(node) = target {
        apply_target(ctx, app, id, node);
    }
    if open_history {
        close(ctx, app);
        app.state.dialogs.text_history.open();
    }
}

fn transport(ui: &mut egui::Ui, buffer: &BufferState) -> Option<u64> {
    let ctx = ui.ctx().clone();
    let document = buffer.document();
    let route = document.history_route();
    let token = document.history_token();
    let drag = current_drag(&ctx, buffer.id, token);
    let enabled = drag.as_ref().is_none_or(|d| !d.cancelled);
    let mut position = document.operation_undo_depth();
    let (response, stepped) = ui
        .add_enabled_ui(enabled, |ui| card::transport(ui, buffer, &mut position))
        .inner;
    if response.has_focus() {
        super::style::lock_navigation_focus(&ctx, focus_id());
    }
    if stepped {
        ctx.memory_mut(|m| m.request_focus(focus_id()));
    }
    let changed = (response.changed() || stepped) && enabled;
    let grabbed = enabled && (response.is_pointer_button_down_on() || changed);
    let started = Drag {
        buffer: buffer.id,
        token,
        cancelled: false,
    };
    store_drag(&ctx, drag.or_else(|| grabbed.then_some(started)));
    changed.then(|| position.checked_sub(1).map_or(0, |i| route[i]))
}

/// The drag in progress, cancelled once another document or history change moves Now.
fn current_drag(ctx: &egui::Context, buffer: u64, token: HistoryToken) -> Option<Drag> {
    let mut drag = ctx.data(|d| d.get_temp::<Drag>(drag_key()))?;
    drag.cancelled |= drag.buffer != buffer || drag.token != token;
    Some(drag)
}

/// A drag lasts while the pointer is down and ends when it is released.
fn store_drag(ctx: &egui::Context, drag: Option<Drag>) {
    let pointer_down = ctx.input(|i| i.pointer.any_down());
    ctx.data_mut(|d| match drag {
        _ if !pointer_down => d.remove::<Drag>(drag_key()),
        Some(drag) => {
            d.insert_temp(drag_key(), drag);
        }
        None => {}
    });
}

fn apply_target(ctx: &egui::Context, app: &mut ScratchpadApp, id: u64, node: u64) {
    let applied = navigate(ctx, app, id, node);
    if let Some(buffer) = app.tab_manager.active_tab().map(|t| t.active_buffer()) {
        ctx.data_mut(|d| {
            if let Some(mut drag) = d.get_temp::<Drag>(drag_key()) {
                if applied && drag.buffer == buffer.id {
                    drag.token = buffer.document().history_token();
                } else {
                    drag.cancelled = true;
                }
                d.insert_temp(drag_key(), drag);
            }
        });
    }
}
