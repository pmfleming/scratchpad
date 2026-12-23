//! Missing dirty startup documents recover as untitled; disk conflicts keep their path.
use super::super::ScratchpadApp;
use crate::app::domain::{BufferFreshness, BufferState, WorkspaceTab};
use crate::app::services::session_store::activity::{ActivityEvent, ActivityKind};

pub(crate) fn refresh_startup_restore_conflicts(app: &mut ScratchpadApp) {
    let activity = &mut app.state.persistence.pending_activity;
    let mut changed = false;
    for buffer in app
        .tab_manager
        .tabs
        .as_mut_slice()
        .iter_mut()
        .flat_map(WorkspaceTab::buffers_mut)
    {
        changed |= refresh_buffer(buffer, activity);
    }
    if changed {
        app.tab_manager.rebuild_buffer_tab_index();
        app.tab_manager.mark_session_dirty();
    }
}

/// As above for one tab, just restored or loaded: what is known of the files
/// of others does not change by it.
pub(crate) fn refresh_restored_tab(app: &mut ScratchpadApp, index: usize) {
    let affected = |tab: &WorkspaceTab| tab.buffers().any(needs_refresh);
    if !app.tab_manager.tabs.get(index).is_some_and(affected) {
        return;
    }
    let activity = &mut app.state.persistence.pending_activity;
    app.tab_manager.change_tab_files(index, |tab| {
        for buffer in tab.buffers_mut() {
            refresh_buffer(buffer, activity);
        }
    });
    app.tab_manager.mark_session_dirty();
}

fn needs_refresh(buffer: &BufferState) -> bool {
    buffer.pending_disk_observation || is_missing_with_changes(buffer)
}

fn is_missing_with_changes(buffer: &BufferState) -> bool {
    buffer.freshness == BufferFreshness::MissingOnDisk && buffer.is_dirty && buffer.path.is_some()
}

/// Records a pending disk observation as activity and recovers a dirty buffer
/// whose file is gone as untitled; returns whether either happened.
fn refresh_buffer(buffer: &mut BufferState, activity: &mut Vec<ActivityEvent>) -> bool {
    let observed = std::mem::take(&mut buffer.pending_disk_observation);
    if observed {
        let kind = if buffer.observed_disk_missing {
            ActivityKind::Missing
        } else {
            ActivityKind::DiskConflict
        };
        activity.push(ActivityEvent::new(kind, buffer));
    }
    let recover = is_missing_with_changes(buffer);
    if recover {
        buffer.recover_as_untitled("recovered");
    }
    observed || recover
}
