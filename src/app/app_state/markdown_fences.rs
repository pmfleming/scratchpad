//! Fence indexes of the documents with Markdown on, and their background
//! scans on the analysis lane.
//!
//! Nothing creates an index unless asked: with Markdown off the registry is
//! an empty map and none of this code runs.
//!
//! Lifecycle. An index is started when Markdown is switched on for a
//! hydrated document, or when a view of a document whose flag is on is first
//! drawn (a restored, reopened, copied or freshly hydrated document; a cold
//! tab is never drawn, so it reads nothing until it is activated). It is
//! dropped when Markdown is switched off, and on the next frame after its
//! document closed.
//!
//! Edits. A document with an index logs every text mutation as it happens
//! (see `TextDocument::take_fence_edits`); the index catches up before it is
//! read, scanned or resumed: in the editor frame after input, and once per
//! frame for every indexed document in [`ScratchpadApp::maintain_markdown_fence_indexes`].
//!
//! Threading: everything here runs on the UI thread. Starting a scan takes a
//! document snapshot (no text is read) and queues a `ScanMarkdownFences`
//! request; the lane reads the snapshot and sends `MarkdownFencesScanned`
//! batches back, which [`ScratchpadApp::poll_background_io`] applies here.
use super::ScratchpadApp;
use crate::app::domain::markdown::{DocumentFences, FenceIndex, FenceScanBatch};
use crate::app::domain::{BufferId, BufferState, TabManager, TextDocument};
use crate::app::services::background_io::{
    BackgroundIoDispatcher, BackgroundIoRequest, BackgroundIoSendError,
};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct MarkdownFenceIndexes {
    documents: HashMap<BufferId, DocumentFences>,
    next_job_id: u64,
}

/// What became of a batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FenceBatchOutcome {
    /// No index for the buffer, or the batch is from a cancelled scan.
    Ignored,
    Applied,
    /// Applied; the scan ended short of the end and should be resumed with a
    /// fresh snapshot.
    NeedsResume,
}

impl MarkdownFenceIndexes {
    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.documents.is_empty()
    }

    #[must_use]
    pub(crate) fn get(&self, buffer_id: BufferId) -> Option<&FenceIndex> {
        self.documents.get(&buffer_id).map(DocumentFences::index)
    }

    #[must_use]
    pub(crate) fn contains(&self, buffer_id: BufferId) -> bool {
        self.documents.contains_key(&buffer_id)
    }

    /// Lends the buffer's fences to one editor frame, which catches them up
    /// with the frame's own edits; give them back with [`Self::put_back`].
    /// Batches for the buffer cannot arrive meanwhile: both run on the UI
    /// thread.
    pub(crate) fn take(&mut self, buffer_id: BufferId) -> Option<DocumentFences> {
        self.documents.remove(&buffer_id)
    }

    pub(crate) fn put_back(&mut self, buffer_id: BufferId, fences: DocumentFences) {
        self.documents.insert(buffer_id, fences);
    }

    /// The buffer's fences, for an edit made outside the editor frame (the
    /// context menu), which catches them up before asking them anything.
    pub(crate) fn get_mut(&mut self, buffer_id: BufferId) -> Option<&mut DocumentFences> {
        self.documents.get_mut(&buffer_id)
    }

    /// Creates the buffer's index if it has none, clears a stopped scan's
    /// failure, and resumes scanning.
    pub(crate) fn start(
        &mut self,
        buffer_id: BufferId,
        document: &mut TextDocument,
        tx: &BackgroundIoDispatcher,
    ) -> Result<(), BackgroundIoSendError> {
        let fences = self
            .documents
            .entry(buffer_id)
            .or_insert_with(|| DocumentFences::start(document));
        fences.index_mut().clear_failure();
        self.resume(buffer_id, document, tx).map(|_| ())
    }

    /// Catches the index up with `document` and queues a scan from the
    /// frontier if it needs one. Returns whether a scan was queued. If the
    /// lane cannot take it, the index stays pending and the error is
    /// returned; resume again later.
    pub(crate) fn resume(
        &mut self,
        buffer_id: BufferId,
        document: &mut TextDocument,
        tx: &BackgroundIoDispatcher,
    ) -> Result<bool, BackgroundIoSendError> {
        let Some(fences) = self.documents.get_mut(&buffer_id) else {
            return Ok(false);
        };
        // The snapshot must be of the text the index describes.
        fences.catch_up(document);
        let index = fences.index_mut();
        if !index.needs_scan() {
            return Ok(false);
        }
        self.next_job_id += 1;
        let job_id = self.next_job_id;
        let job = index.begin_scan(job_id, document.snapshot());
        match tx.send(BackgroundIoRequest::ScanMarkdownFences { buffer_id, job }) {
            Ok(()) => Ok(true),
            Err(error) => {
                index.abandon_scan(job_id);
                Err(error)
            }
        }
    }

    /// Drops the buffer's index (Markdown switched off, tab closed): its scan
    /// is cancelled and its memory returned to the budget.
    pub(crate) fn cancel(&mut self, buffer_id: BufferId) -> bool {
        self.documents.remove(&buffer_id).is_some()
    }

    pub(crate) fn apply_batch(
        &mut self,
        buffer_id: BufferId,
        batch: FenceScanBatch,
    ) -> FenceBatchOutcome {
        let Some(fences) = self.documents.get_mut(&buffer_id) else {
            return FenceBatchOutcome::Ignored;
        };
        let index = fences.index_mut();
        if !index.apply_batch(batch) {
            return FenceBatchOutcome::Ignored;
        }
        if index.needs_scan() {
            FenceBatchOutcome::NeedsResume
        } else {
            FenceBatchOutcome::Applied
        }
    }
}

impl ScratchpadApp {
    /// Builds (or resumes building) the fence index of `buffer_id` on the
    /// analysis lane. Returns false if the buffer does not exist or the lane
    /// could not take the scan (the index then stays pending).
    pub(crate) fn start_markdown_fence_index(&mut self, buffer_id: BufferId) -> bool {
        let Some(buffer) = find_buffer_mut(&mut self.tab_manager, buffer_id) else {
            return false;
        };
        let background_io = &mut self.state.background_io;
        background_io
            .markdown_fences
            .start(buffer_id, buffer.document_mut(), &background_io.tx)
            .inspect_err(super::background_io::record_background_send_error)
            .is_ok()
    }

    /// Drops the fence index of `buffer_id`, cancels its scan and stops its
    /// document logging edits.
    pub(crate) fn cancel_markdown_fence_index(&mut self, buffer_id: BufferId) {
        self.state.background_io.markdown_fences.cancel(buffer_id);
        if let Some(buffer) = find_buffer_mut(&mut self.tab_manager, buffer_id) {
            buffer.document_mut().stop_fence_edit_log();
        }
    }

    #[must_use]
    pub(crate) fn markdown_fence_index(&self, buffer_id: BufferId) -> Option<&FenceIndex> {
        self.state.background_io.markdown_fences.get(buffer_id)
    }

    /// Switches Markdown on or off for one document. This is a display choice
    /// saved with the session: the session becomes dirty, the file does not.
    pub(crate) fn set_buffer_markdown(&mut self, buffer_id: BufferId, markdown: bool) {
        let Some(buffer) = find_buffer_mut(&mut self.tab_manager, buffer_id) else {
            return;
        };
        if buffer.markdown == markdown {
            return;
        }
        buffer.markdown = markdown;
        self.tab_manager.mark_session_dirty();
        if markdown {
            // If the lane is full, the editor frame starts it later.
            self.start_markdown_fence_index(buffer_id);
        } else {
            self.cancel_markdown_fence_index(buffer_id);
            self.forget_drawn_grids(buffer_id);
        }
    }

    /// Drops what the views of `buffer_id` remember of the grids they drew.
    /// With word wrap on, only a wide grid scrolled them sideways: they go
    /// back to x = 0 (the frame shows them there at once; a kept offset
    /// would come back the next time a wide table is in view).
    fn forget_drawn_grids(&mut self, buffer_id: BufferId) {
        let word_wrap = self.state.app_settings.editor.word_wrap;
        for tab in self.tab_manager.tabs.as_mut_slice() {
            for view in &mut tab.layout.views {
                if view.buffer_id == buffer_id {
                    view.drawn_grids = None;
                    if word_wrap && view.wrapped_canvas_wide {
                        view.wrapped_canvas_wide = false;
                        view.clear_horizontal_offset();
                    }
                }
            }
        }
    }

    /// The tab menu's "Markdown": switches the flag of the tab's active file,
    /// the file "Encoding" acts on. The menu activates the tab first, which
    /// hydrates a cold tab, so the change lands on the real document.
    pub(crate) fn toggle_tab_markdown(&mut self, tab_index: usize) {
        let Some(buffer) = self
            .tab_manager
            .tabs
            .as_slice()
            .get(tab_index)
            .map(|tab| tab.active_buffer())
        else {
            return;
        };
        let (buffer_id, markdown) = (buffer.id, buffer.markdown);
        self.set_buffer_markdown(buffer_id, !markdown);
    }

    /// Starts the index of a document with Markdown on that is about to be
    /// drawn and has none yet. A loading preview waits for its full text.
    pub(crate) fn ensure_markdown_fence_index(&mut self, buffer_id: BufferId) {
        if self.state.background_io.markdown_fences.contains(buffer_id) {
            return;
        }
        let wanted = find_buffer_mut(&mut self.tab_manager, buffer_id)
            .is_some_and(|buffer| buffer.markdown && !buffer.is_loading_preview);
        if wanted {
            self.start_markdown_fence_index(buffer_id);
        }
    }

    /// Brings `buffer_id`'s index up to date with its document's edits and
    /// resumes its scan if an edit moved the frontier back.
    pub(crate) fn sync_markdown_fence_edits(&mut self, buffer_id: BufferId) {
        self.resume_markdown_fence_scan(buffer_id);
    }

    /// Once per frame, only while some document has an index: drops the
    /// indexes of documents that closed or switched Markdown off, catches the
    /// others up with edits made outside their editor (replace all, history,
    /// reload) and resumes scans that are pending.
    pub(crate) fn maintain_markdown_fence_indexes(&mut self) {
        if self.state.background_io.markdown_fences.is_empty() {
            return;
        }
        let ids: Vec<BufferId> = self
            .state
            .background_io
            .markdown_fences
            .documents
            .keys()
            .copied()
            .collect();
        for buffer_id in ids {
            let wanted = find_buffer_mut(&mut self.tab_manager, buffer_id)
                .is_some_and(|buffer| buffer.markdown);
            if wanted {
                self.resume_markdown_fence_scan(buffer_id);
            } else {
                self.cancel_markdown_fence_index(buffer_id);
            }
        }
    }

    pub(super) fn apply_markdown_fence_batch(
        &mut self,
        buffer_id: BufferId,
        batch: FenceScanBatch,
    ) {
        if find_buffer_mut(&mut self.tab_manager, buffer_id).is_none() {
            // The tab closed while its index was still registered.
            self.state.background_io.markdown_fences.cancel(buffer_id);
            return;
        }
        let outcome = self
            .state
            .background_io
            .markdown_fences
            .apply_batch(buffer_id, batch);
        if outcome == FenceBatchOutcome::NeedsResume {
            self.resume_markdown_fence_scan(buffer_id);
        }
    }

    pub(crate) fn resume_markdown_fence_scan(&mut self, buffer_id: BufferId) {
        let Some(buffer) = find_buffer_mut(&mut self.tab_manager, buffer_id) else {
            // The tab closed while its index was still registered.
            self.state.background_io.markdown_fences.cancel(buffer_id);
            return;
        };
        let background_io = &mut self.state.background_io;
        if let Err(error) = background_io.markdown_fences.resume(
            buffer_id,
            buffer.document_mut(),
            &background_io.tx,
        ) {
            super::background_io::record_background_send_error(&error);
        }
    }
}

/// The buffer by id: through the tab manager's buffer index, or by a search
/// when that index is behind.
fn find_buffer_mut(tabs: &mut TabManager, buffer_id: BufferId) -> Option<&mut BufferState> {
    let indexed = tabs.tab_index_for_buffer(buffer_id).filter(|&index| {
        tabs.tabs
            .as_slice()
            .get(index)
            .is_some_and(|tab| tab.buffer_by_id(buffer_id).is_some())
    });
    let tab = match indexed {
        Some(index) => tabs.tabs.as_mut_slice().get_mut(index),
        None => tabs
            .tabs
            .as_mut_slice()
            .iter_mut()
            .find(|tab| tab.buffer_by_id(buffer_id).is_some()),
    }?;
    tab.buffer_by_id_mut(buffer_id)
}

#[cfg(test)]
mod tests;
