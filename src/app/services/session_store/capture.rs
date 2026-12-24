use super::{
    ColdSessionTab, SessionActiveSurface, SessionBuffer, SessionPaneNode, SessionTab, SessionView,
    WorkspaceTab,
};
use crate::app::domain::DocumentSnapshot;
use crate::app::domain::buffer::HistorySnapshot;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_CAPTURE: AtomicU64 = AtomicU64::new(1);

pub(crate) struct SessionPersistRequest {
    pub(crate) activity: Vec<super::activity::ActivityEvent>,
    pub(crate) forgotten: Vec<(String, u64)>,
    pub(super) generation: u64,
    pub(super) active_tab_index: usize,
    pub(super) active_surface: SessionActiveSurface,
    pub(super) tabs: Vec<CapturedSessionTab>,
    pub(crate) closed_tabs: Vec<CapturedClosedTab>,
    pub(super) removed_documents: Vec<String>,
}

#[derive(Clone, Default)]
pub(crate) struct SessionCaptureAck {
    pub(crate) revisions: Vec<(String, crate::app::domain::buffer::SnapshotRevision)>,
    pub(crate) closed_tokens: Vec<String>,
    pub(crate) activity_sequences: Vec<u64>,
    pub(crate) forgotten: Vec<(String, u64)>,
}

#[derive(Clone)]
pub(crate) struct CapturedClosedTab {
    pub(crate) token: String,
    pub(super) closed_at: i64,
    pub(super) tab: CapturedSessionTab,
    pub(super) discarded_documents: Vec<String>,
}

#[derive(Clone)]
pub(super) struct CapturedSessionTab {
    pub(super) loading_preview_only: bool,
    pub(super) session_tab: SessionTab,
    pub(super) buffer_snapshots: Vec<CapturedSessionBuffer>,
    pub(super) preserve_existing: bool,
}

#[derive(Clone)]
pub(super) struct CapturedSessionBuffer {
    pub(super) temp_id: String,
    pub(super) snapshot: DocumentSnapshot,
}

impl SessionPersistRequest {
    /// Live tabs followed by the closed-tab archives captured with them.
    pub(super) fn all_tabs(&self) -> impl Iterator<Item = &CapturedSessionTab> {
        let closed = self.closed_tabs.iter().map(|closed| &closed.tab);
        self.tabs.iter().chain(closed)
    }
    pub(super) fn all_tabs_mut(&mut self) -> impl Iterator<Item = &mut CapturedSessionTab> {
        let closed = self.closed_tabs.iter_mut().map(|closed| &mut closed.tab);
        self.tabs.iter_mut().chain(closed)
    }
    /// Copies the piece trees this request shares with shown documents. Until
    /// then the next keystroke in such a document, or move of its caret, copies
    /// the tree first, on the UI thread. For the thread that saves, before
    /// anything else.
    pub(crate) fn leave_documents(&mut self) {
        for tab in self.all_tabs_mut() {
            for buffer in &mut tab.session_tab.buffers {
                let shared = buffer.history_capture.as_mut();
                let Some(history) = shared.filter(|history| history.shares_shown_document()) else {
                    continue;
                };
                history.leave_document();
                let mut texts = tab.buffer_snapshots.iter_mut();
                if let Some(text) = texts.find(|text| text.temp_id == buffer.temp_id) {
                    text.snapshot = history.snapshot();
                }
            }
        }
    }
    pub(crate) fn copy_to_store(
        &mut self,
        copy: &mut crate::app::services::chunk_store::Rebind,
    ) -> std::io::Result<()> {
        for tab in self.all_tabs_mut() {
            for buffer in &mut tab.session_tab.buffers {
                if let Some(history) = &buffer.history_capture {
                    let history = history.copy_to_store(copy)?;
                    let snapshot = history.snapshot();
                    if let Some(captured) = tab
                        .buffer_snapshots
                        .iter_mut()
                        .find(|b| b.temp_id == buffer.temp_id)
                    {
                        captured.snapshot = snapshot;
                    } else {
                        tab.buffer_snapshots.push(CapturedSessionBuffer {
                            temp_id: buffer.temp_id.clone(),
                            snapshot,
                        });
                    }
                    buffer.history_capture = Some(history);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn acknowledgement(&self) -> SessionCaptureAck {
        SessionCaptureAck {
            revisions: self
                .all_tabs()
                .flat_map(|tab| &tab.buffer_snapshots)
                .map(|buffer| (buffer.temp_id.clone(), buffer.snapshot.revision_key()))
                .collect(),
            closed_tokens: self.closed_tabs.iter().map(|c| c.token.clone()).collect(),
            activity_sequences: self.activity.iter().map(|e| e.sequence).collect(),
            forgotten: self.forgotten.clone(),
        }
    }
    pub(crate) fn close_view(
        &mut self,
        tabs: &[WorkspaceTab],
        index: usize,
        view: crate::app::domain::ViewId,
    ) -> bool {
        let Some(original) = tabs.get(index) else {
            return false;
        };
        let removed = original
            .buffer_for_view(view)
            .filter(|_| original.is_last_view_for_buffer(view) == Some(true))
            .cloned();
        let mut remaining = original.clone();
        if !remaining.close_view(view) {
            return false;
        }
        let cold = self.tabs[index]
            .preserve_existing
            .then(|| self.tabs[index].session_tab.clone().into_parts());
        self.tabs[index] = if let Some(mut cold) = cold.clone() {
            cold.retain_workspace_layout(&remaining);
            CapturedSessionTab::capture_cold(cold)
        } else {
            CapturedSessionTab::capture(&remaining)
        };
        if let Some(buffer) = removed {
            let closed = WorkspaceTab::new(buffer);
            let cold = cold.map(|mut cold| {
                cold.retain_workspace_layout(&closed);
                cold
            });
            self.add_closes(vec![CapturedClosedTab::capture(&closed, cold.as_ref())]);
        }
        true
    }

    /// Adds the tabs this request closes, in the order they close.
    pub(crate) fn add_closes(&mut self, mut closing: Vec<CapturedClosedTab>) {
        for closed in &mut closing {
            self.removed_documents
                .append(&mut closed.discarded_documents);
        }
        let discarded: HashSet<_> = self.removed_documents.iter().cloned().collect();
        for closed in closing {
            self.add_close(closed, &discarded);
        }
    }

    fn add_close(&mut self, mut closed: CapturedClosedTab, discarded: &HashSet<String>) {
        use super::activity::{ActivityEvent, ActivityKind};
        closed
            .tab
            .session_tab
            .buffers
            .retain(|b| !discarded.contains(&b.temp_id));
        closed
            .tab
            .buffer_snapshots
            .retain(|b| !discarded.contains(&b.temp_id));
        if closed.tab.session_tab.buffers.is_empty() {
            return;
        }
        let buffer_ids: HashSet<_> = closed
            .tab
            .session_tab
            .buffers
            .iter()
            .map(|b| b.id)
            .collect();
        closed
            .tab
            .session_tab
            .views
            .retain(|v| buffer_ids.contains(&v.buffer_id));
        let views: HashSet<_> = closed.tab.session_tab.views.iter().map(|v| v.id).collect();
        let mut pane = crate::app::domain::PaneNode::from(closed.tab.session_tab.root_pane.clone());
        pane.retain_views(&views);
        closed.tab.session_tab.root_pane = SessionPaneNode::from(&pane);
        if !views.contains(&closed.tab.session_tab.active_view_id) {
            closed.tab.session_tab.active_view_id = pane.first_view_id();
        }
        for buffer in &closed.tab.session_tab.buffers {
            self.activity.push(ActivityEvent {
                sequence: crate::app::domain::buffer::next_text_history_global_seq(),
                timestamp: closed.closed_at as u64,
                kind: ActivityKind::Closed,
                document: buffer.temp_id.clone(),
                name: buffer.name.clone(),
                path: buffer
                    .path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
            });
        }
        self.closed_tabs.push(closed);
    }

    pub(crate) fn capture(
        tabs: &[WorkspaceTab],
        active_tab_index: usize,
        _font_size: f32,
        _word_wrap: bool,
    ) -> Self {
        Self {
            activity: Vec::new(),
            forgotten: Vec::new(),
            generation: NEXT_CAPTURE.fetch_add(1, Ordering::Relaxed),
            active_tab_index,
            active_surface: SessionActiveSurface::Workspace,
            tabs: tabs.iter().map(CapturedSessionTab::capture).collect(),
            closed_tabs: Vec::new(),
            removed_documents: Vec::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn capture_with_cold_tabs(
        tabs: &[WorkspaceTab],
        cold_tabs: &HashMap<usize, ColdSessionTab>,
        active_tab_index: usize,
        active_surface: SessionActiveSurface,
        _font_size: f32,
        _word_wrap: bool,
    ) -> Self {
        Self::capture_without(tabs, cold_tabs, active_tab_index, active_surface, &[])
    }

    /// Captures the tabs but for those at `leaving`. The active index counts
    /// without them.
    pub(crate) fn capture_without(
        tabs: &[WorkspaceTab],
        cold_tabs: &HashMap<usize, ColdSessionTab>,
        active_tab_index: usize,
        active_surface: SessionActiveSurface,
        leaving: &[usize],
    ) -> Self {
        let mut leaving = leaving.to_vec();
        leaving.sort_unstable();
        // By runs of tabs that stay: each has a known length, so what is
        // captured is written in place and not moved again.
        let mut captured = Vec::with_capacity(tabs.len() - leaving.len());
        let mut start = 0;
        for end in leaving.into_iter().chain([tabs.len()]) {
            captured.extend((start..end).map(|index| {
                cold_tabs.get(&index).cloned().map_or_else(
                    || CapturedSessionTab::capture(&tabs[index]),
                    CapturedSessionTab::capture_cold,
                )
            }));
            start = end + 1;
        }
        Self {
            activity: Vec::new(),
            forgotten: Vec::new(),
            generation: NEXT_CAPTURE.fetch_add(1, Ordering::Relaxed),
            active_tab_index,
            active_surface,
            closed_tabs: Vec::new(),
            removed_documents: Vec::new(),
            tabs: captured,
        }
    }
}

impl CapturedClosedTab {
    pub(crate) fn ram_tail_bytes(&self) -> usize {
        self.tab
            .buffer_snapshots
            .iter()
            .map(|buffer| buffer.snapshot.piece_tree().ram_tail_bytes())
            .sum()
    }
    pub(crate) fn capture(tab: &WorkspaceTab, cold: Option<&ColdSessionTab>) -> Self {
        let mut captured = cold.cloned().map_or_else(
            || CapturedSessionTab::capture(tab),
            CapturedSessionTab::capture_cold,
        );
        if cold.is_none() {
            // A closed disk-backed tab must reopen with its original text/history,
            // even if the file subsequently changes or disappears.
            captured.buffer_snapshots = tab
                .buffers()
                .filter(|buffer| !buffer.is_loading_preview)
                .map(|buffer| CapturedSessionBuffer {
                    temp_id: buffer.temp_id.clone(),
                    snapshot: buffer.document().shared_snapshot(),
                })
                .collect();
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        Self {
            token: format!(
                "{}-{}-{}",
                std::process::id(),
                now.as_nanos(),
                NEXT_CAPTURE.fetch_add(1, Ordering::Relaxed)
            ),
            closed_at: now.as_secs().min(i64::MAX as u64) as i64,
            tab: captured,
            discarded_documents: if cold.is_none() {
                tab.buffers()
                    .filter(|b| {
                        b.is_loading_preview
                            || (b.path.is_none()
                                && b.document().history_entries().is_empty()
                                && b.document().piece_tree().len_chars() == 0)
                    })
                    .map(|b| b.temp_id.clone())
                    .collect()
            } else {
                cold.into_iter()
                    .flat_map(|tab| &tab.buffers)
                    .filter(|buffer| {
                        buffer.path.is_none()
                            && !buffer.is_dirty
                            && buffer.text_is_empty
                            && !buffer.has_recorded_edits
                    })
                    .map(|buffer| buffer.temp_id.clone())
                    .collect()
            },
        }
    }
}

pub(crate) fn cold_tab_from_workspace_tab(tab: &WorkspaceTab) -> ColdSessionTab {
    CapturedSessionTab::capture(tab).session_tab.into_parts()
}

impl CapturedSessionTab {
    fn capture_cold(session_tab: ColdSessionTab) -> Self {
        let imported = session_tab
            .buffers
            .iter()
            .all(|buffer| buffer.history_document.is_some());
        let buffer_snapshots = session_tab
            .buffers
            .iter()
            .filter_map(|buffer| {
                buffer
                    .history_document
                    .as_ref()
                    .map(|document| CapturedSessionBuffer {
                        temp_id: buffer.temp_id.clone(),
                        snapshot: document.snapshot(),
                    })
            })
            .collect();
        Self {
            loading_preview_only: false,
            session_tab: SessionTab::from(session_tab),
            buffer_snapshots,
            preserve_existing: !imported,
        }
    }

    /// Supplies a preserved tab's histories from `cached` once every buffer is cached,
    /// so the tab no longer needs hydrating from the database.
    pub(super) fn restore_cached_histories(&mut self, cached: &HashMap<String, HistorySnapshot>) {
        let all_cached = self
            .session_tab
            .buffers
            .iter()
            .all(|b| cached.contains_key(&b.temp_id));
        if !self.preserve_existing || !all_cached {
            return;
        }
        for buffer in &mut self.session_tab.buffers {
            let history = cached[&buffer.temp_id].clone();
            self.buffer_snapshots.push(CapturedSessionBuffer {
                temp_id: buffer.temp_id.clone(),
                snapshot: history.snapshot(),
            });
            buffer.history_capture = Some(history);
        }
        self.preserve_existing = false;
    }

    fn capture(tab: &WorkspaceTab) -> Self {
        let mut buffers = Vec::new();
        let mut buffer_snapshots = Vec::new();
        for buffer in tab.buffers().filter(|buffer| !buffer.is_loading_preview) {
            buffers.push(SessionBuffer::capture(buffer));
            if !buffer.is_loading_preview
                && (buffer.path.is_none()
                    || buffer.is_dirty
                    || buffer.disk_state.is_none()
                    || !buffer.document().history_entries().is_empty())
            {
                buffer_snapshots.push(CapturedSessionBuffer {
                    temp_id: buffer.temp_id.clone(),
                    snapshot: buffer.document().shared_snapshot(),
                });
            }
        }

        let views: Vec<_> = tab
            .layout
            .views()
            .iter()
            .filter(|view| buffers.iter().any(|buffer| buffer.id == view.buffer_id))
            .map(SessionView::from)
            .collect();
        let view_ids = views.iter().map(|view| view.id).collect();
        let mut pane = tab.layout.root_pane().clone();
        pane.retain_views(&view_ids);
        let active_view_id = views
            .iter()
            .find(|view| view.id == tab.layout.active_view_id())
            .or(views.first())
            .map_or(tab.layout.active_view_id(), |view| view.id);
        Self {
            loading_preview_only: tab.buffers().all(|buffer| buffer.is_loading_preview),
            session_tab: SessionTab {
                layout_id: tab.layout_id,
                buffers,
                active_view_id,
                views,
                root_pane: SessionPaneNode::from(&pane),
            },
            buffer_snapshots,
            preserve_existing: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CapturedClosedTab, CapturedSessionTab, SessionPersistRequest};
    use crate::app::domain::{BufferState, CharCursor, CursorRange, WorkspaceTab};

    #[test]
    fn clean_disk_buffer_retains_initial_edit_and_current_content_cache() {
        let mut buffer = BufferState::new(
            "large.txt".to_owned(),
            "partial".to_owned(),
            Some(std::path::PathBuf::from("large.txt")),
        );
        buffer.sync_to_disk_state(Some(crate::app::domain::DiskFileState {
            modified_millis: Some(1),
            len: 7,
        }));

        let captured = CapturedSessionTab::capture(&WorkspaceTab::new(buffer));

        assert_eq!(captured.buffer_snapshots.len(), 1);
        assert_eq!(captured.session_tab.buffers.len(), 1);

        let mut dirty = BufferState::new(
            "dirty.txt".to_owned(),
            "changed".to_owned(),
            Some(std::path::PathBuf::from("dirty.txt")),
        );
        dirty.mark_dirty_after_local_edit();
        let captured_dirty = CapturedSessionTab::capture(&WorkspaceTab::new(dirty));
        assert_eq!(captured_dirty.buffer_snapshots.len(), 1);
    }

    /// A tab of one untitled document, with its caret anchored if `shown`.
    fn tab(shown: bool) -> WorkspaceTab {
        let mut tab = WorkspaceTab::new(BufferState::new("a".into(), "text\n".into(), None));
        if shown {
            let view = tab.layout.active_view_id;
            let (buffer, view) = tab.buffer_and_view_mut(view).unwrap();
            view.set_cursor_range_anchored(buffer, CursorRange::one(CharCursor::new(2)));
        }
        tab
    }

    /// A capture on the UI thread copies no text or tree, and the save leaves
    /// the document's tree to the document before it does anything else.
    #[test]
    fn a_save_shares_the_tree_of_a_shown_document_only_until_it_starts() {
        let tabs = [tab(true), tab(true)];
        let mut request = SessionPersistRequest::capture(&tabs[..1], 0, 16.0, false);
        request
            .closed_tabs
            .push(CapturedClosedTab::capture(&tabs[1], None));
        let before = request.acknowledgement().revisions;
        for tab in &tabs {
            assert!(tab.active_buffer().document().shares_piece_tree());
        }
        request.leave_documents();
        for (tab, captured) in tabs.iter().zip(request.all_tabs()) {
            let buffer = tab.active_buffer();
            assert!(buffer.document().piece_tree().has_live_anchors());
            assert!(!buffer.document().shares_piece_tree());
            let text = &captured.buffer_snapshots[0].snapshot;
            assert_eq!(text.revision_key(), buffer.storage_revision());
            assert_eq!(text.extract_text(), buffer.text());
            let history = captured.session_tab.buffers[0].history_capture.as_ref();
            let same = std::ptr::eq(history.unwrap().piece_tree(), text.piece_tree());
            assert!(same, "the history and the text stand on one copy");
        }
        assert_eq!(request.acknowledgement().revisions, before);
    }

    /// Its tree is not copied, so an edit during the save copies it.
    #[test]
    fn a_document_never_shown_stays_shared_while_it_is_saved() {
        let tabs = [tab(false)];
        let mut request = SessionPersistRequest::capture(&tabs, 0, 16.0, false);
        request.leave_documents();
        assert!(tabs[0].active_buffer().document().shares_piece_tree());
        drop(request);
        assert!(!tabs[0].active_buffer().document().shares_piece_tree());
    }
}
