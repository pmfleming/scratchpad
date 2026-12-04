//! A document's fence index, kept in step with the document's edit log.
use super::FenceIndex;
use crate::app::domain::TextDocument;
use crate::app::domain::buffer::FenceEditsTaken;

/// The fence index of one document with Markdown on, and how far into the
/// document's edit log it has caught up. See `TextDocument::take_fence_edits`.
pub struct DocumentFences {
    index: FenceIndex,
    log_token: u64,
}

/// What [`DocumentFences::catch_up`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FenceCatchUp {
    /// The document had not changed.
    Current,
    /// The logged edits were applied.
    Edited,
    /// The document could not be related to the index (a replaced document,
    /// or a change that skipped the log): the index starts again from line 0.
    Reset,
}

impl DocumentFences {
    /// An empty index for `document`, which from now on logs its edits.
    #[must_use]
    pub fn start(document: &mut TextDocument) -> Self {
        Self {
            index: FenceIndex::new(),
            log_token: document.start_fence_edit_log(),
        }
    }

    #[must_use]
    pub fn index(&self) -> &FenceIndex {
        &self.index
    }

    pub(crate) fn index_mut(&mut self) -> &mut FenceIndex {
        &mut self.index
    }

    /// Applies the edits `document` logged since the last call, so the index
    /// describes the document as it is now. O(1) when the document has not
    /// changed.
    pub fn catch_up(&mut self, document: &mut TextDocument) -> FenceCatchUp {
        let (taken, token) = document.take_fence_edits(self.log_token);
        self.log_token = token;
        let outcome = match &taken {
            FenceEditsTaken::Current => return FenceCatchUp::Current,
            FenceEditsTaken::Edits(_) => FenceCatchUp::Edited,
            FenceEditsTaken::Reset => FenceCatchUp::Reset,
        };
        for edit in &taken.into_edits() {
            self.index.apply_edit(edit);
        }
        outcome
    }
}
