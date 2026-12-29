//! Closing tabs and views. What closes is committed to the store as a closed
//! document before it leaves the window, so a commit that fails, or an edit
//! made while it runs, leaves it open.
//!
//! Closes wait in a queue and go out one commit at a time. Tabs that follow
//! each other in the queue share a commit, however many they are; a view is
//! committed alone, since it changes the layout of a tab that stays.
use super::{capture_session, persistence_unavailable};
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::workspace::lifecycle;
use crate::app::domain::{BufferState, PaneNode, ViewId, WorkspaceTab, buffer::HistoryToken};
use crate::app::services::session_store::CapturedClosedTab;
use std::collections::{HashSet, VecDeque};
use std::io;

/// A tab, or one view of it, and what it held when it was asked to close.
#[derive(Clone)]
pub(crate) struct CloseAfterPersist {
    layout: u64,
    view: Option<ViewId>,
    root: PaneNode,
    revisions: Vec<(String, HistoryToken)>,
}

/// What one commit closes: any number of tabs in the order they close, or one
/// view.
pub(crate) type CloseBatch = Vec<CloseAfterPersist>;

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

/// How the tabs that were asked to close go on.
#[derive(Default)]
pub(crate) struct TabCloses {
    /// They have nothing to commit, or nowhere to commit it: the caller closes
    /// them now.
    pub(crate) now: Vec<usize>,
    /// For [`commit_closes`].
    pub(crate) after_commit: CloseBatch,
    /// Why others stay open, each reason once.
    pub(crate) refused: Vec<io::Error>,
}

impl TabCloses {
    fn refuse(&mut self, reason: io::Error) {
        let text = reason.to_string();
        if !self.refused.iter().any(|known| known.to_string() == text) {
            self.refused.push(reason);
        }
    }
}

/// Sorts the tabs at `indices` by how they close; both lists keep that order.
pub(crate) fn plan_tab_closes(app: &mut ScratchpadApp, indices: &[usize]) -> TabCloses {
    crate::app::app_state::note_titles::settle(app);
    let unavailable = persistence_unavailable(app);
    let restoring = app.startup_restore_pending();
    let mut closes = TabCloses::default();
    for &index in indices {
        if let Err(reason) = settled_tab(app, index) {
            closes.refuse(reason);
            continue;
        }
        let tab = &app.tab_manager.tabs.as_slice()[index];
        if tab.buffers().all(|buffer| buffer.is_loading_preview) {
            closes.now.push(index);
        } else if unavailable {
            retain_ram_close(app, index, None);
            closes.now.push(index);
        } else if restoring {
            closes.refuse(io::Error::other(
                "session is still restoring; tab was kept open",
            ));
        } else {
            closes
                .after_commit
                .push(CloseAfterPersist::capture(tab, None));
        }
    }
    closes
}

/// Refuses a tab whose input or text is still on its way into it.
fn settled_tab(app: &mut ScratchpadApp, index: usize) -> io::Result<()> {
    let tab = &app.tab_manager.tabs.as_slice()[index];
    let mut views = tab.layout.views().iter();
    let queued = views.find(|view| !view.deferred_editor_events.is_empty());
    if let Some(view) = queued.map(|view| view.id) {
        return Err(focus_queued_input(app, index, view, "tab"));
    }
    if tab.buffers().any(BufferState::is_preparing_text) {
        return Err(io::Error::other(
            "Text is still loading; the tab was kept open.",
        ));
    }
    Ok(())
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

/// Shows the next view whose queued input the closing window waits for: a view
/// applies its input when it is drawn with the focus.
pub(crate) fn show_queued_input(app: &mut ScratchpadApp) {
    let mut tabs = app.tab_manager.tabs.as_slice().iter().enumerate();
    let queued = tabs.find_map(|(index, tab)| {
        let mut views = tab.layout.views().iter();
        let view = views.find(|view| !view.deferred_editor_events.is_empty())?;
        Some((index, view.id, view.editor_has_focus))
    });
    let Some((index, view, focused)) = queued else {
        return;
    };
    let shown = index == app.tab_manager.active_tab_index
        && !crate::app::app_state::settings_state::showing_settings(app);
    if !(shown && focused) {
        crate::app::app_state::settings_controller::activate_workspace_surface(app);
        let _ = focus_queued_input(app, index, view, "window");
    }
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
        if let Some(index) = app
            .tab_manager
            .tab_index_of_view(view, app.tab_manager.active_tab_index)
        {
            retain_ram_close(app, index, Some(view));
        }
        return Ok(());
    }
    if app.startup_restore_pending() {
        return Err(io::Error::other(
            "session is still restoring; view was kept open",
        ));
    }
    let mut tabs = app.tab_manager.tabs.iter();
    let Some(tab) = tabs.find(|tab| tab.layout.contains_view(view)) else {
        return Err(io::Error::other("tab is no longer open"));
    };
    let close = CloseAfterPersist::capture(tab, Some(view));
    commit_closes(app, vec![close]);
    Err(io::Error::new(
        io::ErrorKind::WouldBlock,
        "Close is waiting for its session commit",
    ))
}

/// Queues `closes`, in their order, and starts the first commit if nothing
/// else is being saved.
pub(crate) fn commit_closes(app: &mut ScratchpadApp, closes: CloseBatch) {
    let queue = &mut app.state.persistence.close_queue;
    let mut queued: HashSet<_> = queue.iter().map(|c| (c.layout, c.view)).collect();
    queue.extend(
        closes
            .into_iter()
            .filter(|close| queued.insert((close.layout, close.view))),
    );
    poll_close_intents(app);
}

/// Starts the next commit of the queue once the last one is done.
pub(crate) fn poll_close_intents(app: &mut ScratchpadApp) {
    if app.state.persistence.close_in_flight || app.state.background_io.has_pending_persist() {
        return;
    }
    while let Some(batch) = next_batch(&mut app.state.persistence.close_queue) {
        if persistence_unavailable(app) {
            // The store takes nothing more, so it is not asked.
            close_in_memory(app, batch);
        } else if start_commit(app, &batch) {
            return;
        }
    }
    app.resume_progressive_session_hydration();
}

/// The tabs at the front of the queue, or the one view.
fn next_batch(queue: &mut VecDeque<CloseAfterPersist>) -> Option<CloseBatch> {
    let tabs = queue
        .iter()
        .take_while(|close| close.view.is_none())
        .count();
    let batch: CloseBatch = queue.drain(..tabs.max(1).min(queue.len())).collect();
    (!batch.is_empty()).then_some(batch)
}

/// Sends the session without what `batch` closes, and that as closed; false
/// when nothing of it is left to close.
fn start_commit(app: &mut ScratchpadApp, batch: &[CloseAfterPersist]) -> bool {
    let closing = still_open(app, batch);
    let request = match closing.as_slice() {
        [] => return false,
        [(index, target)] if let Some(view) = target.view => {
            let mut request = capture_session(app, &[]);
            if !request.close_view(app.tab_manager.tabs.as_slice(), *index, view) {
                return false;
            }
            request
        }
        tabs => {
            let indices: Vec<_> = tabs.iter().map(|(index, _)| *index).collect();
            capture_session(app, &indices)
        }
    };
    app.state.persistence.close_in_flight = true;
    let batch = closing.into_iter().map(|(_, target)| target).collect();
    app.queue_background_session_close(request, batch);
    true
}

/// Where the targets of `batch` are now, in its order. One that changed since
/// it was asked to close is left out, and stays open.
fn still_open(
    app: &mut ScratchpadApp,
    batch: &[CloseAfterPersist],
) -> Vec<(usize, CloseAfterPersist)> {
    let places = places_of(app, batch);
    let tabs = app.tab_manager.tabs.as_slice();
    let mut open = Vec::with_capacity(batch.len());
    let mut changed = false;
    for (index, target) in places.into_iter().zip(batch) {
        let Some(index) = index else {
            continue;
        };
        if target.matches(&tabs[index]) {
            open.push((index, target.clone()));
        } else {
            changed = true;
        }
    }
    if changed {
        app.tab_manager.mark_session_dirty();
    }
    open
}

/// Where the tab of each target is, in one pass over the tabs.
fn places_of(app: &ScratchpadApp, batch: &[CloseAfterPersist]) -> Vec<Option<usize>> {
    // Mostly there is one target, where a hash of each tab's id would show.
    let targets = batch.iter().enumerate();
    let mut targets: Vec<_> = targets.map(|(at, target)| (target.layout, at)).collect();
    targets.sort_unstable();
    let mut places = vec![None; batch.len()];
    let mut missing = batch.len();
    for (index, tab) in app.tab_manager.tabs.as_slice().iter().enumerate() {
        if missing == 0 {
            break;
        }
        #[cfg(test)]
        TABS_VISITED.set(TABS_VISITED.get() + 1);
        if let Ok(found) = targets.binary_search_by_key(&tab.layout_id, |(layout, _)| *layout) {
            places[targets[found].1] = Some(index);
            missing -= 1;
        }
    }
    places
}

#[cfg(test)]
thread_local! {
    /// Tabs looked at on this thread to find what a commit closes.
    static TABS_VISITED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Closes what a commit has stored.
pub(crate) fn finish_close(app: &mut ScratchpadApp, batch: &[CloseAfterPersist]) {
    let closing = still_open(app, batch);
    leave_window(app, &closing);
}

/// Closes `batch` without the store, which keeps nothing any more: the user
/// must not be left with tabs that cannot be closed.
pub(crate) fn close_in_memory(app: &mut ScratchpadApp, batch: CloseBatch) {
    let closing = still_open(app, &batch);
    for (index, target) in &closing {
        retain_ram_close(app, *index, target.view);
    }
    leave_window(app, &closing);
}

fn leave_window(app: &mut ScratchpadApp, closing: &[(usize, CloseAfterPersist)]) {
    if let [(_, target)] = closing
        && let Some(view) = target.view
    {
        crate::app::commands::workspace::perform_close_view_committed(app, view);
        return;
    }
    let indices: Vec<_> = closing.iter().map(|(index, _)| *index).collect();
    lifecycle::close_tabs_internal(app, &indices);
}

fn retain_ram_close(app: &mut ScratchpadApp, index: usize, view: Option<ViewId>) {
    app.save_table_views();
    let Some(tab) = app.tab_manager.tabs.as_slice().get(index) else {
        return;
    };
    let closed = if let Some(view) = view {
        if tab.is_last_view_for_buffer(view) != Some(true) {
            return;
        }
        let Some(buffer) = tab.buffer_for_view(view) else {
            return;
        };
        CapturedClosedTab::capture(&WorkspaceTab::new(buffer.clone()), None)
    } else {
        CapturedClosedTab::capture(tab, app.tab_manager.cold_session_tabs().get(&index))
    };
    app.state.persistence.pending_closed_tabs.push(closed);
}

#[cfg(test)]
mod tests;
