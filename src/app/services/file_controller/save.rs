use super::FileController;
use crate::app::app_state::{
    PendingBackgroundAction, PendingSavePathAction, ScratchpadApp, StatusDomain, StatusSeverity,
};
use crate::app::diagnostics;
use crate::app::domain::{
    BufferFreshness, BufferId, BufferState, DiskFileState, DocumentSnapshot, EditorViewState,
    EncodingSource, FileHolder, PendingAction, TextFormatMetadata, WorkspaceTab,
};
use crate::app::services::file_service::{ExpectedFile, FileService};
use crate::app::{FilePath, PathMatch};
use std::path::{Path, PathBuf};

mod dialog;
pub(crate) use dialog::SaveDialogState;
mod disk_state;
mod duplicate;
mod observation;
mod reload;
mod result;

struct SaveWriteRequest {
    buffer_id: BufferId,
    path: PathBuf,
    previous_path: Option<PathBuf>,
    buffer_name: String,
    revision: crate::app::domain::buffer::DocumentRevision,
    snapshot: DocumentSnapshot,
    format: TextFormatMetadata,
}

/// What a path chosen in the save dialog is for.
pub(crate) enum SavePathPurpose {
    SaveAs {
        format_override: Option<TextFormatMetadata>,
    },
    SaveCopy,
}

struct ActiveBufferPath {
    buffer_id: BufferId,
    path: PathBuf,
}

impl FileController {
    pub(crate) fn save_file(app: &mut ScratchpadApp) {
        let index = app.tab_manager.active_tab_index;
        let _ = Self::save_file_at(app, index);
    }

    pub(crate) fn save_file_at(app: &mut ScratchpadApp, index: usize) -> bool {
        let Some(index) = Self::load_for_file_change(app, index) else {
            return false;
        };

        let _ = Self::refresh_buffer_disk_state(app, index);
        if Self::defer_save_for_observation(app, index, None, None) {
            return false;
        }
        Self::save_checked_file_at(app, index)
    }

    /// Saves a file that was just compared with the disk.
    fn save_checked_file_at(app: &mut ScratchpadApp, index: usize) -> bool {
        if let Some(path) = Self::buffer_path(app, index) {
            Self::save_existing_path(app, index, path, None)
        } else {
            Self::save_file_as_at(app, index)
        }
    }

    pub(crate) fn save_file_as(app: &mut ScratchpadApp) {
        let index = app.tab_manager.active_tab_index;
        let _ = Self::save_file_as_at(app, index);
    }

    /// Saves with `encoding_name`; `bom` overrides the byte order mark when the encoding has one.
    pub(crate) fn save_file_with_encoding_at(
        app: &mut ScratchpadApp,
        index: usize,
        encoding_name: &str,
        bom: Option<bool>,
    ) -> bool {
        let Some(index) = Self::load_for_file_change(app, index) else {
            return false;
        };

        let _ = Self::refresh_buffer_disk_state(app, index);
        if Self::defer_save_for_observation(app, index, Some(encoding_name.to_owned()), bom) {
            return false;
        }
        Self::save_checked_file_with_encoding_at(app, index, encoding_name, bom)
    }

    /// As [`Self::save_file_with_encoding_at`], for a file that was just
    /// compared with the disk.
    fn save_checked_file_with_encoding_at(
        app: &mut ScratchpadApp,
        index: usize,
        encoding_name: &str,
        bom: Option<bool>,
    ) -> bool {
        let format = match Self::format_with_selected_encoding(app, index, encoding_name, bom) {
            Ok(format) => format,
            Err(error) => {
                diagnostics::record_io_error_with_details(
                    "save_with_encoding",
                    Self::buffer_path(app, index).as_deref(),
                    "file_controller::save",
                    &error,
                    [("encoding", encoding_name.to_owned())],
                );
                app.state.status.set_status_with_detail(
                    StatusSeverity::Error,
                    StatusDomain::Encoding,
                    "Could not save this file with that encoding.",
                    error.to_string(),
                );
                return false;
            }
        };

        if let Some(path) = Self::buffer_path(app, index) {
            Self::save_existing_path(app, index, path, Some(format))
        } else {
            Self::save_new_path(app, index, Some(format))
        }
    }

    pub(crate) fn save_file_as_at(app: &mut ScratchpadApp, index: usize) -> bool {
        if app.tab_manager.tabs.as_slice().is_empty()
            || index >= app.tab_manager.tabs.as_slice().len()
        {
            return false;
        }

        Self::save_new_path(app, index, None)
    }

    pub(crate) fn save_conflict_overwrite(app: &mut ScratchpadApp, index: usize) -> bool {
        let Some(index) = Self::load_for_file_change(app, index) else {
            return false;
        };
        let Some(target) = Self::active_buffer_path(app, index) else {
            return false;
        };

        Self::save_buffer_to_path(app, index, target.path, false, None)
    }

    fn save_existing_path(
        app: &mut ScratchpadApp,
        index: usize,
        path: PathBuf,
        format_override: Option<TextFormatMetadata>,
    ) -> bool {
        if !Self::can_save_existing_path(app, index) {
            return false;
        }

        Self::save_buffer_to_path(app, index, path, false, format_override)
    }

    fn can_save_existing_path(app: &mut ScratchpadApp, index: usize) -> bool {
        if Self::must_wait_to_save(app, index) {
            return false;
        }
        let freshness = app.tab_manager.tabs.as_slice()[index]
            .active_buffer()
            .freshness;
        if matches!(
            freshness,
            BufferFreshness::ConflictOnDisk
                | BufferFreshness::MissingOnDisk
                | BufferFreshness::StaleOnDisk
        ) {
            let status_message = app.tab_manager.tabs.as_slice()[index]
                .active_buffer()
                .disk_status_message();
            crate::app::app_state::workspace::set_pending_action(
                app,
                Some(PendingAction::SaveConflict {
                    tab_index: index,
                    view_id: app.tab_manager.tabs.as_slice()[index].layout.active_view_id,
                }),
            );
            if let Some(message) = status_message {
                app.state
                    .status
                    .set_warning_status_in_domain(StatusDomain::Disk, message);
            }
            return false;
        }

        true
    }

    /// Whether the file at `path` is, or may be, the one of tab `index` and
    /// holds bytes that its encoding could not read, which the text therefore
    /// lacks. Says how to save anyway.
    fn would_lose_unreadable_bytes(app: &mut ScratchpadApp, index: usize, path: &Path) -> bool {
        let buffer = app.tab_manager.tabs.as_slice()[index].active_buffer();
        let may_be_own = |own: &PathBuf| {
            FilePath::new(own).compare(&FilePath::new(path)) != PathMatch::Different
        };
        if !buffer.format.has_decoding_warnings || !buffer.path.as_ref().is_some_and(may_be_own) {
            return false;
        }
        let encoding = &buffer.format.encoding_name;
        let message = format!(
            "Not saved: part of this file is not {encoding} and would be lost. Reopen it with its real encoding, or choose Save under Encoding to keep the text as shown."
        );
        app.state
            .status
            .set_warning_status_in_domain(StatusDomain::Encoding, message);
        true
    }

    /// Whether the active text of tab `index` is not whole yet, so that it
    /// must not be written to any file. Says what it waits for.
    fn must_wait_to_save(app: &mut ScratchpadApp, index: usize) -> bool {
        let waits = app
            .tab_manager
            .tabs
            .get(index)
            .and_then(incomplete_text_message);
        if let Some(message) = waits {
            app.state
                .status
                .set_info_status_in_domain(StatusDomain::File, message);
        }
        waits.is_some()
    }

    /// Opens the save dialog; the save queues when it answers, so this
    /// returns `false`.
    fn save_new_path(
        app: &mut ScratchpadApp,
        index: usize,
        format_override: Option<TextFormatMetadata>,
    ) -> bool {
        Self::request_save_path(app, index, SavePathPurpose::SaveAs { format_override })
    }

    fn buffer_path(app: &ScratchpadApp, index: usize) -> Option<PathBuf> {
        app.tab_manager
            .tabs
            .as_slice()
            .get(index)?
            .active_buffer()
            .path
            .clone()
    }

    fn active_buffer_path(app: &ScratchpadApp, index: usize) -> Option<ActiveBufferPath> {
        let buffer = app.tab_manager.tabs.as_slice().get(index)?.active_buffer();
        Some(ActiveBufferPath {
            buffer_id: buffer.id,
            path: buffer.path.clone()?,
        })
    }

    /// Save As of tab `index` to `path`, as the dialog's answer does; whether
    /// the write was queued.
    #[cfg(test)]
    pub(crate) fn save_as_for_test(app: &mut ScratchpadApp, index: usize, path: PathBuf) -> bool {
        Self::save_buffer_to_path(app, index, path, true, None)
    }

    fn save_buffer_to_path(
        app: &mut ScratchpadApp,
        index: usize,
        path: PathBuf,
        update_buffer_path: bool,
        format_override: Option<TextFormatMetadata>,
    ) -> bool {
        if app.tab_manager.cold_session_tabs().contains_key(&index) {
            // Its text is still only in the store: the file would be emptied.
            app.state.status.set_warning_status_in_domain(
                StatusDomain::File,
                "This document is not loaded yet, so it was not saved.",
            );
            return false;
        }
        if Self::must_wait_to_save(app, index) {
            return false;
        }
        if format_override.is_none() && Self::would_lose_unreadable_bytes(app, index, &path) {
            return false;
        }
        let buffer_id = app.tab_manager.tabs.as_slice()[index].active_buffer().id;
        if update_buffer_path && Self::is_taken_by_open_file(app, Some(buffer_id), &path) {
            return false;
        }

        if app
            .state
            .background_io
            .has_pending_save_for_buffer(buffer_id)
        {
            app.state.status.set_info_status_in_domain(
                StatusDomain::File,
                "Wait for the current save to finish before saving again.",
            );
            return false;
        }

        let buffer = app.tab_manager.tabs.as_slice()[index].active_buffer();
        let expected = expected_file(buffer, update_buffer_path);
        let request = {
            SaveWriteRequest {
                buffer_id: buffer.id,
                path: path.clone(),
                previous_path: buffer.path.clone(),
                buffer_name: buffer.name.clone(),
                revision: buffer.document().revision_key(),
                snapshot: buffer.document_snapshot(),
                format: format_override
                    .clone()
                    .unwrap_or_else(|| buffer.format.clone()),
            }
        };
        app.queue_background_path_save(
            request.path.clone(),
            request.snapshot,
            request.format.clone(),
            PendingSavePathAction {
                since: std::time::Instant::now(),
                buffer_id: request.buffer_id,
                expected_path: request.path,
                previous_path: request.previous_path,
                buffer_name: request.buffer_name,
                saved_revision: request.revision,
                update_buffer_path,
                format_override,
                close: None,
            },
            expected,
        )
    }

    /// Whether a document other than `own` has the file at `path` open, or may
    /// have: that is said, and the document shown if it is known.
    fn is_taken_by_open_file(app: &mut ScratchpadApp, own: Option<BufferId>, path: &Path) -> bool {
        let target = FilePath::new(path);
        let message = match app.tab_manager.other_holder(&target, own) {
            FileHolder::Open(owner) => {
                Self::activate_open_path(app, path, owner);
                "That file is already open.".to_owned()
            }
            FileHolder::MaybeOpen => format!(
                "Not saved: {} may be open in another tab, which cannot be checked now. Close that tab or choose another name.",
                path.file_name().unwrap_or_default().display()
            ),
            FileHolder::Nobody if app.state.background_io.is_saving_another_as(&target, own) => {
                "Not saved: another document is being saved to that file.".to_owned()
            }
            FileHolder::Nobody => return false,
        };
        app.state
            .status
            .set_warning_status_in_domain(StatusDomain::File, message);
        true
    }

    fn format_with_selected_encoding(
        app: &ScratchpadApp,
        index: usize,
        encoding_name: &str,
        bom: Option<bool>,
    ) -> std::io::Result<TextFormatMetadata> {
        let canonical = FileService::canonical_encoding_name(encoding_name)?;
        let mut format = app.tab_manager.tabs.as_slice()[index]
            .active_buffer()
            .format
            .clone();
        format.encoding_name = canonical;
        format.encoding_source = EncodingSource::ExplicitUserChoice;
        if let Some(bom) = bom {
            format.has_bom = bom;
        }
        if !FileService::encoding_supports_bom(&format.encoding_name)? {
            format.has_bom = false;
        }
        Ok(format)
    }

    fn has_pending_reload_for_buffer(app: &ScratchpadApp, buffer_id: BufferId) -> bool {
        app.state
            .background_io
            .has_pending_reload_for_buffer(buffer_id)
    }

    fn has_pending_reopen_with_encoding_for_buffer(
        app: &ScratchpadApp,
        buffer_id: BufferId,
    ) -> bool {
        app.state
            .background_io
            .has_pending_reopen_with_encoding_for_buffer(buffer_id)
    }

    fn find_buffer_location(
        app: &mut ScratchpadApp,
        buffer_id: BufferId,
    ) -> Option<(usize, PathBuf)> {
        let tab_index =
            crate::app::app_state::workspace::mutation::tab_index_for_buffer(app, buffer_id)?;
        app.tab_manager
            .tabs
            .as_slice()
            .get(tab_index)?
            .buffer_by_id(buffer_id)
            .and_then(|buffer| buffer.path.clone())
            .map(|path| (tab_index, path))
    }

    pub(super) fn find_buffer_location_for_save(
        app: &mut ScratchpadApp,
        buffer_id: BufferId,
    ) -> Option<(usize, Option<PathBuf>)> {
        let tab_index =
            crate::app::app_state::workspace::mutation::tab_index_for_buffer(app, buffer_id)?;
        app.tab_manager
            .tabs
            .as_slice()
            .get(tab_index)?
            .buffer_by_id(buffer_id)
            .map(|buffer| (tab_index, buffer.path.clone()))
    }
}

/// Which file a save of `buffer` may replace: one just chosen in the save
/// dialog, or else the one its text was compared with.
fn expected_file(buffer: &BufferState, chosen_now: bool) -> ExpectedFile {
    if chosen_now {
        return ExpectedFile::Any;
    }
    if buffer.awaits_first_save() {
        return ExpectedFile::Missing;
    }
    let known = buffer.disk_state.clone();
    known.map_or(ExpectedFile::Any, ExpectedFile::Unchanged)
}

fn incomplete_text_message(tab: &WorkspaceTab) -> Option<&'static str> {
    let buffer = tab.active_buffer();
    if buffer.is_loading_preview {
        return Some("Wait for the large file to finish loading before saving.");
    }
    let has_input_waiting = |view: &EditorViewState| {
        view.buffer_id == buffer.id && !view.deferred_editor_events.is_empty()
    };
    (buffer.is_preparing_text() || tab.layout.views().iter().any(has_input_waiting))
        .then_some("Wait for accepted input to finish before saving.")
}

fn default_save_as_file_name(buffer_name: &str) -> String {
    let trimmed = buffer_name.trim();
    let mut file_name = if trimmed.is_empty() {
        "untitled".to_owned()
    } else {
        trimmed.to_owned()
    };

    if Path::new(&file_name).extension().is_none() {
        file_name.push_str(".txt");
    }

    file_name
}

#[cfg(test)]
mod tests;
