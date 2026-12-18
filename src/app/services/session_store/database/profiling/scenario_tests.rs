//! The maintenance fixture at a tiny size: each scenario's report fields.
use super::{ColdRead, SessionMaintenanceFixture, cold_read_report, record_cold_read};
use std::sync::atomic::AtomicU64;

/// Only reads that evicted the cache and saw physical I/O count as cold;
/// every read stays in the raw samples, and p99 is over the cold ones.
#[test]
fn cold_read_reports_keep_unverified_reads_out_of_the_timings() {
    let (mut timings, mut raw) = (Vec::new(), Vec::new());
    let samples = [
        (300, true, Some(4096)),
        (100, true, Some(1)),
        (999, false, Some(4096)), // eviction failed
        (888, true, Some(0)),     // served from cache
        (777, true, None),        // I/O not observable
        (200, true, Some(10)),
    ];
    for (elapsed, evicted, read_bytes) in samples {
        let sample = ColdRead {
            elapsed,
            evicted,
            read_bytes,
        };
        record_cold_read(&mut timings, &mut raw, sample);
    }
    assert_eq!(timings, [300, 100, 200]);
    let verified: Vec<_> = raw
        .iter()
        .map(|r| r["physical_read_verified"] == true)
        .collect();
    assert_eq!(verified, [true, true, false, false, false, true]);

    let report = cold_read_report(timings, raw, &AtomicU64::new(7));
    assert_eq!(report["cold_read_p99_ns"], 300);
    assert_eq!(report["physical_read_verified_count"], 3);
    assert_eq!(report["read_sample_count"], 6);
    assert_eq!(report["concurrent_saves"], 7);
    let empty = cold_read_report(Vec::new(), Vec::new(), &AtomicU64::new(0));
    assert!(empty["cold_read_p99_ns"].is_null());
}

fn fixture(root: &std::path::Path) -> SessionMaintenanceFixture {
    let text = "line\n".repeat(64);
    let mut fixture = SessionMaintenanceFixture::new(root.join("session"), text, 1).unwrap();
    fixture.seed_aged(4096, 2).unwrap();
    fixture
}

/// Each scenario after `prepare`: whether a save follows the action, and
/// that the session still restores the fixture's text.
#[test]
fn scenarios_save_only_after_edits_and_keep_the_session_restorable() {
    let root = tempfile::tempdir().unwrap();
    let mut fixture = fixture(root.path());
    for (scenario, saves) in [
        ("stored_usage", false),
        ("closed_token_lookup", false),
        ("closed_archive_append", false),
        ("save_after_navigation", true),
        ("save_after_branch", true),
        ("incremental_save", true),
    ] {
        fixture.prepare(scenario).unwrap();
        let (_, save_ns, _) = fixture.sample(scenario).unwrap();
        assert_eq!(save_ns > 0, saves, "{scenario}");
        fixture.verify().unwrap();
    }
    for (label, error) in [
        ("scenario", fixture.sample("unknown").unwrap_err()),
        (
            "aged operation",
            fixture.aged_operation("unknown").unwrap_err(),
        ),
    ] {
        assert!(error.to_string().starts_with("unknown"), "{label}: {error}");
    }
    let config = fixture.storage_configuration().unwrap();
    assert!(config["page_size_bytes"].as_i64().unwrap() > 0);
}

#[test]
fn typing_samples_time_each_edit_and_the_concurrent_save() {
    let root = tempfile::tempdir().unwrap();
    let mut fixture = fixture(root.path());
    for saving in [false, true] {
        let (times, save_ns) = fixture.typing_sample(saving).unwrap();
        assert_eq!(times.len(), 128, "saving={saving}");
        assert_eq!(save_ns > 0, saving);
    }
    assert!(
        SessionMaintenanceFixture::new(root.path().join("session"), String::new(), 0).is_err(),
        "an existing session directory is never reused"
    );
}

#[test]
fn cold_reads_sample_every_read_while_saves_run() {
    let root = tempfile::tempdir().unwrap();
    let mut fixture = fixture(root.path());
    let report = fixture.cold_reads_during_saves().unwrap();
    assert_eq!(report["read_sample_count"], 128);
    let samples = report["cold_read_samples"].as_array().unwrap();
    let verified = samples
        .iter()
        .filter(|s| s["physical_read_verified"] == true)
        .count();
    assert_eq!(report["physical_read_verified_count"], verified);
    fixture.verify().unwrap();
}
