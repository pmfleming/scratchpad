use super::{
    AppSettings, AppThemeMode, EditorAppearanceSource, FileController, FileOpenDisposition,
    IndentationStyle, NewTabPlacement, ScratchpadApp, StartupSessionBehavior, TabDisplayMode,
    TabListPosition, sanitize_tab_list_auto_hide_delay_seconds,
};
use crate::app::app_state::{AppSurface, workspace};
use crate::app::domain::TextHistoryBudget;
use crate::app::fonts::EditorFontPreset;
use crate::app::services::settings_store::SaveFolderMode;
use eframe::egui;
use model::{SettingEffects, replace_if_changed};
use std::path::{Path, PathBuf};
use std::time::Instant;

mod model;
#[cfg(test)]
mod tests;

pub(crate) fn persist_settings_or_error(app: &mut ScratchpadApp) {
    if let Err(error) = crate::app::app_state::settings_state::persist_settings_now(app) {
        app.state.status.report_settings_save_failed(error);
    }
}

fn apply_setting_effects(app: &mut ScratchpadApp, changed: bool, effects: SettingEffects) {
    if !changed {
        return;
    }
    if effects.invalidate_font {
        app.state.window.applied_editor_font = None;
    }
    if effects.invalidate_theme {
        app.state.window.applied_theme_preference = None;
    }
    if effects.relayout {
        crate::app::app_state::frame::begin_layout_transition(app);
    }
    if effects.apply_history_budget {
        app.apply_history_budget_to_open_buffers();
    }
    persist_settings_or_error(app);
}

fn reset_tab_list_visibility_state(app: &mut ScratchpadApp, keep_open: bool) {
    app.state.chrome.vertical_tabs.reset_visibility(keep_open);
}

fn clear_tab_list_hide_deadline(app: &mut ScratchpadApp) {
    app.state.chrome.vertical_tabs.clear_hide_deadline();
}

fn set_tab_list_width(app: &mut ScratchpadApp, width: f32) {
    app.state.app_settings.workspace.tab_list_width = width;
    apply_setting_effects(app, true, SettingEffects::RELAYOUT);
}

fn set_settings_surface(app: &mut ScratchpadApp, surface: AppSurface, open: bool) -> bool {
    let changed = crate::app::app_state::settings_state::settings_tab_open(app) != open;
    app.state.settings_tab_index = app
        .state
        .settings_tab_index
        .min(app.tab_manager.tabs.as_slice().len());
    app.state.app_settings.ui.settings_tab_open = open;
    let surface_changed = app.state.chrome.set_active_surface(surface);
    if surface_changed {
        app.tab_manager.mark_session_dirty();
    }
    crate::app::app_state::workspace::ensure_active_tab_slot_selected(app);
    app.tab_manager.pending_scroll_to_active = true;
    changed
}

pub(crate) fn set_editor_appearance_source(
    app: &mut ScratchpadApp,
    source: EditorAppearanceSource,
) {
    let changed = app.state.app_settings.set_editor_appearance_source(source);
    apply_setting_effects(app, changed, SettingEffects::FONT_AND_THEME);
}

/// Every appearance control edits the Scratchpad set. While following the
/// system, the first edit copies what is on screen into that set before
/// applying, so only the edited value changes.
fn edit_appearance(
    app: &mut ScratchpadApp,
    effects: SettingEffects,
    edit: impl FnOnce(&mut AppSettings) -> bool,
) {
    let settings = &mut app.state.app_settings;
    let forked = settings.adopt_resolved_appearance();
    let changed = edit(settings);
    let effects = if forked {
        SettingEffects {
            invalidate_theme: true,
            ..effects
        }
    } else {
        effects
    };
    apply_setting_effects(app, forked || changed, effects);
}

pub(crate) fn set_font_size(app: &mut ScratchpadApp, font_size: f32) {
    edit_appearance(app, SettingEffects::PERSIST_ONLY, |settings| {
        settings.set_font_size(font_size)
    });
}

/// `None` selects the desktop's font.
pub(crate) fn set_editor_font(app: &mut ScratchpadApp, choice: Option<EditorFontPreset>) {
    edit_appearance(app, SettingEffects::FONT, |settings| {
        settings.set_editor_font(choice)
    });
}

pub(crate) fn set_word_wrap(app: &mut ScratchpadApp, enabled: bool) {
    let changed = app.state.app_settings.set_word_wrap(enabled);
    apply_setting_effects(app, changed, SettingEffects::PERSIST_ONLY);
}

pub(crate) fn set_show_unsaved_changes(app: &mut ScratchpadApp, enabled: bool) {
    let changed = replace_if_changed(
        &mut app.state.app_settings.editor.show_unsaved_changes,
        enabled,
    );
    if changed {
        app.apply_show_unsaved_changes(enabled);
    }
    apply_setting_effects(app, changed, SettingEffects::PERSIST_ONLY);
}

pub(crate) fn set_show_word_count(app: &mut ScratchpadApp, enabled: bool) {
    let changed = replace_if_changed(&mut app.state.app_settings.editor.show_word_count, enabled);
    if changed && !enabled {
        app.state.background_io.word_counts.clear();
    }
    apply_setting_effects(app, changed, SettingEffects::PERSIST_ONLY);
}

pub(crate) fn set_editor_gutter(app: &mut ScratchpadApp, gutter: u8) {
    let changed = app.state.app_settings.set_editor_gutter(gutter);
    apply_setting_effects(app, changed, SettingEffects::PERSIST_ONLY);
}

pub(crate) fn set_editor_tab_width(app: &mut ScratchpadApp, tab_width: u8) {
    let changed = app.state.app_settings.set_editor_tab_width(tab_width);
    apply_setting_effects(app, changed, SettingEffects::FONT);
}

pub(crate) fn set_indentation_style(app: &mut ScratchpadApp, style: IndentationStyle) {
    let changed = app.state.app_settings.set_indentation_style(style);
    apply_setting_effects(app, changed, SettingEffects::PERSIST_ONLY);
}

pub(crate) fn set_tab_display(app: &mut ScratchpadApp, mode: TabDisplayMode) {
    let changed = app.state.app_settings.set_tab_display(mode);
    apply_setting_effects(app, changed, SettingEffects::PERSIST_ONLY);
}

pub(crate) fn set_theme_mode(app: &mut ScratchpadApp, theme_mode: AppThemeMode) {
    edit_appearance(app, SettingEffects::THEME, |settings| {
        settings.set_theme_mode(theme_mode)
    });
}

// Swatch edits switch a preset to Custom, starting from the colors on screen.
// The window theme follows the resolved background each frame.
pub(crate) fn set_editor_text_color(app: &mut ScratchpadApp, color: egui::Color32) {
    edit_appearance(app, SettingEffects::PERSIST_ONLY, |settings| {
        settings.freeze_palette() | settings.set_editor_text_color(color)
    });
}

pub(crate) fn set_editor_background_color(app: &mut ScratchpadApp, color: egui::Color32) {
    edit_appearance(app, SettingEffects::PERSIST_ONLY, |settings| {
        settings.freeze_palette() | settings.set_editor_background_color(color)
    });
}

pub(crate) fn set_editor_text_highlight_color(app: &mut ScratchpadApp, color: egui::Color32) {
    edit_appearance(app, SettingEffects::PERSIST_ONLY, |settings| {
        settings.freeze_palette() | settings.set_editor_text_highlight_color(color)
    });
}

pub(crate) fn set_editor_heading_color(app: &mut ScratchpadApp, color: egui::Color32) {
    edit_appearance(app, SettingEffects::PERSIST_ONLY, |settings| {
        settings.freeze_palette() | settings.set_editor_heading_color(color)
    });
}

pub(crate) fn set_tab_list_position(app: &mut ScratchpadApp, position: TabListPosition) {
    if app.state.app_settings.workspace.tab_list_position == position {
        return;
    }

    app.state.app_settings.workspace.tab_list_position = position;
    reset_tab_list_visibility_state(app, false);
    if position.is_vertical() {
        app.state.window.overflow_popup_open = false;
    }
    app.tab_manager.pending_scroll_to_active = true;
    apply_setting_effects(app, true, SettingEffects::RELAYOUT);
}

pub(crate) fn set_file_open_disposition(app: &mut ScratchpadApp, disposition: FileOpenDisposition) {
    let changed = app
        .state
        .app_settings
        .set_file_open_disposition(disposition);
    apply_setting_effects(app, changed, SettingEffects::PERSIST_ONLY);
}

pub(crate) fn set_new_tab_placement(app: &mut ScratchpadApp, placement: NewTabPlacement) {
    let changed = app.state.app_settings.set_new_tab_placement(placement);
    apply_setting_effects(app, changed, SettingEffects::PERSIST_ONLY);
}

pub(crate) fn set_new_tab_button(
    app: &mut ScratchpadApp,
    button: crate::app::services::settings_store::NewTabButton,
) {
    let changed = replace_if_changed(&mut app.state.app_settings.workspace.new_tab_button, button);
    apply_setting_effects(app, changed, SettingEffects::PERSIST_ONLY);
}

pub(crate) fn set_startup_session_behavior(
    app: &mut ScratchpadApp,
    behavior: StartupSessionBehavior,
) {
    let changed = app
        .state
        .app_settings
        .set_startup_session_behavior(behavior);
    apply_setting_effects(app, changed, SettingEffects::PERSIST_ONLY);
}

pub(crate) fn set_auto_hide_tab_list(app: &mut ScratchpadApp, enabled: bool) {
    if app.state.app_settings.workspace.auto_hide_tab_list == enabled {
        return;
    }

    app.state.app_settings.workspace.auto_hide_tab_list = enabled;
    reset_tab_list_visibility_state(app, enabled && app.state.chrome.vertical_tabs_open());
    apply_setting_effects(app, true, SettingEffects::RELAYOUT);
}

pub(crate) fn set_tab_list_auto_hide_delay_seconds(app: &mut ScratchpadApp, seconds: f32) {
    let next = sanitize_tab_list_auto_hide_delay_seconds(seconds);
    if (app
        .state
        .app_settings
        .workspace
        .tab_list_auto_hide_delay_seconds
        - next)
        .abs()
        < f32::EPSILON
    {
        return;
    }

    app.state
        .app_settings
        .workspace
        .tab_list_auto_hide_delay_seconds = next;
    clear_tab_list_hide_deadline(app);
    persist_settings_or_error(app);
}

pub(crate) fn set_recent_files_enabled(app: &mut ScratchpadApp, enabled: bool) {
    let changed = replace_if_changed(
        &mut app.state.app_settings.workspace.recent_files_enabled,
        enabled,
    );
    apply_setting_effects(app, changed, SettingEffects::PERSIST_ONLY);
}

pub(crate) fn set_save_folder_mode(app: &mut ScratchpadApp, mode: SaveFolderMode) {
    let changed = replace_if_changed(&mut app.state.app_settings.workspace.save_folder_mode, mode);
    apply_setting_effects(app, changed, SettingEffects::PERSIST_ONLY);
}

/// `None` resets the save folder to the OS Documents folder.
pub(crate) fn set_save_folder(app: &mut ScratchpadApp, folder: Option<PathBuf>) {
    let changed = replace_if_changed(&mut app.state.app_settings.workspace.save_folder, folder);
    apply_setting_effects(app, changed, SettingEffects::PERSIST_ONLY);
}

/// Records the folder of a path chosen in a save dialog, for "Last used folder".
pub(crate) fn remember_save_folder(app: &mut ScratchpadApp, saved_path: &Path) {
    let Some(folder) = saved_path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    else {
        return;
    };
    let workspace = &mut app.state.app_settings.workspace;
    if workspace.last_save_folder.as_deref() == Some(folder) {
        return;
    }
    workspace.last_save_folder = Some(folder.to_path_buf());
    apply_setting_effects(app, true, SettingEffects::PERSIST_ONLY);
}

/// Opens a folder picker for the save folder on its own thread.
pub(crate) fn choose_save_folder(app: &mut ScratchpadApp) {
    if app.state.pending_save_folder_dialog.is_some() {
        return;
    }
    let start = app.state.app_settings.workspace.save_folder.clone();
    match crate::app::platform_file::spawn_pick_folder(
        "Choose Save Folder - Scratchpad",
        start.into_iter().collect(),
    ) {
        Ok(rx) => app.state.pending_save_folder_dialog = Some(rx),
        Err(error) => app.state.status.set_status_with_detail(
            crate::app::app_state::StatusSeverity::Error,
            crate::app::app_state::StatusDomain::File,
            "Could not open the folder dialog.",
            error.to_string(),
        ),
    }
}

pub(crate) fn poll_save_folder_dialog(app: &mut ScratchpadApp, ctx: &egui::Context) {
    let Some((_, answer)) = crate::app::platform_file::take_closed_dialog(
        &mut app.state.pending_save_folder_dialog,
        |rx| rx,
        ctx,
    ) else {
        return;
    };
    if let Some(folder) = answer {
        set_save_folder(app, Some(folder));
    }
}

pub(crate) fn set_status_bar_visible(app: &mut ScratchpadApp, visible: bool) {
    if app.state.app_settings.ui.status_bar_visible == visible {
        app.state.chrome.clear_pending_status_bar_visible();
        return;
    }

    app.state.app_settings.ui.status_bar_visible = visible;
    apply_setting_effects(app, true, SettingEffects::RELAYOUT);
}

pub(crate) fn defer_status_bar_visible(
    app: &mut ScratchpadApp,
    visible: bool,
    ctx: &egui::Context,
) {
    if app
        .state
        .chrome
        .defer_status_bar_visible(app.state.app_settings.ui.status_bar_visible, visible)
    {
        ctx.request_repaint();
    }
}

pub(crate) fn set_history_budget(app: &mut ScratchpadApp, budget: TextHistoryBudget) {
    let changed = app.state.app_settings.set_history_budget(budget);
    apply_setting_effects(app, changed, SettingEffects::HISTORY_BUDGET);
}

pub(crate) fn set_tab_list_width_from_layout(app: &mut ScratchpadApp, width: f32) {
    let next = width.clamp(
        ScratchpadApp::VERTICAL_TAB_LIST_MIN_WIDTH,
        ScratchpadApp::VERTICAL_TAB_LIST_MAX_WIDTH,
    );
    if (app.state.app_settings.workspace.tab_list_width - next).abs() < 1.0 {
        return;
    }

    set_tab_list_width(app, next);
}

pub(crate) fn open_settings(app: &mut ScratchpadApp) {
    open_settings_with_tab_selection(app, false);
}

pub(crate) fn open_settings_preserving_tab_selection(app: &mut ScratchpadApp) {
    open_settings_with_tab_selection(app, true);
}

fn open_settings_with_tab_selection(app: &mut ScratchpadApp, preserve_tab_selection: bool) {
    app.reload_settings_before_workspace_change();
    crate::app::app_state::frame::begin_layout_transition(app);
    if !crate::app::app_state::settings_state::settings_tab_open(app) {
        app.state.settings_preview_quote_index = (app.state.settings_preview_quote_index + 1)
            % crate::app::ui::settings::PREVIEW_QUOTES.len();
        // Opening Settings adds a tab, so it follows "Place new files" too.
        app.state.settings_tab_index =
            crate::app::app_state::workspace::lifecycle::new_tab_insert_index(app);
    }
    if set_settings_surface(app, AppSurface::Settings, true) {
        persist_settings_or_error(app);
    }
    if !preserve_tab_selection {
        crate::app::app_state::workspace::select_only_tab_slot(
            app,
            crate::app::app_state::workspace::active_tab_slot_index(app),
        );
    }
}

pub(crate) fn open_settings_file_tab(app: &mut ScratchpadApp) {
    let path = crate::app::app_state::settings_state::settings_path(app).to_path_buf();
    activate_workspace_surface(app);
    FileController::open_paths_async(app, vec![path]);
}

pub(crate) fn close_settings(app: &mut ScratchpadApp) {
    crate::app::app_state::frame::begin_layout_transition(app);
    if set_settings_surface(app, AppSurface::Workspace, false) {
        persist_settings_or_error(app);
    }
    crate::app::app_state::workspace::select_only_tab_slot(
        app,
        crate::app::app_state::workspace::active_tab_slot_index(app),
    );
    workspace::request_focus_for_active_view(app);
}

pub(crate) fn reset_settings_to_defaults(app: &mut ScratchpadApp) {
    app.initialize_default_workspace_tabs();
    crate::app::app_state::settings_state::apply_settings(app, AppSettings::default());
    if crate::app::app_state::settings_state::settings_tab_open(app) {
        app.state.chrome.set_active_surface(AppSurface::Settings);
    }
    app.state.window.applied_editor_font = None;
    crate::app::app_state::workspace::select_only_tab_slot(
        app,
        crate::app::app_state::workspace::active_tab_slot_index(app),
    );
    crate::app::app_state::workspace::request_session_persist(app);
    match crate::app::app_state::settings_state::persist_settings_now(app) {
        Ok(()) => app.state.status.set_info_status_in_domain(
            crate::app::app_state::StatusDomain::Settings,
            "Settings reset to defaults.",
        ),
        Err(error) => app.state.status.report_settings_save_failed(error),
    }
}

pub(crate) fn activate_workspace_surface(app: &mut ScratchpadApp) {
    if app.state.chrome.active_surface() == AppSurface::Workspace {
        return;
    }
    if app.state.chrome.activate_workspace_surface() {
        app.tab_manager.mark_session_dirty();
    }
}

pub(crate) fn keep_tab_list_open(app: &mut ScratchpadApp) {
    reset_tab_list_visibility_state(app, true);
}

pub(crate) fn delay_tab_list_hide(app: &mut ScratchpadApp, now: Instant) {
    app.state
        .chrome
        .vertical_tabs
        .delay_hide(now, app.state.app_settings.tab_list_auto_hide_delay());
}

pub(crate) fn close_tab_list(app: &mut ScratchpadApp) {
    reset_tab_list_visibility_state(app, false);
}

pub(crate) fn toggle_tab_list(app: &mut ScratchpadApp) {
    if !app.state.app_settings.auto_hide_tab_list() {
        app.state.app_settings.workspace.auto_hide_tab_list = true;
        reset_tab_list_visibility_state(app, false);
        crate::app::app_state::frame::begin_layout_transition(app);
        persist_settings_or_error(app);
        app.state.status.set_info_status_in_domain(
            crate::app::app_state::StatusDomain::Layout,
            "Tab list hidden. Press Ctrl+Alt+B to show it.",
        );
        return;
    }

    let open = !app.state.chrome.vertical_tabs_open();
    reset_tab_list_visibility_state(app, open);
    crate::app::app_state::frame::begin_layout_transition(app);
    app.state.status.set_info_status_in_domain(
        crate::app::app_state::StatusDomain::Layout,
        if open {
            "Tab list shown."
        } else {
            "Tab list hidden. Press Ctrl+Alt+B to show it."
        },
    );
}

pub(crate) fn reset_history_cache_to_recommended(app: &mut ScratchpadApp) {
    app.state.app_settings.reset_history_budget_to_auto();
    apply_setting_effects(app, true, SettingEffects::HISTORY_BUDGET);
}

pub(crate) fn set_search_result_limit(
    app: &mut ScratchpadApp,
    value: crate::app::services::settings_store::SearchResultLimit,
) {
    if app.state.app_settings.search.result_limit == value {
        return;
    }
    app.state.app_settings.search.result_limit = value;
    crate::app::app_state::search_state::runtime::mark_search_dirty(app);
    crate::app::app_state::search_state::runtime::refresh_search_state(app);
    persist_settings_or_error(app);
}

pub(crate) fn set_search_include_file_names(app: &mut ScratchpadApp, include: bool) {
    if replace_if_changed(
        &mut app.state.app_settings.search.include_file_names,
        include,
    ) {
        crate::app::app_state::search_state::runtime::mark_search_dirty(app);
        crate::app::app_state::search_state::runtime::refresh_search_state(app);
        persist_settings_or_error(app);
    }
}
