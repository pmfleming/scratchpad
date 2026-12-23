mod miniature;
mod new_tab_button;
mod resolved_appearance;
mod typography;

use super::widgets::{
    SettingsControlMeasurement, reset_settings_layout_measurements, settings_card_measurements,
    settings_control_measurements,
};
use super::{
    AppThemeMode, EditorAppearanceSource, EditorFontPreset, PREVIEW_QUOTES, ScratchpadApp,
    SettingsUi, appearance, egui, opening, recovery, render_page_body, text_formatting, widgets,
};
use crate::app::app_state::test_support::{
    Painted, apply_test_fonts, apply_test_theme, ui_harness,
};
use crate::app::services::settings_store::AppSettings;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

/// An app in its own temporary directory; drop the app before the directory.
pub(super) fn app() -> (tempfile::TempDir, ScratchpadApp) {
    let root = tempfile::tempdir().unwrap();
    let app = crate::app::app_state::test_support::test_app(root.path());
    (root, app)
}

/// The settings of the app in `harness`.
pub(super) fn settings<'a>(harness: &'a Harness<'_, ScratchpadApp>) -> &'a AppSettings {
    &harness.state().state.app_settings
}

/// Clicks the `role` control labelled `label` and settles two frames.
pub(super) fn click(harness: &mut Harness<'_, ScratchpadApp>, role: egui::Role, label: &str) {
    harness.get_by_role_and_label(role, label).click_accesskit();
    harness.run_steps(2);
}

/// Nodes of `role` in the last frame.
fn count_role(harness: &Harness<'_, ScratchpadApp>, role: egui::Role) -> usize {
    harness.get_all_by_role(role).count()
}

/// Types `text` into the settings search and settles two frames.
fn search(harness: &mut Harness<'_, ScratchpadApp>, text: &str) {
    let id = egui::Id::unique("settings.search");
    harness
        .ctx
        .data_mut(|data| data.insert_temp(id, text.to_owned()));
    harness.run_steps(2);
}

/// Clicks the node labelled `label` and settles two frames.
pub(super) fn click_label(harness: &mut Harness<'_, ScratchpadApp>, label: &str) {
    harness.get_by_label(label).click_accesskit();
    harness.run_steps(2);
}

fn primary_button(harness: &mut Harness<'_, ScratchpadApp>, pos: egui::Pos2, pressed: bool) {
    harness.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    });
}

/// The settings as last written to disk.
pub(super) fn saved_settings(harness: &Harness<'_, ScratchpadApp>) -> AppSettings {
    harness
        .state()
        .state
        .persistence
        .settings_store
        .load()
        .unwrap()
        .unwrap()
}

/// Lays out the whole page once at `width` and returns the recorded control boxes.
fn measure_page(ctx: &egui::Context, width: f32) -> Vec<SettingsControlMeasurement> {
    reset_settings_layout_measurements();
    let (_root, mut app) = app();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.set_width(width);
        ui.set_min_height(9000.0);
        render_page_body(ui, &mut app, width);
    });
    output.textures_delta.clear();
    settings_control_measurements()
}

/// The recorded box of the control `name`.
pub(super) fn measured_rect(name: &str) -> egui::Rect {
    find(&settings_control_measurements(), name).rect
}

pub(super) fn find<'a>(
    measurements: &'a [SettingsControlMeasurement],
    name: &str,
) -> &'a SettingsControlMeasurement {
    measurements
        .iter()
        .find(|m| m.label == name)
        .unwrap_or_else(|| panic!("missing {name}"))
}

#[test]
fn settings_have_six_independent_categories_without_nested_disclosures() {
    let (_root, state) = app();
    let mut harness = ui_harness(egui::vec2(1100.0, 6000.0), state, |ui, app| {
        render_page_body(ui, app, 1100.0);
    });
    assert_eq!(count_role(&harness, egui::Role::DisclosureTriangle), 6);
    for label in [
        "Appearance",
        "Editors",
        "Search",
        "Workspace",
        "History",
        "Application",
    ] {
        harness.get_by_role_and_label(egui::Role::DisclosureTriangle, label);
    }
    assert_eq!(count_role(&harness, egui::Role::Slider), 10);
    for label in ["Memory per file", "Memory across all files"] {
        harness.get_by_role_and_label(egui::Role::Slider, label);
    }
    assert!(harness.query_by_label("Reset section").is_none());
    assert!(
        harness
            .query_by_label("Maximum detailed entries per file")
            .is_none()
    );
    click(&mut harness, egui::Role::DisclosureTriangle, "Appearance");
    assert!(harness.query_by_label("Text preview").is_none());
    harness.get_by_label("Tab preview");
    click(&mut harness, egui::Role::DisclosureTriangle, "History");
    assert!(
        harness
            .query_by_role_and_label(egui::Role::Slider, "Memory per file")
            .is_none()
    );
}

#[test]
fn search_reveals_matching_groups_without_losing_collapse_state() {
    let (_root, state) = app();
    let mut harness = ui_harness(egui::vec2(1100.0, 6000.0), state, |ui, app| {
        render_page_body(ui, app, 1100.0);
    });
    click_label(&mut harness, "Collapse all");
    assert!(harness.query_by_role(egui::Role::Slider).is_none());
    search(&mut harness, "history memory");
    assert_eq!(count_role(&harness, egui::Role::DisclosureTriangle), 1);
    harness.get_by_role_and_label(egui::Role::Slider, "Memory per file");
    search(&mut harness, "nothing-matches");
    harness.get_by_label("No matching settings. Try tabs, font or history.");
    search(&mut harness, "");
    assert_eq!(count_role(&harness, egui::Role::DisclosureTriangle), 6);
    assert!(harness.query_by_role(egui::Role::Slider).is_none());
    click_label(&mut harness, "Expand all");
    assert_eq!(count_role(&harness, egui::Role::Slider), 10);
}

#[test]
fn controls_share_right_edge_and_sliders_align_within_their_groups() {
    for width in [1200.0, 900.0, 500.0, 360.0] {
        let ctx = egui::Context::default();
        apply_test_fonts(&ctx);
        let measurements = measure_page(&ctx, width);
        let find = |name: &str| find(&measurements, name);
        let left = |m: &SettingsControlMeasurement| m.center_x - m.width / 2.0;
        for label in ["dropdown.Font", "dropdown.Size", "segments.Colors"] {
            assert!(
                (find(label).right_x - find("segments.Use appearance from").right_x).abs() < 1.0,
                "{label} at {width}"
            );
        }
        assert!(find("unit.Size").rect.left() > find("combo.Size").right_x);
        assert!((find("unit.Size").center_y - find("combo.Size").center_y).abs() < 1.0);
        let reference = find("slider.Editor padding");
        if width >= 900.0 {
            assert!((find("label.Editor padding").center_y - reference.center_y).abs() < 1.0);
            assert!((left(find("label.Editor padding")) - left(find("label.Font"))).abs() < 1.0);
        }
        let slider = find("slider.Indent width");
        assert!(
            (left(reference) - left(slider)).abs() < 1.0,
            "Indent width at {width}"
        );
        assert!(
            (reference.right_x - slider.right_x).abs() < 1.0,
            "Indent width at {width}"
        );
        assert!((find("number.Indent width").center_y - slider.center_y).abs() < 1.0);
        let reference = find("slider.Memory per file");
        for label in [
            "Memory across all files",
            "Search result limit",
            "Memory while not saving",
        ] {
            let slider = find(&format!("slider.{label}"));
            assert!(
                (left(reference) - left(slider)).abs() < 1.0,
                "{label} at {width}"
            );
            assert!(
                (reference.right_x - slider.right_x).abs() < 1.0,
                "{label} at {width}"
            );
        }
        for (label, reset) in [
            (
                "Memory across all files",
                "Reset memory cache to recommended",
            ),
            (
                "Search result limit",
                "Reset search result limit to recommended",
            ),
            (
                "Memory while not saving",
                "Reset save-failure memory limit to automatic",
            ),
        ] {
            let button = find(&format!("button.{reset}"));
            let lane = find(&format!("inner_select_row.{label}"));
            let number = find(&format!("number.{label}"));
            assert!(
                (button.right_x - lane.right_x).abs() < 1.0,
                "{reset} at {width}"
            );
            assert!(
                (button.center_y - number.center_y).abs() < 1.0,
                "{reset} at {width}"
            );
            assert!(
                button.rect.left() > number.right_x,
                "{reset} overlaps value at {width}"
            );
        }
        let cards = settings_card_measurements();
        assert_eq!(cards.len(), 6, "no nested cards");
        for card in &cards {
            assert!(
                card.right_x <= width + 1.0,
                "card overflow at {width}: {card:?}"
            );
            assert!(
                (card.center_x - width / 2.0).abs() < 1.0,
                "card centering at {width}: {card:?}"
            );
        }
    }
}

#[test]
fn styled_controls_fit_and_align_with_production_fonts_in_both_themes() {
    for dark in [true, false] {
        for width in [360.0, 600.0, 1100.0] {
            for preset in [
                EditorFontPreset::Standard,
                EditorFontPreset::Mono,
                EditorFontPreset::Serif,
            ] {
                let ctx = egui::Context::default();
                ctx.set_visuals(if dark {
                    egui::Visuals::dark()
                } else {
                    egui::Visuals::light()
                });
                let selection = crate::app::fonts::EditorFontSelection::scratchpad(preset);
                crate::app::fonts::apply_editor_fonts(&ctx, &selection, 4.0).unwrap();
                let context = format!("{preset:?} at {width}, dark {dark}");
                assert_styled_controls(&measure_page(&ctx, width), width, &context);
            }
        }
    }
}

/// Selects, dropdowns and buttons end on their rows' right lanes; the size
/// slider, combo and unit sit side by side; every control is at least 35.5
/// tall and inside `width`.
fn assert_styled_controls(measurements: &[SettingsControlMeasurement], width: f32, context: &str) {
    let find = |name: &str| find(measurements, name);
    for (control, row) in [
        ("segments.Use appearance from", "Use appearance from"),
        ("segments.Colors", "Colors"),
        ("dropdown.Font", "Font"),
        ("dropdown.Size", "Size"),
        ("miniatures.Tabs", "Tabs"),
        ("miniatures.New tab button", "New tab button"),
        ("miniatures.Place new files", "Place new files"),
        ("button.Open file", "Settings file"),
    ] {
        let lane = find(&format!("inner_select_row.{row}"));
        assert_near(
            find(control).right_x,
            lane.right_x,
            &format!("{control} {context}"),
        );
    }
    assert!(find("unit.Size").rect.left() > find("combo.Size").right_x);
    let slider = find("slider.Size");
    let combo = find("combo.Size");
    assert!(slider.right_x + 9.0 <= combo.rect.left());
    assert_near(slider.center_y, combo.center_y, context);
    assert!(slider.rect.left() >= find("inner_select_row.Size").rect.left());
    let controls = measurements.iter().filter(|control| {
        ["combo.", "button.", "segment.", "number.", "miniatures."]
            .iter()
            .any(|prefix| control.label.starts_with(prefix))
    });
    for control in controls {
        let label = &control.label;
        assert!(control.rect.height() >= 35.5, "{label}: {:?}", control.rect);
        assert!(control.right_x <= width, "{label} overflows at {width}");
    }
}

/// `a` and `b` within a pixel.
fn assert_near(a: f32, b: f32, context: &str) {
    assert!((a - b).abs() < 1.0, "{a} and {b}: {context}");
}

#[test]
fn long_segment_labels_stack_without_overlapping_the_next_row() {
    reset_settings_layout_measurements();
    let ctx = egui::Context::default();
    let mut selected = 0;
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.set_width(300.0);
        SettingsUi::apply_typography(ui);
        SettingsUi::apply_controls(ui);
        widgets::segmented_row(
            ui,
            "Long choices",
            &mut selected,
            &[
                (0, "Follow the operating system"),
                (1, "Use application preferences"),
            ],
        );
        widgets::action_row(ui, "Next row", "Action", None);
    });
    output.textures_delta.clear();
    let measurements = settings_control_measurements();
    let find = |name: &str| find(&measurements, name);
    let group = find("segments.Long choices").rect;
    assert!(group.height() > 72.0);
    assert!(find("label.Next row").rect.top() >= group.bottom());
    for row in measurements
        .iter()
        .filter(|m| m.label.starts_with("segment."))
    {
        assert!(group.contains_rect(row.rect));
    }
}

#[test]
fn appearance_controls_stay_visible_for_system_source_and_editing_forks_from_it() {
    let (_root, mut app) = app();
    crate::app::app_state::settings_controller::set_editor_appearance_source(
        &mut app,
        EditorAppearanceSource::System,
    );
    let system_size = app.state.app_settings.font_size();
    let system_colors = resolved_colors(&app);
    let mut harness = ui_harness(egui::vec2(1000.0, 1800.0), app, |ui, app| {
        ui.set_width(880.0);
        text_formatting::render_appearance(ui, app);
    });
    for label in ["Font", "Size", "Text", "Background", "Search highlight"] {
        harness.get_by_role_and_label(egui::Role::Label, label);
    }
    click(&mut harness, egui::Role::ComboBox, "Font");
    click_label(&mut harness, "Mono");
    let settings = &settings(&harness);
    assert_eq!(
        settings.editor_appearance_source(),
        EditorAppearanceSource::App
    );
    assert_eq!(
        settings.editor_font_selection(),
        crate::app::fonts::EditorFontSelection::scratchpad(EditorFontPreset::Mono)
    );
    // Only the font changed; the rest is what System showed.
    assert_eq!(settings.font_size(), system_size);
    assert_eq!(resolved_colors(harness.state()), system_colors);
    assert_eq!(settings.theme_mode(), AppThemeMode::Custom);
}

fn resolved_colors(app: &ScratchpadApp) -> [egui::Color32; 4] {
    let settings = &app.state.app_settings;
    [
        settings.editor_text_color(),
        settings.editor_background_color(),
        settings.editor_text_highlight_color(),
        settings.editor_text_highlight_text_color(),
    ]
}

#[test]
fn font_size_slider_and_presets_stay_in_sync_and_persist() {
    let (_root, mut app) = app();
    app.state.app_settings.editor.appearance_source = EditorAppearanceSource::System;
    let system_font = app.state.app_settings.editor_font_selection();
    let system_colors = resolved_colors(&app);
    let mut harness = ui_harness(egui::vec2(1000.0, 1800.0), app, |ui, app| {
        reset_settings_layout_measurements();
        ui.set_width(880.0);
        text_formatting::render_appearance(ui, app);
    });
    harness
        .get_by_role_and_label(egui::Role::Slider, "Size")
        .set_value_accesskit(33.0);
    harness.run_steps(2);
    assert_eq!(settings(&harness).font_size(), 33.0);
    assert_eq!(
        settings(&harness).editor_appearance_source(),
        EditorAppearanceSource::App
    );
    // Only the size changed; font and colors are still the desktop's.
    assert_eq!(settings(&harness).editor_font_selection(), system_font);
    assert_eq!(resolved_colors(harness.state()), system_colors);
    assert_eq!(
        harness
            .get_by_role_and_label(egui::Role::ComboBox, "Size")
            .accesskit_node()
            .value(),
        Some("33".into())
    );
    click(&mut harness, egui::Role::ComboBox, "Size");
    click_label(&mut harness, "20");
    assert_eq!(settings(&harness).font_size(), 20.0);
    let slider = measured_rect("slider.Size");
    let mut pos = egui::pos2(slider.left() + 1.0, slider.center().y);
    harness.event(egui::Event::PointerMoved(pos));
    primary_button(&mut harness, pos, true);
    harness.run_steps(2);
    assert_eq!(settings(&harness).font_size(), 8.0);
    pos.x = slider.right() - 1.0;
    harness.event(egui::Event::PointerMoved(pos));
    harness.run_steps(2);
    assert_eq!(settings(&harness).font_size(), 72.0);
    assert_eq!(
        harness
            .get_by_role_and_label(egui::Role::ComboBox, "Size")
            .accesskit_node()
            .value(),
        Some("72".into())
    );
    primary_button(&mut harness, pos, false);
    harness.run_steps(2);
    let saved = saved_settings(&harness);
    assert_eq!(saved.editor.font_size, 72.0);
}

#[test]
fn global_reset_requires_confirmation_and_cancel_does_not_change_settings() {
    let (_root, mut app) = app();
    app.state.app_settings.editor.editor_gutter = 23;
    let mut harness = ui_harness(egui::vec2(1000.0, 1400.0), app, |ui, app| {
        ui.set_width(880.0);
        opening::render_application(ui, app);
        opening::reset_confirmation(ui.ctx(), app);
    });
    click_label(&mut harness, "Reset settings…");
    assert_eq!(settings(&harness).editor_gutter(), 23);
    click_label(&mut harness, "Cancel");
    assert_eq!(settings(&harness).editor_gutter(), 23);
    click_label(&mut harness, "Reset settings…");
    click(&mut harness, egui::Role::Button, "Reset all settings");
    assert_eq!(
        settings(&harness).editor_gutter(),
        crate::app::services::settings_store::AppSettings::default().editor_gutter()
    );
}

/// Whether `painted` has a button border of `color` centred on `target`.
pub(super) fn has_button_border(
    painted: &Painted,
    target: egui::Rect,
    color: egui::Color32,
) -> bool {
    painted.any_rect(|rect| {
        (rect.rect.center() - target.center()).length() < 1.0
            && rect.stroke.color == color
            && rect.stroke.width >= 1.0
    })
}

/// Whether the text run `label` is painted in `color`.
fn has_text_color(painted: &Painted, label: &str, color: egui::Color32) -> bool {
    painted.texts.iter().any(|(_, text)| {
        text.galley.job.text == label
            && (text.fallback_color == color
                || (text.galley.job.sections.iter()).all(|section| section.format.color == color))
    })
}

/// The application section with its reset confirmation, in custom dark or
/// light colours.
fn reset_harness(dark: bool) -> (tempfile::TempDir, Harness<'static, ScratchpadApp>) {
    let (root, mut state) = app();
    let editor = &mut state.state.app_settings.editor;
    editor.theme_mode = AppThemeMode::Custom;
    editor.editor_background_color = if dark { "#15181d" } else { "#ffffff" }.into();
    let harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 1400.0))
        .with_context_setup(move |ctx| apply_test_theme(ctx, dark))
        .build_ui_state(
            |ui, app| {
                ui.set_width(880.0);
                SettingsUi::apply_typography(ui);
                SettingsUi::apply_controls(ui);
                opening::render_application(ui, app);
                opening::reset_confirmation(ui.ctx(), app);
            },
            state,
        );
    (root, harness)
}

#[test]
fn both_reset_actions_are_destructive_without_restyling_ordinary_buttons() {
    for dark in [true, false] {
        let [text, border, _] = SettingsUi::destructive_colors(dark);
        let (_root, mut harness) = reset_harness(dark);
        harness.run();
        let painted = Painted::of(&harness.output().shapes);
        let reset = harness
            .get_by_role_and_label(egui::Role::Button, "Reset settings…")
            .rect();
        assert!(reset.height() >= 36.0);
        assert!(!has_button_border(&painted, reset, border));
        assert!(has_text_color(&painted, "Reset settings…", text));
        let open = harness.get_by_label("Open file").rect();
        assert!(!has_button_border(&painted, open, border));
        click_label(&mut harness, "Reset settings…");
        // Focus Cancel so the destructive action is in its resting state.
        harness.get_by_label("Cancel").focus();
        harness.run_steps(2);
        let painted = Painted::of(&harness.output().shapes);
        let confirm = harness
            .get_by_role_and_label(egui::Role::Button, "Reset all settings")
            .rect();
        assert!(confirm.height() >= 36.0);
        assert!(!has_button_border(&painted, confirm, border));
        assert!(has_text_color(&painted, "Reset all settings", text));
        let cancel = harness.get_by_label("Cancel").rect();
        assert!(!has_button_border(&painted, cancel, border));
        harness
            .get_by_role_and_label(egui::Role::Button, "Reset all settings")
            .focus();
        harness.run_steps(2);
        assert!(
            !has_button_border(&Painted::of(&harness.output().shapes), confirm, border),
            "focus must use the accent instead of a red border"
        );
    }
}

#[test]
fn both_previews_are_right_aligned_and_vertically_centered_without_clipping() {
    let quotes = PREVIEW_QUOTES.iter().enumerate();
    let texts = quotes.map(|(index, &(text, _))| (index, text, false));
    let cases: Vec<_> = texts
        .chain(std::iter::once((0, "Think you're escaping", true)))
        .collect();
    for width in [300.0, 880.0] {
        for wrap in [true, false] {
            for (size, padding) in [(20.0, 0), (32.0, 16)] {
                for &(quote, quote_text, tabs) in &cases {
                    let (_root, mut app) = app();
                    app.state.settings_preview_quote_index = quote;
                    let editor = &mut app.state.app_settings.editor;
                    (editor.font_size, editor.editor_gutter) = (size, padding);
                    editor.word_wrap = wrap;
                    let painted = render_preview(&app, width, tabs);
                    let key = if tabs { "preview.tabs" } else { "preview.text" };
                    let context = format!("{key} {quote} at {width}, size {size}, wrap {wrap}");
                    assert_preview_placed(key, width, wrap, &context);
                    let shape = painted
                        .text(quote_text)
                        .expect("quote text remains painted");
                    assert_eq!(shape.galley.job.halign, egui::Align::RIGHT, "{context}");
                    let highlight = app.state.app_settings.editor_text_highlight_color();
                    let sections = &shape.galley.job.sections;
                    assert!(
                        sections
                            .iter()
                            .any(|section| section.format.background == highlight),
                        "{context}"
                    );
                }
            }
        }
    }
}

/// One frame of the text or tab preview of `app` at `width` with the
/// production Mono font; what it painted.
fn render_preview(app: &ScratchpadApp, width: f32, tabs: bool) -> Painted {
    reset_settings_layout_measurements();
    let ctx = egui::Context::default();
    let selection = crate::app::fonts::EditorFontSelection::scratchpad(EditorFontPreset::Mono);
    crate::app::fonts::apply_editor_fonts(&ctx, &selection, 4.0).unwrap();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.set_width(width);
        ui.set_min_height(1600.0);
        widgets::render_preview_panel(ui, app, tabs);
    });
    output.textures_delta.clear();
    Painted::of(&output.shapes)
}

/// The preview `key`'s label is right-aligned and vertically centred in its
/// content, inside the panel (also horizontally when wrapping), and the
/// panel inside `width`.
fn assert_preview_placed(key: &str, width: f32, wrap: bool, context: &str) {
    let measurements = settings_control_measurements();
    let find = |name: &str| find(&measurements, name).rect;
    let content = find(&format!("{key}.content"));
    let text = find(&format!("{key}.label"));
    let panel = find(key);
    assert_near(text.right(), content.right(), context);
    assert_near(text.center().y, content.center().y, context);
    assert!(content.height() >= 96.0, "{context}");
    assert!(
        text.top() >= panel.top() && text.bottom() <= panel.bottom(),
        "{context}"
    );
    assert!(panel.right() <= width + 1.0, "{context}");
    if wrap {
        assert!(
            text.left() >= panel.left() && text.right() <= panel.right(),
            "{context}"
        );
    }
}

#[test]
fn padding_slider_keeps_dragging_while_preview_resize_moves_the_row() {
    let (_root, mut state) = app();
    state.state.app_settings.editor.editor_gutter = 0;
    let mut harness = ui_harness(egui::vec2(1100.0, 6000.0), state, |ui, app| {
        reset_settings_layout_measurements();
        render_page_body(ui, app, 1100.0);
    });
    let slider_rect = || measured_rect("slider.Editor padding");
    let initial = slider_rect();
    let start = egui::pos2(initial.left() + 1.0, initial.center().y);
    harness.event(egui::Event::PointerMoved(start));
    primary_button(&mut harness, start, true);
    harness.run_steps(2);
    let mut previous = settings(&harness).editor_gutter();
    for fraction in [0.25, 0.5, 0.75, 0.99] {
        // Keep the button held and pointer on its original horizontal path,
        // even when the changing preview padding moves the entire row.
        let pos = egui::pos2(initial.left() + initial.width() * fraction, start.y);
        harness.event(egui::Event::PointerMoved(pos));
        harness.run_steps(2);
        let current = settings(&harness).editor_gutter();
        assert!(
            current > previous,
            "drag stopped at {current}, fraction {fraction}"
        );
        previous = current;
    }
    assert_eq!(previous, 32);
    assert!(slider_rect().top() > initial.top());
    primary_button(&mut harness, initial.right_center(), false);
    harness.run_steps(2);
}

#[test]
fn rendering_byte_budgets_does_not_round_or_clamp_stored_values() {
    let ctx = egui::Context::default();
    let (_root, mut app) = app();
    app.state.app_settings.history.budget.per_file_byte_budget = 64 * 1024 * 1024 + 123;
    app.state.app_settings.history.failure_ram.bytes += 123;
    app.state.app_settings.search.result_limit =
        crate::app::services::settings_store::SearchResultLimit::from_matches(300_000);
    let original = app.state.app_settings.clone();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.set_width(880.0);
        recovery::render_policy(ui, &mut app);
    });
    output.textures_delta.clear();
    assert_eq!(app.state.app_settings, original);
}

#[test]
fn auto_hide_reveals_delay_and_keeps_the_saved_value_when_disabled() {
    let (_root, mut app) = app();
    app.state.app_settings.workspace.auto_hide_tab_list = false;
    let mut harness = ui_harness(egui::vec2(1000.0, 1800.0), app, |ui, app| {
        ui.set_width(880.0);
        appearance::render_workspace(ui, app);
    });
    assert!(
        harness
            .query_by_role_and_label(egui::Role::ComboBox, "Hide after")
            .is_none()
    );
    click(&mut harness, egui::Role::Switch, "Auto-hide tabs");
    click(&mut harness, egui::Role::ComboBox, "Hide after");
    click_label(&mut harness, "3");
    assert_eq!(settings(&harness).tab_list_auto_hide_delay_seconds(), 3.0);
    click(&mut harness, egui::Role::Switch, "Auto-hide tabs");
    assert!(
        harness
            .query_by_role_and_label(egui::Role::ComboBox, "Hide after")
            .is_none()
    );
    assert_eq!(settings(&harness).tab_list_auto_hide_delay_seconds(), 3.0);
}

#[test]
fn exact_value_inputs_and_recommended_limits_keep_slider_values_in_sync() {
    let (_root, state) = app();
    let mut harness = ui_harness(egui::vec2(1000.0, 1800.0), state, |ui, app| {
        ui.set_width(880.0);
        recovery::render_policy(ui, app);
    });
    for (label, value) in [
        ("Memory per file", 83.0),
        ("Memory across all files", 1024.0),
    ] {
        harness
            .get_by_role_and_label(egui::Role::SpinButton, label)
            .set_value_accesskit(value);
        harness.run_steps(2);
        assert_eq!(
            harness
                .get_by_role_and_label(egui::Role::Slider, label)
                .accesskit_node()
                .numeric_value(),
            Some(value)
        );
    }
    let budget = settings(&harness).history.budget;
    assert_eq!(budget.per_file_byte_budget, 83 * 1024 * 1024);
    assert_eq!(budget.aggregate_byte_budget, 1024 * 1024 * 1024);
    click_label(&mut harness, "Reset memory cache to recommended");
    assert!(settings(&harness).history.budget.derived_from_memory);
    let saved = saved_settings(&harness);
    assert_eq!(saved.history.budget, settings(&harness).history.budget);
}

#[test]
fn font_size_drag_keeps_its_track_stable_until_release() {
    for width in [600.0, 1100.0] {
        let (_root, mut state) = app();
        state.state.app_settings.editor.appearance_source = EditorAppearanceSource::App;
        state.state.app_settings.editor.font_size = 14.0;
        let mut h = ui_harness(egui::vec2(width, 12000.0), state, move |ui, app| {
            reset_settings_layout_measurements();
            render_page_body(ui, app, width);
        });
        let slider_rect = || measured_rect("slider.Size");
        let initial = slider_rect();
        let mut pos = initial.left_center() + egui::vec2(1.0, 0.0);
        h.event(egui::Event::PointerMoved(pos));
        primary_button(&mut h, pos, true);
        h.run_steps(2);
        let mut previous = settings(&h).font_size();
        for fraction in [0.25, 0.5, 0.75, 0.99] {
            pos.x = initial.left() + initial.width() * fraction;
            h.event(egui::Event::PointerMoved(pos));
            h.run_steps(2);
            let size = settings(&h).font_size();
            assert!(size > previous, "Drag stopped at {size} at width {width}");
            assert_eq!(
                slider_rect(),
                initial,
                "Track moved during drag at width {width}"
            );
            previous = size;
        }
        assert_eq!(previous, 72.0);
        primary_button(&mut h, pos, false);
        h.run_steps(2);
        assert_ne!(
            slider_rect(),
            initial,
            "Layout should adopt the new font on release"
        );
        assert_eq!(settings(&h).font_size(), 72.0);
    }
}
