use super::{
    EditorAppearanceSource, EditorFontPreset, PREVIEW_QUOTES, ScratchpadApp, SettingsUi, app, egui,
    widgets,
};
use crate::app::app_state::test_support::{Painted, apply_test_fonts};
use crate::app::services::settings_store::AppSettings;
use egui_kittest::Harness;

/// The colour a section of `text` is painted in.
fn painted_color(
    text: &egui::epaint::TextShape,
    section: &egui::text::LayoutSection,
) -> egui::Color32 {
    if section.format.color == egui::Color32::PLACEHOLDER {
        text.fallback_color
    } else {
        section.format.color
    }
}

/// A frame of a settings label, a tab button and both previews of `app`
/// at `size`; what it painted and the tab button's rectangle.
fn typography_frame(
    app: &mut ScratchpadApp,
    ctx: &egui::Context,
    size: f32,
) -> (Painted, egui::Rect) {
    crate::app::app_state::prepare_context_before_first_frame(app, ctx);
    let font = crate::app::chrome::tab_label_font_id(size);
    let mut tab_rect = egui::Rect::NOTHING;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1100.0, 6000.0));
    let input = egui::RawInput {
        screen_rect: Some(screen),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        SettingsUi::apply_appearance(ui, &app.state.app_settings);
        ui.label("Settings label");
        let tab = crate::app::chrome::tab_button_with_actions(
            ui,
            "typography.tab",
            "Tab label",
            false,
            false,
            crate::app::chrome::TabButtonOptions::new(1000.0).with_label_font_id(font.clone()),
        );
        tab_rect = tab.0.rect;
        widgets::render_preview_panel(ui, app, false);
        widgets::render_preview_panel(ui, app, true);
    });
    output.textures_delta.clear();
    (Painted::of(&output.shapes), tab_rect)
}

/// Checks one painted run: the configured font, the text or highlight
/// colours (the theme's text colour for the tab), and the tab label inside
/// its row.
fn assert_run_typography(
    text: &egui::epaint::TextShape,
    settings: &AppSettings,
    (font, tab_text, tab_rect): (&egui::FontId, egui::Color32, egui::Rect),
) {
    let value = text.galley.text();
    for section in &text.galley.job.sections {
        assert_eq!(&section.format.font_id, font, "{value}");
        let highlighted = section.format.background != egui::Color32::TRANSPARENT;
        let expected = if value == "Tab label" {
            tab_text
        } else if highlighted {
            settings.editor_text_highlight_text_color()
        } else {
            settings.editor_text_color()
        };
        assert_eq!(painted_color(text, section), expected, "{value}");
        if highlighted {
            let background = settings.editor_text_highlight_color();
            assert_eq!(section.format.background, background, "{value}");
        }
    }
    if value == "Tab label" {
        let bounds = egui::Rect::from_min_size(text.pos, text.galley.size());
        assert!(
            tab_rect.contains_rect(bounds),
            "large tab text must fit its row"
        );
    }
}

#[test]
fn labels_tabs_and_both_previews_share_the_configured_font() {
    for preset in [EditorFontPreset::Mono, EditorFontPreset::Serif] {
        for size in [8.0, 16.0, 32.0, 72.0] {
            let (_root, mut app) = app();
            let editor = &mut app.state.app_settings.editor;
            editor.appearance_source = EditorAppearanceSource::App;
            (editor.editor_font, editor.font_size) = (preset, size);
            editor.theme_mode = super::AppThemeMode::Custom;
            editor.editor_text_color = "#e4c7a2".into();
            editor.editor_background_color = "#241837".into();
            editor.editor_text_highlight_color = "#68aeee".into();
            let ctx = egui::Context::default();
            let (painted, tab_rect) = typography_frame(&mut app, &ctx, size);
            let settings = &app.state.app_settings;
            let font = crate::app::chrome::tab_label_font_id(size);
            let tab_text = crate::app::theme::text_primary_for_visuals(&ctx.global_style().visuals);
            let quote = PREVIEW_QUOTES[app.state.settings_preview_quote_index].0;
            let mut matched = 0;
            for (_, text) in &painted.texts {
                let value = text.galley.text();
                let preview = value == quote || value.starts_with("Think you're escaping");
                if preview || value == "Settings label" || value == "Tab label" {
                    matched += 1;
                    assert_run_typography(text, settings, (&font, tab_text, tab_rect));
                }
            }
            let context = format!("{preset:?} at {size}");
            let message = "both previews, Settings label and tab label must render";
            assert_eq!(matched, 4, "{message}: {context}");
            let background = settings.editor_background_color();
            assert!(
                painted.any_rect(|rect| rect.fill == background),
                "{context}"
            );
        }
    }
}

#[test]
fn large_tab_labels_fit_in_each_tab_list_position() {
    use crate::app::domain::{BufferState, WorkspaceTab};
    use crate::app::services::settings_store::TabListPosition;
    use crate::app::ui::tab_strip;

    for position in [
        TabListPosition::Top,
        TabListPosition::Bottom,
        TabListPosition::Left,
        TabListPosition::Right,
    ] {
        let (_root, mut app) = app();
        app.state.app_settings.editor.appearance_source = EditorAppearanceSource::App;
        app.state.app_settings.editor.font_size = 72.0;
        app.state.app_settings.editor.theme_mode = super::AppThemeMode::Light;
        app.state.app_settings.editor.editor_text_color = "#e4c7a2".into();
        app.state.app_settings.workspace.tab_list_position = position;
        app.state.app_settings.workspace.auto_hide_tab_list = false;
        app.tab_manager.set_tabs(
            ["A", "B", "C"]
                .into_iter()
                .map(|name| WorkspaceTab::new(BufferState::new(name.into(), String::new(), None)))
                .collect(),
            0,
        );
        let mut h = Harness::builder()
            .with_size(egui::vec2(3000.0, 900.0))
            .build_ui_state(
                |ui, app| {
                    crate::app::app_state::prepare_context_before_first_frame(app, ui.ctx());
                    match position {
                        TabListPosition::Top => tab_strip::show_header(ui, app),
                        TabListPosition::Bottom => tab_strip::show_bottom_tab_list(ui, app),
                        _ => tab_strip::show_vertical_tab_list(ui, app),
                    }
                },
                app,
            );
        h.run();
        let theme_text = crate::app::theme::text_primary_for_visuals(&h.ctx.global_style().visuals);
        let painted = Painted::of(&h.output().shapes);
        let labels = painted.texts.iter();
        let tabs: Vec<_> = labels
            .filter(|(_, text)| ["A", "B", "C"].contains(&text.galley.text()))
            .collect();
        assert_eq!(tabs.len(), 3, "{position:?}");
        for (clip, text) in tabs {
            let section = &text.galley.job.sections[0];
            assert_eq!(section.format.font_id.size, 72.0, "{position:?}");
            assert_eq!(painted_color(text, section), theme_text, "{position:?}");
            let bounds = egui::Rect::from_min_size(text.pos, text.galley.size());
            let message = format!("{position:?}: {bounds:?} must fit {clip:?}");
            assert!(clip.contains_rect(bounds), "{message}");
        }
    }
}

#[test]
fn horizontal_tab_width_keeps_typical_names_readable_at_large_sizes() {
    for size in [14.0, 48.0, 72.0] {
        let ctx = egui::Context::default();
        apply_test_fonts(&ctx);
        let mut truncated = true;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(2000.0, 500.0),
                )),
                ..Default::default()
            },
            |ui| {
                truncated = crate::app::chrome::tab_button_with_actions(
                    ui,
                    "large-tab",
                    "Notes.txt",
                    true,
                    false,
                    crate::app::chrome::TabButtonOptions::new(
                        crate::app::chrome::tab_button_width(size),
                    )
                    .with_label_font_id(crate::app::chrome::tab_label_font_id(size)),
                )
                .3;
            },
        );
        output.textures_delta.clear();
        assert!(!truncated, "Typical name truncated at {size}pt");
        assert!(
            output.shapes.iter().any(
                |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Notes.txt")
            )
        );
    }
}
