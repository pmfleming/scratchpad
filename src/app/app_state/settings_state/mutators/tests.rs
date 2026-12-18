use super::ScratchpadApp;
use crate::app::app_state::settings_controller;
use crate::app::app_state::test_support::{
    named_tabs, test_app as app_with_root, test_app_with_tabs,
};

#[test]
fn command_open_settings_selects_only_settings_slot() {
    let mut app = test_app(["one.txt", "two.txt"]);
    crate::app::app_state::workspace::select_only_tab_slot(&mut app, 0);
    crate::app::app_state::workspace::toggle_tab_slot_selection(&mut app, 1);

    settings_controller::open_settings(&mut app);

    assert!(crate::app::app_state::settings_state::showing_settings(
        &app
    ));
    assert_eq!(
        selected_slots(&app),
        vec![crate::app::app_state::workspace::active_tab_slot_index(
            &app
        )]
    );
    assert!(crate::app::app_state::workspace::tab_slot_is_settings(
        &app,
        crate::app::app_state::workspace::active_tab_slot_index(&app)
    ));
}

#[test]
fn tab_strip_open_settings_can_preserve_existing_selection() {
    let mut app = test_app(["one.txt", "two.txt"]);
    crate::app::app_state::workspace::select_only_tab_slot(&mut app, 0);
    crate::app::app_state::workspace::toggle_tab_slot_selection(&mut app, 1);

    settings_controller::open_settings_preserving_tab_selection(&mut app);

    assert!(crate::app::app_state::settings_state::showing_settings(
        &app
    ));
    assert_eq!(
        selected_slots(&app),
        vec![
            0,
            1,
            crate::app::app_state::workspace::active_tab_slot_index(&app)
        ]
    );
}

#[test]
fn close_settings_selects_only_active_workspace_slot() {
    let mut app = test_app(["one.txt", "two.txt"]);
    settings_controller::open_settings_preserving_tab_selection(&mut app);
    crate::app::app_state::workspace::toggle_tab_slot_selection(&mut app, 0);

    settings_controller::close_settings(&mut app);

    assert!(!crate::app::app_state::settings_state::showing_settings(
        &app
    ));
    assert_eq!(
        selected_slots(&app),
        vec![crate::app::app_state::workspace::active_tab_slot_index(
            &app
        )]
    );
    assert!(!crate::app::app_state::workspace::tab_slot_is_settings(
        &app,
        crate::app::app_state::workspace::active_tab_slot_index(&app)
    ));
}

#[test]
fn startup_restores_the_active_surface_from_the_session() {
    for show_settings in [false, true] {
        let root = temp_root();
        let mut app = app_with_root(&root);
        assert!(crate::app::app_state::settings_state::settings_tab_open(
            &app
        ));
        if show_settings {
            settings_controller::open_settings(&mut app);
        }
        assert_eq!(
            crate::app::app_state::settings_state::showing_settings(&app),
            show_settings
        );
        crate::app::services::session_manager::persist_session_now(&mut app).unwrap();

        drop(app); // A restart must release the single database owner.
        let mut restored = app_with_root(&root);
        restored.set_session_persist_on_drop(false);

        assert!(crate::app::app_state::settings_state::settings_tab_open(
            &restored
        ));
        assert_eq!(
            crate::app::app_state::settings_state::showing_settings(&restored),
            show_settings
        );
        let active_slot = crate::app::app_state::workspace::active_tab_slot_index(&restored);
        assert_eq!(
            crate::app::app_state::workspace::tab_slot_is_settings(&restored, active_slot),
            show_settings
        );
        assert_eq!(selected_slots(&restored), vec![active_slot]);
    }
}

#[test]
fn reset_settings_to_defaults_restores_startup_default_state() {
    let mut app = test_app(["custom.txt"]);
    settings_controller::close_settings(&mut app);

    settings_controller::reset_settings_to_defaults(&mut app);

    assert!(crate::app::app_state::settings_state::showing_settings(
        &app
    ));
    assert_eq!(
        app.state.app_settings.tab_list_position(),
        crate::app::services::settings_store::TabListPosition::Top
    );
    assert_eq!(
        app.state.app_settings.theme_mode(),
        crate::app::services::settings_store::AppThemeMode::Auto
    );
    assert_eq!(app.tab_manager.tabs.as_slice().len(), 1);
    assert_eq!(
        app.tab_manager.tabs.as_slice()[0].buffers.buffer.name,
        "Untitled"
    );
    assert!(crate::app::app_state::workspace::tab_slot_is_settings(
        &app,
        crate::app::app_state::workspace::active_tab_slot_index(&app)
    ));
}

fn test_app<const N: usize>(names: [&str; N]) -> ScratchpadApp {
    test_app_with_tabs(&temp_root(), named_tabs(&names))
}

fn temp_root() -> std::path::PathBuf {
    tempfile::tempdir().expect("create temp app root").keep()
}

fn selected_slots(app: &ScratchpadApp) -> Vec<usize> {
    app.state.workspace_selection.selected_slots().collect()
}

#[test]
fn search_limit_changes_persist_and_restart_an_open_query() {
    use crate::app::services::settings_store::SearchResultLimit;
    let mut app = test_app(["one.txt"]);
    app.open_search();
    app.set_search_query("needle");
    let generation = app.state.search_state.runtime.requested_generation;
    settings_controller::set_search_result_limit(
        &mut app,
        SearchResultLimit::from_matches(250_000),
    );
    assert!(app.state.search_state.runtime.requested_generation > generation);
    let stored = app
        .state
        .persistence
        .settings_store
        .load()
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.search.result_limit,
        SearchResultLimit::from_matches(250_000)
    );
    settings_controller::reset_settings_to_defaults(&mut app);
    assert_eq!(
        app.state.app_settings.search.result_limit,
        SearchResultLimit::Recommended
    );
}

mod appearance {
    use super::{settings_controller, test_app};
    use crate::app::app_state::ScratchpadApp;
    use crate::app::fonts::EditorFontPreset;
    use crate::app::services::settings_store::{AppThemeMode, EditorAppearanceSource};
    use eframe::egui;

    const RED: egui::Color32 = egui::Color32::from_rgb(200, 30, 30);

    fn colors(app: &ScratchpadApp) -> [egui::Color32; 3] {
        let settings = &app.state.app_settings;
        [
            settings.editor_text_color(),
            settings.editor_background_color(),
            settings.editor_text_highlight_color(),
        ]
    }

    /// Settings as the next start would see them.
    fn reloaded(app: &ScratchpadApp) -> ScratchpadApp {
        let stored = app
            .state
            .persistence
            .settings_store
            .load()
            .unwrap()
            .unwrap();
        let mut next = test_app([]);
        crate::app::app_state::settings_state::apply_settings(&mut next, stored);
        next
    }

    #[test]
    fn editing_while_following_the_system_forks_from_what_is_on_screen() {
        let mut app = test_app([]);
        settings_controller::set_editor_appearance_source(&mut app, EditorAppearanceSource::System);
        let font = app.state.app_settings.editor_font_selection();
        let size = app.state.app_settings.font_size();
        let [_, background, highlight] = colors(&app);

        settings_controller::set_editor_text_color(&mut app, RED);

        let settings = &app.state.app_settings;
        assert_eq!(
            settings.editor_appearance_source(),
            EditorAppearanceSource::App
        );
        assert_eq!(settings.theme_mode(), AppThemeMode::Custom);
        assert_eq!(colors(&app), [RED, background, highlight]);
        assert_eq!(settings.font_size(), size);
        assert_eq!(settings.editor_font_selection(), font);
        assert_eq!(colors(&reloaded(&app)), [RED, background, highlight]);
    }

    #[test]
    fn choosing_a_preset_while_following_the_system_keeps_the_desktop_font() {
        let mut app = test_app([]);
        settings_controller::set_editor_appearance_source(&mut app, EditorAppearanceSource::System);
        let font = app.state.app_settings.editor_font_selection();

        settings_controller::set_theme_mode(&mut app, AppThemeMode::Light);

        assert_eq!(app.state.app_settings.theme_mode(), AppThemeMode::Light);
        assert_eq!(app.state.app_settings.editor_font_selection(), font);
    }

    #[test]
    fn returning_to_scratchpad_without_an_edit_restores_the_saved_set() {
        let mut app = test_app([]);
        settings_controller::set_theme_mode(&mut app, AppThemeMode::Dark);
        settings_controller::set_font_size(&mut app, 20.0);
        settings_controller::set_editor_font(&mut app, Some(EditorFontPreset::Serif));
        let saved = colors(&app);

        settings_controller::set_editor_appearance_source(&mut app, EditorAppearanceSource::System);
        settings_controller::set_editor_appearance_source(&mut app, EditorAppearanceSource::App);

        let settings = &app.state.app_settings;
        assert_eq!(settings.theme_mode(), AppThemeMode::Dark);
        assert_eq!(settings.font_size(), 20.0);
        assert_eq!(settings.editor_font(), EditorFontPreset::Serif);
        assert_eq!(colors(&app), saved);
    }

    #[test]
    fn a_swatch_edit_turns_the_preset_into_a_custom_set_that_survives_a_restart() {
        let mut app = test_app([]);
        settings_controller::set_theme_mode(&mut app, AppThemeMode::Light);
        let [text, background, _] = colors(&app);

        settings_controller::set_editor_text_highlight_color(&mut app, RED);

        assert_eq!(app.state.app_settings.theme_mode(), AppThemeMode::Custom);
        assert_eq!(colors(&app), [text, background, RED]);
        let next = reloaded(&app);
        assert_eq!(next.state.app_settings.theme_mode(), AppThemeMode::Custom);
        assert_eq!(colors(&next), [text, background, RED]);
    }

    #[test]
    fn presets_reset_all_three_swatches() {
        let mut app = test_app([]);
        settings_controller::set_theme_mode(&mut app, AppThemeMode::Dark);
        let stock = colors(&app);
        settings_controller::set_editor_background_color(&mut app, RED);
        settings_controller::set_editor_text_highlight_color(&mut app, RED);

        settings_controller::set_theme_mode(&mut app, AppThemeMode::Dark);

        assert_eq!(app.state.app_settings.theme_mode(), AppThemeMode::Dark);
        assert_eq!(colors(&app), stock);
        assert_eq!(
            reloaded(&app).state.app_settings.theme_mode(),
            AppThemeMode::Dark
        );
    }

    #[test]
    fn choosing_custom_keeps_the_preset_colors_on_screen() {
        let mut app = test_app([]);
        settings_controller::set_theme_mode(&mut app, AppThemeMode::Light);
        let light = colors(&app);

        settings_controller::set_theme_mode(&mut app, AppThemeMode::Custom);

        assert_eq!(app.state.app_settings.theme_mode(), AppThemeMode::Custom);
        assert_eq!(colors(&app), light);
    }

    #[test]
    fn system_font_choice_uses_the_desktop_family() {
        let mut app = test_app([]);
        settings_controller::set_editor_font(&mut app, None);

        let selection = app.state.app_settings.editor_font_selection();
        assert_eq!(selection.source, crate::app::fonts::EditorFontSource::Os);
        assert_eq!(
            selection.os_family,
            crate::app::system_appearance::editor_font_family()
        );
    }
}

#[test]
fn opening_settings_places_its_tab_like_a_new_tab() {
    use crate::app::app_state::workspace;
    use crate::app::services::settings_store::NewTabPlacement;

    for (placement, expected_slot) in [
        (NewTabPlacement::Start, 0),
        (NewTabPlacement::End, 3),
        (NewTabPlacement::BeforeSelection, 1),
        (NewTabPlacement::AfterSelection, 2),
    ] {
        let mut app = test_app(["one.txt", "two.txt", "three.txt"]);
        settings_controller::set_new_tab_placement(&mut app, placement);
        settings_controller::close_settings(&mut app);
        app.tab_manager.active_tab_index = 1;
        workspace::select_only_tab_slot(&mut app, 1);

        settings_controller::open_settings(&mut app);

        assert!(
            workspace::tab_slot_is_settings(&app, expected_slot),
            "{placement:?}"
        );
        assert_eq!(workspace::active_tab_slot_index(&app), expected_slot);
    }
}

#[test]
fn reopening_an_open_settings_tab_keeps_its_place() {
    use crate::app::app_state::workspace;
    use crate::app::services::settings_store::NewTabPlacement;

    let mut app = test_app(["one.txt", "two.txt", "three.txt"]);
    settings_controller::set_new_tab_placement(&mut app, NewTabPlacement::Start);
    app.state.settings_tab_index = 2;
    settings_controller::activate_workspace_surface(&mut app);

    settings_controller::open_settings(&mut app);

    assert!(workspace::tab_slot_is_settings(&app, 2));
}

mod heading_colour {
    use super::{settings_controller, test_app};
    use crate::app::services::settings_store::{
        AppSettings, AppThemeMode, DEFAULT_EDITOR_HEADING_COLOR, EditorAppearanceSource,
        LIGHT_EDITOR_HEADING_COLOR, parse_toml_settings,
    };
    use eframe::egui;

    const LIGHT: egui::Color32 = egui::Color32::from_rgb(0x43, 0x76, 0xcd);
    const DARK: egui::Color32 = egui::Color32::from_rgb(0x68, 0x9a, 0xe8);

    fn app_appearance() -> crate::app::app_state::ScratchpadApp {
        let mut app = test_app(["one.txt"]);
        app.state.app_settings.editor.appearance_source = EditorAppearanceSource::App;
        app
    }

    #[test]
    fn presets_set_the_heading_colour() {
        let mut app = app_appearance();
        settings_controller::set_theme_mode(&mut app, AppThemeMode::Light);
        assert_eq!(app.state.app_settings.editor_heading_color(), LIGHT);
        assert_eq!(
            app.state.app_settings.editor.editor_heading_color,
            LIGHT_EDITOR_HEADING_COLOR
        );
        settings_controller::set_theme_mode(&mut app, AppThemeMode::Dark);
        assert_eq!(app.state.app_settings.editor_heading_color(), DARK);
        assert_eq!(
            app.state.app_settings.editor.editor_heading_color,
            DEFAULT_EDITOR_HEADING_COLOR
        );
    }

    #[test]
    fn moving_to_custom_freezes_all_four_swatches() {
        let mut app = app_appearance();
        settings_controller::set_theme_mode(&mut app, AppThemeMode::Light);
        settings_controller::set_editor_text_color(&mut app, egui::Color32::RED);
        let settings = &app.state.app_settings;
        assert_eq!(settings.theme_mode(), AppThemeMode::Custom);
        assert_eq!(
            settings.editor.editor_heading_color,
            LIGHT_EDITOR_HEADING_COLOR
        );
        assert_eq!(settings.editor_heading_color(), LIGHT);

        // Leaving the System appearance freezes what the desktop showed.
        let mut app = app_appearance();
        app.state.app_settings.editor.appearance_source = EditorAppearanceSource::System;
        let shown = app.state.app_settings.editor_heading_color();
        assert!(shown == LIGHT || shown == DARK);
        settings_controller::set_editor_heading_color(&mut app, egui::Color32::GREEN);
        assert_eq!(app.state.app_settings.theme_mode(), AppThemeMode::Custom);
        assert_eq!(
            app.state.app_settings.editor_heading_color(),
            egui::Color32::GREEN
        );
    }

    #[test]
    fn the_heading_swatch_switches_a_preset_to_custom_and_round_trips() {
        let mut app = app_appearance();
        settings_controller::set_theme_mode(&mut app, AppThemeMode::Dark);
        settings_controller::set_editor_heading_color(&mut app, egui::Color32::from_rgb(1, 2, 3));
        let settings = &app.state.app_settings;
        assert_eq!(settings.theme_mode(), AppThemeMode::Custom);
        let text = toml::to_string(settings).unwrap();
        assert!(
            text.contains("editor_heading_color = \"#010203\""),
            "{text}"
        );
        let restored: AppSettings = toml::from_str(&text).unwrap();
        assert_eq!(
            restored.editor_heading_color(),
            egui::Color32::from_rgb(1, 2, 3)
        );
    }

    #[test]
    fn a_settings_file_without_the_key_gets_the_default() {
        let settings = parse_toml_settings("[editor]\ntheme_mode = \"custom\"\n").unwrap();
        assert_eq!(
            settings.editor.editor_heading_color,
            DEFAULT_EDITOR_HEADING_COLOR
        );
        let settings = parse_toml_settings("[editor]\ntheme_mode = \"light\"\n").unwrap();
        assert_eq!(settings.theme_mode(), AppThemeMode::Light);
        assert_eq!(settings.editor_heading_color(), LIGHT);
    }

    /// A settings file under the App appearance, with the stock colours of
    /// `mode` and the heading line `heading` (or none, as before the key).
    fn loaded(mode: &str, heading: Option<&str>) -> crate::app::app_state::ScratchpadApp {
        use crate::app::services::settings_store::{
            DEFAULT_EDITOR_BACKGROUND_COLOR, DEFAULT_EDITOR_TEXT_COLOR,
            DEFAULT_EDITOR_TEXT_HIGHLIGHT_COLOR, LIGHT_EDITOR_BACKGROUND_COLOR,
            LIGHT_EDITOR_TEXT_COLOR,
        };
        let (text, background) = if mode == "light" {
            (LIGHT_EDITOR_TEXT_COLOR, LIGHT_EDITOR_BACKGROUND_COLOR)
        } else {
            (DEFAULT_EDITOR_TEXT_COLOR, DEFAULT_EDITOR_BACKGROUND_COLOR)
        };
        let heading = heading.map_or_else(String::new, |hex| {
            format!("editor_heading_color = \"{hex}\"\n")
        });
        let toml = format!(
            "[editor]\nappearance_source = \"app\"\ntheme_mode = \"{mode}\"\n\
             editor_text_color = \"{text}\"\neditor_background_color = \"{background}\"\n\
             editor_text_highlight_color = \"{DEFAULT_EDITOR_TEXT_HIGHLIGHT_COLOR}\"\n{heading}"
        );
        let settings = parse_toml_settings(&toml).unwrap();
        let mut app = app_appearance();
        crate::app::app_state::settings_state::apply_settings(&mut app, settings);
        app
    }

    #[test]
    fn a_hand_edited_heading_colour_under_a_preset_is_kept_as_custom() {
        for mode in ["light", "dark", "auto"] {
            let app = loaded(mode, Some("#ff0000"));
            let settings = &app.state.app_settings;
            assert_eq!(settings.theme_mode(), AppThemeMode::Custom, "{mode}");
            assert_eq!(
                settings.editor_heading_color(),
                egui::Color32::from_rgb(0xff, 0, 0),
                "{mode}"
            );
        }
    }

    /// Files from before the key (the default heading colour), and files a
    /// preset wrote, load as their preset.
    #[test]
    fn a_stock_or_missing_heading_colour_keeps_the_preset() {
        for (mode, expected) in [
            ("light", AppThemeMode::Light),
            ("dark", AppThemeMode::Dark),
            ("auto", AppThemeMode::Auto),
        ] {
            for heading in [
                None,
                Some(DEFAULT_EDITOR_HEADING_COLOR),
                Some(LIGHT_EDITOR_HEADING_COLOR),
            ] {
                let app = loaded(mode, heading);
                assert_eq!(
                    app.state.app_settings.theme_mode(),
                    expected,
                    "{mode} {heading:?}"
                );
            }
        }
    }
}

/// Each row sets one value (out of range where the setter clamps); the
/// settings file then holds the expected line and reloads to the same
/// settings.
#[test]
fn setters_store_clamped_values_that_the_settings_file_keeps() {
    use crate::app::services::settings_store::{
        FileOpenDisposition as Open, IndentationStyle, SaveFolderMode, StartupSessionBehavior,
        TabDisplayMode, TabListPosition,
    };
    use settings_controller as set;
    use std::path::Path;
    let cases: [(&str, fn(&mut ScratchpadApp)); 14] = [
        ("editor_tab_width = 1", |app| {
            set::set_editor_tab_width(app, 0)
        }),
        ("editor_tab_width = 16", |app| {
            set::set_editor_tab_width(app, 99)
        }),
        ("editor_gutter = 32", |app| set::set_editor_gutter(app, 99)),
        ("indentation_style = \"spaces\"", |app| {
            set::set_indentation_style(app, IndentationStyle::Spaces);
        }),
        ("tab_display = \"tablines\"", |app| {
            set::set_tab_display(app, TabDisplayMode::Tablines);
        }),
        ("file_open_disposition = \"current_tab\"", |app| {
            set::set_file_open_disposition(app, Open::CurrentTab);
        }),
        (
            "startup_session_behavior = \"start_fresh_session\"",
            |app| {
                set::set_startup_session_behavior(app, StartupSessionBehavior::StartFreshSession);
            },
        ),
        ("tab_list_position = \"right\"", |app| {
            set::set_tab_list_position(app, TabListPosition::Right);
        }),
        ("tab_list_auto_hide_delay_seconds = 10.0", |app| {
            set::set_tab_list_auto_hide_delay_seconds(app, 99.0);
        }),
        ("save_folder_mode = \"save_folder\"", |app| {
            set::set_save_folder_mode(app, SaveFolderMode::SaveFolder);
        }),
        ("save_folder = \"/notes\"", |app| {
            set::set_save_folder(app, Some("/notes".into()));
        }),
        ("last_save_folder = \"/notes\"", |app| {
            set::remember_save_folder(app, Path::new("/notes/a.txt"));
        }),
        ("tab_list_width = 360.0", |app| {
            set::set_tab_list_width_from_layout(app, 9e3)
        }),
        ("status_bar_visible = false", |app| {
            set::set_status_bar_visible(app, false)
        }),
    ];
    for (line, set) in cases {
        let mut app = test_app(["one.txt"]);
        set(&mut app);
        let path = crate::app::app_state::settings_state::settings_path(&app);
        let text = std::fs::read_to_string(path).unwrap();
        assert!(text.lines().any(|l| l == line), "{line}\n{text}");
        let stored = app.state.persistence.settings_store.load().unwrap();
        assert!(stored.unwrap() == app.state.app_settings, "{line}: reload");
    }
}

/// Values the setters already hold, or the default when the input is
/// unusable, write no settings file.
#[test]
fn unchanged_or_unusable_values_leave_the_settings_file_alone() {
    use crate::app::services::settings_store::{SearchResultLimit, TabListPosition};
    use std::path::Path;
    let cases: [(&str, fn(&mut ScratchpadApp)); 6] = [
        ("same position", |app| {
            settings_controller::set_tab_list_position(app, TabListPosition::Top);
        }),
        ("same auto-hide", |app| {
            settings_controller::set_auto_hide_tab_list(app, false);
        }),
        ("delay not a number", |app| {
            settings_controller::set_tab_list_auto_hide_delay_seconds(app, f32::NAN);
        }),
        ("width within a pixel", |app| {
            settings_controller::set_tab_list_width_from_layout(app, 184.5);
        }),
        ("bare file name", |app| {
            settings_controller::remember_save_folder(app, Path::new("a.txt"));
        }),
        ("same search limit", |app| {
            settings_controller::set_search_result_limit(app, SearchResultLimit::Recommended);
        }),
    ];
    for (label, set) in cases {
        let mut app = test_app(["one.txt"]);
        let before = app.state.app_settings.clone();
        set(&mut app);
        assert_eq!(app.state.app_settings, before, "{label}");
        assert!(
            app.state
                .persistence
                .settings_store
                .load()
                .unwrap()
                .is_none(),
            "{label}"
        );
    }
    // A folder already remembered is not written again.
    let mut app = test_app(["one.txt"]);
    settings_controller::remember_save_folder(&mut app, Path::new("/notes/a.txt"));
    std::fs::remove_file(crate::app::app_state::settings_state::settings_path(&app)).unwrap();
    settings_controller::remember_save_folder(&mut app, Path::new("/notes/b.txt"));
    assert!(
        app.state
            .persistence
            .settings_store
            .load()
            .unwrap()
            .is_none()
    );
}

#[test]
fn layout_settings_start_a_transition_and_reset_the_tab_list() {
    use crate::app::app_state::frame::chrome_transition_active;
    use crate::app::services::settings_store::TabListPosition;
    let mut app = test_app(["one.txt"]);
    app.state.window.overflow_popup_open = true;
    settings_controller::delay_tab_list_hide(&mut app, std::time::Instant::now());
    settings_controller::set_tab_list_position(&mut app, TabListPosition::Left);
    assert!(chrome_transition_active(&app));
    assert!(
        !app.state.window.overflow_popup_open,
        "vertical closes the overflow popup"
    );
    assert!(!app.state.chrome.vertical_tabs_open());
    assert!(app.tab_manager.pending_scroll_to_active);

    // Auto-hide keeps an open list open, without a hide deadline.
    settings_controller::keep_tab_list_open(&mut app);
    settings_controller::delay_tab_list_hide(&mut app, std::time::Instant::now());
    settings_controller::set_auto_hide_tab_list(&mut app, true);
    assert!(app.state.app_settings.auto_hide_tab_list());
    assert!(app.state.chrome.vertical_tabs_open());
    assert_eq!(app.state.chrome.vertical_tabs_hide_deadline(), None);

    // A new delay drops a pending deadline.
    settings_controller::delay_tab_list_hide(&mut app, std::time::Instant::now());
    settings_controller::set_tab_list_auto_hide_delay_seconds(&mut app, 1.0);
    assert_eq!(app.state.chrome.vertical_tabs_hide_deadline(), None);
    settings_controller::close_tab_list(&mut app);
    assert!(!app.state.chrome.vertical_tabs_open());
}

#[test]
fn toggling_the_tab_list_enables_auto_hide_then_flips_visibility() {
    let mut app = test_app(["one.txt"]);
    let hidden = "Tab list hidden. Press Ctrl+Alt+B to show it.";
    for (step, open, auto_hide, message) in [
        ("first toggle turns auto-hide on", false, true, hidden),
        ("second shows the list", true, true, "Tab list shown."),
        ("third hides it", false, true, hidden),
    ] {
        settings_controller::toggle_tab_list(&mut app);
        assert_eq!(app.state.chrome.vertical_tabs_open(), open, "{step}");
        assert_eq!(
            app.state.app_settings.auto_hide_tab_list(),
            auto_hide,
            "{step}"
        );
        assert_eq!(
            app.state
                .status
                .current
                .as_ref()
                .map(|status| status.text.as_str()),
            Some(message),
            "{step}"
        );
    }
    let stored = app
        .state
        .persistence
        .settings_store
        .load()
        .unwrap()
        .unwrap();
    assert!(stored.workspace.auto_hide_tab_list);
}

#[test]
fn status_bar_changes_wait_for_the_next_frame_unless_already_applied() {
    let ctx = eframe::egui::Context::default();
    let mut app = test_app(["one.txt"]);
    settings_controller::defer_status_bar_visible(&mut app, false, &ctx);
    settings_controller::set_status_bar_visible(&mut app, true);
    assert_eq!(
        app.state.chrome.take_pending_status_bar_visible(),
        None,
        "setting the current value drops the pending change"
    );
    settings_controller::defer_status_bar_visible(&mut app, true, &ctx);
    assert_eq!(app.state.chrome.take_pending_status_bar_visible(), None);
    settings_controller::defer_status_bar_visible(&mut app, false, &ctx);
    assert_eq!(
        app.state.chrome.take_pending_status_bar_visible(),
        Some(false)
    );
}

#[test]
fn an_answered_folder_dialog_sets_the_save_folder() {
    let ctx = eframe::egui::Context::default();
    for (answer, expected) in [
        (Some(std::path::PathBuf::from("/picked")), Some("/picked")),
        (None, None),
    ] {
        let mut app = test_app(["one.txt"]);
        let (tx, rx) = std::sync::mpsc::channel();
        app.state.pending_save_folder_dialog = Some(rx);
        settings_controller::choose_save_folder(&mut app); // one dialog at a time
        settings_controller::poll_save_folder_dialog(&mut app, &ctx);
        assert!(app.state.pending_save_folder_dialog.is_some(), "still open");
        tx.send(answer).unwrap();
        settings_controller::poll_save_folder_dialog(&mut app, &ctx);
        assert!(app.state.pending_save_folder_dialog.is_none());
        assert_eq!(
            app.state.app_settings.workspace.save_folder.as_deref(),
            expected.map(std::path::Path::new)
        );
    }
}

#[test]
fn settings_file_tab_opens_on_the_workspace() {
    let mut app = test_app(["one.txt"]);
    crate::app::app_state::settings_state::persist_settings_now(&mut app).unwrap();
    settings_controller::open_settings(&mut app);
    settings_controller::open_settings_file_tab(&mut app);
    crate::app::app_state::test_support::wait_for_background_io(&mut app);
    assert!(!crate::app::app_state::settings_state::showing_settings(
        &app
    ));
    let path = crate::app::app_state::settings_state::settings_path(&app).to_path_buf();
    assert_eq!(
        app.tab_manager
            .active_tab()
            .and_then(|tab| tab.buffers.buffer.path.clone()),
        Some(path)
    );
}
