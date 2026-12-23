//! Whether the active document holds a tab character, for the switch that shows
//! control characters: asked every frame, and the answer can take a look
//! through all of the text.
use crate::app::domain::BufferState;
use crate::app::domain::buffer::SnapshotRevision;
use std::cell::RefCell;

/// The last answer and the text it is about. Only that of one document: the
/// status bar shows the active one.
#[derive(Default)]
pub(crate) struct TabCharacterMemo(RefCell<Option<(SnapshotRevision, bool)>>);

impl TabCharacterMemo {
    /// Whether showing control characters would change `buffer`. What is known
    /// without its text is asked each time, and only the look at the text is
    /// kept, until the text changes. A text that cannot be read counts as
    /// having none, and that is not kept: it says nothing about the text.
    #[must_use]
    pub(crate) fn shows_control_chars(&self, buffer: &BufferState) -> bool {
        buffer.has_control_substitutions_besides_tabs() || self.contains_tab(buffer)
    }

    fn contains_tab(&self, buffer: &BufferState) -> bool {
        // Not the generation of the text: a reload starts that again.
        let revision = buffer.document().snapshot_revision();
        if let Some((known, contains)) = &*self.0.borrow()
            && *known == revision
        {
            return *contains;
        }
        let Ok(contains) = buffer.contains_tab_character() else {
            return false;
        };
        *self.0.borrow_mut() = Some((revision, contains));
        contains
    }
}

#[cfg(test)]
mod tests {
    use super::TabCharacterMemo;
    use crate::app::app_state::test_support::note;
    use crate::app::domain::buffer::take_tab_character_scans;
    use crate::app::domain::{BufferState, TextDocument};
    use crate::app::services::chunk_store::ImportContext;

    fn assert_scans(memo: &TabCharacterMemo, buffer: &BufferState, shown: bool, scans: usize) {
        let _ = take_tab_character_scans();
        for _ in 0..3 {
            assert_eq!(memo.shows_control_chars(buffer), shown, "{}", buffer.text());
        }
        assert_eq!(take_tab_character_scans(), scans, "{}", buffer.text());
    }

    #[test]
    fn one_line_is_looked_through_once_for_each_text_it_has() {
        let memo = TabCharacterMemo::default();
        let mut buffer = note("line", "one line");
        assert_scans(&memo, &buffer, false, 1);
        let anchored = buffer.document_mut().piece_tree_mut();
        anchored.create_anchor(2, crate::app::domain::buffer::AnchorBias::Right);
        assert_scans(&memo, &buffer, false, 0);
        buffer.document_mut().insert_direct(0, "\t");
        assert_scans(&memo, &buffer, true, 1);

        // Line breaks and other control characters answer without a look, and
        // are not remembered in its place.
        let lines = note("lines", "two\nlines");
        assert_scans(&memo, &lines, true, 0);
        assert_scans(&memo, &note("mark", "a\u{200e}b"), true, 0);
        assert_scans(&memo, &buffer, true, 0);

        // Another document, and the same one loaded again: its text counts
        // its changes from the start, as the first one did.
        assert_scans(&memo, &note("other", "no such character"), false, 1);
        let mut loading = note("line", "a\tb");
        assert_scans(&memo, &loading, true, 1);
        loading.is_loading_preview = true;
        let generation = loading.document_revision();
        assert!(loading.replace_from_loaded_buffer(note("line", "a b")));
        assert_eq!(loading.document_revision(), generation);
        assert_scans(&memo, &loading, false, 1);
    }

    #[test]
    fn a_line_that_cannot_be_read_is_not_taken_for_one_without_a_tab() {
        // Its one tab is after the chunk that is lost.
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("line");
        std::fs::write(&path, "one long line ".repeat(200_000) + "\t").unwrap();
        let (document, _) =
            TextDocument::import_utf8_file(&path, 0, &ImportContext::default()).unwrap();
        let mut buffer = note("line", "");
        *buffer.document_mut() = document;
        let tree = buffer.document_mut().piece_tree_mut();
        tree.lose_original_chunk_for_test(1_000_000);
        let memo = TabCharacterMemo::default();
        let _ = take_tab_character_scans();
        assert!(!memo.shows_control_chars(&buffer));
        assert!(!memo.shows_control_chars(&buffer));
        assert_eq!(take_tab_character_scans(), 2, "the failure is not kept");
        assert!(memo.0.borrow().is_none());
    }
}
