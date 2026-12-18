//! Search-only residency diagnostics. Missing operations/rungs cannot pass promises.
use crate::app::domain::{BufferState, DocumentSnapshot, WorkspaceTab};
use crate::app::services::chunk_store::ChunkStoreHandle;
use crate::app::services::search::{SearchOptions, SearchProgram, search_program_interruptible};
use crate::app::services::{file_service::FileService, session_store::SessionStore};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{ops::Range, sync::atomic::AtomicU64, time::Instant};

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn result_digest(ranges: &[Range<usize>]) -> String {
    let mut hash = Sha256::new();
    for range in ranges {
        hash.update((range.start as u64).to_le_bytes());
        hash.update((range.end as u64).to_le_bytes());
    }
    format!("{:x}", hash.finalize())
}
fn fixture_text(bytes: usize, fixture: &str) -> String {
    assert!(bytes >= 64);
    let source = super::fixtures::text(bytes, 0x7188_3312);
    let mut text = match fixture {
        "ascii" => String::from_utf8(
            source
                .bytes()
                .map(|b| if b.is_ascii() { b } else { b'x' })
                .collect(),
        )
        .unwrap(),
        "unicode_crlf" => source.replace('\n', "\r\n"),
        _ => panic!("unsupported search fixture"),
    };
    let mut end = bytes - 9;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    while text.len() < bytes - 9 {
        text.push(' ');
    }
    text.push_str("\nneedle\r\n");
    assert_eq!(text.len(), bytes);
    text
}

pub fn search_trial(bytes: usize, fixture: &str, rung: &str, launch: u64) -> Value {
    let revision = std::env::var("SCRATCHPAD_DIAGNOSTIC_REVISION").unwrap_or_else(|_| {
        String::from_utf8(
            std::process::Command::new("git")
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_owned()
    });
    search_trial_with_revision(bytes, fixture, rung, launch, &revision, None)
}

const RUNGS: [&str; 5] = [
    "owned_contiguous",
    "owned_piece_tree",
    "store_resident",
    "store_warm",
    "store_cold",
];

/// `scan_budget`: the `store_resident` rung's scan-cache budget in bytes;
/// `None` derives it from the host's available memory and memory pressure,
/// as the app does (a sample taken during the trial can change it, and the
/// trial then reports itself unavailable rather than time a store read).
fn search_trial_with_revision(
    bytes: usize,
    fixture: &str,
    rung: &str,
    launch: u64,
    revision: &str,
    scan_budget: Option<usize>,
) -> Value {
    assert!(RUNGS.contains(&rung));
    let text = fixture_text(bytes, fixture);
    let expected_start = text.chars().count() - 8;
    let expected: Vec<_> = std::iter::once(expected_start..expected_start + 6).collect();
    let mut trial = unavailable_trial(bytes, fixture, rung, launch, revision, &text);
    match measure_rung(text, bytes, rung, &expected, scan_budget) {
        Ok(measured) => measured.record(&mut trial, &expected),
        Err(unavailable) => unavailable.record(&mut trial),
    }
    trial
}

/// The trial's report before anything is measured: unavailable, with no
/// timing, result or observations.
fn unavailable_trial(
    bytes: usize,
    fixture: &str,
    rung: &str,
    launch: u64,
    revision: &str,
    text: &str,
) -> Value {
    json!({"scenario":"search_file_size_ceiling", "workload_value":bytes,"workload_unit":"bytes", "fixture":fixture,
        "fixture_digest":digest(text.as_bytes()),"result_digest":"","result_count":0,"expected_result_count":1,
        "code_path":format!("search/{rung}"),"completion_endpoint":"all_ranges_returned","revision":revision,"rung":rung,
        "memory_profile_bytes":std::env::var("SCRATCHPAD_MEMORY_PROFILE").ok().and_then(|s|s.parse::<u64>().ok()),
        "host_memory_bytes":crate::app::services::chunk_store::total_memory(),"launch_index":launch,
        "metric_ns":null,"metric":"/elapsed_ns","timing_source":"native_wall","status":"unavailable",
        "unavailable_reason":null,"cancellation_checked":false,"observations":{},"memory":{},"measurement_quality":{},"instructions":{}})
}

/// Why a rung was not timed, and what was observed before it stopped.
struct Unavailable {
    reason: &'static str,
    observations: Option<Value>,
}

impl Unavailable {
    fn record(self, trial: &mut Value) {
        trial["unavailable_reason"] = json!(self.reason);
        if let Some(observations) = self.observations {
            trial["observations"] = observations;
        }
    }
}

/// One timed search: its ranges, elapsed nanoseconds, and what the store
/// observed.
struct RungMeasurement {
    ranges: Vec<Range<usize>>,
    elapsed: u128,
    observations: Value,
    memory: Value,
}

impl RungMeasurement {
    fn without_store(ranges: Vec<Range<usize>>, elapsed: u128) -> Self {
        Self {
            ranges,
            elapsed,
            observations: json!({"store_read_count":0}),
            memory: json!({}),
        }
    }

    fn record(self, trial: &mut Value, expected: &[Range<usize>]) {
        assert_eq!(
            self.ranges, expected,
            "exact character ranges across Unicode/CRLF and chunk boundaries"
        );
        trial["result_digest"] = json!(result_digest(&self.ranges));
        trial["result_count"] = json!(self.ranges.len());
        trial["metric_ns"] = json!(self.elapsed);
        trial["status"] = json!("ok");
        trial["cancellation_checked"] = json!(true);
        trial["observations"] = self.observations;
        trial["observations"]["cancellation_scope"] = json!("before_start_generation_mismatch");
        trial["memory"] = self.memory;
    }
}

fn measure_rung(
    text: String,
    bytes: usize,
    rung: &str,
    expected: &[Range<usize>],
    scan_budget: Option<usize>,
) -> Result<RungMeasurement, Unavailable> {
    if rung == "store_cold" {
        return Err(Unavailable {
            reason: "Physical page-cache eviction/read proof is not implemented for this search diagnostic; no cold timing inferred",
            observations: None,
        });
    }
    let program = SearchProgram::compile(
        "needle",
        SearchOptions {
            match_case: true,
            ..Default::default()
        },
    )
    .unwrap();
    match rung {
        "owned_contiguous" => Ok(owned_contiguous(&text, &program)),
        "owned_piece_tree" => Ok(owned_piece_tree(text, &program)),
        _ => {
            let store = TrialStore::open(rung, scan_budget);
            store.check_scan_budget(bytes)?;
            store.measure(text, bytes, &program, expected)
        }
    }
}

fn owned_contiguous(text: &str, program: &SearchProgram) -> RungMeasurement {
    assert!(search_program_interruptible(text, program, || false).is_none());
    let timer = Instant::now();
    let result = search_program_interruptible(text, program, || true)
        .unwrap()
        .matches;
    RungMeasurement::without_store(result, timer.elapsed().as_nanos())
}

fn owned_piece_tree(text: String, program: &SearchProgram) -> RungMeasurement {
    let cancelled = AtomicU64::new(2);
    let buffer = BufferState::new("owned diagnostic".into(), text, None);
    let snapshot = buffer.document().snapshot();
    assert!(
        crate::app::app_state::profile_snapshot_search_controlled(&snapshot, program, &cancelled)
            .is_none()
    );
    let timer = Instant::now();
    let result = super::search_snapshot_ranges(&snapshot, program).unwrap();
    RungMeasurement::without_store(result, timer.elapsed().as_nanos())
}

/// A fresh session store in a temporary directory with an empty viewport
/// cache; the resident rung's scan cache holds the budget, or what the
/// host's memory allows. Fields drop in order, the directory last.
struct TrialStore {
    store: ChunkStoreHandle,
    session: SessionStore,
    root: tempfile::TempDir,
    resident: bool,
    warm: bool,
}

/// The timed store-backed search and the store's state on either side.
struct TimedStoreSearch {
    result: Vec<Range<usize>>,
    elapsed: u128,
    before: (usize, usize, usize, u64),
    after: (usize, usize, usize, u64),
    viewport: usize,
    reads: u64,
}

impl TrialStore {
    fn open(rung: &str, scan_budget: Option<usize>) -> Self {
        let root = tempfile::tempdir().unwrap();
        let session = SessionStore::new(root.path().join("session"));
        let store = session.chunk_store_handle().unwrap();
        store.set_limits(0, 0);
        let resident = rung == "store_resident";
        if resident {
            match scan_budget {
                Some(budget) => store.set_scan_limits(budget, budget),
                None => store.enable_scan_cache(),
            }
        }
        Self {
            store,
            session,
            root,
            resident,
            warm: rung == "store_warm",
        }
    }

    /// A resident timing needs the whole fixture to fit the scan budget.
    fn check_scan_budget(&self, bytes: usize) -> Result<(), Unavailable> {
        let (_, aggregate, owner, _) = self.store.scan_observation();
        if self.resident && bytes > owner.min(aggregate) {
            return Err(Unavailable {
                reason: "Full fixture does not fit the memory-derived scan budget; no resident timing inferred",
                observations: Some(
                    json!({"scan_aggregate_limit_bytes":aggregate,"scan_per_owner_limit_bytes":owner}),
                ),
            });
        }
        Ok(())
    }

    /// Imports the fixture from a file, persists it, warms the store up
    /// untimed, then times one complete search.
    fn measure(
        &self,
        text: String,
        bytes: usize,
        program: &SearchProgram,
        expected: &[Range<usize>],
    ) -> Result<RungMeasurement, Unavailable> {
        let tabs = self.import(text);
        let snapshot = tabs[0].active_buffer().document().snapshot();
        assert_eq!(snapshot.len_bytes(), bytes);
        let cancelled = AtomicU64::new(2);
        assert!(
            crate::app::app_state::profile_snapshot_search_controlled(
                &snapshot, program, &cancelled
            )
            .is_none()
        );
        // Explicit warm-up, excluded from timing. Warm means primed OS pages,
        // resident additionally requires all timed reads to avoid the store.
        let warmup_start = self.store.epoch().read_count();
        assert_eq!(
            super::search_snapshot_ranges(&snapshot, program).unwrap(),
            expected
        );
        let reads = self.store.epoch().read_count();
        let timed = self.timed_search(&snapshot, program, reads);
        self.check_timed(&timed)?;
        Ok(self.measurement(timed, reads - warmup_start))
    }

    fn import(&self, text: String) -> Vec<WorkspaceTab> {
        let path = self.root.path().join("fixture.txt");
        std::fs::write(&path, &text).unwrap();
        drop(text);
        let file = FileService::read_file_in_store(&path, self.store.clone()).unwrap();
        let tabs = vec![WorkspaceTab::new(
            FileService::build_buffer_from_file_content(&path, file, None),
        )];
        self.session.persist(&tabs, 0, 16.0, false).unwrap();
        tabs
    }

    fn timed_search(
        &self,
        snapshot: &DocumentSnapshot,
        program: &SearchProgram,
        reads: u64,
    ) -> TimedStoreSearch {
        let before = self.store.scan_observation();
        let viewport = self.store.cached_bytes();
        let timer = Instant::now();
        let result = super::search_snapshot_ranges(snapshot, program).unwrap();
        let elapsed = timer.elapsed().as_nanos();
        let after = self.store.scan_observation();
        let reads = self.store.epoch().read_count() - reads;
        TimedStoreSearch {
            result,
            elapsed,
            before,
            after,
            viewport,
            reads,
        }
    }

    /// A resident timing must not read the store and must use the scan
    /// cache; a warm one starts with empty caches and reads the store.
    fn check_timed(&self, timed: &TimedStoreSearch) -> Result<(), Unavailable> {
        let (before, after) = (timed.before, timed.after);
        if self.resident && (timed.reads != 0 || after.3 == before.3) {
            return Err(Unavailable {
                reason: "Timed operation did not retain all reads (budget/pressure changed); timing excluded",
                observations: Some(
                    json!({"store_read_count":timed.reads,"retained_read_count":after.3-before.3}),
                ),
            });
        }
        if self.warm {
            assert!(timed.before.0 == 0 && timed.viewport == 0 && timed.reads > 0);
        }
        Ok(())
    }

    fn measurement(&self, timed: TimedStoreSearch, warmup_reads: u64) -> RungMeasurement {
        let TimedStoreSearch {
            before,
            after,
            viewport,
            reads,
            ..
        } = timed;
        let policy = serde_json::to_value(self.store.admission_observation()).unwrap();
        let mut memory = super::outcomes::memory(&policy);
        memory["scan_cache_bytes"] = json!(after.0);
        memory["scan_aggregate_limit_bytes"] = json!(after.1);
        memory["scan_per_owner_limit_bytes"] = json!(after.2);
        RungMeasurement {
            ranges: timed.result,
            elapsed: timed.elapsed,
            observations: json!({"store_read_count":reads,"retained_read_count":after.3-before.3,
            "app_cache_empty_at_start":before.0==0 && viewport==0,"os_cache_primed":true,
            "scan_bytes_at_start":before.0,"scan_bytes_at_end":after.0,"warmup_store_read_count":warmup_reads}),
            memory,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn search_rungs_preserve_exact_unicode_crlf_results_and_cancellation() {
        for fixture in ["ascii", "unicode_crlf"] {
            let mut expected = None;
            for rung in [
                "owned_contiguous",
                "owned_piece_tree",
                "store_resident",
                "store_warm",
            ] {
                // Unit tests run from source archives without Git or a checkout.
                let result = super::search_trial_with_revision(
                    16 * 1024 * 1024,
                    fixture,
                    rung,
                    0,
                    "test-revision",
                    // Not the host's memory: a pressure sample during the trial
                    // would make the resident rung unavailable on a loaded machine.
                    Some(64 * 1024 * 1024),
                );
                assert_eq!(result["revision"], "test-revision");
                assert_eq!(result["status"], "ok", "{result}");
                let identity = (
                    result["fixture_digest"].clone(),
                    result["result_digest"].clone(),
                );
                if let Some(previous) = &expected {
                    assert_eq!(&identity, previous);
                }
                expected = Some(identity);
            }
        }
    }

    #[test]
    fn unavailable_rungs_report_why_without_a_timing() {
        let cold = super::search_trial_with_revision(4096, "ascii", "store_cold", 1, "r", None);
        // A 4 KiB fixture cannot fit a 1 KiB scan budget.
        let resident =
            super::search_trial_with_revision(4096, "ascii", "store_resident", 1, "r", Some(1024));
        for trial in [&cold, &resident] {
            assert_eq!(trial["status"], "unavailable");
            assert!(trial["metric_ns"].is_null());
            assert!(trial["unavailable_reason"].is_string());
            let fields: Vec<_> = trial
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            // The performance lens compares these fields across commits.
            assert_eq!(fields, TRIAL_FIELDS);
        }
        assert_eq!(cold["observations"], serde_json::json!({}));
        assert_eq!(
            resident["observations"],
            serde_json::json!({"scan_aggregate_limit_bytes":1024,"scan_per_owner_limit_bytes":1024})
        );
    }

    const TRIAL_FIELDS: [&str; 25] = [
        "cancellation_checked",
        "code_path",
        "completion_endpoint",
        "expected_result_count",
        "fixture",
        "fixture_digest",
        "host_memory_bytes",
        "instructions",
        "launch_index",
        "measurement_quality",
        "memory",
        "memory_profile_bytes",
        "metric",
        "metric_ns",
        "observations",
        "result_count",
        "result_digest",
        "revision",
        "rung",
        "scenario",
        "status",
        "timing_source",
        "unavailable_reason",
        "workload_unit",
        "workload_value",
    ];
}
