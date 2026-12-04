//! Fence indexes of the documents with Markdown on, and their background
//! scans on the analysis lane.
//!
//! Nothing creates an index unless asked: with Markdown off the registry is
//! an empty map and none of this code runs.
//!
//! Threading: everything here runs on the UI thread. Starting a scan takes a
//! document snapshot (no text is read) and queues a `ScanMarkdownFences`
//! request; the lane reads the snapshot and sends `MarkdownFencesScanned`
//! batches back, which [`ScratchpadApp::poll_background_io`] applies here.
use super::ScratchpadApp;
use crate::app::domain::markdown::{FenceEdit, FenceIndex, FenceScanBatch};
use crate::app::domain::{BufferId, DocumentSnapshot};
use crate::app::services::background_io::{
    BackgroundIoDispatcher, BackgroundIoRequest, BackgroundIoSendError,
};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct MarkdownFenceIndexes {
    indexes: HashMap<BufferId, FenceIndex>,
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
    pub(crate) fn get(&self, buffer_id: BufferId) -> Option<&FenceIndex> {
        self.indexes.get(&buffer_id)
    }

    /// Creates the buffer's index if it has none, clears a stopped scan's
    /// failure, and resumes scanning. `snapshot` is called only if a scan is
    /// queued.
    pub(crate) fn start(
        &mut self,
        buffer_id: BufferId,
        snapshot: impl FnOnce() -> DocumentSnapshot,
        tx: &BackgroundIoDispatcher,
    ) -> Result<(), BackgroundIoSendError> {
        self.indexes.entry(buffer_id).or_default().clear_failure();
        self.resume(buffer_id, snapshot, tx).map(|_| ())
    }

    /// Queues a scan from the frontier if the index needs one. Returns
    /// whether a scan was queued. If the lane cannot take it, the index stays
    /// pending and the error is returned; resume again later.
    pub(crate) fn resume(
        &mut self,
        buffer_id: BufferId,
        snapshot: impl FnOnce() -> DocumentSnapshot,
        tx: &BackgroundIoDispatcher,
    ) -> Result<bool, BackgroundIoSendError> {
        let Some(index) = self.indexes.get_mut(&buffer_id) else {
            return Ok(false);
        };
        if !index.needs_scan() {
            return Ok(false);
        }
        self.next_job_id += 1;
        let job_id = self.next_job_id;
        let job = index.begin_scan(job_id, snapshot());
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
        self.indexes.remove(&buffer_id).is_some()
    }

    /// Applies an edit of the buffer's document. Returns true when the index
    /// now needs a scan (resume it).
    pub(crate) fn apply_edit(&mut self, buffer_id: BufferId, edit: &FenceEdit) -> bool {
        self.indexes.get_mut(&buffer_id).is_some_and(|index| {
            index.apply_edit(edit);
            index.needs_scan()
        })
    }

    pub(crate) fn apply_batch(
        &mut self,
        buffer_id: BufferId,
        batch: FenceScanBatch,
    ) -> FenceBatchOutcome {
        let Some(index) = self.indexes.get_mut(&buffer_id) else {
            return FenceBatchOutcome::Ignored;
        };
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
        let Some(buffer) = find_buffer(&self.tab_manager, buffer_id) else {
            return false;
        };
        let snapshot = || buffer.document_snapshot();
        let background_io = &mut self.state.background_io;
        background_io
            .markdown_fences
            .start(buffer_id, snapshot, &background_io.tx)
            .inspect_err(super::background_io::record_background_send_error)
            .is_ok()
    }

    /// Drops the fence index of `buffer_id` and cancels its scan.
    pub(crate) fn cancel_markdown_fence_index(&mut self, buffer_id: BufferId) {
        self.state.background_io.markdown_fences.cancel(buffer_id);
    }

    #[must_use]
    pub(crate) fn markdown_fence_index(&self, buffer_id: BufferId) -> Option<&FenceIndex> {
        self.state.background_io.markdown_fences.get(buffer_id)
    }

    /// Applies an edit of `buffer_id`'s document to its fence index, if it
    /// has one, and resumes the scan when the edit moved the frontier back.
    pub(crate) fn apply_markdown_fence_edit(&mut self, buffer_id: BufferId, edit: &FenceEdit) {
        if self
            .state
            .background_io
            .markdown_fences
            .apply_edit(buffer_id, edit)
        {
            self.resume_markdown_fence_scan(buffer_id);
        }
    }

    pub(super) fn apply_markdown_fence_batch(
        &mut self,
        buffer_id: BufferId,
        batch: FenceScanBatch,
    ) {
        if find_buffer(&self.tab_manager, buffer_id).is_none() {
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

    fn resume_markdown_fence_scan(&mut self, buffer_id: BufferId) {
        let Some(buffer) = find_buffer(&self.tab_manager, buffer_id) else {
            // The tab closed while its index was still registered.
            self.state.background_io.markdown_fences.cancel(buffer_id);
            return;
        };
        let snapshot = || buffer.document_snapshot();
        let background_io = &mut self.state.background_io;
        if let Err(error) =
            background_io
                .markdown_fences
                .resume(buffer_id, snapshot, &background_io.tx)
        {
            super::background_io::record_background_send_error(&error);
        }
    }
}

fn find_buffer(
    tabs: &crate::app::domain::TabManager,
    buffer_id: BufferId,
) -> Option<&crate::app::domain::BufferState> {
    tabs.tabs
        .as_slice()
        .iter()
        .find_map(|tab| tab.buffer_by_id(buffer_id))
}

#[cfg(test)]
mod tests;
