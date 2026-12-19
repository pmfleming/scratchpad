use crate::app::app_state::{ScratchpadApp, frame, settings_controller};
use crate::app::services::settings_store::TabListPosition;
use crate::app::theme::{
    BUTTON_SIZE, CAPTION_BUTTON_SIZE, CAPTION_BUTTON_SPACING, CAPTION_TRAILING_PADDING,
    HEADER_HEIGHT, HEADER_LEFT_PADDING, HEADER_RIGHT_PADDING, HEADER_VERTICAL_PADDING, border,
    header_bg,
};
use eframe::egui::{self, Stroke};
use std::time::Instant;

const VERTICAL_TAB_LIST_PADDING: f32 = 8.0;
pub(crate) const AUTO_HIDE_PEEK_SIZE: f32 = 6.0;
const AUTO_HIDE_REVEAL_MARGIN: f32 = 12.0;
const AUTO_HIDE_EDITOR_CORRIDOR_WIDTH: f32 = 84.0;
const AUTO_HIDE_EDITOR_CONTROL_BAND_HEIGHT: f32 = 56.0;

fn auto_hide_visible(
    app: &mut ScratchpadApp,
    ctx: &egui::Context,
    has_context: bool,
    now: Instant,
) -> bool {
    if !app.state.app_settings.auto_hide_tab_list() {
        return true;
    }

    if has_context {
        settings_controller::keep_tab_list_open(app);
        return true;
    }

    if let Some(deadline) = app.state.chrome.vertical_tabs_hide_deadline() {
        if deadline > now {
            ctx.request_repaint_after(deadline.saturating_duration_since(now));
            return true;
        }

        settings_controller::close_tab_list(app);
        return false;
    }

    if app.state.chrome.vertical_tabs_open() {
        settings_controller::delay_tab_list_hide(app, now);
        ctx.request_repaint_after(app.state.app_settings.tab_list_auto_hide_delay());
        return true;
    }

    false
}

pub(crate) struct HeaderLayout {
    pub(crate) spacing: f32,
    pub(crate) caption_controls_width: f32,
    pub(crate) has_overflow: bool,
    pub(crate) visible_strip_width: f32,
    pub(crate) drag_width: f32,
    pub(crate) tab_area_width: f32,
}

impl HeaderLayout {
    pub(crate) fn measure(
        app: &ScratchpadApp,
        remaining_width: f32,
        spacing: f32,
        include_tabs: bool,
    ) -> Self {
        let caption_controls_width = caption_controls_width(app);
        let (new_tab_width, new_tab_gap) = app
            .state
            .app_settings
            .new_tab_button()
            .footprint(BUTTON_SIZE.x, spacing);
        let overflow_button_width = BUTTON_SIZE.x;
        let spacer_before_captions = if caption_controls_width > 0.0 {
            8.0
        } else {
            0.0
        };
        if !include_tabs {
            let tab_area_width =
                (remaining_width - caption_controls_width - spacer_before_captions).max(0.0);
            return Self {
                spacing,
                caption_controls_width,
                has_overflow: false,
                visible_strip_width: 0.0,
                drag_width: tab_area_width,
                tab_area_width,
            };
        }

        let viewport_width_with_overflow = (remaining_width
            - caption_controls_width
            - spacer_before_captions
            - new_tab_width
            - new_tab_gap
            - overflow_button_width
            - spacing)
            .max(0.0);
        let total_tab_width = frame::estimated_tab_strip_width(app, spacing);
        let has_overflow = total_tab_width > viewport_width_with_overflow;
        let viewport_width = (remaining_width
            - caption_controls_width
            - spacer_before_captions
            - new_tab_width
            - new_tab_gap
            - if has_overflow {
                overflow_button_width + spacing
            } else {
                0.0
            })
        .max(0.0);
        let visible_strip_width = total_tab_width.min(viewport_width);
        let drag_width = (viewport_width - visible_strip_width).max(0.0);
        let tab_area_width =
            (remaining_width - caption_controls_width - spacer_before_captions).max(0.0);

        Self {
            spacing,
            caption_controls_width,
            has_overflow,
            visible_strip_width,
            drag_width,
            tab_area_width,
        }
    }
}

fn caption_controls_width(app: &ScratchpadApp) -> f32 {
    caption_controls_width_for_profile(app.state.app_settings.platform_profile())
}

fn caption_controls_width_for_profile(profile: crate::app::platform::PlatformProfile) -> f32 {
    if !crate::app::platform::capabilities(profile).show_window_caption_buttons {
        return 0.0;
    }

    CAPTION_BUTTON_SIZE.x * 3.0 + CAPTION_BUTTON_SPACING * 2.0 + CAPTION_TRAILING_PADDING
}

fn pointer_near_bar(ui: &egui::Ui, expanded_size: f32, position: TabListPosition) -> bool {
    ui.input(|input| {
        input.pointer.hover_pos().is_some_and(|pos| match position {
            TabListPosition::Top => {
                pos.y <= ui.max_rect().top() + expanded_size + AUTO_HIDE_REVEAL_MARGIN
            }
            TabListPosition::Bottom => {
                pos.y >= ui.max_rect().bottom() - expanded_size - AUTO_HIDE_REVEAL_MARGIN
            }
            TabListPosition::Left => {
                pos.x <= ui.max_rect().left() + expanded_size + AUTO_HIDE_REVEAL_MARGIN
            }
            TabListPosition::Right => {
                pos.x >= ui.max_rect().right() - expanded_size - AUTO_HIDE_REVEAL_MARGIN
            }
        })
    })
}

fn pointer_in_vertical_protected_corridor(
    ui: &egui::Ui,
    expanded_size: f32,
    position: TabListPosition,
) -> bool {
    ui.input(|input| {
        input.pointer.hover_pos().is_some_and(|pos| {
            pointer_in_vertical_protected_corridor_at(ui.max_rect(), pos, expanded_size, position)
        })
    })
}

fn pointer_in_vertical_protected_corridor_at(
    viewport: egui::Rect,
    pos: egui::Pos2,
    expanded_size: f32,
    position: TabListPosition,
) -> bool {
    let top_band_bottom = viewport.top() + AUTO_HIDE_EDITOR_CONTROL_BAND_HEIGHT;
    if pos.y > top_band_bottom {
        return false;
    }

    match position {
        TabListPosition::Left => {
            pos.x
                <= viewport.left()
                    + expanded_size
                    + AUTO_HIDE_REVEAL_MARGIN
                    + AUTO_HIDE_EDITOR_CORRIDOR_WIDTH
        }
        TabListPosition::Right => {
            pos.x
                >= viewport.right()
                    - expanded_size
                    - AUTO_HIDE_REVEAL_MARGIN
                    - AUTO_HIDE_EDITOR_CORRIDOR_WIDTH
        }
        TabListPosition::Top | TabListPosition::Bottom => false,
    }
}

pub(crate) fn horizontal_bar_visible(
    ui: &egui::Ui,
    app: &mut ScratchpadApp,
    position: TabListPosition,
    now: Instant,
) -> bool {
    auto_hide_visible(
        app,
        ui.ctx(),
        pointer_near_bar(
            ui,
            crate::app::chrome::tab_row_height(ui.ctx(), app.state.app_settings.font_size())
                + HEADER_VERTICAL_PADDING * 2.0,
            position,
        ),
        now,
    )
}

pub(crate) fn auto_hide_panel_extent(visible: bool, expanded_size: f32) -> f32 {
    if visible {
        expanded_size
    } else {
        AUTO_HIDE_PEEK_SIZE
    }
}

pub(crate) fn horizontal_tab_list_frame(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::NONE
        .fill(header_bg(ui))
        .stroke(Stroke::new(1.0, border(ui)))
        .inner_margin(egui::Margin {
            left: HEADER_LEFT_PADDING as i8,
            right: HEADER_RIGHT_PADDING as i8,
            top: HEADER_VERTICAL_PADDING as i8,
            bottom: HEADER_VERTICAL_PADDING as i8,
        })
}

pub(crate) fn show_horizontal_tab_panel(
    ui: &mut egui::Ui,
    position: TabListPosition,
    panel_id: &'static str,
    row_height: f32,
    bar_visible: bool,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let panel = match position {
        TabListPosition::Top => egui::Panel::top(panel_id),
        TabListPosition::Bottom => egui::Panel::bottom(panel_id),
        TabListPosition::Left | TabListPosition::Right => {
            unreachable!("horizontal tab panel only supports top/bottom")
        }
    };

    panel
        .exact_size(auto_hide_panel_extent(
            bar_visible,
            row_height + HEADER_VERTICAL_PADDING * 2.0,
        ))
        .frame(horizontal_tab_list_frame(ui))
        .show(ui, |ui| {
            if !bar_visible {
                return;
            }
            add_contents(ui);
        });
}

pub(crate) fn show_horizontal_edge_tab_list(
    ui: &mut egui::Ui,
    position: TabListPosition,
    panel_id: &'static str,
    row_height: f32,
    selected: bool,
    bar_visible: bool,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    if !selected {
        return;
    }

    show_horizontal_tab_panel(
        ui,
        position,
        panel_id,
        row_height,
        bar_visible,
        add_contents,
    );
}

pub(crate) fn vertical_tab_list_frame(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::NONE
        .fill(header_bg(ui))
        .stroke(Stroke::new(1.0, border(ui)))
        .inner_margin(egui::Margin::same(VERTICAL_TAB_LIST_PADDING as i8))
}

pub(crate) fn hidden_vertical_tab_list_frame() -> egui::Frame {
    egui::Frame::NONE
}

pub(crate) fn vertical_panel_visible(
    ui: &egui::Ui,
    app: &mut ScratchpadApp,
    side: TabListPosition,
    now: Instant,
) -> bool {
    let reveal_width = if app.state.chrome.vertical_tabs_open() {
        crate::app::app_state::settings_state::vertical_tab_list_width(app)
    } else {
        HEADER_HEIGHT
    };
    let has_context = pointer_near_bar(ui, reveal_width, side)
        || pointer_in_vertical_protected_corridor(ui, reveal_width, side);
    auto_hide_visible(app, ui.ctx(), has_context, now)
}

pub(crate) fn vertical_tab_panel(side: TabListPosition, visible: bool) -> egui::Panel {
    match (side, visible) {
        (TabListPosition::Left, true) => egui::Panel::left("vertical_tab_list_left"),
        (TabListPosition::Left, false) => egui::Panel::left("vertical_tab_list_left_peek"),
        (TabListPosition::Right, true) => egui::Panel::right("vertical_tab_list_right"),
        (TabListPosition::Right, false) => egui::Panel::right("vertical_tab_list_right_peek"),
        (TabListPosition::Top | TabListPosition::Bottom, _) => {
            unreachable!("vertical tab panel only supports left/right")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::caption_controls_width_for_profile;
    use crate::app::platform::PlatformProfile;

    #[test]
    fn windows_header_reserves_caption_control_width() {
        assert!(caption_controls_width_for_profile(PlatformProfile::Windows) > 0.0);
    }

    #[test]
    fn hyprland_header_reserves_no_caption_control_width() {
        assert_eq!(
            caption_controls_width_for_profile(PlatformProfile::Hyprland),
            0.0
        );
    }
}
