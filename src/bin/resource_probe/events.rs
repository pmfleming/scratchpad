use super::alloc_metrics::{AllocationSnapshot, allocation_snapshot, reset_allocation_counters};
pub(super) use scratchpad::profile::human_bytes;
use scratchpad::profile::panic_payload_message;
use scratchpad::profile::process_metrics::{ProcessMeasurement, ProcessSnapshot, process_snapshot};
use serde::Serialize;
use std::io::Write;
use std::time::Instant;

/// One measured step as the performance lens reads it. The flattened parts
/// serialize in place, in their own field order, so the event's fields keep
/// their order.
#[derive(Serialize)]
struct ResourceEvent {
    #[serde(flatten)]
    step: StepDescriptor,
    setup_elapsed_ns: u128,
    elapsed_ns: u128,
    measurement_contract: serde_json::Value,
    observed_outcome: serde_json::Value,
    memory_observation: serde_json::Value,
    measurement_scope: &'static str,
    workload_details: serde_json::Value,
    allocator_scope: &'static str,
    process_resources: ProcessMeasurement,
    working_set_bytes: Option<u64>,
    peak_working_set_bytes: Option<u64>,
    #[serde(flatten)]
    allocation: AllocationSnapshot,
    #[serde(flatten)]
    outcome: StepOutcome,
    status: &'static str,
    note: Option<String>,
}

#[derive(Serialize)]
pub(super) struct StepOutcome {
    pub(super) result_value: usize,
    pub(super) result_unit: &'static str,
    pub(super) result_label: String,
    pub(super) manifest_size_bytes: Option<u64>,
    pub(super) phase_elapsed_ns: serde_json::Value,
    pub(super) retained_live_bytes_before_teardown: Option<u64>,
    pub(super) retained_file_chunks: Option<usize>,
    pub(super) file_chunk_cache_limit: Option<usize>,
}

#[derive(Serialize)]
pub(super) struct StepDescriptor {
    pub(super) scenario: &'static str,
    pub(super) scenario_label: &'static str,
    pub(super) workload_family: &'static str,
    pub(super) focus: &'static str,
    pub(super) step_index: usize,
    pub(super) workload_value: usize,
    pub(super) workload_unit: &'static str,
    pub(super) workload_label: String,
}

#[derive(Clone, Copy)]
pub(super) struct WorkloadSpec {
    pub(super) scenario: &'static str,
    pub(super) scenario_label: &'static str,
    pub(super) workload_family: &'static str,
    pub(super) focus: &'static str,
    pub(super) workload_unit: &'static str,
}

fn started(step: &StepDescriptor) {
    if !std::env::args().any(|arg| arg == "--scenario") {
        return;
    }
    let mut event = serde_json::to_value(step).unwrap();
    event["event"] = serde_json::json!("step_started");
    println!("{event}");
    std::io::stdout().flush().unwrap();
}

pub(super) fn emit_workload_steps(
    values: impl IntoIterator<Item = usize>,
    spec: WorkloadSpec,
    run: impl Fn(usize) -> StepOutcome,
) {
    for (step_index, workload_value) in values.into_iter().enumerate() {
        emit_step(spec.descriptor(step_index, workload_value), || {
            run(workload_value)
        });
    }
}

pub(super) fn emit_step(step: StepDescriptor, run: impl FnOnce() -> StepOutcome) {
    emit_step_with_setup(step, 0, run);
}

pub(super) fn emit_prepared_step<T>(
    step: StepDescriptor,
    setup: impl FnOnce() -> T,
    run: impl FnOnce(&mut T) -> StepOutcome,
) {
    if !super::selected(step.scenario) {
        return;
    }
    started(&step);
    let setup_start = Instant::now();
    let mut prepared = setup();
    let setup_elapsed_ns = setup_start.elapsed().as_nanos();
    emit_step_with_setup(step, setup_elapsed_ns, || run(&mut prepared));
}

pub(super) fn emit_prepared_workload_steps<T>(
    values: impl IntoIterator<Item = usize>,
    spec: WorkloadSpec,
    setup: impl Fn(usize) -> T,
    run: impl Fn(&mut T) -> StepOutcome,
) {
    for (step_index, workload_value) in values.into_iter().enumerate() {
        emit_prepared_step(
            spec.descriptor(step_index, workload_value),
            || setup(workload_value),
            &run,
        );
    }
}

pub(super) fn emit_prepared_operation(
    step: StepDescriptor,
    details: serde_json::Value,
    run: impl FnOnce() -> StepOutcome,
) {
    emit_measured_step(step, 0, "prepared_operation", details, run);
}

fn emit_step_with_setup(
    step: StepDescriptor,
    setup_elapsed_ns: u128,
    run: impl FnOnce() -> StepOutcome,
) {
    let scope = if setup_elapsed_ns > 0 {
        "prepared_operation"
    } else {
        "scenario_including_fixture_work"
    };
    emit_measured_step(step, setup_elapsed_ns, scope, serde_json::Value::Null, run);
}

fn emit_measured_step(
    step: StepDescriptor,
    setup_elapsed_ns: u128,
    measurement_scope: &'static str,
    workload_details: serde_json::Value,
    run: impl FnOnce() -> StepOutcome,
) {
    if !super::selected(step.scenario) {
        return;
    }
    started(&step);
    let process_before = process_snapshot();
    reset_allocation_counters();
    let start = Instant::now();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
    let elapsed_ns = start.elapsed().as_nanos();
    let metrics = allocation_snapshot();
    let process_after = process_snapshot();
    let (status, outcome, note) = match result {
        Ok(outcome) => ("ok", outcome, None),
        Err(payload) => (
            "panic",
            StepOutcome::items(0),
            Some(panic_payload_message(payload)),
        ),
    };

    let event = ResourceEvent::new(
        step,
        MeasuredInterval {
            setup_elapsed_ns,
            elapsed_ns,
            measurement_scope,
            workload_details,
            process_before,
            process_after,
            allocation: metrics,
        },
        (status, outcome, note),
    );
    println!(
        "{}",
        serde_json::to_string(&event).expect("serialize resource event")
    );
    let _ = std::io::stdout().flush();
}

/// The measured interval's timing and what the process and heap showed
/// around it.
struct MeasuredInterval {
    setup_elapsed_ns: u128,
    elapsed_ns: u128,
    measurement_scope: &'static str,
    workload_details: serde_json::Value,
    process_before: ProcessSnapshot,
    process_after: ProcessSnapshot,
    allocation: AllocationSnapshot,
}

impl ResourceEvent {
    fn new(
        step: StepDescriptor,
        interval: MeasuredInterval,
        (status, outcome, note): (&'static str, StepOutcome, Option<String>),
    ) -> Self {
        let MeasuredInterval {
            setup_elapsed_ns,
            elapsed_ns,
            measurement_scope,
            workload_details,
            process_before,
            process_after,
            allocation,
        } = interval;
        Self {
            measurement_contract: measurement_contract(step.scenario),
            observed_outcome: scratchpad::profile::outcomes::resource(
                step.scenario,
                status == "ok",
                &outcome.phase_elapsed_ns,
            ),
            memory_observation: scratchpad::profile::outcomes::memory(&outcome.phase_elapsed_ns),
            step,
            setup_elapsed_ns,
            elapsed_ns,
            measurement_scope,
            workload_details,
            allocator_scope: "process_wide_absolute_live_heap_with_interval_traffic_and_baseline",
            working_set_bytes: process_after.working_set_bytes,
            peak_working_set_bytes: process_after.peak_working_set_bytes,
            process_resources: ProcessMeasurement::between(process_before, process_after),
            allocation,
            outcome,
            status,
            note,
        }
    }
}

/// Scenarios measured on a production path, with the text backing and the
/// code path each measures; any other scenario measures a prepared
/// component over owned text.
const PRODUCTION_CONTRACTS: [(&[&str], &str, &str); 6] = [
    (
        &["search_app_result_tracking"],
        "owned",
        "SearchResultFixture/ScratchpadApp::poll_search",
    ),
    (
        &["production_paste", "ui_during_store_writes"],
        "store",
        "ScratchpadApp::raw_input_hook/logic/ui/tessellation",
    ),
    (
        &[
            "cold_reads_during_save",
            "aged_store_save",
            "aged_store_restore",
            "aged_store_close",
            "aged_store_forget",
        ],
        "store",
        "SessionMaintenanceFixture/SessionStore/Chunk::load",
    ),
    (
        &[
            "store_import",
            "large_utf8_load_peak_memory",
            "file_backed_chunk_cache_tracking",
            "file_backed_random_window",
            "file_backed_search",
        ],
        "store",
        "FileService::read_file_in_store/DocumentSnapshot",
    ),
    (
        &["large_file_first_visible_paint"],
        "bounded_window",
        "FileService::read_first_visible_window",
    ),
    (
        &[
            "large_dirty_buffer_save",
            "typing_without_save",
            "typing_during_save",
            "session_steady_persist_cost",
            "session_persist_cost",
            "session_restore_cost",
            "startup_visible_restore_cost",
        ],
        "store",
        "SessionStore",
    ),
];

fn measurement_contract(scenario: &str) -> serde_json::Value {
    let (backing, production, path) = PRODUCTION_CONTRACTS
        .iter()
        .find(|(scenarios, _, _)| scenarios.contains(&scenario))
        .map_or(
            ("owned", false, "prepared_component"),
            |&(_, backing, path)| (backing, true, path),
        );
    scratchpad::profile::fixtures::contract(backing, production, path)
}

impl StepOutcome {
    pub(super) fn items(value: usize) -> Self {
        Self {
            result_value: value,
            retained_live_bytes_before_teardown: None,
            phase_elapsed_ns: serde_json::json!({}),
            result_unit: "items",
            result_label: format!("{value} items"),
            manifest_size_bytes: None,
            retained_file_chunks: None,
            file_chunk_cache_limit: None,
        }
    }

    pub(super) fn items_with_manifest(value: usize, manifest_size_bytes: Option<u64>) -> Self {
        Self {
            manifest_size_bytes,
            ..Self::items(value)
        }
    }

    pub(super) fn file_chunks(retained: usize, limit: usize, visited_bytes: usize) -> Self {
        Self {
            result_value: visited_bytes,
            retained_live_bytes_before_teardown: None,
            phase_elapsed_ns: serde_json::json!({}),
            result_unit: "bytes",
            result_label: format!(
                "visited {visited_bytes} bytes; retained {retained} of {limit} allowed chunks"
            ),
            manifest_size_bytes: None,
            retained_file_chunks: Some(retained),
            file_chunk_cache_limit: Some(limit),
        }
    }
}

impl WorkloadSpec {
    pub(super) fn descriptor(self, step_index: usize, workload_value: usize) -> StepDescriptor {
        StepDescriptor {
            scenario: self.scenario,
            scenario_label: self.scenario_label,
            workload_family: self.workload_family,
            focus: self.focus,
            step_index,
            workload_value,
            workload_unit: self.workload_unit,
            workload_label: workload_label(workload_value, self.workload_unit),
        }
    }
}

fn workload_label(value: usize, unit: &str) -> String {
    match unit {
        "bytes" => human_bytes(value),
        "files" => format!("{value} files"),
        "tabs" => format!("{value} tabs"),
        "views" => format!("{value} views"),
        "pieces" => format!("{value} pieces"),
        "edits" => format!("{value} edits"),
        "anchors" => format!("{value} anchors"),
        "fragments" => format!("{value} fragments"),
        _ => format!("{value} {unit}"),
    }
}

pub(super) fn ns_to_ms_label(ns: u128) -> String {
    format!("{:.2}", ns as f64 / 1_000_000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The order the performance lens has always read these fields in.
    const EVENT_FIELDS: [&str; 38] = [
        "scenario",
        "scenario_label",
        "workload_family",
        "focus",
        "step_index",
        "workload_value",
        "workload_unit",
        "workload_label",
        "setup_elapsed_ns",
        "elapsed_ns",
        "measurement_contract",
        "observed_outcome",
        "memory_observation",
        "measurement_scope",
        "workload_details",
        "allocator_scope",
        "process_resources",
        "working_set_bytes",
        "peak_working_set_bytes",
        "allocated_bytes",
        "deallocated_bytes",
        "live_bytes",
        "baseline_live_bytes",
        "live_growth_bytes",
        "peak_live_bytes",
        "allocation_count",
        "deallocation_count",
        "reallocation_count",
        "result_value",
        "result_unit",
        "result_label",
        "manifest_size_bytes",
        "phase_elapsed_ns",
        "retained_live_bytes_before_teardown",
        "retained_file_chunks",
        "file_chunk_cache_limit",
        "status",
        "note",
    ];

    #[test]
    fn an_event_serializes_every_field_once_in_the_lens_order() {
        let spec = WorkloadSpec {
            scenario: "tab_build_targeted",
            scenario_label: "Tab build targeted path",
            workload_family: "tab-management",
            focus: "tab-build",
            workload_unit: "tabs",
        };
        let event = ResourceEvent::new(
            spec.descriptor(1, 512),
            MeasuredInterval {
                setup_elapsed_ns: 3,
                elapsed_ns: 4,
                measurement_scope: "prepared_operation",
                workload_details: serde_json::Value::Null,
                process_before: process_snapshot(),
                process_after: process_snapshot(),
                allocation: allocation_snapshot(),
            },
            ("ok", StepOutcome::items(7), None),
        );
        let text = serde_json::to_string(&event).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value.as_object().unwrap().len(), EVENT_FIELDS.len());
        // Top-level fields come first in their own object, so each is found
        // after the one before it.
        let mut from = 0;
        for field in EVENT_FIELDS {
            let at = text[from..]
                .find(&format!("\"{field}\":"))
                .unwrap_or_else(|| panic!("{field} out of order in {text}"));
            from += at + field.len();
        }
        assert_eq!(value["workload_label"], "512 tabs");
        assert_eq!(value["result_label"], "7 items");
        assert_eq!(value["status"], "ok");
    }

    #[test]
    fn scenarios_keep_their_measurement_contracts() {
        for (scenario, backing, production, path) in [
            ("tab_build_targeted", "owned", false, "prepared_component"),
            (
                "file_backed_search",
                "store",
                true,
                "FileService::read_file_in_store/DocumentSnapshot",
            ),
            ("typing_during_save", "store", true, "SessionStore"),
            (
                "aged_store_forget",
                "store",
                true,
                "SessionMaintenanceFixture/SessionStore/Chunk::load",
            ),
            (
                "production_paste",
                "store",
                true,
                "ScratchpadApp::raw_input_hook/logic/ui/tessellation",
            ),
            (
                "search_app_result_tracking",
                "owned",
                true,
                "SearchResultFixture/ScratchpadApp::poll_search",
            ),
            (
                "large_file_first_visible_paint",
                "bounded_window",
                true,
                "FileService::read_first_visible_window",
            ),
        ] {
            let contract = measurement_contract(scenario);
            assert_eq!(
                contract,
                scratchpad::profile::fixtures::contract(backing, production, path),
                "{scenario}"
            );
        }
    }
}
