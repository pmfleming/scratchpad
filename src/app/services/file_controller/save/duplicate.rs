use super::SavePathPurpose;
use super::{FileController, ScratchpadApp, StatusDomain};
use crate::app::domain::{BufferState, WorkspaceTab};
use std::path::PathBuf;

impl FileController {
    /// Opens the save dialog for the copy; the copy is made when it answers.
    pub(crate) fn save_conflict_as_copy(app: &mut ScratchpadApp, index: usize) -> bool {
        Self::request_save_path(app, index, SavePathPurpose::SaveCopy)
    }

    pub(super) fn save_copy_to_path(app: &mut ScratchpadApp, index: usize, path: PathBuf) -> bool {
        if Self::must_wait_to_save(app, index) {
            return false;
        }
        if Self::activate_existing_path(app, &path) {
            app.state.status.set_warning_status_in_domain(
                StatusDomain::File,
                "Choose a different path for the copy.",
            );
            return false;
        }
        app.save_table_views();
        let Some(tab) = app.tab_manager.tabs.as_slice().get(index) else {
            return false;
        };
        let original = tab.active_buffer();
        let text = match original.document().try_extract_text() {
            Ok(text) => text,
            Err(error) => {
                app.state.status.report_save_failed(error);
                return false;
            }
        };
        let mut copy = BufferState::new(original.name.clone(), text, None);
        copy.replace_format_without_text_change(original.format.clone());
        copy.show_control_chars = original.show_control_chars;
        copy.markdown = original.markdown;
        copy.tables.clone_from(&original.tables);
        copy.right_to_left_reading_order = original.right_to_left_reading_order;
        copy.is_dirty = true;
        crate::app::app_state::workspace::lifecycle::append_created_tab(
            app,
            WorkspaceTab::new(copy),
        );
        Self::save_buffer_to_path(app, app.tab_manager.active_tab_index, path, true, None)
    }
}
