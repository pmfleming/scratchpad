//! App workflows no other probe reaches, one JSON line per run: restoring a
//! session through the app, closing all but one tab of it, what the store keeps
//! of the text handles of closed tabs, searching targets that are not alike,
//! and pasting into a CR LF document. A diagnostic beside the capacity and resource probes,
//! whose scenario tables the performance lens reads.
//!
//! `cargo run --release --bin workflow_probe -- <workflow>... [--tabs N] [--limit-s N]`
use scratchpad::profile::fixtures::FileSet;
use scratchpad::profile::process_metrics::{ProcessMeasurement, process_snapshot};
use scratchpad::profile::{
    MB, RestoredTabs, SearchShape, run_bulk_close_profile, run_live_text_crlf_paste_profile,
    run_restored_handles_profile, run_session_restore_profile, search_shape_sample,
};
use serde_json::{Value, json};
use std::time::Duration;

const RESTORES: [RestoredTabs; 3] = [
    RestoredTabs::Untitled,
    RestoredTabs::Files(FileSet::Distinct),
    RestoredTabs::Files(FileSet::HardLinked),
];
/// Close Others, with a search of the closed documents beside it or without.
const CLOSES: [(RestoredTabs, bool); 3] = [
    (RestoredTabs::Untitled, false),
    (RestoredTabs::Files(FileSet::Distinct), false),
    (RestoredTabs::Untitled, true),
];
const RESTORED_HANDLES: &str = "restored_handles";
/// Longer than the store waits between two looks at what it can clean up.
const STORE_IDLE: Duration = Duration::from_secs(7);
const PASTE_CRLF: &str = "paste_crlf";

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let tabs = number(&args, "--tabs").unwrap_or(1_000);
    let limit = Duration::from_secs(number(&args, "--limit-s").unwrap_or(120) as u64);
    let selected = |workflow: &str| args.iter().any(|arg| arg == workflow);
    let mut ran = 0;
    let mut report = |workflow: &str, run: &dyn Fn() -> Value| {
        if selected(workflow) {
            println!("{}", measured(workflow, run));
            ran += 1;
        }
    };
    for restored in RESTORES {
        let workflow = format!("restore_{}", restored.id());
        report(&workflow, &|| {
            run_session_restore_profile(tabs, restored, limit)
        });
    }
    for (closed, searching) in CLOSES {
        report(&close_id(closed, searching), &|| {
            run_bulk_close_profile(tabs, closed, searching, limit)
        });
    }
    report(RESTORED_HANDLES, &|| {
        run_restored_handles_profile(tabs, STORE_IDLE, limit)
    });
    for shape in SearchShape::ALL {
        report(shape.id(), &|| search_shape_sample(shape));
    }
    report(PASTE_CRLF, &|| run_live_text_crlf_paste_profile(128 * MB));
    if ran == 0 {
        eprintln!("workflows: {}", workflows().join(" "));
        std::process::exit(2);
    }
}

fn close_id(closed: RestoredTabs, searching: bool) -> String {
    let search = if searching { "_searching" } else { "" };
    format!("close_others_{}{search}", closed.id())
}

fn workflows() -> Vec<String> {
    RESTORES
        .iter()
        .map(|restored| format!("restore_{}", restored.id()))
        .chain(CLOSES.map(|(closed, searching)| close_id(closed, searching)))
        .chain(SearchShape::ALL.iter().map(|shape| shape.id().to_owned()))
        .chain([RESTORED_HANDLES, PASTE_CRLF].map(str::to_owned))
        .collect()
}

fn number(args: &[String], name: &str) -> Option<usize> {
    let position = args.iter().position(|arg| arg == name)?;
    args.get(position + 1)?.parse().ok()
}

fn measured(workflow: &str, run: &dyn Fn() -> Value) -> Value {
    let before = process_snapshot();
    let result = run();
    let process = ProcessMeasurement::between(before, process_snapshot());
    json!({"workflow":workflow,"result":result,"process":process})
}
