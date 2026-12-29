use super::{AppSurface, EncodingMode, ScratchpadApp};
use crate::app::app_state::settings_state;
use crate::app::capacity_metrics::{FramePhase, record_frame_phase};
use crate::app::chrome::{handle_window_resize, show_window_resize_cursor};
use crate::app::diagnostics;
use crate::app::fonts;
use crate::app::platform;
use crate::app::services::file_controller::FileController;
use crate::app::services::settings_store::TabListPosition;
use crate::app::shortcuts;
use crate::app::ui::{callout, dialogs, editor_area, settings, status_bar, tab_strip, transition};
use eframe::egui;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long after a close request another one counts as a new decision, and
/// not as the second click of a double click.
const CLOSE_AGAIN_AFTER: Duration = Duration::from_millis(500);

/// What closing the window does about files that are still being saved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SavesBeforeExit {
    /// The window is not closing, or not waiting for saves.
    #[default]
    None,
    /// Closing waits for them since then.
    Finishing(Instant),
    /// Closing was asked for again: it no longer waits.
    Skipped,
}

impl SavesBeforeExit {
    /// A save needs an answer from the user: the window does not close by itself.
    pub(crate) fn stay_open(&mut self) {
        *self = Self::None;
    }

    pub(crate) fn is_finishing(self) -> bool {
        matches!(self, Self::Finishing(_))
    }

    fn close_requested_again(&mut self) {
        if let Self::Finishing(since) = *self
            && since.elapsed() >= CLOSE_AGAIN_AFTER
        {
            *self = Self::Skipped;
        }
    }
}

/// Opens on the file's encoding. Reopen is the default unless the file cannot be reopened.
pub(crate) fn open_encoding_dialog(app: &mut ScratchpadApp) {
    let (choice, reopenable, bom) = app.tab_manager.active_tab().map_or_else(
        || ("UTF-8".to_owned(), false, false),
        |tab| {
            let buffer = tab.active_buffer();
            (
                buffer.format.encoding_name.clone(),
                buffer.path.is_some() && !buffer.is_dirty,
                buffer.format.has_bom,
            )
        },
    );
    let mode = if reopenable {
        EncodingMode::Reopen
    } else {
        EncodingMode::Save
    };
    app.state.dialogs.encoding.open_with(choice, mode, bom);
}

pub(crate) fn close_encoding_dialog(app: &mut ScratchpadApp) {
    app.state.dialogs.encoding.close();
}

pub(super) fn handle_pending_close_request(app: &mut ScratchpadApp, ctx: &egui::Context) -> bool {
    if !ctx.input(|input| input.viewport().close_requested()) || app.state.window.close_in_progress
    {
        return false;
    }

    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
    request_exit(app, ctx);
    true
}

/// Keep lifecycle work independent of UI delivery. eframe calls this path even
/// when minimized/occluded, without consuming the last visible frame's UI input.
pub(super) fn update_logic(app: &mut ScratchpadApp, ctx: &egui::Context) {
    app.state.search_state.runtime.repaint.bind(ctx);
    crate::app::services::session_manager::poll_session_reset(app);
    crate::app::services::session_manager::start_requested_session(app, ctx);
    crate::app::services::session_manager::poll_storage_health(app);
    app.state.window.lifecycle.update(ctx);
    if handle_pending_close_request(app, ctx) || app.state.window.close_in_progress {
        return;
    }
    app.tab_manager.evict_inactive_tab_state();
    app.poll_file_watcher(ctx);
    FileController::poll_open_file_dialog(app, ctx);
    FileController::poll_save_dialog(app, ctx);
    crate::app::app_state::settings_controller::poll_save_folder_dialog(app, ctx);
    let background_poll_started_at = Instant::now();
    app.poll_background_io(ctx);
    app.maintain_markdown_fence_indexes();
    super::note_titles::maintain(app, ctx);
    app.maintain_save_deltas(ctx);
    app.maintain_saved_text_checks();
    app.maintain_word_counts(ctx);
    crate::app::services::session_manager::poll_close_intents(app);
    if exit_can_go_on(app) {
        app.state.window.exit_after_input = false;
        exit_when_settled(app, ctx);
        if app.state.window.close_in_progress {
            return;
        }
    }
    crate::app::services::session_manager::report_database_notices(app);
    app.apply_pending_broker_launches(ctx);
    record_frame_phase(
        FramePhase::BackgroundPoll,
        background_poll_started_at.elapsed(),
    );
    if maybe_exit_empty_workspace(app, ctx) {
        return;
    }
    crate::app::services::session_manager::maybe_persist_session(app, ctx);
    sync_window_title(app, ctx);
}

pub(super) fn maybe_exit_empty_workspace(app: &mut ScratchpadApp, ctx: &egui::Context) -> bool {
    // Settings counts too. An empty workspace during restore is not a close intent.
    if app.startup_restore_pending() || crate::app::app_state::workspace::total_tab_slots(app) != 0
    {
        app.state.window.empty_workspace_exit_attempted = false;
        return false;
    }
    if !app.state.window.empty_workspace_exit_attempted {
        app.state.window.empty_workspace_exit_attempted = true;
        request_exit(app, ctx);
    }
    // A retryable save error keeps the window open, but must not retry every frame.
    // Explicit window-close requests may retry; opening a tab rearms automatic exit.
    true
}

pub(super) fn prepare_frame(app: &mut ScratchpadApp, ctx: &egui::Context) {
    let started_at = Instant::now();
    app.record_window_state(ctx);
    if handle_window_resize(ctx, platform_capabilities(app).allow_app_resize_grips)
        && app.state.window.overflow_popup_open
    {
        // Rebuild the overflow popup lazily against the resized viewport.
        app.state.window.overflow_popup_open = false;
    }
    handle_dropped_files(app, ctx);
    dialogs::zoom_scrubber::handle_input(ctx, app);
    dialogs::handle_text_history_navigation(ctx, app);
    settings_state::apply_theme_to_context(app, ctx);
    crate::app::ui::widget_ids::configure_debug_options(ctx);
    sync_editor_fonts(app, ctx);
    callout::set_modal_scroll_blocker_active(ctx, modal_callout_open(app));
    transition::set_chrome_transition_active(ctx, chrome_transition_active(app));
    record_frame_phase(FramePhase::Prepare, started_at.elapsed());
}

pub fn prepare_context_before_first_frame(app: &mut ScratchpadApp, ctx: &egui::Context) {
    sync_editor_fonts(app, ctx);
    settings_state::apply_theme_to_context(app, ctx);
    crate::app::ui::widget_ids::configure_debug_options(ctx);
}

pub(super) fn render_frame(app: &mut ScratchpadApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    apply_deferred_layout_settings(app, ctx);
    crate::app::shortcut_tooltips::sync_context(
        ctx,
        app.state.app_settings.platform_profile(),
        &app.state.app_settings.shortcuts,
    );
    let paint_started_at = Instant::now();
    paint_root_background(ui, app.state.app_settings.editor_background_color());
    record_frame_phase(FramePhase::Paint, paint_started_at.elapsed());
    let chrome_started_at = Instant::now();
    render_tab_chrome(app, ui);
    record_frame_phase(FramePhase::Chrome, chrome_started_at.elapsed());
    let active_surface_started_at = Instant::now();
    render_active_surface(app, ui);
    crate::app::ui::tab_drag::finish_drag_frame(ui);
    record_frame_phase(
        FramePhase::ActiveSurface,
        active_surface_started_at.elapsed(),
    );
    let dialogs_started_at = Instant::now();
    dialogs::show_pending_action_modal(ctx, app);
    dialogs::show_encoding_window(ctx, app);
    dialogs::show_text_history_window(ctx, app);
    dialogs::zoom_scrubber::show(ctx, app);
    dialogs::show_status_history_window(ctx, app);
    record_frame_phase(FramePhase::Dialogs, dialogs_started_at.elapsed());
    let shortcuts_started_at = Instant::now();
    shortcuts::handle_shortcuts(app, ctx);
    dialogs::dismiss_text_history(ctx, app);
    record_frame_phase(FramePhase::Shortcuts, shortcuts_started_at.elapsed());
    let finish_started_at = Instant::now();
    finish_frame_transitions(app, ctx);
    show_window_resize_cursor(ctx, platform_capabilities(app).allow_app_resize_grips);
    record_frame_phase(FramePhase::Finish, finish_started_at.elapsed());
}

fn platform_capabilities(app: &ScratchpadApp) -> platform::PlatformCapabilities {
    platform::capabilities(app.state.app_settings.platform_profile())
}

fn render_tab_chrome(app: &mut ScratchpadApp, ui: &mut egui::Ui) {
    if app.state.app_settings.tab_list_position() == TabListPosition::Top {
        tab_strip::show_header(ui, app);
    } else if platform_capabilities(app).allow_app_drag_regions {
        tab_strip::show_top_drag_bar(ui, app);
    }
    if app.state.app_settings.status_bar_visible() {
        status_bar::show_status_bar(ui, app);
    }
    tab_strip::show_bottom_tab_list(ui, app);
    tab_strip::show_vertical_tab_list(ui, app);
}

fn render_active_surface(app: &mut ScratchpadApp, ui: &mut egui::Ui) {
    match app.state.chrome.active_surface() {
        AppSurface::Workspace => editor_area::show_editor(ui, app),
        AppSurface::Settings => settings::show_page(ui, app),
    }
}

fn sync_window_title(app: &mut ScratchpadApp, ctx: &egui::Context) {
    let title = window_title(app);
    if app.state.window.current_title.as_ref() == Some(&title) {
        return;
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
    app.state.window.current_title = Some(title);
}

fn handle_dropped_files(app: &mut ScratchpadApp, ctx: &egui::Context) {
    let paths = ctx.input(|input| dropped_file_paths(&input.raw.dropped_files));
    if paths.is_empty() {
        return;
    }

    FileController::open_paths_async(app, paths);
}

fn persist_with_error_status(app: &mut ScratchpadApp) -> bool {
    match crate::app::services::session_manager::persist_session_now(app) {
        Ok(()) => true,
        Err(error) => {
            let protected = app.state.persistence.session_store.writes_blocked();
            app.state.status.report_session_save_failed(error);
            // The original data is protected; trapping the window cannot repair it.
            protected
        }
    }
}

pub(crate) fn begin_chrome_transition(app: &mut ScratchpadApp) {
    app.state.chrome.transition.begin();
}

pub(crate) fn begin_layout_transition(app: &mut ScratchpadApp) {
    begin_chrome_transition(app);
}

pub(crate) fn chrome_transition_active(app: &ScratchpadApp) -> bool {
    app.state.chrome.transition.is_active()
}

fn modal_callout_open(app: &ScratchpadApp) -> bool {
    // History is a movable live navigator; allow the underlying editor to scroll.
    app.state.dialogs.any_modal_open()
        || crate::app::app_state::workspace::pending_action(app).is_some()
}

fn finish_frame_transitions(app: &mut ScratchpadApp, ctx: &egui::Context) {
    app.state.chrome.transition.finish_frame();
    transition::set_chrome_transition_active(ctx, chrome_transition_active(app));
    if chrome_transition_active(app) {
        ctx.request_repaint();
    }
}

fn apply_deferred_layout_settings(app: &mut ScratchpadApp, ctx: &egui::Context) {
    if ctx.current_pass_index() != 0 {
        return;
    }
    if let Some(visible) = app.state.chrome.take_pending_status_bar_visible() {
        crate::app::app_state::settings_controller::set_status_bar_visible(app, visible);
    }
}

pub(crate) fn estimated_tab_strip_width(app: &ScratchpadApp, spacing: f32) -> f32 {
    let tab_count = crate::app::app_state::workspace::total_tab_slots(app);
    if tab_count > 0 {
        (tab_count as f32
            * crate::app::chrome::tab_button_width(app.state.app_settings.font_size()))
            + ((tab_count.saturating_sub(1)) as f32 * spacing)
    } else {
        0.0
    }
}

fn pending_accepted_input(app: &ScratchpadApp) -> bool {
    app.state.persistence.close_in_flight
        || !app.state.persistence.close_queue.is_empty()
        || app.tab_manager.tabs.as_slice().iter().any(|tab| {
            tab.buffers().any(|buffer| buffer.is_preparing_text())
                || tab
                    .layout
                    .views()
                    .iter()
                    .any(|view| !view.deferred_editor_events.is_empty())
        })
}

/// Whether a close that waited for typed text or for file saves goes on now.
fn exit_can_go_on(app: &mut ScratchpadApp) -> bool {
    let window = &mut app.state.window;
    let mut goes_on = window.exit_after_input;
    if window.saves_before_exit.is_finishing() && app.state.background_io.pending_file_saves() == 0
    {
        // A save that met a changed file asks what to do with it.
        let asks = crate::app::app_state::workspace::pending_action(app).is_some();
        app.state.window.saves_before_exit.stay_open();
        goes_on |= !asks;
    }
    let waits = goes_on && pending_accepted_input(app);
    if waits {
        crate::app::services::session_manager::show_queued_input(app);
    }
    goes_on && !waits
}

/// Closes the window once typed text is applied and files are saved. Asking
/// again while files are being saved closes without waiting for them: their
/// text is kept in the session either way.
pub(crate) fn request_exit(app: &mut ScratchpadApp, ctx: &egui::Context) {
    app.state.window.saves_before_exit.close_requested_again();
    exit_when_settled(app, ctx);
}

/// Whether typed text or file saves are to be finished first; the close then
/// goes on by itself (see [`exit_can_go_on`]).
fn exit_must_wait(app: &mut ScratchpadApp) -> bool {
    if pending_accepted_input(app) {
        crate::app::services::session_manager::show_queued_input(app);
        app.state.window.exit_after_input = true;
        return true;
    }
    let saves = &mut app.state.window.saves_before_exit;
    let waits =
        *saves != SavesBeforeExit::Skipped && app.state.background_io.pending_file_saves() > 0;
    if waits && !saves.is_finishing() {
        *saves = SavesBeforeExit::Finishing(Instant::now());
    }
    waits
}

fn exit_when_settled(app: &mut ScratchpadApp, ctx: &egui::Context) {
    if app.state.persistence.session_reset.is_some() {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        return;
    }
    if app.state.window.close_in_progress {
        return;
    }

    if exit_must_wait(app) {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        ctx.request_repaint();
        return;
    }
    // A close that fails below starts over.
    app.state.window.saves_before_exit = SavesBeforeExit::None;
    app.state.persistence.session_store.set_bulk_stopped(true);
    app.record_window_state(ctx);
    if !settings_let_exit_go_on(app) {
        app.state.persistence.session_store.set_bulk_stopped(false);
        return;
    }

    if persist_with_error_status(app) {
        if !app.state.persistence.session_store.writes_blocked()
            && let Err(cause) = app.state.persistence.session_store.shutdown()
        {
            app.state.status.report_session_save_failed(cause);
            app.state.persistence.session_store.set_bulk_stopped(false);
            return;
        }
        app.state.window.close_in_progress = true;
        // The exit save was completed or deliberately skipped. Drop must not retry it.
        app.state.persistence.persist_session_on_drop = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    } else {
        app.state.persistence.session_store.set_bulk_stopped(false);
    }
}

/// Saves the settings. When that fails the window stays open once, to say so; it must not
/// be impossible to close because of a file that cannot be written.
fn settings_let_exit_go_on(app: &mut ScratchpadApp) -> bool {
    let Err(error) = crate::app::app_state::settings_state::persist_settings_now(app) else {
        app.state.window.settings_stopped_exit = None;
        return true;
    };
    app.state.status.set_status_with_detail(
        crate::app::app_state::StatusSeverity::Error,
        crate::app::app_state::StatusDomain::Settings,
        "Could not save your settings. Close again to close without saving them.",
        error.to_string(),
    );
    let stopped = &mut app.state.window.settings_stopped_exit;
    stopped.get_or_insert_with(Instant::now).elapsed() >= CLOSE_AGAIN_AFTER
}

pub(crate) fn window_title(app: &ScratchpadApp) -> String {
    if crate::app::app_state::settings_state::showing_settings(app) {
        return "Settings - Scratchpad".to_owned();
    }

    if app.tab_manager.tabs.is_empty() {
        return "Scratchpad".to_owned();
    }

    let index = app
        .tab_manager
        .active_tab_index
        .min(app.tab_manager.tabs.len() - 1);
    let tab = &app.tab_manager.tabs[index];
    format!("{} - Scratchpad", tab.active_buffer().name)
}

fn sync_editor_fonts(app: &mut ScratchpadApp, ctx: &egui::Context) {
    let selection = app.state.app_settings.editor_font_selection();
    if app.state.window.applied_editor_font.as_ref() == Some(&selection) {
        return;
    }

    if let Err(error) = fonts::apply_editor_fonts(
        ctx,
        &selection,
        f32::from(app.state.app_settings.editor_tab_width()),
    ) {
        diagnostics::record_warning(
            "apply_editor_font",
            None,
            "app_state::frame",
            format!(
                "Editor font '{}' unavailable; using default fallback: {error}",
                selection.label()
            ),
        );
        app.state.status.set_status_with_detail(
            crate::app::app_state::StatusSeverity::Warning,
            crate::app::app_state::StatusDomain::Settings,
            format!(
                "Could not use editor font '{}'. The bundled fallback is in use.",
                selection.label()
            ),
            error.to_string(),
        );
    }
    clear_editor_layout_caches(app);
    app.state.window.applied_editor_font = Some(selection);
}

fn clear_editor_layout_caches(app: &mut ScratchpadApp) {
    for tab in app.tab_manager.tabs.as_mut_slice() {
        for view in tab.layout.views_mut() {
            view.layout_cache.clear();
            // Display rows and their heights belong to the old font metrics too.
            view.latest_display_snapshot = None;
            view.latest_display_snapshot_revision = None;
        }
    }
}

fn paint_root_background(ui: &egui::Ui, fill: egui::Color32) {
    ui.painter().rect_filled(ui.max_rect(), 0.0, fill);
}

fn dropped_file_paths(dropped_files: &[egui::DroppedFileHandle]) -> Vec<PathBuf> {
    dropped_files
        .iter()
        .map(|file| file.path().to_path_buf())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{dropped_file_paths, egui};
    use std::{path::PathBuf, sync::Arc};

    #[derive(Debug)]
    struct TestDroppedFile(PathBuf);

    impl egui::DroppedFile for TestDroppedFile {
        fn path(&self) -> &std::path::Path {
            &self.0
        }

        fn bytes(&self) -> Result<Vec<u8>, String> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn dropped_file_paths_returns_all_paths() {
        let first = PathBuf::from(r"C:\notes\one.txt");
        let second = PathBuf::from(r"C:\notes\two.txt");
        let dropped_files: Vec<egui::DroppedFileHandle> = vec![
            Arc::new(TestDroppedFile(first.clone())),
            Arc::new(TestDroppedFile(second.clone())),
        ];

        assert_eq!(dropped_file_paths(&dropped_files), vec![first, second]);
    }
}
