//! The fence index's line shift: lines added or removed in one place move
//! the entries after them lazily, so repeated edits there rewrite almost
//! nothing, and the index still answers exactly as a full rescan would,
//! whether the edit site moves, scans deliver batches meanwhile, or edits
//! are undone and redone.
use super::index::{PIECES, assert_matches_reference, assert_matches_states, char_offset_of_line};
use super::support::{edit, metrics_guard, reference_states, scan};
use crate::app::domain::TextDocument;
use crate::app::domain::markdown::fence_index::{STORED_ENTRY_BYTES, take_rewritten_entries};
use crate::app::domain::markdown::{FenceIndex, FenceIndexStatus, FenceScanJob};
use rand::{RngExt, SeedableRng, rngs::StdRng};

fn fenced_blocks(blocks: usize) -> String {
    "prose\n```\ncode\n```\n".repeat(blocks)
}

/// Enter and Backspace on line 1 of a document with 40,000 fence entries:
/// the first edit rewrites the few entries before it, the rest none.
#[test]
fn repeated_line_edits_in_one_place_rewrite_almost_no_entries() {
    let _metrics = metrics_guard();
    let mut document = TextDocument::new(fenced_blocks(20_000));
    let mut index = FenceIndex::new();
    scan(&mut index, &document, 1 << 20);
    assert_eq!(index.entry_count(), 40_000);
    take_rewritten_entries();
    for step in 0..200 {
        let at = char_offset_of_line(&document, 1);
        let fence_edit = if step % 2 == 0 {
            edit(&mut document, at, at, "\n")
        } else {
            edit(&mut document, at, at + 1, "")
        };
        index.apply_edit(&fence_edit);
        assert_eq!(index.status(), FenceIndexStatus::Complete);
    }
    let rewritten = take_rewritten_entries();
    assert!(rewritten <= 16, "200 edits rewrote {rewritten} entries");
    assert_matches_reference(&index, &document, "after the edits");
    assert_eq!(
        index.frontier(),
        document.piece_tree().metrics().newlines + 1
    );
}

/// Runs one step of `budget` bytes of the scan `job`, if one runs, applying
/// its batch; the job is dropped once it finished.
fn step_scan(index: &mut FenceIndex, job: &mut Option<Box<FenceScanJob>>, budget: usize) {
    if let Some(running) = job.as_mut() {
        let stepped = running.step(budget);
        if let Some(batch) = stepped.batch {
            index.apply_batch(batch);
        }
        if stepped.finished {
            *job = None;
        }
    }
}

/// Random edits that jump between a few sites, some undone right away, with
/// a scan of a moved frontier delivering its batches step by step between
/// them: after every edit and every batch the index agrees with a
/// reference classification wherever it knows a line, and its charge
/// matches its entries.
#[test]
fn moving_edit_sites_and_batches_in_flight_match_a_reference() {
    let _metrics = metrics_guard();
    for seed in 0..24 {
        let mut rng = StdRng::seed_from_u64(seed);
        let mut document = TextDocument::new(fenced_blocks(400));
        let mut index = FenceIndex::new();
        scan(&mut index, &document, 1 << 20);
        let mut job = None;
        for step in 0..120 {
            let context = format!("seed {seed} step {step}");
            let lines = document.piece_tree().metrics().newlines + 1;
            let site = [1, lines / 3, lines / 2, lines.saturating_sub(3)][rng.random_range(0..4)];
            let at = char_offset_of_line(&document, site.min(lines - 1));
            let inserted = PIECES[rng.random_range(0..PIECES.len())];
            index.apply_edit(&edit(&mut document, at, at, inserted));
            if rng.random_bool(0.3) {
                let undo = at + inserted.chars().count();
                index.apply_edit(&edit(&mut document, at, undo, ""));
            }
            // A batch changes the index, not the text: one reference serves
            // both checks.
            let expected = reference_states(&document.extract_text());
            assert_matches_states(&index, &expected, &context);
            if index.needs_scan() {
                job = Some(index.begin_scan(seed * 1000 + step, document.snapshot()));
            }
            step_scan(&mut index, &mut job, 64);
            assert_matches_states(&index, &expected, &context);
            assert_eq!(
                index.charged_bytes(),
                index.entry_capacity() * STORED_ENTRY_BYTES,
                "{context}"
            );
        }
        while job.is_some() {
            step_scan(&mut index, &mut job, 1 << 20);
        }
        if index.needs_scan() {
            scan(&mut index, &document, 1 << 20);
        }
        assert_eq!(index.status(), FenceIndexStatus::Complete, "seed {seed}");
        assert_matches_reference(&index, &document, &format!("seed {seed} at the end"));
    }
}
