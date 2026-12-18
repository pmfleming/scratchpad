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
    let recover = buffer.freshness == BufferFreshness::MissingOnDisk
        && buffer.is_dirty
        && buffer.path.is_some();
    if recover {
        buffer.recover_as_untitled("recovered");
    }
    observed || recover
}
