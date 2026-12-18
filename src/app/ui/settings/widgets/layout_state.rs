use super::egui;
use std::mem::DropGuard;

thread_local! {
    static SETTINGS_CONTROL_LANE: std::cell::Cell<Option<egui::Rect>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
#[derive(Clone, Debug)]
pub(in crate::app::ui::settings) struct SettingsControlMeasurement {
    pub(crate) label: String,
    pub(crate) rect: egui::Rect,
    pub(crate) width: f32,
    pub(crate) center_x: f32,
    pub(crate) center_y: f32,
    pub(crate) right_x: f32,
}

#[cfg(test)]
thread_local! {
    static SETTINGS_CARD_MEASUREMENTS: std::cell::RefCell<Vec<SettingsControlMeasurement>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static SETTINGS_CONTROL_MEASUREMENTS: std::cell::RefCell<Vec<SettingsControlMeasurement>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(in crate::app::ui::settings) fn reset_settings_layout_measurements() {
    SETTINGS_CARD_MEASUREMENTS.with(|measurements| measurements.borrow_mut().clear());
    SETTINGS_CONTROL_MEASUREMENTS.with(|measurements| measurements.borrow_mut().clear());
}

#[cfg(test)]
pub(in crate::app::ui::settings) fn settings_card_measurements() -> Vec<SettingsControlMeasurement>
{
    SETTINGS_CARD_MEASUREMENTS.with(|measurements| measurements.borrow().clone())
}

#[cfg(test)]
pub(in crate::app::ui::settings) fn settings_control_measurements()
-> Vec<SettingsControlMeasurement> {
    SETTINGS_CONTROL_MEASUREMENTS.with(|measurements| measurements.borrow().clone())
}

/// Which test store a settings box measurement goes to.
#[derive(Clone, Copy)]
pub(super) enum SettingsBox {
    Control,
    Card,
}

/// Records a settings box for layout tests; nothing is recorded outside tests.
pub(super) fn record_settings_box(kind: SettingsBox, label: impl Into<String>, rect: egui::Rect) {
    #[cfg(test)]
    {
        let measurements = match kind {
            SettingsBox::Control => &SETTINGS_CONTROL_MEASUREMENTS,
            SettingsBox::Card => &SETTINGS_CARD_MEASUREMENTS,
        };
        measurements.with(|measurements| {
            measurements.borrow_mut().push(SettingsControlMeasurement {
                label: label.into(),
                rect,
                width: rect.width(),
                center_x: rect.center().x,
                center_y: rect.center().y,
                right_x: rect.right(),
            });
        });
    }

    #[cfg(not(test))]
    let _ = (kind, label, rect);
}

pub(super) fn active_settings_control_lane() -> Option<egui::Rect> {
    SETTINGS_CONTROL_LANE.get()
}

pub(super) fn with_settings_control_lane<R>(
    rect: egui::Rect,
    add_contents: impl FnOnce() -> R,
) -> R {
    let previous = SETTINGS_CONTROL_LANE.replace(Some(rect));
    let _restore = DropGuard::new(previous, |previous| SETTINGS_CONTROL_LANE.set(previous));
    add_contents()
}
