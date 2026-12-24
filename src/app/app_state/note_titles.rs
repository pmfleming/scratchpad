//! Keeps the names of notes without a file in step with their first line.
//!
//! Only the active document can be typed in, so only it is watched: one
//! comparison of its revision a frame. The name changes when typing pauses,
//! when another document becomes active, and before the note is closed or
//! saved, not at every letter: a tab list sorted by name would move under the
//! user, and every change of a name counts the names of all tabs again.
use super::ScratchpadApp;
use crate::app::domain::buffer::SnapshotRevision;
use crate::app::domain::{BufferId, BufferState};
use eframe::egui;

/// How long the text has to rest before the name follows it, in seconds.
const PAUSE: f64 = 0.5;

#[derive(Default)]
pub(crate) struct NoteTitles {
    watched: Option<Watched>,
}

struct Watched {
    buffer: BufferId,
    revision: SnapshotRevision,
    /// When the text changed last, until its name has followed.
    changed_at: Option<f64>,
}

/// Runs once a frame.
pub(crate) fn maintain(app: &mut ScratchpadApp, ctx: &egui::Context) {
    if follow_active_note(app, ctx) {
        app.apply_current_tab_ordering();
    }
}

/// Whether a name changed.
fn follow_active_note(app: &mut ScratchpadApp, ctx: &egui::Context) -> bool {
    let Some(buffer) = active_note(app) else {
        let renamed = settle_if_ready(app);
        app.state.note_titles.watched = None;
        return renamed;
    };
    let (id, revision) = (buffer.id, buffer.storage_revision());
    let watched = app.state.note_titles.watched.as_ref();
    if watched.is_none_or(|watched| watched.buffer != id) && !buffer.text_name_ready() {
        // It is watched from the frame on that has its text.
        let renamed = settle_if_ready(app);
        app.state.note_titles.watched = None;
        return renamed;
    }
    match &mut app.state.note_titles.watched {
        Some(watched) if watched.buffer == id => {
            let now = ctx.input(|input| input.time);
            match watched.pause_left(revision, now) {
                Some(left) if left > 0.0 => {
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
                    false
                }
                Some(_) => settle_if_ready(app),
                None => false,
            }
        }
        _ => {
            let renamed = settle_if_ready(app);
            watch(app, id, revision) || renamed
        }
    }
}

impl Watched {
    /// Notes the document's `revision`, and says how long its name still
    /// waits; `None` when the name is up to date.
    fn pause_left(&mut self, revision: SnapshotRevision, now: f64) -> Option<f64> {
        if self.revision != revision {
            self.revision = revision;
            self.changed_at = Some(now);
        }
        self.changed_at.map(|at| at + PAUSE - now)
    }
}

/// [`settle`] for a frame of the window, which does not wait for the text. A
/// note that is left before its text is there is named when it is active again.
pub(crate) fn settle_if_ready(app: &mut ScratchpadApp) -> bool {
    let watched = app.state.note_titles.watched.as_ref();
    let due = watched.filter(|watched| watched.changed_at.is_some());
    let Some(id) = due.map(|watched| watched.buffer) else {
        return false;
    };
    let ready = note_mut(app, id).is_none_or(|note| note.text_name_ready());
    ready && settle(app)
}

/// Lets the name of the watched note follow its text now, if it is due, and
/// says whether it changed. The tabs keep their order: a caller about to
/// close one knows it by its place.
pub(crate) fn settle(app: &mut ScratchpadApp) -> bool {
    let due = app.state.note_titles.watched.as_mut();
    let Some(watched) = due.filter(|watched| watched.changed_at.is_some()) else {
        return false;
    };
    watched.changed_at = None;
    let id = watched.buffer;
    rename_by_text(app, id)
}

/// Starts watching a document that became active, before it is typed in.
fn watch(app: &mut ScratchpadApp, buffer: BufferId, revision: SnapshotRevision) -> bool {
    app.state.note_titles.watched = Some(Watched {
        buffer,
        revision,
        changed_at: None,
    });
    if let Some(note) = note_mut(app, buffer) {
        note.recognize_text_name();
    }
    // Its text may have changed while it was not active, by Replace All.
    rename_by_text(app, buffer)
}

fn rename_by_text(app: &mut ScratchpadApp, buffer: BufferId) -> bool {
    let renamed = note_mut(app, buffer).is_some_and(BufferState::refresh_text_name);
    if renamed {
        app.tab_manager.mark_session_dirty();
    }
    renamed
}

/// The active document, if it has no file and its text is all there.
fn active_note(app: &ScratchpadApp) -> Option<&BufferState> {
    let tabs = &app.tab_manager;
    if tabs.cold_session_tabs.contains_key(&tabs.active_tab_index) {
        return None;
    }
    let buffer = tabs.active_tab()?.active_buffer();
    let has_text = !buffer.is_loading_preview && !buffer.is_preparing_text();
    (buffer.path.is_none() && has_text).then_some(buffer)
}

fn note_mut(app: &mut ScratchpadApp, buffer: BufferId) -> Option<&mut BufferState> {
    let mut tabs = app.tab_manager.tabs.as_mut_slice().iter_mut();
    tabs.find_map(|tab| tab.buffer_by_id_mut(buffer))
}

#[cfg(test)]
mod tests;
