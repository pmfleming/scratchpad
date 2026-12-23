use super::{
    AppDiagnostic, AppDiagnosticKind, DiagnosticsState, ERROR_LOG_NAME, build_io_diagnostic,
    extract_hexes,
    log_file::{KEPT, LARGEST, append},
    repeats::Repeats,
    should_capture_log_record,
};
use log::{Level, Metadata};
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

fn records(path: &Path) -> Vec<serde_json::Value> {
    let contents = fs::read_to_string(path).unwrap();
    let lines = contents.lines();
    lines
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn a_log_that_grew_too_long_keeps_its_last_whole_records() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(ERROR_LOG_NAME);
    let long = "é".repeat(1_000);
    let line = |n: usize| format!("{{\"message\":\"{n} {long}\"}}\n");
    let lines = LARGEST as usize / 2_000 + 1;
    fs::write(&path, (0..lines).map(line).collect::<String>()).unwrap();
    append(&path, &AppDiagnostic::new(AppDiagnosticKind::Io, "newest")).unwrap();

    assert!(fs::metadata(&path).unwrap().len() < KEPT + 1_000);
    let kept = records(&path);
    assert_eq!(kept.last().unwrap()["message"], "newest");
    let number = |record: &serde_json::Value| -> usize {
        let message = record["message"].as_str().unwrap();
        message.split(' ').next().unwrap().parse().unwrap()
    };
    let numbers: Vec<_> = kept[..kept.len() - 1].iter().map(number).collect();
    assert!(numbers.len() > 500);
    assert_eq!(numbers, (lines - numbers.len()..lines).collect::<Vec<_>>());

    append(&path, &AppDiagnostic::new(AppDiagnosticKind::Io, "next")).unwrap();
    assert_eq!(records(&path).len(), kept.len() + 1, "only added to");
}

#[test]
fn a_long_log_without_line_breaks_is_emptied() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(ERROR_LOG_NAME);
    fs::write(&path, vec![0; LARGEST as usize + 1]).unwrap();
    append(&path, &AppDiagnostic::new(AppDiagnosticKind::Io, "newest")).unwrap();
    assert_eq!(records(&path).len(), 1);
}

#[test]
fn failures_that_take_turns_are_written_ever_more_rarely() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(ERROR_LOG_NAME);
    let mut state = DiagnosticsState::new(path.clone());
    let failure = |operation, request: usize| {
        let details = [("request_id", request.to_string())];
        build_io_diagnostic(operation, None, "test", "disk full".into(), details)
    };
    for request in 1..=250 {
        state.record(failure("commit", request));
        state.record(failure("result", request));
    }
    let written = records(&path);
    let told: Vec<_> = written
        .iter()
        .map(|r| {
            (
                r["operation"].as_str().unwrap(),
                r["details"]["times"].as_str(),
            )
        })
        .collect();
    let expected = [None, Some("10"), Some("100")];
    let expected = expected.map(|times| [("commit", times), ("result", times)]);
    assert_eq!(told, expected.concat());
    assert_eq!(written[2]["details"]["request_id"], "10");
}

#[test]
fn an_event_is_news_again_after_a_quiet_while() {
    let event = AppDiagnostic::new(AppDiagnosticKind::Io, "disk full");
    let mut repeats = Repeats::default();
    let start = Instant::now();
    let after = |minutes| start + Duration::from_mins(minutes);
    assert_eq!(repeats.count(&event, start), Some(1));
    assert_eq!(repeats.count(&event, after(9)), None);
    assert_eq!(repeats.count(&event, after(18)), None, "still going on");
    assert_eq!(repeats.count(&event, after(28)), Some(1));
    for other in 0..40 {
        let other = AppDiagnostic::new(AppDiagnosticKind::Io, format!("other {other}"));
        assert_eq!(repeats.count(&other, after(28)), Some(1));
    }
    assert_eq!(repeats.count(&event, after(28)), Some(1), "forgotten");
}

#[test]
fn structured_log_creates_parent_and_preserves_ordered_records_when_appending() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("nested").join(ERROR_LOG_NAME);
    let target_path = directory.path().join("target.txt");
    let diagnostic = build_io_diagnostic(
        "save_file",
        Some(&target_path),
        "test_source",
        "disk full".to_owned(),
        [("encoding", "UTF-8".to_owned())],
    );

    append(&path, &diagnostic).unwrap();

    append(&path, &AppDiagnostic::new(AppDiagnosticKind::Io, "second")).unwrap();
    let contents = fs::read_to_string(path).unwrap();
    let records: Vec<serde_json::Value> = contents
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["message"], "disk full");
    assert_eq!(records[1]["message"], "second");
    let payload = &records[0];
    assert_eq!(payload["kind"], "io");
    assert_eq!(payload["operation"], "save_file");
    assert_eq!(payload["source"], "test_source");
    assert_eq!(payload["path"], target_path.display().to_string());
    assert_eq!(payload["details"]["encoding"], "UTF-8");
}

#[test]
fn unavailable_log_path_does_not_panic() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().to_path_buf();
    let mut state = DiagnosticsState::new(path);

    state.append_diagnostic(&AppDiagnostic::new(AppDiagnosticKind::Io, "blocked"));

    assert!(state.last_write_error.is_some());
}

#[test]
fn duplicate_widget_ids_are_deduplicated() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(ERROR_LOG_NAME);
    let mut state = DiagnosticsState::new(path.clone());
    for _ in 0..2 {
        state.begin_frame();
        for (rect, kind) in [("rect-a", "first"), ("rect-b", "second")] {
            state.track_widget(
                "id".into(),
                "hex".into(),
                rect.into(),
                kind,
                "loc".into(),
                None,
            );
        }
    }

    let contents = fs::read_to_string(path).unwrap();
    assert_eq!(contents.matches("egui_id_conflict").count(), 1);
}

#[test]
fn extract_hexes_reads_all_warning_ids() {
    let message = "Widget rect [[0.0 0.0] - [1.0 1.0]] changed id between passes: prev ids: [\"AAAA\", \"BBBB\", \"CCCC\"], new ids: [\"DDDD\"]";

    assert_eq!(
        extract_hexes(message, "prev ids: [", "]"),
        vec!["AAAA", "BBBB", "CCCC"]
    );
    assert_eq!(extract_hexes(message, "new ids: [", "]"), vec!["DDDD"]);
}

#[test]
fn changed_id_warning_attributes_all_matching_pass_sites() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(ERROR_LOG_NAME);
    let mut state = DiagnosticsState::new(path.clone());

    state.begin_pass(0);
    state.track_widget(
        "prev-id".to_owned(),
        "BBBB".to_owned(),
        "prev-rect".to_owned(),
        "prev_kind",
        "prev.rs:10".to_owned(),
        Some("prev-parent".to_owned()),
    );
    state.begin_pass(1);
    state.track_widget(
        "new-id".to_owned(),
        "DDDD".to_owned(),
        "new-rect".to_owned(),
        "new_kind",
        "new.rs:20".to_owned(),
        Some("new-parent".to_owned()),
    );

    state.log_record(
        Level::Warn,
        "egui::context",
        "Widget rect [[0.0 0.0] - [1.0 1.0]] changed id between passes: prev ids: [\"AAAA\", \"BBBB\"], new ids: [\"CCCC\", \"DDDD\"]".to_owned(),
    );

    let contents = fs::read_to_string(path).unwrap();
    let payload: serde_json::Value = serde_json::from_str(contents.trim()).unwrap();
    assert_eq!(
        payload["details"]["prev_site"],
        "BBBB prev.rs:10 prev_kind pass=0 parent_ui_id=prev-parent"
    );
    assert_eq!(
        payload["details"]["new_site"],
        "DDDD new.rs:20 new_kind pass=1 parent_ui_id=new-parent"
    );
}

#[test]
fn logger_filters_by_severity_origin_and_the_exact_benign_clipboard_error() {
    let empty_clipboard = "arboard paste error: The clipboard contents were not available in the requested format or the clipboard is empty.";
    for (level, target, message, expected) in [
        (Level::Warn, "egui", "id clash detected", true),
        (Level::Warn, "scratchpad", "ordinary warning", true),
        (Level::Warn, "scratchpad::worker", "ordinary warning", true),
        (Level::Warn, "some_dependency", "ordinary warning", false),
        (Level::Warn, "some_dependency", "Widget rect changed", true),
        (Level::Info, "scratchpad", "ordinary warning", false),
        (Level::Debug, "egui", "Widget rect changed", false),
        (
            Level::Error,
            "egui_winit::clipboard",
            empty_clipboard,
            false,
        ),
        (
            Level::Error,
            "egui_winit::clipboard",
            "arboard paste error: clipboard provider is unavailable",
            true,
        ),
        (Level::Error, "egui", empty_clipboard, true),
    ] {
        let metadata = Metadata::builder().level(level).target(target).build();
        assert_eq!(
            should_capture_log_record(&metadata, message),
            expected,
            "{level:?} {target}: {message}"
        );
    }
}
