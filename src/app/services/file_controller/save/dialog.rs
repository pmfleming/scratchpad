//! Save As runs its native dialog on a worker thread. The old blocking call
//! froze the event loop for as long as the dialog was open, which desktops
//! report as "Application Not Responding". Work that used to follow the
//! blocking call (closing the prompted tab, continuing Save All) now runs when
//! the dialog answers.

use super::{FileController, SavePathPurpose, default_save_as_file_name};
use crate::app::app_state::{ScratchpadApp, StatusDomain, StatusSeverity};
use crate::app::domain::buffer::title::title_file_name;
use crate::app::domain::{BufferId, PendingAction};
use crate::app::platform_file;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

/// A Save As dialog running on its own thread, and what to do with its answer.
pub(crate) struct SaveDialogState {
    pub(crate) rx: Receiver<Option<PathBuf>>,
    pub(crate) buffer_id: BufferId,
    pub(crate) purpose: SavePathPurpose,
    /// The prompt this save answers; it closes or clears once the save queues.
    pub(crate) prompt: Option<PendingAction>,
}

impl FileController {
    /// Opens the Save As dialog for the active buffer of tab `index`. Returns
    /// `false`: nothing is queued until the dialog answers.
    pub(super) fn request_save_path(
        app: &mut ScratchpadApp,
        index: usize,
        purpose: SavePathPurpose,
    ) -> bool {
        if app.state.pending_save_dialog.is_some() {
            app.state
                .status
                .set_info_status_in_domain(StatusDomain::File, "The save dialog is already open.");
            return false;
        }
        if Self::must_wait_to_save(app, index) {
            return false;
        }
        crate::app::app_state::note_titles::settle(app);
        let Some(buffer) = app
            .tab_manager
            .tabs
            .as_slice()
            .get(index)
            .map(|tab| tab.active_buffer())
        else {
            return false;
        };
        let buffer_id = buffer.id;
        let file_name = if buffer.is_named_by_text() {
            title_file_name(&buffer.name)
        } else {
            default_save_as_file_name(&buffer.name)
        };
        let folders = app
            .state
            .app_settings
            .workspace
            .save_dialog_folders(buffer.path.as_deref().and_then(Path::parent));
        let prompt = prompt_about(app, buffer_id);
        match platform_file::spawn_pick_save_as_path(file_name, folders) {
            Ok(rx) => {
                app.state.pending_save_dialog = Some(SaveDialogState {
                    rx,
                    buffer_id,
                    purpose,
                    prompt,
                });
                app.state
                    .status
                    .set_info_status_in_domain(StatusDomain::File, "Save dialog opened.");
            }
            Err(error) => app.state.status.set_status_with_detail(
                StatusSeverity::Error,
                StatusDomain::File,
                "Could not open the save dialog.",
                error.to_string(),
            ),
        }
        false
    }

    /// Whether the open save dialog is choosing a path for `buffer_id`.
    pub(crate) fn is_choosing_save_path_for(app: &ScratchpadApp, buffer_id: BufferId) -> bool {
        app.state
            .pending_save_dialog
            .as_ref()
            .is_some_and(|pending| pending.buffer_id == buffer_id)
    }

    pub(crate) fn poll_save_dialog(app: &mut ScratchpadApp, ctx: &egui::Context) {
        let Some((pending, answer)) =
            platform_file::take_closed_dialog(&mut app.state.pending_save_dialog, |p| &p.rx, ctx)
        else {
            return;
        };
        let queued = if let Some(path) = &answer {
            Self::save_to_chosen_path(app, pending.buffer_id, pending.purpose, path.clone())
        } else {
            app.state
                .status
                .set_info_status_in_domain(StatusDomain::File, "Save cancelled.");
            false
        };
        crate::app::commands::finish_save_dialog(
            app,
            answer.as_deref(),
            pending.buffer_id,
            pending.prompt.filter(|_| queued),
        );
    }

    /// Queues the save of `buffer_id` to `path`; `true` when it queued.
    pub(super) fn save_to_chosen_path(
        app: &mut ScratchpadApp,
        buffer_id: BufferId,
        purpose: SavePathPurpose,
        path: PathBuf,
    ) -> bool {
        let Some(index) = Self::activate_buffer_in_its_tab(app, buffer_id) else {
            app.state.status.set_warning_status_in_domain(
                StatusDomain::File,
                "The document closed before it could be saved.",
            );
            return false;
        };
        let Some(index) = Self::load_for_file_change(app, index) else {
            return false;
        };
        match purpose {
            SavePathPurpose::SaveAs { format_override } => {
                Self::save_buffer_to_path(app, index, path, true, format_override)
            }
            SavePathPurpose::SaveCopy => Self::save_copy_to_path(app, index, path),
        }
    }

    /// Saves act on a tab's active buffer; make `buffer_id` active again in
    /// case the user switched views while the dialog was open.
    pub(super) fn activate_buffer_in_its_tab(
        app: &mut ScratchpadApp,
        buffer_id: BufferId,
    ) -> Option<usize> {
        let (index, _) = Self::find_buffer_location_for_save(app, buffer_id)?;
        let tab = app.tab_manager.tabs.as_mut_slice().get_mut(index)?;
        tab.activate_buffer(buffer_id).then_some(index)
    }
}

/// The prompt on screen that saving `buffer_id` answers.
pub(super) fn prompt_about(app: &ScratchpadApp, buffer_id: BufferId) -> Option<PendingAction> {
    let prompt = app.tab_manager.pending_action;
    prompt.filter(|prompt| prompt_shows_buffer(app, *prompt, buffer_id))
}

/// Whether `prompt` is about `buffer_id`, so saving it answers the prompt.
fn prompt_shows_buffer(app: &ScratchpadApp, prompt: PendingAction, buffer_id: BufferId) -> bool {
    let tabs = app.tab_manager.tabs.as_slice();
    match prompt {
        PendingAction::CloseTab(index) => tabs
            .get(index)
            .is_some_and(|tab| tab.buffer_by_id(buffer_id).is_some()),
        PendingAction::CloseView { tab_index, view_id }
        | PendingAction::SaveConflict { tab_index, view_id } => tabs
            .get(tab_index)
            .and_then(|tab| tab.buffer_for_view(view_id))
            .is_some_and(|buffer| buffer.id == buffer_id),
    }
}
