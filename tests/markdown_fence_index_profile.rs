//! Opt-in measurement of the Markdown fence index on a large store-backed
//! file; no timing assertions. Size in bytes from
//! `SCRATCHPAD_FENCE_PROFILE_BYTES` (default 1 GiB).
//! cargo test --release --test markdown_fence_index_profile -- --ignored --nocapture
//! The second test measures a document of nothing but fence lines.
use scratchpad::profile::{GB, run_markdown_fence_index_profile};

#[test]
#[ignore = "builds a 1 GiB store-backed fixture; run explicitly on an idle host"]
fn fence_index_on_a_large_store_backed_file() {
    let bytes = std::env::var("SCRATCHPAD_FENCE_PROFILE_BYTES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(GB);
    let profile = run_markdown_fence_index_profile(bytes);
    println!("{}", serde_json::to_string_pretty(&profile).unwrap());
}

/// Every line a fence line (2 MiB): entries per batch, the UI-thread cost of
/// admitting a batch, and editor frames while the index is built.
/// cargo test --release --test markdown_fence_index_profile dense -- --ignored --nocapture
#[test]
#[ignore = "measures frames; run explicitly on an idle host"]
fn fence_index_on_dense_fence_lines() {
    let profile = scratchpad::profile::run_dense_fence_profile();
    println!("{}", serde_json::to_string_pretty(&profile).unwrap());
}
