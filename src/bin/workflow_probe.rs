//! App workflows no other probe reaches, one JSON line per run: restoring a
//! session through the app, searching targets that are not alike, and pasting
//! into a CR LF document. A diagnostic beside the capacity and resource probes,
//! whose scenario tables the performance lens reads.
//!
//! cargo run --release --bin workflow_probe -- <workflow>... [--tabs N] [--limit-s N]
use scratchpad::profile::fixtures::FileSet;
use scratchpad::profile::process_metrics::{ProcessMeasurement, process_snapshot};
use scratchpad::profile::{
    MB, RestoredTabs, SearchShape, run_live_text_crlf_paste_profile, run_session_restore_profile,
    search_shape_sample,
};
use serde_json::{Value, json};
use std::time::Duration;

const RESTORES: [RestoredTabs; 3] = [
    RestoredTabs::Untitled,
    RestoredTabs::Files(FileSet::Distinct),
    RestoredTabs::Files(FileSet::HardLinked),
];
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
    for shape in SearchShape::ALL {
        report(shape.id(), &|| search_shape_sample(shape));
    }
    report(PASTE_CRLF, &|| run_live_text_crlf_paste_profile(128 * MB));
    if ran == 0 {
        eprintln!("workflows: {}", workflows().join(" "));
        std::process::exit(2);
    }
}

fn workflows() -> Vec<String> {
    RESTORES
        .iter()
        .map(|restored| format!("restore_{}", restored.id()))
        .chain(SearchShape::ALL.iter().map(|shape| shape.id().to_owned()))
        .chain([PASTE_CRLF.to_owned()])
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
