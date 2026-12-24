//! Comparisons of long documents with the text last saved, on the analysis
//! lane. An undo, a redo or a history jump that ends at a text as long as the
//! saved one asks for one (`BufferState::saved_text_to_compare`); until the
//! answer comes the document counts as changed.
//!
//! One comparison runs per document. When the document moves on, the running
//! one is told to stop, and its return starts the next one if one is due.
use super::ScratchpadApp;
use crate::app::domain::{BufferId, BufferState, buffer::SnapshotRevision};
use crate::app::services::background_io::BackgroundIoRequest;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) type SavedTextChecks = HashMap<BufferId, SavedTextCheck>;

/// A comparison on the lane, and what it compares.
pub(crate) struct SavedTextCheck {
    revision: SnapshotRevision,
    path: Option<PathBuf>,
    saved_digest: String,
    superseded: Arc<AtomicBool>,
}

impl SavedTextCheck {
    /// Whether `buffer` still wants this comparison: for the text, the path
    /// and the saved text it has now.
    fn answers_for(&self, buffer: &BufferState) -> bool {
        buffer.saved_text_to_compare() == Some(self.saved_digest.as_str())
            && self.path == buffer.path
            && self.revision == buffer.storage_revision()
    }
}

impl ScratchpadApp {
    /// Once per frame: a comparison that found no room on the lane is sent
    /// when its document is looked at.
    pub(crate) fn maintain_saved_text_checks(&mut self) {
        let active = self.tab_manager.active_tab().map(|tab| tab.active_buffer());
        if let Some(buffer) = active.filter(|buffer| buffer.saved_text_to_compare().is_some()) {
            self.check_saved_text(buffer.id);
        }
    }

    /// Starts the comparison the document asks for, or stops the running one
    /// that no longer answers for it. Called after each change of its text.
    pub(crate) fn check_saved_text(&mut self, buffer_id: BufferId) {
        let background = &mut self.state.background_io;
        let running = background.saved_text_checks.get(&buffer_id);
        let Some(buffer) = self.tab_manager.buffer_by_id(buffer_id) else {
            return;
        };
        if let Some(running) = running {
            if !running.answers_for(buffer) {
                running.superseded.store(true, Ordering::Release);
            }
            return;
        }
        let Some(saved_digest) = buffer.saved_text_to_compare() else {
            return;
        };
        let check = SavedTextCheck {
            revision: buffer.storage_revision(),
            path: buffer.path.clone(),
            saved_digest: saved_digest.to_owned(),
            superseded: Arc::default(),
        };
        let sent = background.tx.send(BackgroundIoRequest::CompareSavedText {
            buffer_id,
            snapshot: buffer.document_snapshot(),
            saved_digest: check.saved_digest.clone(),
            superseded: Arc::clone(&check.superseded),
        });
        if sent.is_ok() {
            background.saved_text_checks.insert(buffer_id, check);
        }
    }

    /// `same` is `None` for a comparison that was stopped.
    pub(crate) fn apply_saved_text_compared(&mut self, buffer_id: BufferId, same: Option<bool>) {
        let checks = &mut self.state.background_io.saved_text_checks;
        let Some(check) = checks.remove(&buffer_id) else {
            return;
        };
        let Some(buffer) = self.tab_manager.buffer_by_id_mut(buffer_id) else {
            return;
        };
        match same {
            Some(same) if check.answers_for(buffer) => {
                buffer.finish_saved_text_comparison(same);
                self.tab_manager.mark_session_dirty();
            }
            _ => self.check_saved_text(buffer_id),
        }
    }
}

#[cfg(test)]
mod tests;
