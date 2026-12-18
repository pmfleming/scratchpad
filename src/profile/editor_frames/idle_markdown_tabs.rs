//! Many tabs with Markdown on, one of them active: the per-frame upkeep of
//! the fence indexes of documents nobody is editing must not grow with
//! their number.
use super::super::render::PROFILE_SCREEN_SIZE;
use super::super::support::install_navigation_workspace;
use super::EditorFrameHarness;
use crate::ScratchpadApp;
use crate::app::domain::markdown::FenceIndexStatus;

/// Open tabs, every one with Markdown on and its fence index built.
pub(crate) const IDLE_MARKDOWN_TABS: usize = 1_000;
/// Text per tab.
pub(crate) const BYTES_PER_TAB: usize = 16 * 1024;

pub(super) fn install(app: &mut ScratchpadApp) {
    install_navigation_workspace(app, IDLE_MARKDOWN_TABS, 1, BYTES_PER_TAB);
    let ids: Vec<_> = app
        .tab_manager
        .tabs
        .as_slice()
        .iter()
        .map(|tab| tab.active_buffer().id)
        .collect();
    for id in ids {
        // A full lane leaves an index pending; the frames resume it.
        app.set_buffer_markdown(id, true);
    }
}

/// Untimed frames until every tab's fence index is complete.
pub(super) fn wait_until_indexed(harness: &mut EditorFrameHarness) {
    let started = std::time::Instant::now();
    while !all_indexed(harness.app()) {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(120),
            "every fence index completes"
        );
        let input = harness.frames.timed_input(PROFILE_SCREEN_SIZE);
        harness.frames.run_untimed_frame(input);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn all_indexed(app: &ScratchpadApp) -> bool {
    app.tab_manager.tabs.as_slice().iter().all(|tab| {
        app.markdown_fence_index(tab.active_buffer().id)
            .is_some_and(|index| index.status() == FenceIndexStatus::Complete)
    })
}
