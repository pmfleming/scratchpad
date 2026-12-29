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
//! dropped when Markdown is switched off, and on the frame after its
//! document closed (once the last copy of its edit log is gone).
//!
//! Edits. A document with an index logs every text mutation as it happens
//! (see `TextDocument::take_fence_edits`); the index catches up before it is
//! read, scanned or resumed: in the editor frame after input, and once per
//! frame, in [`ScratchpadApp::maintain_markdown_fence_indexes`], for each
//! document whose log reported an edit or its end since the last frame (a
//! document nobody edits is not visited).
//!
//! Threading: everything here runs on the UI thread. Starting a scan takes a
//! document snapshot (no text is read) and queues a `ScanMarkdownFences`
//! request; the lane reads the snapshot and sends `MarkdownFencesScanned`
//! batches back, which [`ScratchpadApp::poll_background_io`] applies here.
use super::ScratchpadApp;
use crate::app::domain::buffer::FenceLogWatch;
use crate::app::domain::markdown::{DocumentFences, FenceIndex, FenceScanBatch};
use crate::app::domain::{BufferId, BufferState, TabManager, TextDocument};
use crate::app::services::background_io::{
    BackgroundIoDispatcher, BackgroundIoRequest, BackgroundIoSendError,
};
use crate::app::services::file_controller::FileController;
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};

pub(crate) struct MarkdownFenceIndexes {
    documents: HashMap<BufferId, DocumentFences>,
    next_job_id: u64,
    /// Where documents' logs report edits to catch up with and their end
    /// (`FenceLogSignal`); drained once per frame.
    notices: (Sender<BufferId>, Receiver<BufferId>),
    /// Documents whose scan the lane could not take yet: tried again on
    /// the next frame.
    retry: Vec<BufferId>,
    /// The documents one frame visits, kept for its allocation.
    due: Vec<BufferId>,
}

impl Default for MarkdownFenceIndexes {
    fn default() -> Self {
        Self {
            documents: HashMap::new(),
            next_job_id: 0,
            notices: mpsc::channel(),
            retry: Vec::new(),
            due: Vec::new(),
        }
    }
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
        buffer: &mut BufferState,
        tx: &BackgroundIoDispatcher,
    ) -> Result<(), BackgroundIoSendError> {
        let buffer_id = buffer.id;
        let saved = buffer.tables.clone();
        let document = buffer.document_mut();
        let watch = FenceLogWatch {
            buffer_id,
            notices: self.notices.0.clone(),
        };
        let fences = self.documents.entry(buffer_id).or_insert_with(|| {
            let mut fences = DocumentFences::start_watched(document, Some(watch));
            if let Some(saved) = saved {
                fences.show_saved(saved);
            }
            fences
        });
        fences.index_mut().clear_failure();
        self.resume(buffer_id, document, tx).map(|_| ())
    }

    /// Catches the index up with `document` and queues a scan from the
    /// frontier if it needs one. Returns whether a scan was queued. If the
    /// lane cannot take it, the index stays pending and the error is
    /// returned; the next frame tries again.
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
        if !fences.index().needs_scan() {
            return Ok(false);
        }
        self.next_job_id += 1;
        let job_id = self.next_job_id;
        let job = fences.begin_scan(job_id, document);
        match tx.send(BackgroundIoRequest::ScanMarkdownFences { buffer_id, job }) {
            Ok(()) => Ok(true),
            Err(error) => {
                fences.index_mut().abandon_scan(job_id);
                self.retry.push(buffer_id);
                Err(error)
            }
        }
    }

    /// Drops the buffer's index (Markdown switched off, tab closed): its scan
    /// is cancelled and its memory returned to the budget.
    pub(crate) fn cancel(&mut self, buffer_id: BufferId) -> bool {
        self.documents.remove(&buffer_id).is_some()
    }

    /// Notes in its buffer how the tables of `buffer`'s document are shown,
    /// for the session to keep and for Markdown to be switched on again.
    fn save_tables_of(&mut self, buffer: &mut BufferState) {
        if let Some(fences) = self.documents.get_mut(&buffer.id) {
            let mut tables = buffer.tables.take();
            fences.save_tables(buffer.document_mut(), &mut tables);
            buffer.tables = tables;
        }
    }

    /// The documents this frame must visit: those whose log reported edits
    /// to catch up with or its end since the last frame, and those whose
    /// scan the lane could not take. Give the list back with
    /// [`Self::done_with`]; no allocation once warm.
    fn take_due(&mut self) -> Vec<BufferId> {
        let mut due = std::mem::take(&mut self.due);
        due.append(&mut self.retry);
        due.extend(self.notices.1.try_iter());
        due.sort_unstable();
        due.dedup();
        due
    }

    fn done_with(&mut self, mut due: Vec<BufferId>) {
        due.clear();
        self.due = due;
    }

    pub(crate) fn apply_batch(
        &mut self,
        buffer_id: BufferId,
        mut batch: FenceScanBatch,
    ) -> FenceBatchOutcome {
        let Some(fences) = self.documents.get_mut(&buffer_id) else {
            return FenceBatchOutcome::Ignored;
        };
        let placed = batch.placed.take();
        if !fences.index_mut().apply_batch(batch) {
            return FenceBatchOutcome::Ignored;
        }
        if let Some(placed) = placed {
            fences.place_tables(*placed);
        }
        if fences.index().needs_scan() {
            FenceBatchOutcome::NeedsResume
        } else {
            FenceBatchOutcome::Applied
        }
    }
}

impl ScratchpadApp {
    /// Notes in their buffers how the documents' tables are shown, for the
    /// session about to be captured.
    pub(crate) fn save_table_views(&mut self) {
        let fences = &mut self.state.background_io.markdown_fences;
        if fences.is_empty() {
            return;
        }
        for tab in self.tab_manager.tabs.as_mut_slice() {
            for buffer in tab.buffers_mut() {
                if buffer.markdown {
                    fences.save_tables_of(buffer);
                }
            }
        }
    }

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
            .start(buffer, &background_io.tx)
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
        if !markdown {
            let fences = &mut self.state.background_io.markdown_fences;
            fences.save_tables_of(buffer);
        }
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
    /// the file "Encoding" acts on. The change is for the document itself: a
    /// tab whose text is still on its way is loaded first.
    pub(crate) fn toggle_tab_markdown(&mut self, tab_index: usize) {
        let Some(tab_index) = FileController::load_for_file_change(self, tab_index) else {
            return;
        };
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
    /// drawn and has none yet. One without its text waits for that.
    pub(crate) fn ensure_markdown_fence_index(&mut self, buffer_id: BufferId) {
        if self.state.background_io.markdown_fences.contains(buffer_id) {
            return;
        }
        let wanted = find_buffer_mut(&mut self.tab_manager, buffer_id)
            .is_some_and(|buffer| buffer.markdown && !buffer.awaits_text());
        if wanted {
            self.start_markdown_fence_index(buffer_id);
        }
    }

    /// Brings `buffer_id`'s index up to date with its document's edits and
    /// resumes its scan if an edit moved the frontier back.
    pub(crate) fn sync_markdown_fence_edits(&mut self, buffer_id: BufferId) {
        self.resume_markdown_fence_scan(buffer_id);
    }

    /// Once per frame, only while some document has an index, and only for
    /// the documents that need it (see `MarkdownFenceIndexes::take_due`):
    /// drops the index of a document that closed, was replaced without its
    /// log, or switched Markdown off; catches the others up with edits made
    /// outside their editor (replace all, history, reload) and resumes
    /// scans that are pending. A document nobody edits costs nothing here.
    pub(crate) fn maintain_markdown_fence_indexes(&mut self) {
        let fences = &mut self.state.background_io.markdown_fences;
        if fences.is_empty() {
            return;
        }
        let due = fences.take_due();
        for &buffer_id in &due {
            self.maintain_markdown_fence_index(buffer_id);
        }
        self.state.background_io.markdown_fences.done_with(due);
    }

    /// One document's upkeep, with one lookup of its buffer.
    fn maintain_markdown_fence_index(&mut self, buffer_id: BufferId) {
        let background_io = &mut self.state.background_io;
        if !background_io.markdown_fences.contains(buffer_id) {
            return;
        }
        let buffer = find_buffer_mut(&mut self.tab_manager, buffer_id);
        match buffer {
            Some(buffer) if buffer.markdown => {
                let sent = background_io.markdown_fences.resume(
                    buffer_id,
                    buffer.document_mut(),
                    &background_io.tx,
                );
                if let Err(error) = sent {
                    super::background_io::record_background_send_error(&error);
                }
            }
            buffer => {
                background_io.markdown_fences.cancel(buffer_id);
                if let Some(buffer) = buffer {
                    buffer.document_mut().stop_fence_edit_log();
                }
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

/// The buffer by id, counted for the tests of how often scans look one up.
fn find_buffer_mut(tabs: &mut TabManager, buffer_id: BufferId) -> Option<&mut BufferState> {
    #[cfg(test)]
    BUFFER_LOOKUPS.with(|lookups| lookups.set(lookups.get() + 1));
    tabs.buffer_by_id_mut(buffer_id)
}

#[cfg(test)]
mod maintain_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
thread_local! {
    static BUFFER_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Buffers looked up by id on this thread since the last call.
#[cfg(test)]
fn take_buffer_lookups() -> usize {
    BUFFER_LOOKUPS.with(|lookups| lookups.replace(0))
}
