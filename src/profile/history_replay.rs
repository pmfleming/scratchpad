//! Undo and redo of one small edit in a large file on disk, as a buffer
//! replays them: the text operation, its metadata, and whether the text now
//! equals what is on disk. `TextDocument` benches stop before that question,
//! and answering it is where the time goes.
use super::fixtures;
use super::render::store_backed_buffer;
use crate::app::domain::buffer::TextHistoryEvent;
use crate::app::domain::{BufferState, CharCursor, CursorRange};
use crate::app::services::session_store::SessionStore;

pub struct HistoryReplayFixture {
    // Dropped before the store and its directory.
    buffer: BufferState,
    _store: SessionStore,
    _root: tempfile::TempDir,
}

impl HistoryReplayFixture {
    /// A `bytes`-long file opened through the chunk store with one character
    /// typed in its middle.
    #[must_use]
    pub fn new(bytes: usize) -> Self {
        let root = tempfile::tempdir().expect("history replay root");
        let path = root.path().join("replayed.txt");
        fixtures::write(&path, bytes).expect("write the replayed file");
        let store = SessionStore::new(root.path().join("session"));
        let mut buffer = store_backed_buffer(&store, &path);
        assert!(
            buffer.saved_digest().is_some(),
            "replaying compares the text with the file it was opened from"
        );
        type_in_buffer(&mut buffer, "x");
        Self {
            buffer,
            _store: store,
            _root: root,
        }
    }

    /// Undoes the edit, back to the text on disk.
    pub fn undo(&mut self) {
        self.buffer
            .undo_last_text_operation()
            .expect("an edit to undo");
        self.finish_replay();
        assert!(
            !self.buffer.is_dirty || self.buffer.saved_text_to_compare().is_some(),
            "the undone text is the saved text, or waits to be compared with it"
        );
    }

    /// Makes the edit again.
    pub fn redo(&mut self) {
        self.buffer
            .redo_last_text_operation()
            .expect("an edit to redo");
        self.finish_replay();
        assert!(
            self.buffer.is_dirty && self.buffer.saved_text_to_compare().is_none(),
            "the edited text is not the saved text"
        );
    }

    /// What the frame that replayed an operation does with the buffer.
    fn finish_replay(&mut self) {
        self.buffer.mark_dirty_after_local_edit();
        let event = self.buffer.take_text_history_event();
        assert_eq!(event, Some(TextHistoryEvent::Replay));
    }
}

/// Types `text` in the middle of `buffer` as one undoable edit.
pub fn type_in_buffer(buffer: &mut BufferState, text: &str) {
    let middle = buffer.document().piece_tree().len_chars() / 2;
    let caret = |index| CursorRange::one(CharCursor::new(index));
    buffer
        .replace_char_ranges_with_undo(
            &[(middle..middle, text.to_owned())],
            caret(middle),
            caret(middle + text.chars().count()),
        )
        .expect("type in the middle");
    buffer.mark_dirty_after_local_edit();
}

#[cfg(test)]
mod tests {
    #[test]
    fn replaying_an_edit_ends_at_the_saved_and_the_edited_text() {
        let mut fixture = super::HistoryReplayFixture::new(300 * 1024);
        let edited = fixture.buffer.text();
        fixture.undo();
        let saved = crate::profile::fixtures::text(300 * 1024, 0x7192_a335);
        assert_eq!(fixture.buffer.text(), saved);
        fixture.redo();
        assert_eq!(fixture.buffer.text(), edited);
    }
}
