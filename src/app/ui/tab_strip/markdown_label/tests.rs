use super::{MARKDOWN_VIEW_ON, markdown_label_color};
use crate::app::app_state::test_support::{
    Painted, app_ui_harness, apply_test_theme, named_tabs, note, test_app_with_tabs,
};
use crate::app::app_state::{ScratchpadApp, workspace};
use crate::app::color_contrast::contrast_ratio;
use crate::app::domain::SplitAxis;
use crate::app::services::settings_store::{AppSettings, AppThemeMode};
use crate::app::theme::{header_bg, tab_active_bg, tab_hover_bg, text_primary};
use crate::app::ui::tab_strip::tab_cell::tab_presentation;
use eframe::egui;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use std::collections::HashMap;

/// Custom colours: the theme's own editor background and `heading`.
fn settings(dark: bool, heading: &str) -> AppSettings {
    let mut settings = AppSettings::default();
    settings.editor.theme_mode = AppThemeMode::Custom;
    settings.editor.editor_background_color = if dark { "#15181d" } else { "#ffffff" }.into();
    settings.editor.editor_heading_color = heading.into();
    settings
}

#[test]
fn the_headings_colour_is_kept_or_stepped_until_it_reads_on_every_tab_background() {
    for dark in [true, false] {
        for (case, heading) in [
            ("dark preset", "#689ae8"),
            ("light preset", "#4376cd"),
            ("pale custom", "#fff36d"),
            ("dim custom", "#2a2f3a"),
        ] {
            let label = format!("{case} on {}", if dark { "dark" } else { "light" });
            let settings = settings(dark, heading);
            let ctx = egui::Context::default();
            apply_test_theme(&ctx, dark);
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let color = markdown_label_color(ui, &settings);
                let backgrounds = [
                    tab_active_bg(ui),
                    tab_hover_bg(ui),
                    header_bg(ui),
                    settings.editor_background_color(),
                ];
                let readable = |color| {
                    backgrounds
                        .iter()
                        .all(|&background| contrast_ratio(background, color) >= 4.5)
                };
                assert!(readable(color), "{label}: {color:?}");
                let heading = settings.editor_heading_color();
                assert_eq!(
                    color == heading,
                    readable(heading),
                    "{label}: kept if readable"
                );
                assert_ne!(
                    color,
                    text_primary(ui),
                    "{label}: still a colour of its own"
                );
                assert_eq!(
                    markdown_label_color(ui, &settings),
                    color,
                    "{label}: cached"
                );
            });
            output.textures_delta.clear();
        }
    }
}

/// Tabs: "plain.txt", "notes.md" (Markdown on), and "pair" holding
/// "a.md" (Markdown on) and "b.txt" split beside it.
fn app(root: &std::path::Path) -> ScratchpadApp {
    let mut tabs = named_tabs(&["plain.txt", "notes.md"]);
    tabs[1].buffers.buffer.markdown = true;
    let mut pair = crate::app::domain::WorkspaceTab::new(note("a.md", ""));
    pair.buffers.buffer.markdown = true;
    pair.open_buffer_as_split(note("b.txt", ""), SplitAxis::Vertical, true, 0.5)
        .unwrap();
    tabs.push(pair);
    let mut app = test_app_with_tabs(root, tabs);
    crate::app::app_state::settings_controller::open_settings(&mut app);
    app
}

#[test]
fn a_tab_is_marked_by_the_file_its_name_shows() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    // A workspace tab by index, or the Settings slot.
    let marked = |app: &ScratchpadApp, tab: Option<usize>| {
        let slot = tab.map_or_else(
            || {
                (0..workspace::total_tab_slots(app))
                    .find(|&slot| workspace::tab_slot_is_settings(app, slot))
            },
            |index| Some(workspace::slot_for_workspace_index(app, index)),
        );
        let presentation = tab_presentation(app, slot.unwrap(), &HashMap::new()).unwrap();
        let said = presentation
            .tooltip
            .ends_with(&format!("\n{MARKDOWN_VIEW_ON}"));
        assert_eq!(said, presentation.markdown, "{tab:?}: the tooltip says it");
        presentation.markdown
    };
    // The pair opened "b.txt" beside "a.md" and made it active.
    for (case, tab, expected) in [
        ("settings", None, false),
        ("Markdown off", Some(0), false),
        ("Markdown on", Some(1), true),
        ("pair, active file off", Some(2), false),
    ] {
        assert_eq!(marked(&app, tab), expected, "{case}");
    }
    let pair = &mut app.tab_manager.tabs.as_mut_slice()[2];
    let a = pair
        .buffers()
        .find(|buffer| buffer.name == "a.md")
        .unwrap()
        .id;
    let view = pair
        .layout
        .views()
        .iter()
        .find(|view| view.buffer_id == a)
        .unwrap()
        .id;
    assert!(pair.activate_view(view));
    assert!(marked(&app, Some(2)), "pair, active file on");
}

#[test]
fn marked_tabs_are_described_and_drawn_in_the_markdown_colour() {
    let root = tempfile::tempdir().unwrap();
    let harness = app_ui_harness(app(root.path()));
    let settings = &harness.state().state.app_settings;
    let marked = harness.ctx.data(|data| {
        data.get_temp::<(super::Key, egui::Color32)>(egui::Id::unique(
            "tab_strip.markdown_label_color",
        ))
    });
    let (key, markdown) = marked.expect("the colour was worked out for a drawn tab");
    assert_eq!(key.1, settings.editor_heading_color());
    let plain = drawn_tab(&harness, "Settings").0;
    assert_eq!(drawn_tab(&harness, "notes.md"), (markdown, true));
    assert_eq!(drawn_tab(&harness, "plain.txt"), (plain, false));
}

/// Tab `label` as `harness` last drew it: its name's colour, and whether it
/// is described as in Markdown view.
pub(crate) fn drawn_tab(
    harness: &Harness<'_, ScratchpadApp>,
    label: &str,
) -> (egui::Color32, bool) {
    let painted = Painted::of(&harness.output().shapes);
    let text = painted
        .text(label)
        .unwrap_or_else(|| panic!("{label} painted"));
    let node = harness.get_by_role_and_label(egui::Role::Tab, label);
    let description = node.accesskit_node().description().unwrap_or_default();
    let color = text.galley.job.sections[0].format.color;
    (color, description.contains(MARKDOWN_VIEW_ON))
}
