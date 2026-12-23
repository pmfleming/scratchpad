//! A document of one line, word wrap off: the status bar looks for a tab
//! character in all of it.
use super::PROSE_PARAGRAPH;
use crate::ScratchpadApp;
use crate::app::domain::{BufferState, WorkspaceTab};
use std::path::Path;

/// One line without a tab character, word wrap off: opened from disk
/// when it is larger than text kept in memory.
pub(super) fn install(app: &mut ScratchpadApp, session_root: &Path, bytes: usize) {
    crate::app::app_state::settings_controller::set_word_wrap(app, false);
    let text: String = PROSE_PARAGRAPH
        .replace('\n', " ")
        .chars()
        .cycle()
        .scan(0, |length, ch| {
            *length += ch.len_utf8();
            (*length <= bytes).then_some(ch)
        })
        .collect();
    let buffer = if bytes > 16 * super::super::MB {
        let path = session_root.join("one-line.txt");
        std::fs::create_dir_all(session_root).unwrap();
        std::fs::write(&path, text).unwrap();
        super::super::render::store_backed_buffer_from_path(app, &path)
    } else {
        BufferState::new("one-line.txt".to_owned(), text, None)
    };
    super::super::support::install_profile_tab(app, WorkspaceTab::new(buffer), |_| ());
}
