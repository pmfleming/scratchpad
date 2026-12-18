//! The session maintenance fixture's cold reads, in a test process of their
//! own: every sample spawns `fadvise` to evict the database's cached pages,
//! and a spawned process holds a copy of each open descriptor until it
//! executes. In the library's test process that refused the session lock to
//! database tests reopening a session at the same moment.
use scratchpad::app::services::session_store::SessionMaintenanceFixture;

#[test]
fn cold_reads_sample_every_read_while_saves_run() {
    let root = tempfile::tempdir().unwrap();
    let text = "line\n".repeat(64);
    let mut fixture = SessionMaintenanceFixture::new(root.path().join("session"), text, 1).unwrap();
    fixture.seed_aged(4096, 2).unwrap();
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
