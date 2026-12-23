//! Many tabs that share names, and a tab renamed between frames: the tab strip
//! has to know which names are taken more than once.
use super::super::render::{PROFILE_SCREEN_SIZE, RenderPreparationSample};
use super::EditorFrameHarness;
use crate::ScratchpadApp;

/// Tabs that share a name.
const TABS_PER_NAME: usize = 10;

/// The tabs of the many-tabs fixture, [`TABS_PER_NAME`] of each name.
pub(super) fn install_repeated_names(app: &mut ScratchpadApp, tabs: usize, bytes: usize) {
    super::super::support::install_navigation_workspace(app, tabs, 1, bytes);
    for (index, tab) in app.tab_manager.tabs.as_mut_slice().iter_mut().enumerate() {
        tab.active_buffer_mut()
            .set_name(format!("tab_{}_root.rs", index / TABS_PER_NAME));
    }
}

/// A frame after the active tab was renamed, untimed, to one of two names.
pub(super) fn renamed_frame(
    harness: &mut EditorFrameHarness,
    step: usize,
) -> RenderPreparationSample {
    if let Some(tab) = harness.app_mut().tab_manager.active_tab_mut() {
        tab.active_buffer_mut()
            .set_name(format!("tab_{}_root.rs", step % 2));
    }
    harness
        .frames
        .run_event_to_tessellation_frame(|frames| frames.timed_input(PROFILE_SCREEN_SIZE))
}
