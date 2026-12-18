#![forbid(unsafe_code)]
use scratchpad::profile::search_workflow_sample;
use serde_json::{Value, json};

const OPERATIONS: [&str; 4] = ["dispatch", "first_result", "first_render", "completion"];

fn main() {
    let manifest: Value =
        serde_json::from_str(include_str!("../../benches/measurement_manifest.json"))
            .expect("valid project measurement manifest");
    let repetitions = env_count("SCRATCHPAD_WORKFLOW_REPETITIONS", 30);
    let max_targets = env_count("SCRATCHPAD_WORKFLOW_MAX_TARGETS", usize::MAX);
    let mut rows = Vec::new();
    for mode in ["active", "current", "all"] {
        let workload = Workload::from_manifest(&manifest, mode, max_targets);
        let samples: Vec<Value> = (0..repetitions)
            .map(|_| search_workflow_sample(mode, workload.targets, workload.bytes))
            .collect();
        for operation in OPERATIONS {
            rows.push(operation_row(&manifest, &workload, &samples, operation));
        }
    }
    println!(
        "{}",
        json!({"meta":{"probe_status":"completed", "present_included":false}, "scenarios":rows})
    );
}

/// A positive count from the environment, or `default`; never below one.
fn env_count(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(default)
        .max(1)
}

/// One search mode's fixture: its target count (capped) and bytes per target.
struct Workload {
    mode: &'static str,
    targets: usize,
    bytes: usize,
}

impl Workload {
    fn from_manifest(manifest: &Value, mode: &'static str, max_targets: usize) -> Self {
        let workload = &manifest["workflow_workloads"][mode];
        let size = |key: &str| {
            workload[key]
                .as_u64()
                .and_then(|value| usize::try_from(value).ok())
                .filter(|value| *value > 0)
                .expect("positive workflow fixture size")
        };
        Self {
            mode,
            targets: size("targets").min(max_targets),
            bytes: size("bytes_per_target"),
        }
    }
}

/// One operation's latencies across the samples, in milliseconds.
struct Latencies {
    raw: Vec<f64>,
    mean: f64,
    median: f64,
    maximum: f64,
}

impl Latencies {
    fn of(samples: &[Value], operation: &str) -> Self {
        let raw: Vec<f64> = samples
            .iter()
            .map(|sample| sample[operation].as_f64().expect("measured operation") / 1e6)
            .collect();
        let mut sorted = raw.clone();
        sorted.sort_by(f64::total_cmp);
        let median = (sorted[sorted.len() / 2] + sorted[(sorted.len() - 1) / 2]) / 2.0;
        Self {
            mean: sorted.iter().sum::<f64>() / sorted.len() as f64,
            median,
            maximum: sorted[sorted.len() - 1],
            raw,
        }
    }

    /// Over budget at the median fails; a pass needs 30 or more samples
    /// all within budget.
    fn budget_status(&self, budget: f64, repetitions: usize) -> &'static str {
        if self.median > budget {
            "fail"
        } else if repetitions >= 30 && self.maximum <= budget {
            "pass"
        } else {
            "uncertain"
        }
    }
}

fn operation_row(
    manifest: &Value,
    workload: &Workload,
    samples: &[Value],
    operation: &str,
) -> Value {
    let Workload {
        mode,
        targets,
        bytes,
    } = *workload;
    let repetitions = samples.len();
    let key = format!("search_workflow_{mode}_{operation}");
    let budget = manifest["probe_measurements"][&key]["threshold_ms"]
        .as_f64()
        .filter(|value| value.is_finite() && *value > 0.0)
        .expect("positive project-owned workflow budget");
    let latencies = Latencies::of(samples, operation);
    json!({"name":format!("{key}/{targets}"), "benchmark_key":key,
        "workload_family":"search", "measurement_status":"valid", "threshold_authoritative":true,
        "threshold_source":"benches/measurement_manifest.json", "threshold_ms":budget,
        "measurement_scope":format!("query_command_to_{operation}"),
        "observed_outcome":{"endpoint":operation,"residency":"owned","durability_at_endpoint":"not_required",
            "completed":samples.iter().all(|s| s[operation].as_u64().is_some())},
        "measurement_role":"promise_health", "present_included":false,
        "omitted_work":["GPU upload and submission", "compositor and display present"],
        "parameter_value":targets, "parameter_unit":"targets", "bytes_per_target":bytes,
        "total_bytes":targets*bytes, "mode":mode, "latency_kind":operation,
        "repetition_count":repetitions, "independent_fixtures":true, "cache_state":"warm_in_memory",
        "sample_elapsed_ms":latencies.raw, "raw_samples":samples,
        "mean_ms":latencies.mean, "median_ms":latencies.median, "max_ms":latencies.maximum,
        "budget_probe_ns":latencies.median*1e6, "budget_probe_label":"median_of_independent_trials",
        "budget_status":latencies.budget_status(budget, repetitions),
        "statistical_claim":"observed repeated-run budget compliance; no population tail guarantee"})
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn latencies_summarize_in_milliseconds_and_judge_the_budget() {
        let samples = [
            json!({"dispatch": 3_000_000}),
            json!({"dispatch": 1_000_000}),
            json!({"dispatch": 2_000_000}),
            json!({"dispatch": 6_000_000}),
        ];
        let latencies = super::Latencies::of(&samples, "dispatch");
        assert_eq!(latencies.raw, [3.0, 1.0, 2.0, 6.0]);
        assert_eq!(latencies.median, 2.5);
        assert_eq!(latencies.maximum, 6.0);
        assert_eq!(latencies.mean, 3.0);
        assert_eq!(latencies.budget_status(2.0, 30), "fail");
        assert_eq!(latencies.budget_status(6.0, 30), "pass");
        assert_eq!(latencies.budget_status(6.0, 29), "uncertain");
        assert_eq!(latencies.budget_status(5.0, 30), "uncertain");
    }
}
