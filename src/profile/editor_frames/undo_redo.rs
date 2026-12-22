//! Ctrl+Z and Ctrl+Y on one typed character: every frame replays it, one way
//! and then the other, so every other frame ends at the text on disk.
use super::super::render::{PROFILE_SCREEN_SIZE, UiRenderFrameHarness};
use super::jump_up::ctrl_key;
use eframe::egui;

/// Types the character the frames then replay, untimed.
pub(super) fn prepare(frames: &mut UiRenderFrameHarness) {
    let mut input = frames.timed_input(PROFILE_SCREEN_SIZE);
    input.events.push(egui::Event::Text("x".to_owned()));
    frames.run_untimed_frame(input);
}

pub(super) fn input(frames: &UiRenderFrameHarness, step: usize) -> egui::RawInput {
    let key = if step.is_multiple_of(2) {
        egui::Key::Z
    } else {
        egui::Key::Y
    };
    let mut input = frames.timed_input(PROFILE_SCREEN_SIZE);
    input.events.push(ctrl_key(key));
    input
}
