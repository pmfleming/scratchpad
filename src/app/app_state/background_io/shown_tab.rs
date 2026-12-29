//! Loading the text of a tab that is about to be shown while it is still only
//! in the store. The window waits for it only as long as nobody notices: the
//! store can be busy with a save, or the disk slow.
use super::{
    BackgroundIoResult, PendingBackgroundAction, PendingSessionHydrationAction, RestoredTabResult,
    ScratchpadApp, cold_session_tab_buffer_ids,
};
use crate::app::domain::{BufferId, WorkspaceTab};
use crate::app::services::file_controller::FileController;
use crate::app::services::repaint::WakeSender;
use crate::app::services::session_store::{ColdSessionTab, SessionStore};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SendError};
use std::time::Duration;

/// How long the window waits before it shows the tab without its text. Most
/// tabs are there well before, and then no frame without the text is drawn.
#[cfg(not(test))]
pub(crate) const PATIENCE: Duration = Duration::from_millis(50);
/// Tests see the loaded tab, unless they are about the wait.
#[cfg(test)]
pub(crate) const PATIENCE: Duration = Duration::from_secs(20);

/// One tab that is read on a thread of its own: the lane for the session can
/// be in the middle of a save, or of loading another tab.
struct ShownTabLoad {
    store: SessionStore,
    tab: ColdSessionTab,
    tab_index: usize,
    request_id: u64,
    /// Takes the answer once the window no longer waits for it.
    late: WakeSender<BackgroundIoResult>,
}

impl ShownTabLoad {
    /// The answer comes to the receiver, or as a background result when that
    /// is gone.
    fn start(self) -> std::io::Result<Receiver<RestoredTabResult>> {
        // Without room in the channel an answer is either taken or given back.
        let (answer, waiting) = mpsc::sync_channel(0);
        let run = move || {
            let loaded = self.store.restore_cold_session_tab(self.tab);
            let result = loaded
                .map(|(tab, status)| (Box::new(tab), status))
                .map_err(|error| error.to_string());
            if let Err(SendError(result)) = answer.send(result) {
                let _ = self.late.send(BackgroundIoResult::SessionTabHydrated {
                    request_id: self.request_id,
                    tab_index: self.tab_index,
                    result,
                });
            }
        };
        std::thread::Builder::new()
            .name("load-shown-tab".into())
            .spawn(run)?;
        Ok(waiting)
    }
}

impl ScratchpadApp {
    /// Loads the tab at `index`, which is about to be shown, if its text is
    /// still only in the store. One that takes long is shown without its text,
    /// which follows; what is typed meanwhile is applied to it then.
    pub(crate) fn load_shown_tab(&mut self, index: usize) {
        self.load_shown_tab_within(index, self.state.background_io.shown_tab_patience);
    }

    /// As above, with `patience` as the time before it is shown.
    pub(crate) fn load_shown_tab_within(&mut self, index: usize, patience: Duration) {
        let Some(tab) = self.tab_manager.cold_session_tabs().get(&index).cloned() else {
            return;
        };
        if self.tab_manager.tabs[index].text_is_coming() {
            return;
        }
        let expected_buffer_ids = cold_session_tab_buffer_ids(&tab);
        let background = &mut self.state.background_io;
        let request_id = background.allocate_background_request_id();
        let load = ShownTabLoad {
            store: self.state.persistence.session_store.clone(),
            tab,
            tab_index: index,
            request_id,
            late: background.tx.result_sender(),
        };
        let Ok(waiting) = load.start() else {
            self.hydrate_tab_if_needed(index);
            return;
        };
        match waiting.recv_timeout(patience) {
            Ok(result) => {
                if let Some((tab, status)) = self.restored_tab_or_report(result) {
                    self.install_hydrated_tabs(vec![(index, *tab, status)]);
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                self.await_shown_tab(request_id, index, expected_buffer_ids);
            }
            // The thread is gone without an answer.
            Err(RecvTimeoutError::Disconnected) => {
                self.hydrate_tab_if_needed(index);
            }
        }
    }

    /// The tab at `index` is shown before the request `request_id` has loaded
    /// it.
    fn await_shown_tab(
        &mut self,
        request_id: u64,
        index: usize,
        expected_buffer_ids: Vec<BufferId>,
    ) {
        let action = PendingSessionHydrationAction {
            progressive: false,
            expected_buffer_ids,
        };
        self.state.background_io.insert_pending_background_action(
            request_id,
            PendingBackgroundAction::HydrateSessionTab(action),
        );
        if let Some(tab) = self.tab_manager.tabs.get_mut(index) {
            tab.set_text_is_coming(true);
        }
    }

    /// The tab with `documents` has its text now. If it is shown, its file is
    /// looked at, which its activation had to leave out.
    pub(super) fn finish_shown_tab(&mut self, documents: &[BufferId]) {
        let shown = self.tab_manager.active_tab();
        if shown.is_some_and(|tab| documents.contains(&tab.active_buffer().id)) {
            FileController::refresh_active_buffer_disk_state(self);
        }
    }

    /// The text of the tab with `documents` could not be read. What was typed
    /// meanwhile has no place to go.
    pub(super) fn give_up_on_shown_tab(&mut self, documents: &[BufferId]) {
        if let Some(index) = self.unloaded_tab_with(documents) {
            let tab = &mut self.tab_manager.tabs[index];
            tab.set_text_is_coming(false);
            tab.forget_queued_input();
        }
    }

    /// The tab was loaded with documents it no longer holds: it is asked for
    /// again as it is now.
    pub(super) fn ask_again_for_shown_tab(&mut self, documents: &[BufferId]) {
        if let Some(index) = self.unloaded_tab_with(documents) {
            self.tab_manager.tabs[index].set_text_is_coming(false);
            self.load_shown_tab(index);
        }
    }

    fn unloaded_tab_with(&self, documents: &[BufferId]) -> Option<usize> {
        let tabs = &self.tab_manager;
        documents.iter().find_map(|&document| {
            let (index, _) = tabs.buffer_location(document)?;
            let waits = tabs.cold_session_tabs().contains_key(&index);
            (waits && tabs.tabs[index].text_is_coming()).then_some(index)
        })
    }

    /// The active tab, for a change to its layout or to how its text is shown.
    /// One whose text is still on its way is loaded first: the change would go
    /// with the stand-in.
    pub(crate) fn active_tab_to_change(&mut self) -> Option<&mut WorkspaceTab> {
        self.hydrate_tab_if_needed(self.tab_manager.active_tab_index);
        self.tab_manager.active_tab_mut()
    }
}
