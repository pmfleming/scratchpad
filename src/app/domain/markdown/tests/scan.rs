//! The streaming scanner and the scan job, independent of chunking.
use super::support::{
    metrics_guard, reference_states, sample_markdown, scan, states, store_document,
};
use crate::app::domain::TextDocument;
use crate::app::domain::markdown::{
    ALL_HTML_ENDS, BATCH_MAX_ENTRIES, FENCE_SCAN_STEP_BYTES, FenceIndex, FenceIndexStatus,
    FenceLineScanner, FenceScanStatus, line_class,
};
use rand::{RngExt, SeedableRng, rngs::StdRng};
use std::ops::ControlFlow;

#[test]
fn split_feeding_matches_line_by_line_classification() {
    let _metrics = metrics_guard();
    let text = sample_markdown(200, "\r\n")
        + "```\n~~~~\n  ~~~ x`y\n- ```js\n  ```\n> ~~~\n1. x\n10) y\n* \n<!-- c -->\n<div>\n<pre>\n<!--\na\rb\n\r\n"
        + "- **a** x\n* * *\n- - -\n- * * *\n- - x\n2. y\n01. z\n1234567890. no\n-\tx\n1.\t  y\n>\tq\n> > - ```\n"
        + "<pre>x</pre>\n<span a=\"1\" b=c d>\n</span >\n<https://a.b>\n< 5\n<!-->\n<?>\n<![CDATA[x]]>\n"
        + "</div>\n<div/>\n<details open>\n<!DOCTYPE html>\n#\n####### x\n|-|:-:|\n===\n--\n-\n- \n> - > 1. - x\n"
        + "x </script> y\n-->\n?>\n]]>\n</pre> x </textarea>\n        - deep\n";
    let expected: Vec<_> = text.split('\n').map(line_class).collect();
    for seed in 0..20 {
        let mut rng = StdRng::seed_from_u64(seed);
        let bytes = text.as_bytes();
        let mut scanner = FenceLineScanner::wanting(ALL_HTML_ENDS);
        let mut found = Vec::new();
        let mut start = 0;
        while start < bytes.len() {
            let end = (start + rng.random_range(1..9)).min(bytes.len());
            let _ = scanner.feed(&bytes[start..end], |marker| {
                found.push(*marker);
                ControlFlow::Continue(ALL_HTML_ENDS)
            });
            start = end;
        }
        found.push(scanner.finish_line());
        assert_eq!(found, expected, "seed {seed}");
    }
}

#[test]
fn step_size_does_not_change_the_index() {
    let _metrics = metrics_guard();
    let text = sample_markdown(3_000, "\n");
    let document = TextDocument::new(text.clone());
    let expected = reference_states(&text);
    for step_bytes in [1, 7, 4096, usize::MAX] {
        let mut index = FenceIndex::new();
        scan(&mut index, &document, step_bytes);
        assert_eq!(index.status(), FenceIndexStatus::Complete, "{step_bytes}");
        assert_eq!(states(&index, expected.len()), expected, "{step_bytes}");
        assert_eq!(index.frontier(), expected.len());
    }
}

#[test]
fn the_first_step_publishes_at_once_and_later_steps_are_batched() {
    let _metrics = metrics_guard();
    let document = TextDocument::new(sample_markdown(100_000, "\n"));
    let mut index = FenceIndex::new();
    let batches = scan(&mut index, &document, 4096);
    assert!(batches.len() >= 2);
    let first = &batches[0];
    assert_eq!(first.status, FenceScanStatus::Running);
    assert_eq!(first.stats.steps, 1);
    assert_eq!(first.from_line, 0);
    assert!(first.to_line > 0);
    // Steps between publications are folded into one batch, contiguously.
    for pair in batches.windows(2) {
        assert_eq!(pair[0].to_line, pair[1].from_line);
    }
    let steps: u64 = batches.iter().map(|batch| batch.stats.steps).sum();
    let bytes: u64 = batches.iter().map(|batch| batch.stats.bytes).sum();
    assert_eq!(bytes as usize, document.piece_tree().len_bytes());
    // A step reads whole pieces: at most one piece past its budget.
    let max_piece = 256 * 1024;
    assert!(steps as usize >= document.piece_tree().len_bytes().div_ceil(4096 + max_piece));
    let largest = batches
        .iter()
        .map(|batch| batch.stats.max_step_bytes)
        .max()
        .unwrap();
    assert!(largest as usize <= 4096 + max_piece, "{largest}");
}

#[test]
fn store_bound_scan_matches_owned_scan_and_reads_from_the_store() {
    let _metrics = metrics_guard();
    let text = sample_markdown(5_000, "\r\n");
    let stored = store_document(&text);
    let reads_before = stored
        .session
        .chunk_store_handle()
        .unwrap()
        .epoch()
        .read_count();
    let mut index = FenceIndex::new();
    scan(&mut index, &stored.document, 16 * 1024);
    let expected = reference_states(&text);
    assert_eq!(index.status(), FenceIndexStatus::Complete);
    assert_eq!(states(&index, expected.len()), expected);
    let reads = stored
        .session
        .chunk_store_handle()
        .unwrap()
        .epoch()
        .read_count()
        - reads_before;
    assert!(reads > 0, "the scan must read through the store");
}

/// Every line a fence line: a 1 MiB step finds an entry per four bytes, but
/// stops at the line that fills a batch and publishes it, and the next step
/// resumes at the next line. The index ends exactly as a reference
/// classification says, whatever the line endings or the text's end.
#[test]
fn a_dense_step_stops_at_the_batch_limit_and_resumes_at_the_next_line() {
    // Half the global fence-index budget: exclusive, so no other index is
    // cut short by it.
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    for text in [
        "```\n".repeat(300_000),
        "```\r\n".repeat(200_000) + "```",
        "~~~\n".repeat(BATCH_MAX_ENTRIES) + "after\n",
    ] {
        for stored in [false, true] {
            let mut store = stored.then(|| store_document(&text));
            let owned = TextDocument::new(text.clone());
            let document = store.as_mut().map_or(&owned, |store| &store.document);
            let mut index = FenceIndex::new();
            let batches = scan(&mut index, document, FENCE_SCAN_STEP_BYTES);
            let largest = batches.iter().map(|batch| batch.entries.len()).max();
            assert!(largest <= Some(BATCH_MAX_ENTRIES), "{largest:?}");
            let expected = reference_states(&text);
            assert_eq!(index.status(), FenceIndexStatus::Complete);
            assert_eq!(index.frontier(), expected.len());
            assert_eq!(states(&index, expected.len()), expected);
        }
    }
}
