use crate::app::ui::line_icon::MenuIcon;
use crate::app::ui::widget_ids;
use eframe::egui::{self, Color32, Vec2};
use std::hash::Hash;

pub(crate) mod window;

pub(crate) const HEADER_BG: Color32 = Color32::from_rgb(24, 27, 33);
pub(crate) const TAB_ACTIVE_BG: Color32 = Color32::from_rgb(48, 54, 64);
pub(crate) const TAB_HOVER_BG: Color32 = Color32::from_rgb(43, 49, 58);
pub(crate) const TAB_SELECTED_BG: Color32 = Color32::from_rgb(34, 43, 59);
pub(crate) const TAB_SELECTED_ACCENT: Color32 = Color32::from_rgb(104, 154, 232);
pub(crate) const ACTION_BG: Color32 = Color32::from_rgb(38, 43, 50);
pub(crate) const ACTION_HOVER_BG: Color32 = Color32::from_rgb(52, 58, 68);
pub(crate) const CLOSE_HOVER_BG: Color32 = Color32::from_rgb(164, 58, 58);
pub(crate) const BORDER: Color32 = Color32::from_rgb(59, 66, 76);
pub(crate) const TEXT_PRIMARY: Color32 = Color32::WHITE;
// Opaque secondary colors keep the hierarchy predictable on every surface.
// Full RGB with a reduced premultiplied alpha would brighten dark backgrounds.
pub(crate) const TEXT_MUTED: Color32 = Color32::from_rgb(160, 173, 181);
pub(crate) const DIFF_ADD: Color32 = Color32::from_rgb(140, 200, 150);
pub(crate) const DIFF_DEL: Color32 = Color32::from_rgb(229, 147, 147);
const DIFF_ADD_LIGHT: Color32 = Color32::from_rgb(47, 122, 62);
const DIFF_DEL_LIGHT: Color32 = Color32::from_rgb(176, 65, 62);
const HEADER_BG_LIGHT: Color32 = Color32::from_rgb(240, 243, 248);
const TAB_ACTIVE_BG_LIGHT: Color32 = Color32::from_rgb(255, 255, 255);
const TAB_HOVER_BG_LIGHT: Color32 = Color32::from_rgb(226, 232, 240);
const TAB_SELECTED_BG_LIGHT: Color32 = Color32::from_rgb(219, 231, 248);
const TAB_SELECTED_ACCENT_LIGHT: Color32 = Color32::from_rgb(67, 118, 205);
const ACTION_BG_LIGHT: Color32 = Color32::from_rgb(230, 236, 244);
const ACTION_HOVER_BG_LIGHT: Color32 = Color32::from_rgb(213, 222, 234);
const BORDER_LIGHT: Color32 = Color32::from_rgb(184, 194, 208);
const TEXT_PRIMARY_LIGHT: Color32 = Color32::from_rgb(28, 35, 45);
const TEXT_MUTED_LIGHT: Color32 = Color32::from_rgb(89, 99, 111);

fn theme_color(dark_mode: bool, dark: Color32, light: Color32) -> Color32 {
    if dark_mode { dark } else { light }
}

fn ui_theme_color(ui: &egui::Ui, dark: Color32, light: Color32) -> Color32 {
    theme_color(ui.visuals().dark_mode, dark, light)
}

#[must_use]
pub(crate) fn header_bg(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, HEADER_BG, HEADER_BG_LIGHT)
}

#[must_use]
pub(crate) fn tab_active_bg(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, TAB_ACTIVE_BG, TAB_ACTIVE_BG_LIGHT)
}

#[must_use]
pub(crate) fn tab_hover_bg(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, TAB_HOVER_BG, TAB_HOVER_BG_LIGHT)
}

#[must_use]
pub(crate) fn tab_selected_bg(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, TAB_SELECTED_BG, TAB_SELECTED_BG_LIGHT)
}

#[must_use]
pub(crate) fn tab_selected_accent(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, TAB_SELECTED_ACCENT, TAB_SELECTED_ACCENT_LIGHT)
}

#[must_use]
pub(crate) fn action_bg(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, ACTION_BG, ACTION_BG_LIGHT)
}

#[must_use]
pub(crate) fn action_hover_bg(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, ACTION_HOVER_BG, ACTION_HOVER_BG_LIGHT)
}

#[must_use]
pub(crate) fn border(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, BORDER, BORDER_LIGHT)
}

#[must_use]
pub(crate) fn text_primary(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, TEXT_PRIMARY, TEXT_PRIMARY_LIGHT)
}

#[must_use]
pub(crate) fn text_muted(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, TEXT_MUTED, TEXT_MUTED_LIGHT)
}

/// The muted text colour of `ui`'s style (Settings sets its own), else the
/// theme's.
#[must_use]
pub(crate) fn weak_text(ui: &egui::Ui) -> Color32 {
    ui.visuals()
        .weak_text_color
        .unwrap_or_else(|| text_muted(ui))
}

#[must_use]
pub(crate) fn diff_add(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, DIFF_ADD, DIFF_ADD_LIGHT)
}

#[must_use]
pub(crate) fn diff_del(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, DIFF_DEL, DIFF_DEL_LIGHT)
}

#[must_use]
pub(crate) fn tab_active_bg_for_visuals(visuals: &egui::Visuals) -> Color32 {
    theme_color(visuals.dark_mode, TAB_ACTIVE_BG, TAB_ACTIVE_BG_LIGHT)
}

#[must_use]
pub(crate) fn border_for_visuals(visuals: &egui::Visuals) -> Color32 {
    theme_color(visuals.dark_mode, BORDER, BORDER_LIGHT)
}

#[must_use]
pub(crate) fn tab_selected_bg_for_visuals(visuals: &egui::Visuals) -> Color32 {
    theme_color(visuals.dark_mode, TAB_SELECTED_BG, TAB_SELECTED_BG_LIGHT)
}

#[must_use]
pub(crate) fn text_primary_for_visuals(visuals: &egui::Visuals) -> Color32 {
    theme_color(visuals.dark_mode, TEXT_PRIMARY, TEXT_PRIMARY_LIGHT)
}

pub(crate) const HEADER_CONTROL_HEIGHT: f32 = 30.0;
pub(crate) const HEADER_VERTICAL_PADDING: f32 = 2.0;
pub(crate) const BUTTON_SIZE: Vec2 = Vec2::new(30.0, HEADER_CONTROL_HEIGHT);
pub(crate) const CAPTION_BUTTON_SIZE: Vec2 = Vec2::new(36.0, HEADER_CONTROL_HEIGHT);
pub(crate) const CAPTION_BUTTON_SPACING: f32 = 0.0;
pub(crate) const CAPTION_TRAILING_PADDING: f32 = 0.0;
pub(crate) const HEADER_LEFT_PADDING: f32 = 8.0;
pub(crate) const HEADER_RIGHT_PADDING: f32 = 0.0;
pub(crate) const HEADER_HEIGHT: f32 = HEADER_CONTROL_HEIGHT + HEADER_VERTICAL_PADDING * 2.0;
pub(crate) const TAB_HEIGHT: f32 = HEADER_CONTROL_HEIGHT;
pub(crate) const TAB_BUTTON_WIDTH: f32 = 140.0;
pub(crate) const TAB_LIST_SCROLLBAR_GUTTER: f32 = 8.0;

/// Flat button surfaces, retaining hover fills and a keyboard-focus outline.
pub(crate) fn flatten_buttons(visuals: &mut egui::Visuals) {
    visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = egui::CornerRadius::ZERO;
        widget.bg_stroke = egui::Stroke::NONE;
    }
    visuals.widgets.active.corner_radius = egui::CornerRadius::ZERO;
}

#[must_use]
pub(crate) fn tab_list_scroll_style() -> egui::style::ScrollStyle {
    let mut style = egui::style::ScrollStyle::floating();
    style.floating_allocated_width = TAB_LIST_SCROLLBAR_GUTTER;
    style
}

pub(crate) const ROW_HEIGHT: f32 = 30.0;

pub(crate) fn on_accent(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::BLACK
    } else {
        egui::Color32::WHITE
    }
}

pub(crate) fn text_end(
    ui: &egui::Ui,
    rect: egui::Rect,
    label: &str,
    size: f32,
    color: egui::Color32,
) {
    let fits = |text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font(ui, size), color)
            .size()
            .x
            <= rect.width()
    };
    if fits(label) {
        text(ui, rect, label, size, color);
        return;
    }
    let starts: Vec<_> = label
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(label.len()))
        .collect();
    let index = starts.partition_point(|&start| !fits(&format!("…{}", &label[start..])));
    let suffix = starts.get(index).copied().unwrap_or(label.len());
    text(ui, rect, &format!("…{}", &label[suffix..]), size, color);
}

pub(crate) fn text_right(
    ui: &egui::Ui,
    rect: egui::Rect,
    label: &str,
    size: f32,
    color: egui::Color32,
) {
    let width = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font(ui, size), color)
        .size()
        .x;
    text(
        ui,
        egui::Rect::from_min_max(
            egui::pos2((rect.right() - width).max(rect.left()), rect.top()),
            rect.max,
        ),
        label,
        size,
        color,
    );
}

pub(crate) fn apply(ui: &mut egui::Ui) {
    let accent = tab_selected_accent(ui);
    let selected = tab_selected_bg(ui);
    let danger = diff_del(ui);
    let style = ui.style_mut();
    flatten_buttons(&mut style.visuals);
    style.spacing.item_spacing = egui::vec2(6.0, 6.0);
    style.spacing.button_padding = egui::vec2(8.0, 5.0);
    style.visuals.selection.bg_fill = selected;
    style.visuals.selection.stroke = egui::Stroke::new(1.0, accent);
    style.visuals.widgets.active.bg_stroke = style.visuals.selection.stroke;
    style.visuals.error_fg_color = danger;
    style.visuals.window_corner_radius = egui::CornerRadius::ZERO;
    style.visuals.menu_corner_radius = egui::CornerRadius::ZERO;
    for widget in [
        &mut style.visuals.widgets.noninteractive,
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
        &mut style.visuals.widgets.open,
    ] {
        widget.corner_radius = egui::CornerRadius::ZERO;
    }
}

pub(crate) fn icon_button(
    ui: &mut egui::Ui,
    key: impl Hash,
    icon: &str,
    label: &str,
    enabled: bool,
) -> egui::Response {
    icon_button_with_hint(ui, key, icon, label, label, enabled)
}

/// An icon button whose tooltip says more than its accessible name, such as a shortcut.
pub(crate) fn icon_button_with_hint(
    ui: &mut egui::Ui,
    key: impl Hash,
    icon: &str,
    label: &str,
    hint: &str,
    enabled: bool,
) -> egui::Response {
    widget_ids::scope(ui, key, |ui| {
        ui.spacing_mut().button_padding = egui::Vec2::ZERO;
        let response = ui.add_enabled(
            enabled,
            egui::Button::new(egui::RichText::new(icon).font(egui_phosphor::font_id(15.0)))
                .frame(false)
                .min_size(egui::vec2(26.0, 26.0)),
        );
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
        response.on_hover_text(hint)
    })
    .inner
}

pub(crate) fn text(ui: &egui::Ui, rect: egui::Rect, label: &str, size: f32, color: egui::Color32) {
    if rect.width() <= 0.0 {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(
        label.to_owned(),
        if label.chars().count() == 1
            && label
                .chars()
                .all(|c| ('\u{e000}'..='\u{f8ff}').contains(&c))
        {
            egui_phosphor::font_id(size)
        } else {
            font(ui, size)
        },
        color,
    );
    job.wrap.max_width = rect.width();
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let pos = egui::pos2(rect.left(), rect.center().y - galley.size().y * 0.5);
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .galley(pos, galley, color);
}

pub(crate) fn font(ui: &egui::Ui, size: f32) -> egui::FontId {
    let mut font = ui
        .style()
        .override_font_id
        .clone()
        .unwrap_or_else(|| egui::TextStyle::Body.resolve(ui.style()));
    font.size = size;
    font
}

pub(crate) fn icon_label(
    ui: &egui::Ui,
    icon: &str,
    text: &str,
    size: f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let color = text_primary(ui);
    job.append(
        icon,
        0.0,
        egui::TextFormat::simple(egui_phosphor::font_id(size), color),
    );
    job.append(text, 5.0, egui::TextFormat::simple(font(ui, size), color));
    job
}

pub(crate) fn now_badge(ui: &egui::Ui, rect: egui::Rect) {
    badge(ui, rect, "NOW");
}

/// A small accent tag, such as History's NOW.
pub(crate) fn badge(ui: &egui::Ui, rect: egui::Rect, label: &str) {
    ui.painter().rect_filled(rect, 0, tab_selected_accent(ui));
    text(
        ui,
        rect.shrink2(egui::vec2(4.0, 0.0)),
        label,
        10.0,
        on_accent(ui),
    );
}

/// Width of a `badge` holding `label`.
pub(crate) fn badge_width(ui: &egui::Ui, label: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(label.to_owned(), font(ui, 10.0), on_accent(ui))
        .size()
        .x
        + 8.0
}

/// A list row's background when it is selected, or else hovered.
pub(crate) fn row_fill(ui: &egui::Ui, rect: egui::Rect, selected: bool, hovered: bool) {
    if selected || hovered {
        let fill = if selected {
            tab_selected_bg(ui)
        } else {
            action_bg(ui)
        };
        ui.painter().rect_filled(rect, 0, fill);
    }
}

/// How a rail marker is drawn: the list's emphasis, a filled step, or an open step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RailDot {
    Current,
    Filled,
    Hollow,
}

/// Paints the vertical rail through `rect` at `x` with a marker at `dot_y`.
pub(crate) fn rail(ui: &egui::Ui, rect: egui::Rect, x: f32, dot_y: f32, dot: RailDot) {
    let accent = tab_selected_accent(ui);
    ui.painter().line_segment(
        [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
        egui::Stroke::new(1.5, accent),
    );
    let center = egui::pos2(x, dot_y);
    let (radius, fill, width) = match dot {
        RailDot::Current => (5.0, text_primary(ui), 2.5),
        RailDot::Filled => (3.0, accent, 1.5),
        RailDot::Hollow => (3.0, ui.visuals().panel_fill, 1.5),
    };
    ui.painter()
        .circle(center, radius, fill, egui::Stroke::new(width, accent));
}

/// The flat, bordered frame shared by History and Search windows.
pub(crate) fn window_frame(ctx: &egui::Context, fill: egui::Color32) -> egui::Frame {
    egui::Frame::NONE
        .fill(fill)
        .stroke(egui::Stroke::new(
            1.0,
            border_for_visuals(&ctx.global_style().visuals),
        ))
        .inner_margin(egui::Margin::symmetric(12, 8))
}

/// Tiling desktops close panels on an outside click and omit their close button.
pub(crate) fn dismiss_on_outside_click(app: &crate::app::app_state::ScratchpadApp) -> bool {
    use crate::app::platform::{PlatformProfile, resolved_profile};
    matches!(
        resolved_profile(app.state.app_settings.platform_profile()),
        PlatformProfile::LinuxGeneric | PlatformProfile::Hyprland
    )
}

/// Keeps arrow keys and Escape with a focused list instead of moving egui focus.
pub(crate) fn lock_navigation_focus(ctx: &egui::Context, id: egui::Id) {
    ctx.memory_mut(|m| {
        m.set_focus_lock_filter(
            id,
            egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                tab: false,
                escape: true,
            },
        );
    });
}

/// Popup and menu style matching the panels: square, bordered, no shadow, and
/// the list selection colour for hovered rows.
pub(crate) fn menu_style(fill: egui::Color32) -> egui::style::StyleModifier {
    egui::style::StyleModifier::new(move |style| {
        egui::containers::menu::menu_style(style);
        let border = border_for_visuals(&style.visuals);
        let hover = tab_selected_bg_for_visuals(&style.visuals);
        let visuals = &mut style.visuals;
        visuals.menu_corner_radius = egui::CornerRadius::ZERO;
        visuals.popup_shadow = egui::Shadow::NONE;
        visuals.window_fill = fill;
        visuals.panel_fill = fill;
        visuals.window_stroke = egui::Stroke::new(1.0, border);
        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.corner_radius = egui::CornerRadius::ZERO;
        }
        for widget in [
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.bg_fill = hover;
            widget.weak_bg_fill = hover;
        }
    })
}

/// A menu row label: icon, text and, right-aligned, its shortcut or value.
/// The text comes first: a shortcut that leaves no room for it is cut short.
pub(crate) fn paint_menu_row(
    ui: &egui::Ui,
    rect: egui::Rect,
    icon: Option<MenuIcon<'_>>,
    label: &str,
    trailing: Option<&str>,
    enabled: bool,
) {
    const ICON_X: f32 = 12.0;
    const LABEL_X: f32 = 36.0;
    let size = egui::TextStyle::Button.resolve(ui.style()).size;
    let color = if enabled {
        text_primary(ui)
    } else {
        text_muted(ui).gamma_multiply(0.7)
    };
    let left = rect.left() + if icon.is_some() { LABEL_X } else { ICON_X };
    if let Some(icon) = icon {
        let place = egui::Rect::from_min_size(
            rect.min + egui::vec2(ICON_X, 0.0),
            egui::vec2(18.0, rect.height()),
        );
        let color = if enabled { text_muted(ui) } else { color };
        paint_menu_icon(ui, place, icon, size, color);
    }
    let width = |text: &str, size| {
        let font = font(ui, size);
        let galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
        galley.size().x
    };
    let mut right = rect.right() - 10.0;
    if let Some(trailing) = trailing {
        let room = right - left - width(label, size).ceil() - 8.0;
        let tail = width(trailing, 11.0).min(room).max(0.0);
        let place = egui::Rect::from_x_y_ranges(right - tail..=right, rect.y_range());
        text(ui, place, trailing, 11.0, text_muted(ui));
        right -= tail + 8.0;
    }
    let place = egui::Rect::from_x_y_ranges(left..=right, rect.y_range());
    text(ui, place, label, size, color);
}

fn paint_menu_icon(
    ui: &egui::Ui,
    place: egui::Rect,
    icon: MenuIcon<'_>,
    size: f32,
    color: Color32,
) {
    match icon {
        MenuIcon::Glyph(glyph) => text(ui, place, glyph, size, color),
        MenuIcon::Lines(icon) => {
            // As wide as a glyph, from the same left edge.
            let size = size.max(16.0);
            let center = egui::pos2(place.left() + size * 0.5, place.center().y);
            icon.paint(ui.painter(), center, size, color);
        }
    }
}

/// Transparent menu rows that take the list selection colour on hover; square corners.
pub(crate) fn flat_rows(ui: &mut egui::Ui) {
    let hover = tab_selected_bg(ui);
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.inactive.bg_fill = egui::Color32::TRANSPARENT;
    widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
    for state in [&mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
        state.bg_fill = hover;
        state.weak_bg_fill = hover;
    }
    for state in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        state.bg_stroke = egui::Stroke::NONE;
        state.corner_radius = egui::CornerRadius::ZERO;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Color32, HEADER_BG, HEADER_BG_LIGHT, TEXT_MUTED, TEXT_MUTED_LIGHT, TEXT_PRIMARY,
        TEXT_PRIMARY_LIGHT,
    };

    fn luminance(color: Color32) -> f32 {
        let linear = |channel: u8| {
            let value = f32::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
    }

    #[test]
    fn secondary_text_is_readable_but_quieter_than_primary_in_both_themes() {
        for (primary, secondary, backgrounds) in [
            (
                TEXT_PRIMARY,
                TEXT_MUTED,
                [HEADER_BG, Color32::from_rgb(25, 29, 32)],
            ),
            (
                TEXT_PRIMARY_LIGHT,
                TEXT_MUTED_LIGHT,
                [HEADER_BG_LIGHT, Color32::from_rgb(250, 251, 252)],
            ),
        ] {
            assert_eq!(secondary.a(), 255);
            for background in backgrounds {
                let contrast = |text| {
                    let a = luminance(text);
                    let b = luminance(background);
                    (a.max(b) + 0.05) / (a.min(b) + 0.05)
                };
                assert!(contrast(secondary) >= 4.5);
                assert!(contrast(primary) > contrast(secondary));
            }
        }
    }
}
