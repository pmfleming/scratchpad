mod egui_warning;
mod log_file;
mod model;
mod repeats;
#[cfg(test)]
mod tests;
pub mod window_trace;

use egui_warning::{
    extract_hexes, is_egui_target, is_egui_warning_message, should_capture_log_record,
    widget_rect_changed_fingerprint,
};
pub(crate) use model::AppDiagnosticKind;
use model::{AppDiagnostic, TrackedWidget};

use eframe::egui;
use log::{Level, LevelFilter, Log, Metadata, Record};
use std::collections::{HashMap, HashSet, VecDeque};
use std::panic;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const ERROR_LOG_NAME: &str = "error.log";
const RECENT_CONFLICT_LIMIT: usize = 256;

static DIAGNOSTICS: OnceLock<Mutex<DiagnosticsState>> = OnceLock::new();
static LOGGER: AppDiagnosticsLogger = AppDiagnosticsLogger;
static LOGGER_INSTALLED: OnceLock<()> = OnceLock::new();
static PANIC_HOOK_INSTALLED: OnceLock<()> = OnceLock::new();

#[derive(Debug)]
struct DiagnosticsState {
    log_path: PathBuf,
    frame: u64,
    pass_index: usize,
    seen_ids: HashMap<String, TrackedWidget>,
    prev_pass: HashMap<String, TrackedWidget>,
    current_pass: HashMap<String, TrackedWidget>,
    recent_conflicts: HashSet<String>,
    recent_conflict_order: VecDeque<String>,
    repeats: repeats::Repeats,
    last_write_error: Option<String>,
}

impl DiagnosticsState {
    fn new(log_path: PathBuf) -> Self {
        Self {
            log_path,
            frame: 0,
            pass_index: 0,
            seen_ids: HashMap::new(),
            prev_pass: HashMap::new(),
            current_pass: HashMap::new(),
            recent_conflicts: HashSet::new(),
            recent_conflict_order: VecDeque::new(),
            repeats: repeats::Repeats::default(),
            last_write_error: None,
        }
    }

    fn reconfigure(&mut self, log_path: PathBuf) {
        if self.log_path != log_path {
            self.log_path = log_path;
            self.seen_ids.clear();
            self.prev_pass.clear();
            self.current_pass.clear();
            self.recent_conflicts.clear();
            self.recent_conflict_order.clear();
            self.repeats = repeats::Repeats::default();
            self.last_write_error = None;
        }
    }

    fn begin_frame(&mut self) {
        self.frame = self.frame.saturating_add(1);
        self.pass_index = 0;
        self.seen_ids.clear();
        self.prev_pass.clear();
        self.current_pass.clear();
    }

    fn begin_pass(&mut self, pass_index: usize) {
        self.pass_index = pass_index;
        if pass_index == 0 {
            self.begin_frame();
            return;
        }

        self.prev_pass = std::mem::take(&mut self.current_pass);
        self.seen_ids.clear();
    }

    fn track_widget(
        &mut self,
        id: String,
        short_hex: String,
        rect: String,
        kind: &'static str,
        location: String,
        parent_ui_id: Option<String>,
    ) {
        let current = TrackedWidget {
            kind: kind.to_owned(),
            rect,
            location,
            pass_index: self.pass_index,
            parent_ui_id,
        };

        self.current_pass.insert(short_hex, current.clone());

        if let Some(previous) = self.seen_ids.get(&id).cloned() {
            let fingerprint = format!(
                "{}|{}|{}|{}|{}",
                id, previous.kind, previous.rect, current.kind, current.rect
            );
            if self.mark_conflict_reported(fingerprint) {
                let diagnostic = AppDiagnostic::new(
                    AppDiagnosticKind::EguiIdConflict,
                    format!(
                        "duplicate egui id tracked: previous_kind={} current_kind={}",
                        previous.kind, current.kind
                    ),
                )
                .with_source("widget_ids::track")
                .with_widget_id(id.clone())
                .with_rect(format!(
                    "previous={} current={}",
                    previous.rect, current.rect
                ))
                .with_details([
                    (
                        "previous_parent_ui_id",
                        detail_or_unknown(previous.parent_ui_id.as_deref()),
                    ),
                    (
                        "current_parent_ui_id",
                        detail_or_unknown(current.parent_ui_id.as_deref()),
                    ),
                    ("previous_pass", previous.pass_index.to_string()),
                    ("current_pass", current.pass_index.to_string()),
                ])
                .with_frame(self.frame);
                self.append_diagnostic(&diagnostic);
            }
        } else {
            self.seen_ids.insert(id, current);
        }
    }

    fn log_record(&mut self, level: Level, target: &str, message: String) {
        let kind = if is_egui_target(target) || is_egui_warning_message(&message) {
            AppDiagnosticKind::EguiWarning
        } else {
            AppDiagnosticKind::Other
        };
        let mut diagnostic = AppDiagnostic::new(kind, message.clone())
            .with_source(format!("log::{level}:{target}"))
            .with_frame(self.frame);

        if diagnostic.kind == AppDiagnosticKind::EguiWarning && is_changed_id_warning(&message) {
            let prev_sites =
                self.resolve_sites(extract_hexes(&message, "prev ids: [", "]"), &self.prev_pass);
            let new_sites = self.resolve_sites(
                extract_hexes(&message, "new ids: [", "]"),
                &self.current_pass,
            );
            insert_sites_detail(&mut diagnostic, "prev_site", &prev_sites);
            insert_sites_detail(&mut diagnostic, "new_site", &new_sites);

            let fingerprint = widget_rect_changed_fingerprint(&message, &prev_sites, &new_sites);
            if !self.mark_conflict_reported(fingerprint) {
                return;
            }
        }

        self.record(diagnostic);
    }

    fn resolve_sites(
        &self,
        hexes: Vec<String>,
        pass: &HashMap<String, TrackedWidget>,
    ) -> Vec<String> {
        hexes
            .into_iter()
            .filter_map(|hex| {
                pass.get(&hex).map(|widget| {
                    let parent = widget.parent_ui_id.as_deref().unwrap_or("<unknown_parent>");
                    format!(
                        "{} {} {} pass={} parent_ui_id={}",
                        hex, widget.location, widget.kind, widget.pass_index, parent
                    )
                })
            })
            .collect()
    }

    fn log_panic(&mut self, message: String) {
        let diagnostic = AppDiagnostic::new(AppDiagnosticKind::Panic, message)
            .with_source("panic_hook")
            .with_frame(self.frame);
        self.append_diagnostic(&diagnostic);
    }

    fn append_session_header(&mut self) {
        let diagnostic = AppDiagnostic::new(
            AppDiagnosticKind::SessionStarted,
            format!(
                "Scratchpad session started; version={}; profile={}; os={}; eframe={}",
                env!("CARGO_PKG_VERSION"),
                if cfg!(debug_assertions) {
                    "debug"
                } else {
                    "release"
                },
                std::env::consts::OS,
                option_env!("SCRATCHPAD_EFRAME_VERSION").unwrap_or("unknown")
            ),
        );
        self.append_diagnostic(&diagnostic);
    }

    /// Writes `diagnostic`, unless it only repeats one that was written.
    fn record(&mut self, diagnostic: AppDiagnostic) {
        match self.repeats.count(&diagnostic, Instant::now()) {
            None => {}
            Some(1) => self.append_diagnostic(&diagnostic),
            Some(times) => {
                let times = [("times", times.to_string())];
                self.append_diagnostic(&diagnostic.with_details(times));
            }
        }
    }

    fn append_diagnostic(&mut self, diagnostic: &AppDiagnostic) {
        match log_file::append(&self.log_path, diagnostic) {
            Ok(()) => self.last_write_error = None,
            Err(error) => self.last_write_error = Some(error.to_string()),
        }
    }

    fn mark_conflict_reported(&mut self, fingerprint: String) -> bool {
        if self.recent_conflicts.contains(&fingerprint) {
            return false;
        }
        self.recent_conflicts.insert(fingerprint.clone());
        self.recent_conflict_order.push_back(fingerprint);
        while self.recent_conflict_order.len() > RECENT_CONFLICT_LIMIT {
            if let Some(oldest) = self.recent_conflict_order.pop_front() {
                self.recent_conflicts.remove(&oldest);
            }
        }
        true
    }
}

fn is_changed_id_warning(message: &str) -> bool {
    message.starts_with("Widget rect ") && message.contains("changed id between passes")
}

fn insert_sites_detail(diagnostic: &mut AppDiagnostic, key: &str, sites: &[String]) {
    if !sites.is_empty() {
        diagnostic.details.insert(key.to_owned(), sites.join(" | "));
    }
}

fn detail_or_unknown(value: Option<&str>) -> String {
    value.unwrap_or("<unknown>").to_owned()
}

pub(crate) fn error_log_path(root: &Path) -> PathBuf {
    root.join(ERROR_LOG_NAME)
}

pub(crate) fn initialize(log_path: PathBuf) {
    let diagnostics =
        DIAGNOSTICS.get_or_init(|| Mutex::new(DiagnosticsState::new(log_path.clone())));
    if let Ok(mut state) = diagnostics.lock() {
        state.reconfigure(log_path);
        state.append_session_header();
    }
    install_logger();
    install_panic_hook();
}

pub(crate) fn begin_pass(pass_index: usize) {
    with_state(|state| state.begin_pass(pass_index));
}

pub(crate) fn track_widget_id(
    id: egui::Id,
    rect: egui::Rect,
    kind: &'static str,
    location: &'static std::panic::Location<'static>,
    parent_ui_id: Option<egui::Id>,
) {
    let id_str = format!("{:016X}", id.value());
    let short_hex = id.short_debug_format();
    let rect_str = format!("{rect:?}");
    let loc_str = format!("{}:{}", location.file(), location.line());
    let parent_ui_id = parent_ui_id.map(|id| format!("{:016X}", id.value()));
    with_state(|state| {
        state.track_widget(id_str, short_hex, rect_str, kind, loc_str, parent_ui_id);
    });
}

pub(crate) fn record_io_error(
    operation: &'static str,
    path: Option<&Path>,
    source: &'static str,
    error: &dyn std::fmt::Display,
) {
    record_diagnostic(build_io_diagnostic(
        operation,
        path,
        source,
        error.to_string(),
        std::iter::empty(),
    ));
}

pub(crate) fn record_io_error_with_details(
    operation: &'static str,
    path: Option<&Path>,
    source: &'static str,
    error: &dyn std::fmt::Display,
    details: impl IntoIterator<Item = (&'static str, String)>,
) {
    record_diagnostic(build_io_diagnostic(
        operation,
        path,
        source,
        error.to_string(),
        details,
    ));
}

pub(crate) fn record_warning(
    operation: &'static str,
    path: Option<&Path>,
    source: &'static str,
    message: impl Into<String>,
) {
    let mut diagnostic = AppDiagnostic::new(AppDiagnosticKind::Other, message)
        .with_source(source)
        .with_operation(operation);
    if let Some(path) = path {
        diagnostic = diagnostic.with_path(path);
    }
    record_diagnostic(diagnostic);
}

pub(crate) fn record_background_failure(
    operation: &'static str,
    source: &'static str,
    message: impl Into<String>,
    details: impl IntoIterator<Item = (&'static str, String)>,
) {
    record_diagnostic(
        AppDiagnostic::new(AppDiagnosticKind::Other, message)
            .with_source(source)
            .with_operation(operation)
            .with_details(details),
    );
}

fn build_io_diagnostic(
    operation: &'static str,
    path: Option<&Path>,
    source: &'static str,
    message: String,
    details: impl IntoIterator<Item = (&'static str, String)>,
) -> AppDiagnostic {
    let mut diagnostic = AppDiagnostic::new(AppDiagnosticKind::Io, message)
        .with_source(source)
        .with_operation(operation)
        .with_details(details);
    if let Some(path) = path {
        diagnostic = diagnostic.with_path(path);
    }
    diagnostic
}

fn record_diagnostic(diagnostic: AppDiagnostic) {
    with_state(|state| {
        let diagnostic = diagnostic.with_frame(state.frame);
        state.record(diagnostic);
    });
}

fn install_logger() {
    LOGGER_INSTALLED.get_or_init(|| {
        if log::set_logger(&LOGGER).is_ok() {
            log::set_max_level(if window_trace::enabled() {
                LevelFilter::Trace
            } else {
                LevelFilter::Warn
            });
        }
    });
}

fn install_panic_hook() {
    PANIC_HOOK_INSTALLED.get_or_init(|| {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            let message = panic_message(info);
            with_state(|state| state.log_panic(message));
            previous(info);
        }));
    });
}

fn with_state(action: impl FnOnce(&mut DiagnosticsState)) {
    if let Some(diagnostics) = DIAGNOSTICS.get()
        && let Ok(mut state) = diagnostics.lock()
    {
        action(&mut state);
    }
}

fn timestamp_now() -> String {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => format!("{}.{:03}Z", duration.as_secs(), duration.subsec_millis()),
        Err(_) => "0.000Z".to_owned(),
    }
}

fn panic_message(info: &panic::PanicHookInfo<'_>) -> String {
    let payload = info
        .payload()
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| info.payload().downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic payload is not a string".to_owned());
    let location = info.location().map_or_else(
        || "unknown location".to_owned(),
        |location| format!("{}:{}", location.file(), location.line()),
    );
    let thread = std::thread::current()
        .name()
        .unwrap_or("unnamed")
        .to_owned();
    format!("thread={thread}; location={location}; message={payload}")
}

#[cfg(test)]
thread_local! {
    static TEST_EGUI_WARNINGS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(crate) fn take_test_egui_warnings() -> Vec<String> {
    install_logger();
    TEST_EGUI_WARNINGS.with(|warnings| std::mem::take(&mut *warnings.borrow_mut()))
}

struct AppDiagnosticsLogger;

impl Log for AppDiagnosticsLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= Level::Warn || window_trace::captures(metadata.target())
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        if window_trace::captures(record.target()) {
            window_trace::record(record);
        }
        if record.level() > Level::Warn {
            return;
        }
        let message = record.args().to_string();
        #[cfg(test)]
        if record.target().starts_with("egui") {
            TEST_EGUI_WARNINGS.with(|warnings| warnings.borrow_mut().push(message.clone()));
        }
        if !should_capture_log_record(record.metadata(), &message) {
            return;
        }
        with_state(|state| state.log_record(record.level(), record.target(), message));
    }

    fn flush(&self) {}
}
