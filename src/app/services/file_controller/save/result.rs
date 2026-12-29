use super::FileController;
use crate::app::CanonicalPathKey;
use crate::app::app_state::{PendingSavePathAction, ScratchpadApp};
use crate::app::diagnostics;
use crate::app::domain::{DiskFileState, buffer::SavedText};
use crate::app::services::background_io::SaveError;
use std::path::{Path, PathBuf};

impl FileController {
    fn finalize_save(
        app: &mut ScratchpadApp,
        index: usize,
        path: PathBuf,
        disk_state: Option<DiskFileState>,
        saved: Option<SavedText>,
        action: PendingSavePathAction,
    ) {
        let close = action.close;
        let buffer_id = action.buffer_id;
        let settings_path = crate::app::app_state::settings_state::settings_path(app).to_path_buf();
        let old_key = app.tab_manager.tabs.as_slice()[index]
            .buffer_by_id(action.buffer_id)
            .and_then(|buffer| buffer.path_key.clone());
        let new_key = action
            .update_buffer_path
            .then(|| CanonicalPathKey::from_path(&path));
        {
            let Some(buffer) =
                app.tab_manager.tabs.as_mut_slice()[index].buffer_by_id_mut(action.buffer_id)
            else {
                return;
            };
            if let Some(format) = action.format_override {
                buffer.replace_format_without_text_change(format);
            }
            if action.update_buffer_path {
                Self::assign_saved_path(buffer, &path);
            }
            // The file holds the text as it is shown now.
            buffer.format.has_decoding_warnings = false;
            buffer.finish_save(saved, action.saved_revision);
            buffer.document_mut().seal_history_group();
            buffer.disk_state = disk_state;
            buffer.freshness = crate::app::domain::BufferFreshness::InSync;
            buffer.is_settings_file = buffer
                .path
                .as_ref()
                .is_some_and(|path| crate::app::paths_match(path, &settings_path));
        }
        if action.update_buffer_path {
            app.tab_manager.rebuild_buffer_tab_index();
        } else {
            app.tab_manager.note_changed_in_place();
        }
        validate_save_path_index(
            app,
            action.buffer_id,
            old_key,
            new_key,
            action.update_buffer_path,
        );
        crate::app::app_state::workspace::clear_status_message(app);
        app.check_saved_text(action.buffer_id);
        app.tab_manager.mark_session_dirty();
        app.apply_current_tab_ordering();
        crate::app::app_state::workspace::request_session_persist(app);
        // What was typed while the file was written keeps it open.
        let saved = app.tab_manager.buffer_by_id(buffer_id);
        if let Some(close) = close.filter(|_| saved.is_some_and(|buffer| !buffer.is_dirty)) {
            crate::app::commands::close_after_save(app, close);
        }
    }

    pub(crate) fn apply_async_save_result(
        app: &mut ScratchpadApp,
        action: PendingSavePathAction,
        path: PathBuf,
        disk_state: Option<DiskFileState>,
        saved: Option<SavedText>,
        result: Result<(), SaveError>,
    ) {
        if !crate::app::paths_match(&path, &action.expected_path) {
            return;
        }

        let Some((index, current_path)) =
            Self::find_buffer_location_for_save(app, action.buffer_id)
        else {
            return;
        };

        if !paths_match_optional(current_path.as_deref(), action.previous_path.as_deref()) {
            return;
        }

        match result {
            Ok(()) => {
                Self::finalize_save(app, index, path, disk_state, saved, action);
            }
            Err(SaveError::ChangedOnDisk) => Self::save_again_after_change(app, &action),
            Err(SaveError::Failed(error)) => {
                diagnostics::record_background_failure(
                    if action.update_buffer_path {
                        "save_as_result"
                    } else {
                        "save_file_result"
                    },
                    "file_controller::save",
                    &error,
                    [
                        ("path", action.expected_path.display().to_string()),
                        ("buffer", action.buffer_name),
                    ],
                );
                app.state.status.report_save_failed(error);
                app.state.window.saves_before_exit.stay_open();
            }
        }
    }
}

impl FileController {
    /// The file changed while its save was waiting. Saving again compares the
    /// two first, and asks what to do if both have changes.
    fn save_again_after_change(app: &mut ScratchpadApp, action: &PendingSavePathAction) {
        let Some(index) = Self::activate_buffer_in_its_tab(app, action.buffer_id) else {
            return;
        };
        if let Some(format) = &action.format_override {
            let (encoding, bom) = (&format.encoding_name, Some(format.has_bom));
            Self::save_file_with_encoding_at(app, index, encoding, bom);
        } else {
            Self::save_file_at(app, index);
        }
    }
}

fn validate_save_path_index(
    app: &ScratchpadApp,
    buffer_id: crate::app::domain::BufferId,
    old_key: Option<CanonicalPathKey>,
    new_key: Option<CanonicalPathKey>,
    update_buffer_path: bool,
) {
    if !update_buffer_path {
        return;
    }

    if let Some(old_key) = old_key.filter(|old| Some(old) != new_key.as_ref()) {
        debug_assert_ne!(
            app.tab_manager
                .path_tab_index
                .get(&old_key)
                .map(|owner| owner.0),
            Some(buffer_id),
            "old save-as path key was not removed"
        );
    }
    if let Some(new_key) = new_key {
        debug_assert_eq!(
            app.tab_manager
                .path_tab_index
                .get(&new_key)
                .map(|owner| owner.0),
            Some(buffer_id),
            "new save-as path key was not inserted exactly once"
        );
    }
}

fn paths_match_optional(left: Option<&Path>, right: Option<&Path>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => crate::app::paths_match(left, right),
        (None, None) => true,
        _ => false,
    }
}
