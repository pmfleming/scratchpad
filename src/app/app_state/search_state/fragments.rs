use super::stop::{SearchStop, Searched, StopSignal};
use crate::app::capacity_metrics;
use crate::app::domain::DocumentSnapshot;
use crate::app::domain::buffer::{DocumentChunk, DocumentChunks};
use crate::app::services::search::{self, SearchMode, SearchProgram};
use std::io;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;

// Keep fragment windows near the piece-tree leaf target so edited buffers are
// more likely to expose each chunk as a borrowed span instead of a flattened
// range allocation.
pub(super) const SEARCH_FRAGMENT_CHUNK_CHARS: usize = 256 * 1024;
pub(super) const INTRA_BUFFER_PARALLELISM_MIN_CHUNKS: usize = 4;

pub(super) fn intra_buffer_parallelism() -> usize {
    thread::available_parallelism()
        .map_or(1, |p| p.get().min(8))
        .max(1)
}

struct FragmentSearchContext<'a> {
    snapshot: &'a DocumentSnapshot,
    program: &'a SearchProgram,
    generation: u64,
    latest_generation: &'a AtomicU64,
    intra_parallelism: usize,
}

pub(super) fn search_target_ranges(
    snapshot: &DocumentSnapshot,
    search_range: Option<Range<usize>>,
    program: &SearchProgram,
    generation: u64,
    latest_generation: &AtomicU64,
    intra_parallelism: usize,
) -> Searched<Vec<Range<usize>>> {
    let normalized = search_range
        .map(|range| snapshot.normalize_char_range(range))
        .unwrap_or(0..snapshot.document_length().chars);

    if snapshot.piece_tree().metrics().pieces <= 1 {
        let (text, _) = snapshot.try_search_text(Some(normalized.clone()))?;
        let outcome = search::search_program_interruptible(&text, program, || {
            latest_generation.load(Ordering::Relaxed) == generation
        })
        .ok_or_else(|| SearchStop::of_matcher(program))?;
        debug_assert!(outcome.error.is_none());
        return Ok(without_overlaps(outcome.matches)
            .into_iter()
            .map(|range| range.start + normalized.start..range.end + normalized.start)
            .collect());
    }

    let context = FragmentSearchContext {
        snapshot,
        program,
        generation,
        latest_generation,
        intra_parallelism,
    };
    search_fragmented(context, normalized)
}

struct FragmentSearchPlan<'a> {
    chunks: DocumentChunks<'a>,
    final_boundary: Option<usize>,
}

fn fragment_search_plan<'a>(
    context: &FragmentSearchContext<'a>,
    range: Range<usize>,
) -> FragmentSearchPlan<'a> {
    if range.is_empty() || context.program.query().is_empty() {
        return FragmentSearchPlan {
            chunks: context.snapshot.chunk_iter_for_range(0..0, 1, 0, 0),
            final_boundary: None,
        };
    }

    let whole_word_context = usize::from(context.program.options().whole_word);
    let (chunk_chars, leading_overlap, trailing_overlap, final_boundary) =
        match context.program.options().mode {
            SearchMode::PlainText => {
                let query_chars = context.program.max_match_chars();
                let overlap = query_chars + whole_word_context;
                (
                    SEARCH_FRAGMENT_CHUNK_CHARS.max(query_chars.saturating_mul(4)),
                    overlap,
                    overlap,
                    None,
                )
            }
            SearchMode::Regex => {
                let leading_overlap = 1 + whole_word_context;
                let trailing_overlap = context
                    .program
                    .max_match_chars()
                    .saturating_add(leading_overlap);
                (
                    SEARCH_FRAGMENT_CHUNK_CHARS.max(trailing_overlap.max(1)),
                    leading_overlap,
                    trailing_overlap,
                    Some(range.end),
                )
            }
        };
    FragmentSearchPlan {
        chunks: context.snapshot.chunk_iter_for_range(
            range,
            chunk_chars,
            leading_overlap,
            trailing_overlap,
        ),
        final_boundary,
    }
}

fn search_fragmented(
    context: FragmentSearchContext<'_>,
    range: Range<usize>,
) -> Searched<Vec<Range<usize>>> {
    let plan = fragment_search_plan(&context, range);
    let final_boundary = plan.final_boundary;
    // A thread that finds the limit reached stops the others as a new query does.
    let matches = process_chunks_concurrent(
        plan.chunks,
        context.intra_parallelism,
        context.generation,
        context.latest_generation,
        context.program.result_limit(),
        |chunk| {
            let (window_text, window_offset) = context
                .snapshot
                .try_search_text(Some(chunk.window_range.clone()))?;
            let outcome = search::search_program_window_interruptible(
                window_text.as_ref(),
                context.program,
                chunk
                    .window_range
                    .len()
                    .saturating_sub(chunk.core_range.len()),
                || context.latest_generation.load(Ordering::Relaxed) == context.generation,
            )
            .ok_or_else(|| SearchStop::of_matcher(context.program))?;
            debug_assert!(outcome.error.is_none());
            Ok(outcome
                .matches
                .into_iter()
                .filter_map(|matched| {
                    let start = window_offset + matched.start;
                    let end = window_offset + matched.end;
                    chunk_owns_match(chunk, start, final_boundary).then_some(start..end)
                })
                .collect())
        },
    )
    .map_err(|stop| match stop {
        SearchStop::Cancelled => SearchStop::of_matcher(context.program),
        stop => stop,
    })?;
    if context.program.accept_match_count(matches.len()) {
        Ok(without_overlaps(matches))
    } else {
        Err(SearchStop::LimitReached)
    }
}

/// Leaves out the matches that overlap the one before, so that all of the
/// rest can be replaced. Without match-case the matchers find those as well,
/// and with it neighbouring windows can.
fn without_overlaps(mut matches: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut free_from = 0;
    matches.retain(|range| {
        let free = range.start >= free_from;
        if free {
            free_from = range.end;
        }
        free
    });
    matches
}

/// Overlapping windows report a match only from the chunk whose core owns its
/// start; a regex match starting exactly at the range end belongs to the last chunk.
fn chunk_owns_match(chunk: &DocumentChunk, start: usize, final_boundary: Option<usize>) -> bool {
    chunk.core_range.contains(&start)
        || final_boundary
            .is_some_and(|boundary| chunk.core_range.end == boundary && start == boundary)
}

fn next_chunk_batch(
    chunks: &mut impl Iterator<Item = io::Result<DocumentChunk>>,
) -> io::Result<Vec<DocumentChunk>> {
    // Planning and text loading stay bounded to the same eight windows.
    let batch = chunks.take(8).collect::<io::Result<Vec<_>>>()?;
    capacity_metrics::record_search_chunks(batch.len());
    Ok(batch)
}

/// What every chunk batch of one search shares: its generation, the shared
/// stop signal, the result budget and the per-chunk search.
struct ChunkBatchContext<'a, P> {
    generation: u64,
    latest_generation: &'a AtomicU64,
    stop: &'a StopSignal,
    max_matches: usize,
    process: &'a P,
}

impl<P: Fn(&DocumentChunk) -> Searched<Vec<Range<usize>>> + Sync> ChunkBatchContext<'_, P> {
    fn current(&self) -> bool {
        !self.stop.is_raised() && self.latest_generation.load(Ordering::Relaxed) == self.generation
    }

    fn process_batch(&self, chunks: &[DocumentChunk]) -> Searched<Vec<Vec<Range<usize>>>> {
        let mut matches = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            if !self.current() {
                return Err(SearchStop::Cancelled);
            }
            matches.push((self.process)(chunk)?);
        }
        Ok(matches)
    }

    /// One worker: processes each batch it receives and sends back its
    /// matches, until a batch stops the search or the cohort hangs up.
    fn serve_batches(
        &self,
        receive: &mpsc::Receiver<Vec<DocumentChunk>>,
        results: &mpsc::SyncSender<Vec<Vec<Range<usize>>>>,
    ) {
        while let Ok(chunks) = receive.recv() {
            match self.process_batch(&chunks) {
                Ok(matches) => {
                    if results.send(matches).is_err() {
                        break;
                    }
                }
                Err(stop) => {
                    self.stop.raise(stop);
                    break;
                }
            }
        }
    }
}

fn process_chunks_concurrent(
    mut input: impl Iterator<Item = io::Result<DocumentChunk>>,
    intra_parallelism: usize,
    generation: u64,
    latest_generation: &AtomicU64,
    max_matches: usize,
    process: impl Fn(&DocumentChunk) -> Searched<Vec<Range<usize>>> + Sync,
) -> Searched<Vec<Range<usize>>> {
    let stop = StopSignal::default();
    let context = ChunkBatchContext {
        generation,
        latest_generation,
        stop: &stop,
        max_matches,
        process: &process,
    };
    if !context.current() {
        return Err(SearchStop::Cancelled);
    }
    let chunks = next_chunk_batch(&mut input)?;
    let workers = intra_parallelism.min(chunks.len()).max(1);
    if workers == 1 || chunks.len() < INTRA_BUFFER_PARALLELISM_MIN_CHUNKS {
        return collect_chunk_batches(
            input,
            chunks,
            || context.current(),
            |chunks, matches| {
                let found = std::iter::once(context.process_batch(chunks));
                append_match_batches(matches, max_matches, found)
            },
        );
    }
    capacity_metrics::record_search_intra_buffer_workers(workers);
    let found = process_chunks_with_workers(input, chunks, workers, &context);
    stop.conclude(found)
}

fn process_chunks_with_workers<P: Fn(&DocumentChunk) -> Searched<Vec<Range<usize>>> + Sync>(
    input: impl Iterator<Item = io::Result<DocumentChunk>>,
    chunks: Vec<DocumentChunk>,
    workers: usize,
    context: &ChunkBatchContext<'_, P>,
) -> Searched<Vec<Range<usize>>> {
    // One cohort per target; at most eight windows are outstanding at a time.
    thread::scope(|scope| {
        let mut channels = Vec::with_capacity(workers);
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let (send, receive) = mpsc::sync_channel::<Vec<DocumentChunk>>(0);
            let (results, completed) = mpsc::sync_channel(1);
            handles.push(scope.spawn(move || context.serve_batches(&receive, &results)));
            channels.push((send, completed));
        }
        let result = collect_chunk_batches(
            input,
            chunks,
            || context.current(),
            |chunks, matches| dispatch_batch(&channels, chunks, matches, context.max_matches),
        );
        // Release both sides before joining, including cancellation, read failure
        // and panic paths; no worker can remain blocked sending a result.
        drop(channels);
        for handle in handles {
            if handle.join().is_err() {
                let cause = "a search thread ended unexpectedly".to_owned();
                context.stop.raise(SearchStop::Failed(cause));
            }
        }
        result
    })
}

/// A worker's channels: batches in, their matches out.
type WorkerChannels = (
    mpsc::SyncSender<Vec<DocumentChunk>>,
    mpsc::Receiver<Vec<Vec<Range<usize>>>>,
);

/// Splits `chunks` over the workers, then appends their matches in input
/// order, regardless of completion order. A worker that hung up has raised
/// the reason in the stop signal.
fn dispatch_batch(
    channels: &[WorkerChannels],
    chunks: &[DocumentChunk],
    matches: &mut Vec<Range<usize>>,
    max_matches: usize,
) -> Searched<bool> {
    let batches = chunks.chunks(chunks.len().div_ceil(channels.len()));
    let used = batches.len();
    for ((send, _), batch) in channels.iter().zip(batches) {
        send.send(batch.to_vec())
            .map_err(|_| SearchStop::Cancelled)?;
    }
    let found = channels[..used]
        .iter()
        .map(|(_, completed)| completed.recv().map_err(|_| SearchStop::Cancelled));
    append_match_batches(matches, max_matches, found)
}

fn collect_chunk_batches(
    mut input: impl Iterator<Item = io::Result<DocumentChunk>>,
    mut chunks: Vec<DocumentChunk>,
    current: impl Fn() -> bool,
    mut process: impl FnMut(&[DocumentChunk], &mut Vec<Range<usize>>) -> Searched<bool>,
) -> Searched<Vec<Range<usize>>> {
    let mut matches = Vec::new();
    while current() {
        if chunks.is_empty() || process(&chunks, &mut matches)? {
            return Ok(matches);
        }
        chunks = next_chunk_batch(&mut input)?;
    }
    Err(SearchStop::Cancelled)
}

// true preserves one overflow sentinel so the caller can reject incomplete results.
fn append_match_batches(
    matches: &mut Vec<Range<usize>>,
    max_matches: usize,
    batches: impl IntoIterator<Item = Searched<Vec<Vec<Range<usize>>>>>,
) -> Searched<bool> {
    for batch in batches {
        for mut found in batch? {
            found.truncate(max_matches.saturating_add(1).saturating_sub(matches.len()));
            matches.append(&mut found);
            if matches.len() > max_matches {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A bounded prefix for display after the normal global budget is exceeded.
/// Each scan window remains bounded; overlapping chunks never duplicate hits.
pub(super) fn search_target_prefix(
    snapshot: &DocumentSnapshot,
    search_range: Option<Range<usize>>,
    program: &SearchProgram,
    generation: u64,
    latest_generation: &AtomicU64,
    limit: usize,
) -> Searched<Vec<Range<usize>>> {
    let range = search_range.unwrap_or(0..snapshot.document_length().chars);
    let context = FragmentSearchContext {
        snapshot,
        program,
        generation,
        latest_generation,
        intra_parallelism: 1,
    };
    let plan = fragment_search_plan(&context, range);
    let mut matches = Vec::new();
    for chunk in plan.chunks {
        let chunk = chunk?;
        if latest_generation.load(Ordering::Relaxed) != generation {
            return Err(SearchStop::Cancelled);
        }
        let (text, offset) = snapshot.try_search_text(Some(chunk.window_range.clone()))?;
        let outcome = search::search_program_interruptible(&text, program, || {
            latest_generation.load(Ordering::Relaxed) == generation
        })
        .ok_or_else(|| SearchStop::of_matcher(program))?;
        let owned = (&chunk, plan.final_boundary);
        if append_owned_matches(&mut matches, outcome.matches, offset, owned, limit) {
            return Ok(matches);
        }
    }
    Ok(matches)
}

/// Appends the matches `found` at char `offset` that the chunk owns and
/// that follow the last one kept, until `limit`; whether it was reached.
#[inline]
fn append_owned_matches(
    matches: &mut Vec<Range<usize>>,
    found: Vec<Range<usize>>,
    offset: usize,
    (chunk, final_boundary): (&DocumentChunk, Option<usize>),
    limit: usize,
) -> bool {
    for range in found {
        let range = range.start + offset..range.end + offset;
        if chunk_owns_match(chunk, range.start, final_boundary)
            && matches
                .last()
                .is_none_or(|previous| previous.end <= range.start)
        {
            if matches.len() == limit {
                return true;
            }
            matches.push(range);
        }
    }
    false
}

#[cfg(test)]
mod batching_tests {
    use super::{
        DocumentChunk, SearchStop, process_chunks_concurrent, search_target_prefix,
        search_target_ranges, without_overlaps,
    };
    use crate::app::services::search::{self, SearchMode, SearchProgram};
    use std::io;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::thread;

    fn chunks(count: usize) -> impl Iterator<Item = io::Result<DocumentChunk>> {
        (0..count).map(|index| {
            Ok(DocumentChunk {
                core_range: index..index + 1,
                window_range: index..index + 1,
            })
        })
    }

    #[test]
    fn one_worker_cohort_preserves_order_across_many_bounded_batches() {
        let threads = std::sync::Mutex::new(std::collections::HashSet::new());
        let generation = AtomicU64::new(1);
        let found = process_chunks_concurrent(chunks(37), 3, 1, &generation, usize::MAX, |chunk| {
            threads.lock().unwrap().insert(thread::current().id());
            if chunk.core_range.start.is_multiple_of(8) {
                thread::sleep(std::time::Duration::from_millis(1));
            }
            Ok(vec![chunk.core_range.clone()])
        })
        .unwrap();
        assert_eq!(
            found,
            (0..37).map(|index| index..index + 1).collect::<Vec<_>>()
        );
        assert_eq!(threads.into_inner().unwrap().len(), 3);
        for workers in [1, 4] {
            for count in [0usize, 1, 3, 8, 9, 37] {
                for limit in [0usize, 1, 8, usize::MAX] {
                    let found = process_chunks_concurrent(
                        chunks(count),
                        workers,
                        1,
                        &generation,
                        limit,
                        |chunk| Ok(vec![chunk.core_range.clone()]),
                    )
                    .unwrap();
                    let expected = (0..count.min(limit.saturating_add(1)))
                        .map(|index| index..index + 1)
                        .collect::<Vec<_>>();
                    assert_eq!(
                        found, expected,
                        "workers={workers}, count={count}, limit={limit}"
                    );
                }
            }
        }
    }

    #[test]
    fn failed_cancelled_or_panicked_batches_never_return_partial_completion() {
        for failed_index in [0, 11, 36] {
            for workers in [1, 4] {
                let generation = AtomicU64::new(1);
                let failed = |chunk: &DocumentChunk| {
                    if chunk.core_range.start == failed_index {
                        return Err(SearchStop::Failed("unreadable".into()));
                    }
                    Ok(vec![chunk.core_range.clone()])
                };
                let stop = process_chunks_concurrent(
                    chunks(37),
                    workers,
                    1,
                    &generation,
                    usize::MAX,
                    failed,
                );
                assert_eq!(stop, Err(SearchStop::Failed("unreadable".into())));
                // The same while the window itself is planned.
                let unplanned = chunks(failed_index)
                    .chain(std::iter::once(Err(io::Error::other("unplanned"))))
                    .chain(chunks(4));
                let found = |chunk: &DocumentChunk| Ok(vec![chunk.core_range.clone()]);
                let stop = process_chunks_concurrent(
                    unplanned,
                    workers,
                    1,
                    &generation,
                    usize::MAX,
                    found,
                );
                assert_eq!(stop, Err(SearchStop::Failed("unplanned".into())));
            }
        }
        let generation = AtomicU64::new(1);
        let replaced =
            process_chunks_concurrent(chunks(37), 4, 1, &generation, usize::MAX, |chunk| {
                if chunk.core_range.start == 11 {
                    generation.store(2, Ordering::Relaxed);
                }
                Ok(vec![chunk.core_range.clone()])
            });
        assert_eq!(replaced, Err(SearchStop::Cancelled));
        generation.store(1, Ordering::Relaxed);
        let panicked =
            process_chunks_concurrent(chunks(37), 4, 1, &generation, usize::MAX, |chunk| {
                assert_ne!(chunk.core_range.start, 11, "injected worker panic");
                Ok(vec![chunk.core_range.clone()])
            });
        assert!(matches!(panicked, Err(SearchStop::Failed(_))));
    }

    #[test]
    fn bounded_planning_preserves_unicode_regex_and_nonoverlapping_plain_matches() {
        use crate::app::domain::TextDocument;
        use crate::app::services::search::SearchOptions;
        let text = format!("{}\n{}", "aaéaaa 東京\n".repeat(200_000), "aaaaa");
        let snapshot = TextDocument::new(text.clone()).snapshot();
        assert!(snapshot.piece_tree().metrics().pieces > 8);
        for (query, mode) in [
            ("aaa", SearchMode::PlainText),
            ("東京", SearchMode::PlainText),
            (r"a{2,3}", SearchMode::Regex),
        ] {
            let program = SearchProgram::compile(
                query,
                SearchOptions {
                    mode,
                    match_case: true,
                    ..SearchOptions::default()
                },
            )
            .unwrap();
            let expected = search::search_program(&text, &program).matches;
            let generation = AtomicU64::new(1);
            for workers in [1, 4] {
                assert_eq!(
                    search_target_ranges(&snapshot, None, &program, 1, &generation, workers)
                        .unwrap(),
                    expected
                );
            }
            generation.store(2, Ordering::Relaxed);
            let replaced = search_target_ranges(&snapshot, None, &program, 1, &generation, 4);
            assert_eq!(replaced, Err(SearchStop::Cancelled));
        }
    }

    /// Without match-case the matcher takes the short or the long way for each
    /// window by itself, and the search of the closed documents goes through
    /// `search_target_prefix`: every way finds the matches of the whole text.
    #[test]
    fn windows_without_match_case_find_what_the_whole_text_holds() {
        use crate::app::domain::TextDocument;
        use crate::app::services::search::SearchOptions;
        let plain = "Token aaa cafe\u{301} caf\u{e9} \u{41f}\u{440}\u{438}\u{432}\u{435}\u{442} \u{6771}\u{4eac}\n";
        // Some windows hold a Kelvin sign, which matches "k", and others none.
        let text = format!(
            "{}to\u{212a}en\n{}aaa",
            "ascii token AAA\n".repeat(25_000),
            plain.repeat(25_000)
        );
        let snapshot = TextDocument::new(text.clone()).snapshot();
        assert!(snapshot.piece_tree().metrics().pieces > 4);
        for (query, whole_word, ignore_accents) in [
            ("tOKen", false, false),
            ("token", true, false),
            ("aa", false, false),
            ("caf", true, false),
            ("\u{43f}\u{420}\u{418}", false, false),
            ("\u{6771}\u{4eac}", true, false),
            ("cafe", false, true),
            ("cafe", true, true),
            ("caf\u{e9} CAFE", false, true),
            ("token", true, true),
        ] {
            let options = SearchOptions {
                whole_word,
                ignore_accents,
                ..SearchOptions::default()
            };
            let program = SearchProgram::compile(query, options).unwrap();
            let expected = without_overlaps(search::search_program(&text, &program).matches);
            let generation = AtomicU64::new(1);
            for workers in [1, 4] {
                let found =
                    search_target_ranges(&snapshot, None, &program, 1, &generation, workers);
                assert!(found.unwrap() == expected, "{query}, {workers} workers");
            }
            let prefix =
                search_target_prefix(&snapshot, None, &program, 1, &generation, usize::MAX);
            assert!(prefix.unwrap() == expected, "{query}, listed");
        }
    }
}
