//! The words of the active document and of its selection, for the status bar
//! (`[editor] show_word_count`). They are counted on the analysis lane once
//! the text and the selection have been left alone for a moment. Of a text
//! too long to be read again after every pause, only the selection is
//! counted.
use super::ScratchpadApp;
use crate::app::domain::buffer::SnapshotRevision;
use crate::app::domain::{BufferId, BufferState};
use crate::app::services::background_io::BackgroundIoRequest;
use eframe::egui;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long the text and the selection are left alone before a count.
const PAUSE: Duration = Duration::from_millis(400);
/// A longer text is not counted.
const MAX_BYTES: usize = 16 * 1024 * 1024;

/// A part of a document as it was.
#[derive(Clone, PartialEq)]
struct Part {
    buffer_id: BufferId,
    revision: SnapshotRevision,
    chars: Range<usize>,
}

struct Running {
    part: Part,
    superseded: Arc<AtomicBool>,
}

#[derive(Default)]
pub(crate) struct WordCounts {
    buffer_id: Option<BufferId>,
    /// What is to be counted, the document and the selection, and since when.
    wanted: [Option<Part>; 2],
    since: Option<Instant>,
    /// `None`: the text could not be read.
    counted: [Option<(Part, Option<usize>)>; 2],
    running: Option<Running>,
}

impl WordCounts {
    /// Forgets the counts. One that runs is told to stop.
    pub(crate) fn clear(&mut self) {
        let running = self.running.take();
        if let Some(running) = &running {
            running.superseded.store(true, Ordering::Release);
        }
        *self = Self {
            running,
            ..Self::default()
        };
    }

    /// Whether a count runs. One that is of no use any more is told to stop.
    fn is_running(&self) -> bool {
        let Some(running) = &self.running else {
            return false;
        };
        if !self.wanted.contains(&Some(running.part.clone())) {
            running.superseded.store(true, Ordering::Release);
        }
        true
    }

    /// The first of the wanted parts that is not counted yet.
    fn missing(&self) -> Option<&Part> {
        let parts = self.wanted.iter().zip(&self.counted);
        let mut missing = parts.filter_map(|(wanted, counted)| {
            let wanted = wanted.as_ref()?;
            let known = counted.as_ref().is_some_and(|(part, _)| part == wanted);
            (!known).then_some(wanted)
        });
        missing.next()
    }

    /// What the status bar says. While a changed text waits for its count,
    /// the last one is shown.
    pub(crate) fn label(&self, buffer_id: BufferId) -> Option<String> {
        let [document, selection] = &self.wanted;
        let [all, selected] = &self.counted;
        let all = all
            .as_ref()
            .filter(|(part, _)| part.buffer_id == buffer_id && document.is_some());
        let selected = selected
            .as_ref()
            .filter(|(part, _)| part.buffer_id == buffer_id && selection.as_ref() == Some(part));
        let words = |counted: Option<&(Part, Option<usize>)>| counted.and_then(|(_, words)| *words);
        match (words(selected), words(all)) {
            (Some(selected), Some(all)) => Some(format!("Words: {selected} of {all}")),
            (Some(selected), None) => Some(format!("Words: {selected} selected")),
            (None, Some(all)) => Some(format!("Words: {all}")),
            (None, None) => None,
        }
    }
}

/// The document and its selection, where they are to be counted.
fn parts_of(buffer: &BufferState, selection: Option<Range<usize>>) -> [Option<Part>; 2] {
    let length = buffer.current_file_length();
    let part = |chars: Range<usize>| Part {
        buffer_id: buffer.id,
        revision: buffer.storage_revision(),
        chars,
    };
    let document = (length.bytes <= MAX_BYTES).then(|| part(0..length.chars));
    let selection = selection.filter(|range| !range.is_empty() && range.len() <= MAX_BYTES);
    [document, selection.map(part)]
}

impl ScratchpadApp {
    /// Once per frame. Does nothing with the setting off.
    pub(crate) fn maintain_word_counts(&mut self, ctx: &egui::Context) {
        if !self.state.app_settings.show_word_count() {
            return;
        }
        let Some(tab) = self.tab_manager.active_tab() else {
            return;
        };
        let buffer = tab.active_buffer();
        if buffer.is_unloaded {
            // Its text counts at once when it is there.
            return;
        }
        let view = tab.layout.active_view();
        let selection = view.and_then(|view| view.cursor_range.or(view.pending_cursor_range));
        let selection = selection.map(|range| {
            let (start, end) = range.sorted_indices();
            start..end
        });
        let background = &mut self.state.background_io;
        let counts = &mut background.word_counts;
        let wanted = parts_of(buffer, selection);
        // Another document is counted at once.
        let another = counts.buffer_id.replace(buffer.id) != Some(buffer.id);
        if another || wanted != counts.wanted {
            counts.since = (!another).then(Instant::now);
            counts.wanted = wanted;
        }
        if counts.is_running() {
            return;
        }
        let Some(part) = counts.missing().cloned() else {
            return;
        };
        let waited = counts.since.map_or(PAUSE, |since| since.elapsed());
        let left = PAUSE.saturating_sub(waited);
        if !left.is_zero() {
            ctx.request_repaint_after(left);
            return;
        }
        let superseded = Arc::<AtomicBool>::default();
        let sent = background.tx.send(BackgroundIoRequest::CountWords {
            snapshot: buffer.document().shared_snapshot(),
            chars: part.chars.clone(),
            superseded: Arc::clone(&superseded),
        });
        if sent.is_ok() {
            counts.running = Some(Running { part, superseded });
        } else {
            ctx.request_repaint_after(PAUSE);
        }
    }

    /// `words` is `None` for a count that was stopped or could not read the
    /// text.
    pub(crate) fn apply_words_counted(&mut self, words: Option<usize>) {
        let counts = &mut self.state.background_io.word_counts;
        let Some(running) = counts.running.take() else {
            return;
        };
        if running.superseded.load(Ordering::Acquire) {
            return;
        }
        // With all of the document selected, both are the same part.
        for (wanted, counted) in counts.wanted.iter().zip(&mut counts.counted) {
            if wanted.as_ref() == Some(&running.part) {
                *counted = Some((running.part.clone(), words));
            }
        }
    }
}

#[cfg(test)]
mod tests;
