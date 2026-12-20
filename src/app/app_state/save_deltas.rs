//! The lines each shown document marks as differing from its file on disk:
//! starting a document's tracker (`SaveDelta`) and making its runs exact by
//! a comparison on the analysis lane.
//!
//! Only documents of the active tab are looked at, once per frame each, in
//! O(1) unless a comparison is sent: a document gets a tracker when it is
//! first shown with a path (known to equal the disk file when it is clean,
//! unknown when it has unsaved edits). A comparison reads the disk file off
//! the UI thread (32 MiB at most) and is applied only to the revision it was
//! made for, and only if the disk text it read is the one the document was
//! last synchronised with (or, while the disk changed under unsaved edits,
//! the one last seen there). It is sent when the tracker wants one (an
//! undo, redo or history jump, a bulk edit, an unknown tracker), the text
//! has rested for [`SETTLE`], none is on the lane and none failed for this
//! revision; and when a save completed while the text had moved on, or the
//! disk changed under unsaved edits.
//!
//! An automatic reload compares the text before it with the text loaded;
//! those runs are shown while the document is marked as reloaded.
mod colors;

use super::ScratchpadApp;
use crate::app::domain::buffer::LineRun;
use crate::app::domain::{BufferFreshness, BufferId, BufferState, DocumentSnapshot};
use crate::app::services::background_io::{BackgroundIoRequest, LineBaseline};
use crate::app::services::file_service::COMPARE_LIMIT;
use eframe::egui;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long a document's text rests before it is compared.
const SETTLE: Duration = Duration::from_millis(150);
/// Kept job states before those of closed documents are dropped.
const KEPT_JOBS: usize = 64;

/// What the editor shows beside a document's lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineChanges {
    /// Unsaved edits.
    Unsaved,
    /// Lines an automatic reload changed.
    Reloaded,
    /// Unsaved edits, compared with a disk file that changed under them.
    DiskChanged,
}

impl LineChanges {
    /// What the editor's accessible description says when the caret's
    /// line is marked.
    pub(crate) fn caret_line_description(self) -> &'static str {
        match self {
            Self::Unsaved => "This line has unsaved changes.",
            Self::Reloaded => "This line changed when the file was reloaded from disk.",
            Self::DiskChanged => "This line differs from the file on disk, which changed.",
        }
    }
}

#[derive(Default)]
pub(crate) struct SaveDeltaJobs {
    jobs: HashMap<BufferId, Job>,
    /// The colours for the editor background last seen.
    colors: Option<colors::LineChangeColors>,
    /// A document waits for its text to rest.
    waiting: bool,
    /// A shown document is tracked.
    tracked: bool,
}

#[derive(Default)]
struct Job {
    /// The revision last seen, and when it was first seen.
    revision: u64,
    since: Option<Instant>,
    /// A comparison is on the lane.
    outstanding: bool,
    /// The revision whose comparison failed or found another disk text: not
    /// compared again until the text or the disk changes.
    failed: Option<u64>,
    freshness: BufferFreshness,
    /// The digest of the disk text last synchronised with.
    digest: Option<String>,
    /// Lines the last automatic reload changed.
    reloaded: Option<Vec<LineRun>>,
}

impl SaveDeltaJobs {
    /// The runs to show beside `buffer`'s lines, and what they are.
    pub(crate) fn changes<'a>(
        &'a self,
        buffer: &'a BufferState,
    ) -> Option<(&'a [LineRun], LineChanges)> {
        match buffer.freshness {
            BufferFreshness::AutoReloaded => {
                let reloaded = self.jobs.get(&buffer.id)?.reloaded.as_deref()?;
                Some((reloaded, LineChanges::Reloaded))
            }
            BufferFreshness::ConflictOnDisk | BufferFreshness::StaleOnDisk => Some((
                buffer.document().save_delta_runs()?,
                LineChanges::DiskChanged,
            )),
            BufferFreshness::InSync | BufferFreshness::MissingOnDisk => {
                Some((buffer.document().save_delta_runs()?, LineChanges::Unsaved))
            }
        }
    }

    /// Looks at one shown document: the comparison to send, if one is due.
    fn visit(&mut self, buffer: &mut BufferState, now: Instant) -> Option<BackgroundIoRequest> {
        if buffer.path.is_none() || buffer.is_loading_preview {
            return None;
        }
        self.tracked = true;
        track(buffer);
        let job = self.jobs.entry(buffer.id).or_default();
        if job.note(buffer, now) {
            buffer.document_mut().want_save_delta_comparison();
        }
        let revision = buffer.document_revision();
        let due = !job.outstanding
            && job.failed != Some(revision)
            && buffer.document().save_delta_wants_comparison();
        if !due {
            return None;
        }
        if buffer.document().piece_tree().len_bytes() as u64 > COMPARE_LIMIT {
            // Too large to compare: the tracker's runs stay.
            job.failed = Some(revision);
            return None;
        }
        if job.since.is_some_and(|since| now < since + SETTLE) {
            self.waiting = true;
            return None;
        }
        job.outstanding = true;
        Some(BackgroundIoRequest::CompareLines {
            buffer_id: buffer.id,
            revision,
            snapshot: buffer.document_snapshot(),
            baseline: LineBaseline::Disk {
                path: buffer.path.clone()?,
                encoding: buffer.format.encoding_name.clone(),
            },
        })
    }
}

/// Starts `buffer`'s tracker (known when the buffer is clean), and clears
/// its marks while it is clean and in sync with the disk file (saved,
/// undone to the saved text, reloaded).
fn track(buffer: &mut BufferState) {
    let clean = !buffer.is_dirty;
    if !buffer.document().has_save_delta() {
        buffer.document_mut().start_save_delta(clean);
    }
    let marked = buffer
        .document()
        .save_delta_runs()
        .is_none_or(|runs| !runs.is_empty());
    if clean && buffer.freshness == BufferFreshness::InSync && marked {
        buffer.document_mut().clear_save_delta();
    }
}

impl Job {
    /// Notes `buffer`'s revision, disk state and disk text: whether a
    /// comparison is wanted because the disk text changed (a save that
    /// raced an edit, or a change under unsaved edits).
    fn note(&mut self, buffer: &BufferState, now: Instant) -> bool {
        let revision = buffer.document_revision();
        if revision != self.revision || self.since.is_none() {
            self.revision = revision;
            self.since = Some(now);
        }
        if buffer.freshness != BufferFreshness::AutoReloaded {
            self.reloaded = None;
        }
        let disk_changed = self.freshness != buffer.freshness
            || self.digest.as_deref() != buffer.disk_content_digest.as_deref();
        if disk_changed {
            self.freshness = buffer.freshness;
            self.digest.clone_from(&buffer.disk_content_digest);
            self.failed = None;
        }
        disk_changed && buffer.is_dirty
    }
}

/// The disk text a comparison of `buffer` must have read.
fn expected_digest(buffer: &BufferState) -> Option<&str> {
    match buffer.freshness {
        BufferFreshness::ConflictOnDisk | BufferFreshness::StaleOnDisk => {
            buffer.observed_disk_digest.as_deref()
        }
        _ => buffer.disk_content_digest.as_deref(),
    }
}

impl ScratchpadApp {
    /// Once per frame: the active tab's documents (see the module notes).
    pub(crate) fn maintain_save_deltas(&mut self, ctx: &egui::Context) {
        if self.visit_save_deltas(Instant::now()) {
            ctx.request_repaint_after(SETTLE);
        }
    }

    /// Looks at the active tab's documents at `now`: whether one waits for
    /// its text to rest.
    fn visit_save_deltas(&mut self, now: Instant) -> bool {
        if !self.state.app_settings.show_unsaved_changes() {
            return false;
        }
        let background = &mut self.state.background_io;
        background.save_deltas.waiting = false;
        background.save_deltas.tracked = false;
        // A cold session tab holds empty shells until its text is loaded.
        let active = self.tab_manager.active_tab_index;
        if self.tab_manager.cold_session_tabs().contains_key(&active) {
            return false;
        }
        let Some(tab) = self.tab_manager.active_tab_mut() else {
            return false;
        };
        for buffer in tab.buffers_mut() {
            if let Some(request) = background.save_deltas.visit(buffer, now)
                && background.tx.send(request).is_err()
            {
                background.save_deltas.finished(buffer.id);
            }
        }
        if background.save_deltas.tracked {
            // Parsed from the settings: only when a strip may be painted.
            let editor_background = self.state.app_settings.editor_background_color();
            background.save_deltas.note_background(editor_background);
        }
        let waiting = background.save_deltas.waiting;
        if background.save_deltas.jobs.len() > KEPT_JOBS {
            let tabs = &self.tab_manager;
            let jobs = &mut self.state.background_io.save_deltas.jobs;
            jobs.retain(|id, job| job.outstanding || tabs.buffer_by_id(*id).is_some());
        }
        waiting
    }

    /// Compares the text `before` an automatic reload of `buffer_id` with
    /// the text loaded.
    pub(crate) fn compare_reloaded_lines(&mut self, buffer_id: BufferId, before: DocumentSnapshot) {
        let Some(buffer) = self.tab_manager.buffer_by_id(buffer_id) else {
            return;
        };
        if !self.state.app_settings.show_unsaved_changes() {
            return;
        }
        let request = BackgroundIoRequest::CompareLines {
            buffer_id,
            revision: buffer.document_revision(),
            snapshot: buffer.document_snapshot(),
            baseline: LineBaseline::Reloaded(before),
        };
        let _ = self.state.background_io.tx.send(request);
    }

    /// A comparison's result: applied only to the revision it was made for,
    /// and only if it read the disk text expected.
    pub(crate) fn apply_lines_compared(
        &mut self,
        buffer_id: BufferId,
        revision: u64,
        (reloaded, disk_digest): (bool, Option<String>),
        result: Result<Vec<LineRun>, String>,
    ) {
        let jobs = &mut self.state.background_io.save_deltas;
        if !reloaded {
            jobs.finished(buffer_id);
        }
        let Some(buffer) = self
            .tab_manager
            .tabs
            .as_mut_slice()
            .iter_mut()
            .find_map(|tab| tab.buffer_by_id_mut(buffer_id))
        else {
            return;
        };
        if buffer.document_revision() != revision {
            return;
        }
        let job = jobs.jobs.entry(buffer_id).or_default();
        match (result, disk_digest) {
            (Ok(runs), _) if reloaded => job.reloaded = Some(runs),
            (Ok(runs), Some(digest)) if expected_digest(buffer).is_none_or(|e| e == digest) => {
                buffer.document_mut().set_save_delta_runs(runs);
            }
            _ => job.failed = Some(revision),
        }
    }

    /// Stops every tracker (the setting switched off), or lets the shown
    /// documents start theirs on the next frame (switched on).
    pub(crate) fn apply_show_unsaved_changes(&mut self, enabled: bool) {
        if enabled {
            return;
        }
        self.state.background_io.save_deltas.jobs.clear();
        for tab in self.tab_manager.tabs.as_mut_slice() {
            for buffer in tab.buffers_mut() {
                buffer.document_mut().stop_save_delta();
            }
        }
    }
}

impl SaveDeltaJobs {
    /// The colour of `changes` on the editor background.
    pub(crate) fn color(&self, changes: LineChanges) -> egui::Color32 {
        self.colors
            .unwrap_or_else(|| colors::LineChangeColors::on(egui::Color32::BLACK))
            .of(changes)
    }

    fn note_background(&mut self, background: egui::Color32) {
        if self
            .colors
            .is_none_or(|colors| colors.background() != background)
        {
            self.colors = Some(colors::LineChangeColors::on(background));
        }
    }

    fn finished(&mut self, buffer_id: BufferId) {
        if let Some(job) = self.jobs.get_mut(&buffer_id) {
            job.outstanding = false;
        }
    }
}

#[cfg(test)]
#[path = "save_deltas_tests.rs"]
mod tests;
