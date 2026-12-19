use super::{SETTINGS, Search, egui};
use crate::app::app_state::{ScratchpadApp, test_support::Painted};
use crate::app::services::settings_store::AppSettings;
use crate::app::ui::settings::{
    render_page_body,
    widgets::{self, SettingsControlMeasurement},
};
use egui_kittest::{Harness, kittest::Queryable};

#[test]
fn highlighting_requires_a_selective_query_and_matches_labels_and_aliases() {
    for query in ["", " ", "---", "a", "e", "or", "to", "ce", "not-a-setting"] {
        let search = Search::new(query);
        assert!(
            SETTINGS
                .iter()
                .all(|(_, label, _)| !search.highlights(label)),
            "{query}"
        );
    }
    for (query, expected) in [
        ("FONT size", "Size"),
        ("gutter", "Editor padding"),
        ("unlimited", "Search result limit"),
        ("failure", "Memory while not saving"),
        ("memory per file", "Memory per file"),
        ("colour background", "Background"),
        ("OS", "Use appearance from"),
    ] {
        let search = Search::new(query);
        let labels: Vec<_> = SETTINGS
            .iter()
            .filter(|(_, label, _)| search.highlights(label))
            .map(|(_, label, _)| *label)
            .collect();
        assert_eq!(labels, [expected], "{query}");
    }
}

/// A settings page `width` points wide at `scale`, in the dark or light
/// theme, with the original settings to compare against.
fn page_harness(
    width: f32,
    scale: f32,
    dark: bool,
) -> (
    tempfile::TempDir,
    Harness<'static, ScratchpadApp>,
    AppSettings,
) {
    let root = tempfile::tempdir().unwrap();
    let mut app = crate::app::app_state::test_support::test_app(root.path());
    app.state.app_settings.workspace.auto_hide_tab_list = false;
    let original = app.state.app_settings.clone();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(width + 20.0, 6000.0))
        .with_pixels_per_point(scale)
        .with_context_setup(move |ctx| {
            crate::app::fonts::apply_editor_fonts(
                ctx,
                &crate::app::fonts::EditorFontSelection::scratchpad(
                    crate::app::fonts::EditorFontPreset::Mono,
                ),
                4.0,
            )
            .unwrap();
            ctx.set_visuals(if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
        })
        .build_ui_state(
            move |ui, app| {
                widgets::reset_settings_layout_measurements();
                ui.set_width(width);
                render_page_body(ui, app, width);
            },
            app,
        );
    harness.run();
    (root, harness, original)
}

/// Types `query` into the search field and settles the page.
fn search_for(harness: &mut Harness<'_, ScratchpadApp>, query: &str) {
    harness
        .ctx
        .data_mut(|data| data.insert_temp(egui::Id::unique("settings.search"), query.to_owned()));
    harness.run_steps(2);
}

/// The box recorded under `label` in the last frame.
fn recorded(label: &str) -> egui::Rect {
    widgets::settings_control_measurements()
        .into_iter()
        .find(|m| m.label == label)
        .unwrap_or_else(|| panic!("{label} was not recorded"))
        .rect
}

/// The highlight behind `label` spans the search field to within a
/// physical pixel, is painted whole, contains the row's label and control,
/// and leaves them where they are without a search (`plain`).
fn assert_highlight(
    harness: &Harness<'_, ScratchpadApp>,
    label: &str,
    plain: &[SettingsControlMeasurement],
    context: &str,
) {
    let highlight = recorded(&format!("search_match.{label}"));
    let field = recorded("search_field");
    let pixel = 1.0 / harness.ctx.pixels_per_point();
    for (edge, got, want) in [
        ("left", highlight.left(), field.left()),
        ("right", highlight.right(), field.right()),
    ] {
        assert!(
            (got - want).abs() <= pixel,
            "{context}: {edge} {got} vs {want}"
        );
    }
    let painted = Painted::of(&harness.output().shapes);
    let (clip, _) = painted
        .rects
        .iter()
        .find(|(_, shape)| shape.rect == highlight)
        .unwrap_or_else(|| panic!("{context}: highlight not painted"));
    assert!(
        clip.contains_rect(highlight),
        "{context}: clipped by {clip:?}"
    );
    for prefix in ["label", "inner_select_row"] {
        let name = format!("{prefix}.{label}");
        let control = recorded(&name);
        assert!(
            highlight.contains_rect(control),
            "{context}: {prefix}: {control:?} in {highlight:?}"
        );
        if let Some(before) = plain.iter().find(|m| m.label == name) {
            assert_eq!(
                control.x_range(),
                before.rect.x_range(),
                "{context}: {prefix} moved"
            );
        }
    }
}

#[test]
fn matching_rows_are_highlighted_as_wide_as_the_search_field_without_changing_settings_or_layout() {
    let cases = [360.0, 880.0, 1100.0].into_iter().flat_map(|width| {
        [1.0, 1.5]
            .into_iter()
            .flat_map(move |scale| [true, false].map(move |dark| (width, scale, dark)))
    });
    for (width, scale, dark) in cases {
        let (_root, mut harness, original) = page_harness(width, scale, dark);
        let plain = widgets::settings_control_measurements();
        for (query, expected) in [
            ("f", None),
            ("or", None),
            ("font size", Some("Size")),
            ("gutter", Some("Editor padding")),
            ("unlimited", Some("Search result limit")),
            ("failure", Some("Memory while not saving")),
            ("delay", Some("Hide after")),
            ("no-such-setting", None),
            ("", None),
        ] {
            let context = format!("{query:?} at {width} x{scale}, dark {dark}");
            search_for(&mut harness, query);
            let highlighted: Vec<_> = widgets::settings_control_measurements()
                .into_iter()
                .filter(|m| m.label.starts_with("search_match."))
                .map(|m| m.label)
                .collect();
            let want: Vec<_> = expected
                .map(|l| format!("search_match.{l}"))
                .into_iter()
                .collect();
            assert_eq!(highlighted, want, "{context}");
            if let Some(label) = expected {
                assert_highlight(&harness, label, &plain, &context);
            }
            if query == "delay" {
                harness.get_by_role_and_label(egui::Role::ComboBox, "Hide after");
            }
            assert_eq!(harness.state().state.app_settings, original, "{context}");
        }
        assert!(
            harness
                .query_by_role_and_label(egui::Role::ComboBox, "Hide after")
                .is_none()
        );
    }
}
