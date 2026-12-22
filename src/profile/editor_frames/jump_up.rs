//! Ctrl+Home from far down a document. A jump down lays out the lines around
//! its target; a jump up keeps the old viewport's last line in the slice
//! (`viewport_text_slice`), so its cost grows with the distance jumped.
use super::super::render::{PROFILE_SCREEN_SIZE, RenderPreparationSample, UiRenderFrameHarness};
use super::table_input::set_caret;
use crate::ScratchpadApp;
use eframe::egui;

/// Frames per jump, both timed: the one Ctrl+Home arrives in and the next,
/// one of which lays the jump out.
pub(super) const JUMP_CYCLE: usize = 2;
/// Lines jumped over, or the whole document when it is shorter. A 64 MiB
/// file has about 590,000 lines, more than one slice can lay out in memory.
const JUMP_LINES: usize = 20_000;

/// Frame `step` of the interaction. Before each jump, untimed, the caret
/// goes back down and the view settles there.
pub(super) fn frame(frames: &mut UiRenderFrameHarness, step: usize) -> RenderPreparationSample {
    let jumps = step.is_multiple_of(JUMP_CYCLE);
    if jumps {
        let line = jump_line(frames.app());
        set_caret(frames.app_mut(), line, 0);
        for _ in 0..super::SETTLE_FRAMES {
            frames.run_untimed_frame(frames.timed_input(PROFILE_SCREEN_SIZE));
        }
    }
    frames.run_event_to_tessellation_frame(|frames| {
        let mut input = frames.timed_input(PROFILE_SCREEN_SIZE);
        if jumps {
            input.events.push(ctrl_key(egui::Key::Home));
        }
        input
    })
}

/// The line a jump starts from.
fn jump_line(app: &ScratchpadApp) -> usize {
    app.tab_manager
        .active_tab()
        .map_or(0, |tab| tab.active_buffer().line_count())
        .saturating_sub(1)
        .min(JUMP_LINES)
}

pub(super) fn ctrl_key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        },
    }
}
