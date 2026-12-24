//! Says that the disk keeps the window waiting.
use super::status_attention_color;
use crate::app::app_state::ScratchpadApp;
use crate::app::services::chunk_store::DiskWait;
use crate::app::ui::widget_ids::{self, WidgetRole};
use eframe::egui;

const DETAIL: &str = "Text of this session is read from the disk, which takes longer than usual. \
     Scratchpad goes on by itself when the disk answers.";

pub(super) fn show(ui: &mut egui::Ui, app: &ScratchpadApp) {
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
    ui.separator();
    let color = status_attention_color(ui.visuals().dark_mode);
    widget_ids::surface_response(ui, "disk_wait", WidgetRole::Label, |ui| {
        ui.label(egui::RichText::new(message).color(color))
    })
    .on_hover_text(DETAIL);
}
