use crate::app::app_state::workspace::restore_conflict;
use crate::app::app_state::{AppSurface, ScratchpadApp, StatusDomain, StatusSeverity};
use crate::app::domain::{BufferState, PaneNode, ViewId, WorkspaceTab, buffer::HistoryToken};
use crate::app::services::session_store::{
    CapturedClosedTab, RestoreStatusLevel, RestoredSession, SessionActiveSurface,
    SessionPersistRequest, SessionStore,
};
use eframe::egui;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

mod storage_health;
pub(crate) use storage_health::{StorageStatus, note_file_refusal, poll_storage_health};

/// A save that failed is tried again after this long, such as when there may
/// be room on the disk again.
const RETRY_AFTER: Duration = Duration::from_secs(5);

pub(crate) fn maybe_persist_session(app: &mut ScratchpadApp, ctx: &egui::Context) {
    ctx.request_repaint_after(Duration::from_mins(1));
    if app.startup_restore_pending()
        || app.state.persistence.session_restore_failed
        || app.state.persistence.close_in_flight
        || !app.state.persistence.close_queue.is_empty()
        || (!app.tab_manager.session_dirty
            && app.state.persistence.last_session_persist.elapsed() < Duration::from_mins(1))
    {
        return;
    }

    match retry_in(app) {
        Some(Duration::ZERO) => {}
        Some(wait) => {
            ctx.request_repaint_after(wait);
            return;
        }
        None => return,
    }
    ctx.request_repaint_after(crate::app::app_state::SESSION_SNAPSHOT_INTERVAL);
    if app.state.persistence.last_session_persist.elapsed()
        < crate::app::app_state::SESSION_SNAPSHOT_INTERVAL
    {
        return;
    }
    if app.state.background_io.has_pending_persist() {
        return;
    }

    let request = capture_session(app);
    app.tab_manager.clear_session_dirty();
    app.queue_background_session_persist(request);
}

/// How long the timed save still waits after one failed; `None` when another
/// try is of no use, since the store takes nothing more. The user was told
/// then, and a new session has a store of its own.
fn retry_in(app: &ScratchpadApp) -> Option<Duration> {
    let persistence = &app.state.persistence;
    let Some(failed_at) = persistence.save_failed_at else {
        return Some(Duration::ZERO);
    };
    let blocked = persistence.session_store.writes_blocked();
    (!blocked).then(|| RETRY_AFTER.saturating_sub(failed_at.elapsed()))
}

pub(crate) fn persist_session_now(app: &mut ScratchpadApp) -> io::Result<()> {
    crate::app::app_state::note_titles::settle(app);
    if app.state.persistence.close_in_flight || !app.state.persistence.close_queue.is_empty() {
        app.tab_manager.mark_session_dirty();
        return Ok(());
    }
    // Covers explicit saves and Drop as well as exit. Never replace a committed
    // session with the startup placeholder, streamed prefix, or failed fallback.
    if app.startup_restore_pending() || app.state.persistence.session_restore_failed {
        return Ok(());
    }
    let request = capture_session(app);
    let acknowledgement = request.acknowledgement();
    app.state
        .persistence
        .session_store
        .persist_request(request)?;
    acknowledge_capture(app, &acknowledgement);
    app.tab_manager.clear_session_dirty();
    app.state.persistence.last_session_persist = Instant::now();
    app.state.persistence.save_failed_at = None;
    Ok(())
}

/// UI actions request persistence without waiting behind a body batch or fsync.
/// Exit and Drop use the explicit synchronous final-save barrier above.
pub(crate) fn request_session_persist(app: &mut ScratchpadApp) {
    app.tab_manager.mark_session_dirty();
    if app.startup_restore_pending()
        || app.state.persistence.session_restore_failed
        || app.state.persistence.close_in_flight
        || !app.state.persistence.close_queue.is_empty()
        || app.state.background_io.has_pending_persist()
    {
        return;
    }
    let request = capture_session(app);
    app.queue_background_session_persist(request);
}

/// Commit the closed archive and the remaining workspace before the UI removes
/// the tab. A failed transaction leaves the live tab and its latest edits intact.
pub(crate) fn persist_tab_close(app: &mut ScratchpadApp, index: usize) -> io::Result<()> {
    crate::app::app_state::note_titles::settle(app);
    let Some(tab) = app.tab_manager.tabs.as_slice().get(index) else {
        return close_without_tab(app, index);
    };
    let queued = tab
        .layout
        .views()
        .iter()
        .find(|v| !v.deferred_editor_events.is_empty())
        .map(|v| v.id);
    if let Some(view) = queued {
        return Err(focus_queued_input(app, index, view, "tab"));
    }
    if tab.buffers().any(BufferState::is_preparing_text) {
        return Err(io::Error::other(
            "Text is still loading; the tab was kept open.",
        ));
    }
    if tab.buffers().all(|buffer| buffer.is_loading_preview) {
        return Ok(());
    }
    close_without_tab(app, index)
}
/// The persistence-dependent part of a tab close, which also applies to an
/// index that is no longer open.
fn close_without_tab(app: &mut ScratchpadApp, index: usize) -> io::Result<()> {
    if persistence_unavailable(app) {
        retain_ram_close(app, index, None);
        return Ok(());
    }
    if app.startup_restore_pending() {
        return Err(io::Error::other(
            "session is still restoring; tab was kept open",
        ));
    }
    enqueue(app, index, None)
}

/// Moves focus to a view whose queued input must be applied before it closes.
fn focus_queued_input(
    app: &mut ScratchpadApp,
    index: usize,
    view: ViewId,
    closing: &str,
) -> io::Error {
    app.tab_manager.set_active_tab_index_clamped(index);
    app.tab_manager.tabs.as_mut_slice()[index].activate_view(view);
    crate::app::app_state::workspace::request_focus_for_view(app, view);
    io::Error::other(format!(
        "Still applying your input; the {closing} was kept open."
    ))
}

/// A failed restore or permanently unavailable store must not trap the user.
/// Dirty-close confirmation still runs before these persistence helpers.
fn persistence_unavailable(app: &ScratchpadApp) -> bool {
    app.state.persistence.session_restore_failed
        || app.state.persistence.session_store.writes_blocked()
}

fn capture_session(app: &ScratchpadApp) -> SessionPersistRequest {
    let mut request = SessionPersistRequest::capture_with_cold_tabs(
        app.tab_manager.tabs.as_slice(),
        app.tab_manager.cold_session_tabs(),
        app.tab_manager.active_tab_index,
        session_active_surface(app),
        app.state.app_settings.font_size(),
        app.state.app_settings.word_wrap(),
    );
    request
        .closed_tabs
        .clone_from(&app.state.persistence.pending_closed_tabs);
    request
        .activity
        .clone_from(&app.state.persistence.pending_activity);
    request.forgotten = app
        .state
        .persistence
        .pending_history_forgets
        .iter()
        .map(|(id, epoch)| (id.clone(), *epoch))
        .collect();
    request
}

pub(crate) fn acknowledge_capture(
    app: &mut ScratchpadApp,
    ack: &crate::app::services::session_store::SessionCaptureAck,
) {
    let revisions: std::collections::HashMap<_, _> = ack
        .revisions
        .iter()
        .map(|(id, revision)| (id.as_str(), revision))
        .collect();
    for tab in app.tab_manager.tabs.as_mut_slice() {
        for buffer in tab.buffers_mut() {
            if let Some(revision) = revisions.get(buffer.temp_id.as_str()) {
                buffer.acknowledge_storage(revision);
            }
        }
    }
    let sequences: std::collections::HashSet<_> = ack.activity_sequences.iter().copied().collect();
    app.state
        .persistence
        .pending_activity
        .retain(|event| !sequences.contains(&event.sequence));
    app.state
        .persistence
        .pending_closed_tabs
        .retain(|closed| !ack.closed_tokens.contains(&closed.token));
    app.state
        .persistence
        .pending_history_forgets
        .retain(|id, epoch| {
            !ack.forgotten
                .iter()
                .any(|(saved_id, saved_epoch)| saved_id == id && saved_epoch == epoch)
        });
}

/// Retain a final view's document and the remaining layout in the same commit.
pub(crate) fn persist_view_close(app: &mut ScratchpadApp, view: ViewId) -> io::Result<()> {
    crate::app::app_state::note_titles::settle(app);
    let tabs = app.tab_manager.tabs.as_slice();
    let queued = tabs.iter().position(|t| {
        t.layout
            .view(view)
            .is_some_and(|v| !v.deferred_editor_events.is_empty())
    });
    if let Some(index) = queued {
        return Err(focus_queued_input(app, index, view, "view"));
    }
    let mut buffers = tabs.iter().filter_map(|t| t.buffer_for_view(view));
    if buffers.clone().any(BufferState::is_preparing_text) {
        return Err(io::Error::other(
            "Text is still loading; the view was kept open.",
        ));
    }
    if buffers.any(|buffer| buffer.is_loading_preview) {
        return Ok(());
    }
    if persistence_unavailable(app) {
        retain_ram_close(app, app.tab_manager.active_tab_index, Some(view));
        return Ok(());
    }
    if app.startup_restore_pending() {
        return Err(io::Error::other(
            "session is still restoring; view was kept open",
        ));
    }
    enqueue(app, app.tab_manager.active_tab_index, Some(view))
}

pub(crate) fn restore_session_state(app: &mut ScratchpadApp) -> Option<()> {
    let result = app.state.persistence.session_store.load();
    report_database_notices(app);
    match result {
        Ok(Some(restored)) => {
            apply_restored_session(app, restored);
            Some(())
        }
        Ok(None) => None,
        Err(error) => {
            app.state.persistence.session_restore_failed = true;
            app.state.status.report_startup_restore_failed(error);
            app.state.dialogs.status_history.open();
            None
        }
    }
}

/// Database initialization can happen during restore, recovery queries or saving.
/// Notices are shared by store clones and consumed once into the [] status log.
pub(crate) fn report_database_notices(app: &mut ScratchpadApp) {
    for notice in app.state.persistence.session_store.take_notices() {
        match notice.level {
            RestoreStatusLevel::Info => app
                .state
                .status
                .set_info_status_in_domain(StatusDomain::Session, notice.message),
            RestoreStatusLevel::Warning => app
                .state
                .status
                .set_warning_status_in_domain(StatusDomain::Session, notice.message),
        }
    }
}

pub(crate) fn apply_restored_session(app: &mut ScratchpadApp, restored: RestoredSession) {
    if let Some(status) = restored.restore_status.as_ref() {
        match status.level {
            RestoreStatusLevel::Info => app
                .state
                .status
                .set_info_status_in_domain(StatusDomain::Session, status.message.clone()),
            RestoreStatusLevel::Warning => app
                .state
                .status
                .set_warning_status_in_domain(StatusDomain::Session, status.message.clone()),
        }
    }
    app.tab_manager
        .set_tabs(restored.tabs, restored.active_tab_index);
    app.tab_manager.evict_inactive_tab_state();
    apply_restored_active_surface(app, restored.active_surface);
    restore_conflict::refresh_startup_restore_conflicts(app);
}

pub(crate) fn session_active_surface(app: &ScratchpadApp) -> SessionActiveSurface {
    if crate::app::app_state::settings_state::showing_settings(app) {
        SessionActiveSurface::Settings
    } else {
        SessionActiveSurface::Workspace
    }
}

pub(crate) fn apply_restored_active_surface(
    app: &mut ScratchpadApp,
    active_surface: SessionActiveSurface,
) {
    let surface = match active_surface {
        SessionActiveSurface::Settings
            if crate::app::app_state::settings_state::settings_tab_open(app) =>
        {
            AppSurface::Settings
        }
        SessionActiveSurface::Settings | SessionActiveSurface::Workspace => AppSurface::Workspace,
    };
    app.state.chrome.set_active_surface(surface);
    crate::app::app_state::workspace::select_only_tab_slot(
        app,
        crate::app::app_state::workspace::active_tab_slot_index(app),
    );
}

#[derive(Clone)]
pub(crate) struct CloseAfterPersist {
    layout: u64,
    view: Option<ViewId>,
    root: PaneNode,
    revisions: Vec<(String, HistoryToken)>,
}
impl CloseAfterPersist {
    fn capture(tab: &WorkspaceTab, view: Option<ViewId>) -> Self {
        Self {
            layout: tab.layout_id,
            view,
            root: tab.layout.root_pane.clone(),
            revisions: tab
                .buffers()
                .map(|b| (b.temp_id.clone(), b.document().history_token()))
                .collect(),
        }
    }
    fn position_in(&self, tabs: &[WorkspaceTab]) -> Option<usize> {
        tabs.iter().position(|tab| tab.layout_id == self.layout)
    }
    fn matches(&self, tab: &WorkspaceTab) -> bool {
        self.root == tab.layout.root_pane
            && self.revisions.len() == tab.buffers().count()
            && tab.buffers().all(|buffer| {
                !buffer.is_preparing_text()
                    && self.revisions.iter().any(|(id, revision)| {
                        *id == buffer.temp_id && *revision == buffer.document().history_token()
                    })
            })
            && tab
                .layout
                .views()
                .iter()
                .all(|v| v.deferred_editor_events.is_empty())
    }
}

pub(crate) fn poll_close_intents(app: &mut ScratchpadApp) {
    if app.state.persistence.close_in_flight || app.state.background_io.has_pending_persist() {
        return;
    }
    let Some(target) = app.state.persistence.close_queue.pop_front() else {
        return;
    };
    let Some(index) = target.position_in(app.tab_manager.tabs.as_slice()) else {
        return;
    };
    if !target.matches(&app.tab_manager.tabs.as_slice()[index]) {
        app.tab_manager.mark_session_dirty();
        return;
    }
    let mut request = capture_session(app);
    if let Some(view) = target.view {
        if !request.close_view(app.tab_manager.tabs.as_slice(), index, view) {
            return;
        }
    } else {
        let tab = &app.tab_manager.tabs.as_slice()[index];
        request.close_tab(
            index,
            CapturedClosedTab::capture(tab, app.tab_manager.cold_session_tabs().get(&index)),
        );
    }
    app.state.persistence.close_in_flight = true;
    app.queue_background_session_close(request, target);
}

pub(crate) fn finish_close(app: &mut ScratchpadApp, target: CloseAfterPersist) {
    let Some(index) = target.position_in(app.tab_manager.tabs.as_slice()) else {
        return;
    };
    if !target.matches(&app.tab_manager.tabs.as_slice()[index]) {
        app.tab_manager.mark_session_dirty();
        return;
    }
    if let Some(view) = target.view {
        crate::app::commands::workspace::perform_close_view_committed(app, view);
    } else {
        crate::app::app_state::workspace::lifecycle::close_tab_internal(app, index);
    }
}

pub(crate) fn finish_unavailable_close(app: &mut ScratchpadApp, target: CloseAfterPersist) {
    let Some(index) = target.position_in(app.tab_manager.tabs.as_slice()) else {
        return;
    };
    if !target.matches(&app.tab_manager.tabs.as_slice()[index]) {
        return;
    }
    retain_ram_close(app, index, target.view);
    finish_close(app, target);
}

pub(crate) struct PendingSessionReset {
    receiver: Receiver<(SessionStore, Result<PathBuf, String>)>,
    acknowledgement: crate::app::services::session_store::SessionCaptureAck,
}

/// Starts a new session now, or as soon as current file operations finish.
pub(crate) fn start_new_session(app: &mut ScratchpadApp, ctx: &egui::Context) {
    app.state.persistence.session_start_requested = true;
    start_requested_session(app, ctx);
}

/// Begins a requested new session once nothing else is writing; each frame
/// tries again until then.
pub(crate) fn start_requested_session(app: &mut ScratchpadApp, ctx: &egui::Context) {
    let persistence = &mut app.state.persistence;
    if !persistence.session_start_requested {
        return;
    }
    if !persistence.session_store.storage_unavailable() || persistence.session_reset.is_some() {
        persistence.session_start_requested = false;
        return;
    }
    if reset_must_wait(app) {
        ctx.request_repaint_after(Duration::from_millis(100));
        return;
    }
    app.state.persistence.session_start_requested = false;
    spawn_session_reset(app, ctx);
}

/// File operations and pending input a reset must not overtake.
fn reset_must_wait(app: &ScratchpadApp) -> bool {
    app.state.persistence.close_in_flight
        || !app.state.persistence.close_queue.is_empty()
        || app.state.background_io.has_pending_background_actions()
        || app.tab_manager.tabs.as_slice().iter().any(|tab| {
            tab.buffers().any(|buffer| buffer.is_preparing_text())
                || tab
                    .layout
                    .views()
                    .iter()
                    .any(|view| !view.deferred_editor_events.is_empty())
        })
}

fn spawn_session_reset(app: &mut ScratchpadApp, ctx: &egui::Context) {
    app.state.persistence.session_store.set_bulk_stopped(true);
    let request = capture_session(app);
    let acknowledgement = request.acknowledgement();
    let mut store = app.state.persistence.session_store.clone();
    let (sender, receiver) = mpsc::channel();
    let ctx = ctx.clone();
    match std::thread::Builder::new()
        .name("session-reset".into())
        .spawn(move || {
            let result = store
                .start_new_session(request)
                .map_err(|error| error.to_string());
            let _ = sender.send((store, result));
            ctx.request_repaint();
        }) {
        Ok(_) => {
            app.state.persistence.session_reset = Some(PendingSessionReset {
                receiver,
                acknowledgement,
            });
        }
        Err(error) => report_reset_failure(app, error.to_string()),
    }
}

pub(crate) fn poll_session_reset(app: &mut ScratchpadApp) {
    let Some(pending) = &app.state.persistence.session_reset else {
        return;
    };
    let result = match pending.receiver.try_recv() {
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err("New session setup stopped unexpectedly.".into()),
        Ok((store, result)) => {
            app.state.persistence.session_store = store;
            result
        }
    };
    let acknowledgement = pending.acknowledgement.clone();
    app.state.persistence.session_reset = None;
    match result {
        Ok(backup) => {
            app.state.persistence.session_restore_failed = false;
            app.apply_history_budget_to_open_buffers();
            acknowledge_capture(app, &acknowledgement);
            app.state.persistence.last_session_persist = Instant::now();
            app.state.persistence.save_failed_at = None;
            // Edits made while the reset was running must still be saved.
            app.tab_manager.mark_session_dirty();
            app.state.status.set_status_with_detail(
                StatusSeverity::Warning,
                StatusDomain::Session,
                "New session created. Session saving has resumed.",
                format!(
                    "Previous session moved to: {}\nThis backup is temporary and may be deleted during temporary-file cleanup.",
                    backup.display()
                ),
            );
        }
        Err(error) => report_reset_failure(app, error),
    }
}

fn report_reset_failure(app: &mut ScratchpadApp, error: String) {
    app.state.persistence.session_store.set_bulk_stopped(false);
    app.state.status.set_status_with_detail(
        StatusSeverity::Error,
        StatusDomain::Session,
        "Could not start a new session. Session saving is still paused. You can try again.",
        error,
    );
    app.state.dialogs.status_history.open();
}

// Close intents keep their live tab until a background commit acknowledges the same revision.
fn enqueue(app: &mut ScratchpadApp, index: usize, view: Option<ViewId>) -> std::io::Result<()> {
    let tab = app
        .tab_manager
        .tabs
        .as_slice()
        .get(index)
        .ok_or_else(|| std::io::Error::other("tab is no longer open"))?;
    let target = CloseAfterPersist::capture(tab, view);
    if !app
        .state
        .persistence
        .close_queue
        .iter()
        .any(|other| other.layout == target.layout && other.view == target.view)
    {
        app.state.persistence.close_queue.push_back(target);
    }
    poll_close_intents(app);
    Err(std::io::Error::new(
        std::io::ErrorKind::WouldBlock,
        "Close is waiting for its session commit",
    ))
}
fn retain_ram_close(app: &mut ScratchpadApp, index: usize, view: Option<ViewId>) {
    let Some(tab) = app.tab_manager.tabs.as_slice().get(index) else {
        return;
    };
    if let Some(view) = view {
        if tab.is_last_view_for_buffer(view) != Some(true) {
            return;
        }
        if let Some(buffer) = tab.buffer_for_view(view) {
            app.state
                .persistence
                .pending_closed_tabs
                .push(CapturedClosedTab::capture(
                    &WorkspaceTab::new(buffer.clone()),
                    None,
                ));
        }
    } else {
        app.state
            .persistence
            .pending_closed_tabs
            .push(CapturedClosedTab::capture(
                tab,
                app.tab_manager.cold_session_tabs().get(&index),
            ));
    }
}

#[cfg(test)]
mod tests {
    use crate::app::app_state::{test_support, workspace::lifecycle};
    use crate::app::domain::WorkspaceTab;
    #[test]
    fn close_during_a_writer_pause_keeps_a_newer_edit_and_a_later_close_commits_it() {
        let root = tempfile::tempdir().unwrap();
        let mut app = test_support::test_app(root.path());
        app.tab_manager.set_tabs(
            vec![WorkspaceTab::new(crate::app::domain::BufferState::new(
                "close".into(),
                "accepted".into(),
                None,
            ))],
            0,
        );
        crate::app::services::session_manager::persist_session_now(&mut app).unwrap();
        let store = app.state.persistence.session_store.clone();
        let pause = store
            .profile_pause_writer(std::time::Duration::from_millis(200))
            .unwrap();
        lifecycle::perform_close_tab(&mut app, 0);
        assert_eq!(app.tab_manager.tabs.len(), 1);
        app.tab_manager
            .active_tab_mut()
            .unwrap()
            .active_buffer_mut()
            .replace_text("newer accepted text".into());
        test_support::wait_for_background_io(&mut app);
        pause.join().unwrap().unwrap();
        assert_eq!(app.tab_manager.tabs.len(), 1);
        assert_eq!(
            app.tab_manager.active_tab().unwrap().active_buffer().text(),
            "newer accepted text"
        );
        lifecycle::perform_close_tab(&mut app, 0);
        test_support::wait_for_background_io(&mut app);
        assert!(
            app.tab_manager.tabs.is_empty(),
            "{:?}",
            app.state.status.current
        );
        assert_eq!(store.newest_closed_text(), "newer accepted text");
    }
}
