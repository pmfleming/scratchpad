//! Says that the disk keeps the window, or closing it, waiting.
use super::status_attention_color;
use crate::app::app_state::ScratchpadApp;
use crate::app::services::chunk_store::DiskWait;
use crate::app::ui::widget_ids::{self, WidgetRole};
use eframe::egui;

const READING: &str = "Text of this session is read from the disk, which takes longer than usual. \
     Scratchpad goes on by itself when the disk answers.";

const SAVING: &str = "The window closes when these files are saved. Closing it now keeps their text \
     in the session, and a file that is not saved yet stays as it was.";

pub(super) fn show(ui: &mut egui::Ui, app: &ScratchpadApp) {
    show_saves_before_exit(ui, app);
    show_reading(ui, app);
}

fn show_saves_before_exit(ui: &mut egui::Ui, app: &ScratchpadApp) {
    if !app.state.window.saves_before_exit.is_finishing() {
        return;
    }
    let files = match app.state.background_io.pending_file_saves() {
        1 => "1 file save".to_owned(),
        saves => format!("{saves} file saves"),
    };
    let message = format!("Finishing {files} before closing. Close again to close now.");
    show_message(ui, "saves_before_exit", message, SAVING);
}

fn show_reading(ui: &mut egui::Ui, app: &ScratchpadApp) {
    let store = app.state.persistence.session_store.opened_chunk_store();
    let message = match store.and_then(|store| store.disk_wait()) {
        None => return,
        Some(DiskWait::Begun { shown_in }) => {
            ui.ctx().request_repaint_after(shown_in);
            return;
        }
        Some(DiskWait::Waiting) => "Waiting for the disk…".to_owned(),
        Some(DiskWait::Over { took, shown_for }) => {
            ui.ctx().request_repaint_after(shown_for);
            format!("Waited {:.1} s for the disk", took.as_secs_f32())
        }
    };
    show_message(ui, "disk_wait", message, READING);
}

fn show_message(ui: &mut egui::Ui, id: &str, message: String, detail: &str) {
    ui.separator();
    let color = status_attention_color(ui.visuals().dark_mode);
    widget_ids::surface_response(ui, id, WidgetRole::Label, |ui| {
        ui.label(egui::RichText::new(message).color(color))
    })
    .on_hover_text(detail);
}
