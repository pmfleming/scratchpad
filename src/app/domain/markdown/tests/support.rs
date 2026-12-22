//! Shared helpers: a reference fence classifier, synchronous scans, and
//! owned or store-bound documents.
use crate::app::domain::TextDocument;
use crate::app::domain::markdown::fence_machine::FenceMachine;
use crate::app::domain::markdown::{
    DocumentFences, EditedSpan, FenceEdit, FenceIndex, FenceIndexStatus, FenceScanBatch,
    FenceScanStatus, FenceState, line_class,
};
use crate::app::services::chunk_store::ImportContext;
use crate::app::services::session_store::SessionStore;
use rand::{RngExt, rngs::StdRng};

/// Fence state of every line (`\n`-separated, so a trailing newline gives a
/// last empty line), computed line by line with the fence state machine,
/// independently of the index, its scans and its edits.
pub(super) fn reference_states(text: &str) -> Vec<FenceState> {
    let mut machine = FenceMachine::START;
    text.split('\n')
        .map(|line| machine.advance(&line_class(line)).state())
        .collect()
}

pub(super) fn states(index: &FenceIndex, lines: usize) -> Vec<FenceState> {
    let iterated: Vec<_> = index.states(0..lines).collect();
    let probed: Vec<_> = (0..lines).map(|line| index.state_at(line)).collect();
    assert_eq!(iterated, probed, "states() and state_at() disagree");
    let windows =
        (0..=lines).flat_map(|start| [0, 1, 2, 5, 17].map(|width| (start, start + width)));
    for (start, end) in windows.chain([(0, lines)]) {
        let end = end.min(lines);
        assert_eq!(
            index.code_runs(start..end).collect::<Vec<_>>(),
            code_runs(&iterated, start..end),
            "code_runs({start}..{end}) disagrees with states()"
        );
    }
    iterated
}

/// Runs a scan of `document` to its end on this thread, applying every
/// batch. Returns the batches.
pub(super) fn scan(
    index: &mut FenceIndex,
    document: &TextDocument,
    step_bytes: usize,
) -> Vec<FenceScanBatch> {
    let mut job = index.begin_scan(7, document.snapshot());
    let mut batches = Vec::new();
    loop {
        let step = job.step(step_bytes);
        if let Some(batch) = step.batch {
            index.apply_batch(batch.clone());
            batches.push(batch);
        }
        if step.finished {
            return batches;
        }
    }
}

/// Replaces chars `start..end` of `document` with `inserted` and returns the
/// edit for the index.
pub(super) fn edit(
    document: &mut TextDocument,
    start: usize,
    end: usize,
    inserted: &str,
) -> FenceEdit {
    let removed = document.piece_tree().extract_range(start..end);
    document.delete_char_range_direct(start..end);
    document.insert_direct(start, inserted);
    FenceEdit::after_edit(
        document.piece_tree(),
        EditedSpan {
            start_char: start,
            removed_text: Some(&removed),
            inserted_text: inserted,
        },
    )
}

/// Fences for `document`, with the whole document scanned in one step.
pub(super) fn started(document: &mut TextDocument) -> DocumentFences {
    let mut fences = DocumentFences::start(document);
    scan(fences.index_mut(), document, 1 << 20);
    assert_eq!(fences.index().status(), FenceIndexStatus::Complete);
    fences
}

pub(super) fn scanned(text: &str) -> (FenceIndex, TextDocument) {
    let document = TextDocument::new(text.to_owned());
    let mut index = FenceIndex::new();
    let batches = scan(&mut index, &document, 64);
    assert_eq!(
        batches.last().map(|batch| &batch.status),
        Some(&FenceScanStatus::Complete)
    );
    (index, document)
}

/// A document imported into a chunk store whose cache is disabled, so every
/// read goes to the store, as for a large file opened from disk.
pub(super) struct StoreDocument {
    pub(super) document: TextDocument,
    pub(super) session: SessionStore,
    _root: tempfile::TempDir,
}

pub(super) fn store_document(text: &str) -> StoreDocument {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("doc.md");
    std::fs::write(&path, text).unwrap();
    let session = SessionStore::new(root.path().join("session"));
    let store = session.chunk_store_handle().unwrap();
    let (document, _) = TextDocument::import_utf8_file(
        &path,
        0,
        &ImportContext {
            store: Some(store.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    session.flush_text_chunks().unwrap();
    store.set_limits(0, 0);
    assert!(document.piece_tree().store().is_some());
    StoreDocument {
        document,
        session,
        _root: root,
    }
}

/// A Markdown document of about `lines` lines with headings, prose, tables
/// and fences of every kind, including nested and mismatched markers.
pub(super) fn sample_markdown(lines: usize, line_ending: &str) -> String {
    const BLOCK: &[&str] = &[
        "# Heading é",
        "Some prose with `code` and | a pipe.",
        "| a | b |",
        "|---|:-:|",
        "| 1 | 東京 |",
        "````md",
        "```",
        "inner fence text is code",
        "```",
        "````",
        "~~~ title",
        "```",
        "still inside the tilde fence",
        "~~~",
        "   ```js",
        "    ```",
        "``` not a closer",
        "```",
        "```a`b",
        "after an invalid opener",
    ];
    let mut text = String::new();
    for index in 0..lines {
        text.push_str(BLOCK[index % BLOCK.len()]);
        text.push_str(line_ending);
    }
    text
}

/// Scans record into the global Markdown counters; hold this so tests that
/// assert those counters (the Markdown-off goldens) never see the work.
pub(super) fn metrics_guard() -> crate::app::capacity_metrics::MetricsTestGuard {
    crate::app::capacity_metrics::markdown_work_guard()
}

/// `count` pieces drawn at random from `pieces`, joined.
pub(super) fn random_pieces(rng: &mut StdRng, pieces: &[&str], count: usize) -> String {
    (0..count)
        .map(|_| pieces[rng.random_range(0..pieces.len())])
        .collect()
}

/// A random edit of `document`: up to `span` chars from a random place
/// replaced by up to two random pieces; the edit for the index.
pub(super) fn random_edit(
    rng: &mut StdRng,
    document: &mut TextDocument,
    pieces: &[&str],
    span: usize,
) -> FenceEdit {
    let len = document.piece_tree().len_chars();
    let start = rng.random_range(0..=len);
    let end = rng.random_range(start..=len.min(start + span));
    let count = rng.random_range(0..3);
    let inserted = random_pieces(rng, pieces, count);
    edit(document, start, end, &inserted)
}

/// The runs of consecutive lines of `lines` whose state in `states` is
/// inside a fenced block.
fn code_runs(states: &[FenceState], lines: std::ops::Range<usize>) -> Vec<std::ops::Range<usize>> {
    let mut runs: Vec<std::ops::Range<usize>> = Vec::new();
    for line in lines.filter(|&line| matches!(states[line], FenceState::Inside { .. })) {
        match runs.last_mut() {
            Some(run) if run.end == line => run.end += 1,
            _ => runs.push(line..line + 1),
        }
    }
    runs
}

/// The state of every line of `text` after one scan, one letter per line:
/// `O`utside, `P`rose in a container (`H` a heading there), `I`nside a
/// fence, `U`nknown. Checked against the reference states first.
pub(super) fn state_letters(text: &str) -> String {
    let (index, _) = scanned(text);
    let lines = text.split('\n').count();
    let found = states(&index, lines);
    assert_eq!(found, reference_states(text), "index and reference agree");
    found
        .iter()
        .map(|state| match state {
            FenceState::Outside => 'O',
            FenceState::Inside { .. } => 'I',
            FenceState::Contained { heading: false } => 'P',
            FenceState::Contained { heading: true } => 'H',
            FenceState::Unknown => 'U',
        })
        .collect()
}
