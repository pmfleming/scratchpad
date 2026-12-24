use super::super::name_hits::name_match;
use super::super::stop::{SearchStop, Searched, StopSignal};
use super::results::SearchResultAccumulator;
use super::{SearchRequest, SearchResult, SearchTargetSnapshot};
use crate::app::app_state::search_state::SearchStatus;
use crate::app::app_state::search_state::fragments::{
    INTRA_BUFFER_PARALLELISM_MIN_CHUNKS, SEARCH_FRAGMENT_CHUNK_CHARS, intra_buffer_parallelism,
    search_target_ranges,
};
use crate::app::services::search::SearchProgram;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::thread;

use crate::app::app_state::search_state::SEARCH_RESULT_LIMIT_MESSAGE;

const SEARCH_TARGET_PARALLELISM_CAP: usize = 8;
const SEARCH_TARGET_PARALLELISM_MIN_TARGETS: usize = 4;

struct TargetSearchOutcome {
    target_index: usize,
    ranges: Vec<Range<usize>>,
    name: Option<Range<usize>>,
}

pub(crate) fn process_search_request(
    request: SearchRequest,
    latest_generation: &AtomicU64,
) -> Option<SearchResult> {
    process_search_request_with_partials(request, latest_generation, None)
}

pub(crate) fn process_search_request_with_partials(
    request: SearchRequest,
    latest_generation: &AtomicU64,
    mut partial_emit: Option<&mut dyn FnMut(SearchResult)>,
) -> Option<SearchResult> {
    let generation = request.generation;
    let program = match SearchProgram::compile(&request.query, request.options) {
        Ok(program) => program.with_result_limit(request.result_limit),
        Err(error) => {
            let status = SearchStatus::InvalidQuery(error.message().to_owned());
            return Some(empty_result(generation, status));
        }
    };

    let mut results = SearchResultAccumulator::default();
    let ended = if search_target_parallelism(request.targets.len()) <= 1 {
        process_search_targets_serial(
            &request,
            &program,
            latest_generation,
            &mut results,
            partial_emit,
        )
    } else {
        process_search_targets_parallel(
            &request,
            &program,
            latest_generation,
            &mut results,
            &mut partial_emit,
        )
    };
    let reported = match ended {
        Ok(()) => Ok(results.finish(generation)),
        Err(SearchStop::LimitReached) => overflow_preview(
            &program,
            &request.targets,
            request.result_limit,
            generation,
            latest_generation,
        ),
        Err(stop) => Err(stop),
    };
    let result = match reported {
        Ok(result) => result,
        Err(SearchStop::Failed(cause)) => empty_result(generation, SearchStatus::Error(cause)),
        Err(SearchStop::Cancelled | SearchStop::LimitReached) => return None,
    };
    (latest_generation.load(Ordering::Relaxed) == generation).then_some(result)
}

/// Over the result limit: the first `limit` matches in target order, for
/// display beside the limit error.
fn overflow_preview(
    program: &SearchProgram,
    targets: &[SearchTargetSnapshot],
    limit: usize,
    generation: u64,
    latest_generation: &AtomicU64,
) -> Searched<SearchResult> {
    let program = SearchProgram::compile(program.query(), program.options())
        .map_err(|error| SearchStop::Failed(error.message().to_owned()))?;
    let mut previews = SearchResultAccumulator::default();
    let mut remaining = limit;
    for target in targets {
        if remaining == 0 {
            break;
        }
        let ranges = super::super::fragments::search_target_prefix(
            &target.document_snapshot,
            target.search_range.clone(),
            &program,
            generation,
            latest_generation,
            remaining,
        )
        .map_err(|stop| stop.in_file(&target.buffer_label))?;
        remaining -= ranges.len();
        previews.push_target_matches(target, &ranges, None);
    }
    let mut result = previews.finish(generation);
    result.status = SearchStatus::Error(SEARCH_RESULT_LIMIT_MESSAGE.into());
    Ok(result)
}

/// One target's matches, counted against the result limit of the whole search.
fn search_target(
    target: &SearchTargetSnapshot,
    program: &SearchProgram,
    generation: u64,
    latest_generation: &AtomicU64,
    intra_parallelism: usize,
) -> Searched<Vec<Range<usize>>> {
    let ranges = search_target_ranges(
        &target.document_snapshot,
        target.search_range.clone(),
        program,
        generation,
        latest_generation,
        intra_parallelism,
    )
    .map_err(|stop| stop.in_file(&target.buffer_label))?;
    if program.reserve_result_matches(ranges.len()) {
        Ok(ranges)
    } else {
        Err(SearchStop::LimitReached)
    }
}

fn process_search_targets_serial(
    request: &SearchRequest,
    program: &SearchProgram,
    latest_generation: &AtomicU64,
    results: &mut SearchResultAccumulator,
    mut partial_emit: Option<&mut dyn FnMut(SearchResult)>,
) -> Searched<()> {
    let generation = request.generation;
    let target_count = request.targets.len();
    let intra_parallelism = intra_buffer_parallelism();
    let mut last_emitted_match_count = 0usize;

    for (index, target) in request.targets.iter().enumerate() {
        if latest_generation.load(Ordering::Relaxed) != generation {
            return Err(SearchStop::Cancelled);
        }
        let ranges = search_target(
            target,
            program,
            generation,
            latest_generation,
            intra_parallelism,
        )?;
        let name = name_match(target, program, request.include_file_names);
        results.push_target_matches(target, &ranges, name);

        if let Some(emit) = partial_emit.as_deref_mut()
            && index + 1 < target_count
            && latest_generation.load(Ordering::Relaxed) == generation
            && should_publish_partial(results.match_count(), last_emitted_match_count, index)
        {
            emit(results.partial_snapshot(generation, index + 1, target_count));
            last_emitted_match_count = results.match_count();
        }
    }
    Ok(())
}

fn process_search_targets_parallel(
    request: &SearchRequest,
    program: &SearchProgram,
    latest_generation: &AtomicU64,
    results: &mut SearchResultAccumulator,
    partial_emit: &mut Option<&mut dyn FnMut(SearchResult)>,
) -> Searched<()> {
    let (outcome_tx, outcome_rx) = mpsc::channel::<TargetSearchOutcome>();
    let threads = search_target_parallelism(request.targets.len());
    let search = SharedSearch {
        request,
        program,
        latest_generation,
        unclaimed: AtomicUsize::new(0),
        longest_for_one_thread: longest_for_one_thread(&request.targets, threads),
        several_threads: Mutex::new(()),
        stop: StopSignal::default(),
    };
    thread::scope(|scope| {
        for _ in 0..threads {
            let tx = outcome_tx.clone();
            let search = &search;
            scope.spawn(move || search.search_unclaimed(&tx));
        }
        drop(outcome_tx);
        collect_parallel_outcomes(outcome_rx, results, request, partial_emit);
    });
    let ended = if program.result_limit_exceeded() {
        Err(SearchStop::LimitReached)
    } else if search.stop.is_raised() {
        Err(SearchStop::Cancelled)
    } else {
        Ok(())
    };
    search.stop.conclude(ended)
}

/// One search over many files on several threads. Each thread takes the next
/// file that none has taken, so all of them work on the files whose results
/// are shown first, and a thread with a long file holds up no other file.
struct SharedSearch<'a> {
    request: &'a SearchRequest,
    program: &'a SearchProgram,
    latest_generation: &'a AtomicU64,
    /// The first target that no thread has taken.
    unclaimed: AtomicUsize,
    longest_for_one_thread: usize,
    /// Held by the thread whose file is searched by several.
    several_threads: Mutex<()>,
    stop: StopSignal,
}

impl SharedSearch<'_> {
    /// One thread: searches files until none is left or the search ends.
    fn search_unclaimed(&self, outcomes: &mpsc::Sender<TargetSearchOutcome>) {
        while let Some((target_index, target)) = self.claim() {
            match self.search(target_index, target) {
                Ok(outcome) => {
                    if outcomes.send(outcome).is_err() {
                        return;
                    }
                }
                Err(reason) => {
                    self.stop.raise(reason);
                    return;
                }
            }
        }
    }

    fn claim(&self) -> Option<(usize, &SearchTargetSnapshot)> {
        if self.stop.is_raised() || self.program.result_limit_exceeded() {
            return None;
        }
        let index = self.unclaimed.fetch_add(1, Ordering::Relaxed);
        Some((index, self.request.targets.get(index)?))
    }

    fn search(
        &self,
        target_index: usize,
        target: &SearchTargetSnapshot,
    ) -> Searched<TargetSearchOutcome> {
        let generation = self.request.generation;
        if self.latest_generation.load(Ordering::Relaxed) != generation {
            return Err(SearchStop::Cancelled);
        }
        // Without waiting: while another long file has the threads, one is enough.
        let several_threads = (searched_chars(target) > self.longest_for_one_thread)
            .then(|| self.several_threads.try_lock().ok())
            .flatten();
        let parallelism = match several_threads {
            Some(_) => intra_buffer_parallelism(),
            None => 1,
        };
        let ranges = search_target(
            target,
            self.program,
            generation,
            self.latest_generation,
            parallelism,
        )?;
        drop(several_threads);
        Ok(TargetSearchOutcome {
            target_index,
            ranges,
            name: name_match(target, self.program, self.request.include_file_names),
        })
    }
}

fn searched_chars(target: &SearchTargetSnapshot) -> usize {
    match &target.search_range {
        Some(range) => range.len(),
        None => target.document_snapshot.document_length().chars,
    }
}

/// The length over which a file is searched by several threads: such a file
/// is more than one of the `threads` has to do if the text is shared out
/// evenly, so the others would be done and wait for it. Below that every
/// thread has files of its own, and more threads only get in their way.
fn longest_for_one_thread(targets: &[SearchTargetSnapshot], threads: usize) -> usize {
    let all: usize = targets.iter().map(searched_chars).sum();
    (all / threads).max(INTRA_BUFFER_PARALLELISM_MIN_CHUNKS * SEARCH_FRAGMENT_CHUNK_CHARS)
}

fn collect_parallel_outcomes(
    outcome_rx: mpsc::Receiver<TargetSearchOutcome>,
    results: &mut SearchResultAccumulator,
    request: &SearchRequest,
    partial_emit: &mut Option<&mut dyn FnMut(SearchResult)>,
) {
    let target_count = request.targets.len();
    let mut last_emitted_match_count = 0usize;
    let mut next_index = 0usize;
    let mut pending: HashMap<usize, TargetSearchOutcome> = HashMap::new();
    while let Ok(outcome) = outcome_rx.recv() {
        pending.insert(outcome.target_index, outcome);
        while let Some(outcome) = pending.remove(&next_index) {
            let target = &request.targets[next_index];
            results.push_target_matches(target, &outcome.ranges, outcome.name);
            next_index += 1;
            if let Some(emit) = partial_emit.as_deref_mut()
                && next_index < target_count
                && should_publish_partial(
                    results.match_count(),
                    last_emitted_match_count,
                    next_index.saturating_sub(1),
                )
            {
                emit(results.partial_snapshot(request.generation, next_index, target_count));
                last_emitted_match_count = results.match_count();
            }
        }
    }
}

/// A search that ends in `status` with nothing found.
fn empty_result(generation: u64, status: SearchStatus) -> SearchResult {
    SearchResult {
        generation,
        matches: Vec::new(),
        result_groups: Vec::new(),
        name_hits: super::super::name_hits::NameHits::default(),
        displayed_match_count: 0,
        status,
    }
}

fn should_publish_partial(
    current_match_count: usize,
    last_emitted_match_count: usize,
    completed_target_index: usize,
) -> bool {
    const MINIMUM_PARTIAL_MATCH_DELTA: usize = 64;
    // Each partial owns a complete prefix. Geometric growth bounds cumulative
    // cloning to linear work while preserving the first available match and final result.
    completed_target_index == 0
        || (last_emitted_match_count == 0 && current_match_count > 0)
        || current_match_count
            >= last_emitted_match_count
                .saturating_add(last_emitted_match_count.max(MINIMUM_PARTIAL_MATCH_DELTA))
}

fn search_target_parallelism(target_count: usize) -> usize {
    if target_count < SEARCH_TARGET_PARALLELISM_MIN_TARGETS {
        return 1;
    }

    thread::available_parallelism()
        .map_or(1, |parallelism| {
            parallelism.get().min(SEARCH_TARGET_PARALLELISM_CAP)
        })
        .min(target_count)
}

#[cfg(test)]
mod partial_tests {
    use super::{
        AtomicU64, Mutex, Ordering, SearchProgram, SearchRequest, SearchStatus,
        SearchTargetSnapshot, SharedSearch, StopSignal, longest_for_one_thread,
        process_search_request_with_partials,
    };
    use crate::app::app_state::search_state::worker::SearchFileIdentity;
    use crate::app::domain::TextDocument;
    use crate::app::services::search::SearchOptions;
    use std::assert_matches;

    fn request(count: usize) -> SearchRequest {
        let text = TextDocument::new("needle ".repeat(50)).snapshot();
        let empty = TextDocument::new("no matches".into()).snapshot();
        SearchRequest {
            result_limit: crate::app::app_state::search_state::MAX_SEARCH_RESULTS,
            generation: 1,
            query: "needle".into(),
            options: SearchOptions::default(),
            include_file_names: false,
            targets: (0..count)
                .map(|index| SearchTargetSnapshot {
                    file_identity: SearchFileIdentity::Untitled(index as u64),
                    tab_index: index,
                    view_id: index as u64,
                    buffer_id: index as u64,
                    tab_label: format!("tab-{index}"),
                    buffer_label: format!("file-{index}"),
                    document_snapshot: if index == 0 {
                        empty.clone()
                    } else {
                        text.clone()
                    },
                    search_range: None,
                })
                .collect(),
        }
    }

    #[test]
    fn streamed_prefixes_deliver_first_matches_and_bound_copying_in_both_paths() {
        for count in [3, 200] {
            let current = AtomicU64::new(1);
            let mut prefixes = Vec::new();
            let result = process_search_request_with_partials(
                request(count),
                &current,
                Some(&mut |result| {
                    let SearchStatus::Searching {
                        scanned_targets, ..
                    } = result.status
                    else {
                        panic!("partial status");
                    };
                    assert_eq!(result.matches.len(), scanned_targets.saturating_sub(1) * 50);
                    prefixes.push((scanned_targets, result.matches.len()));
                }),
            )
            .unwrap();
            assert_eq!(
                prefixes.iter().find(|(_, matches)| *matches > 0),
                Some(&(2, 50))
            );
            assert_eq!(result.matches.len(), (count - 1) * 50);
            assert!(
                prefixes.iter().map(|(_, matches)| matches).sum::<usize>()
                    <= 2 * result.matches.len()
            );
            assert_matches!(result.status, SearchStatus::Ready);
            for (index, matched) in result.matches.iter().enumerate() {
                assert_eq!(matched.tab_index, 1 + index / 50);
                assert_eq!(matched.range, (index % 50) * 7..(index % 50) * 7 + 6);
            }
        }
    }

    /// The files are not shared out beforehand: a thread whose others are busy
    /// with long files searches all the rest, and stops when the search ends.
    #[test]
    fn a_thread_takes_the_next_file_until_none_is_left_or_the_search_ends() {
        let request = request(40);
        let program = SearchProgram::compile(&request.query, request.options).unwrap();
        for (generation, already_taken, found) in [(1, 0, 40), (1, 25, 15), (2, 0, 0)] {
            let search = SharedSearch {
                request: &request,
                program: &program,
                latest_generation: &AtomicU64::new(generation),
                unclaimed: already_taken.into(),
                longest_for_one_thread: usize::MAX,
                several_threads: Mutex::default(),
                stop: StopSignal::default(),
            };
            let (sender, outcomes) = std::sync::mpsc::channel();
            search.search_unclaimed(&sender);
            search.search_unclaimed(&sender);
            drop(sender);
            let indexes: Vec<_> = outcomes.iter().map(|found| found.target_index).collect();
            assert_eq!(
                indexes,
                (already_taken..already_taken + found).collect::<Vec<_>>()
            );
            // A replaced search is stopped by the first file that is taken.
            assert_eq!(search.stop.is_raised(), generation == 2);
        }
    }

    /// Several threads search a file only when it is more than one thread's
    /// share, and only one file at a time; a second one does not wait.
    #[test]
    fn a_long_file_gets_several_threads_unless_another_has_them() {
        const WINDOW: usize = super::SEARCH_FRAGMENT_CHUNK_CHARS;
        let mut request = request(40);
        assert_eq!(longest_for_one_thread(&request.targets, 8), 4 * WINDOW);
        let long = TextDocument::new("needle \n".repeat(WINDOW)).snapshot();
        for target in &mut request.targets {
            target.document_snapshot = long.clone();
        }
        // As long as the others: every thread has enough of its own.
        assert_eq!(longest_for_one_thread(&request.targets, 8), 5 * 8 * WINDOW);
        request.targets.truncate(2);
        let program = SearchProgram::compile(&request.query, request.options).unwrap();
        let search = SharedSearch {
            request: &request,
            program: &program,
            latest_generation: &AtomicU64::new(1),
            unclaimed: 0.into(),
            longest_for_one_thread: 4 * WINDOW,
            several_threads: Mutex::default(),
            stop: StopSignal::default(),
        };
        let alone = search.search(0, &request.targets[0]).ok().unwrap();
        assert!(search.several_threads.try_lock().is_ok(), "given back");
        let taken = search.several_threads.lock().unwrap();
        let beside = search.search(1, &request.targets[1]).ok().unwrap();
        drop(taken);
        assert_eq!(alone.ranges.len(), WINDOW);
        assert_eq!(alone.ranges, beside.ranges);
    }

    #[test]
    fn cancelling_after_a_partial_does_not_publish_a_completed_result() {
        let current = AtomicU64::new(1);
        assert!(
            process_search_request_with_partials(
                request(200),
                &current,
                Some(&mut |result| {
                    if !result.matches.is_empty() {
                        current.store(2, Ordering::Relaxed);
                    }
                })
            )
            .is_none()
        );
    }
}

#[cfg(test)]
mod budget_tests {
    use super::{
        AtomicU64, SearchRequest, SearchStatus, SearchTargetSnapshot,
        process_search_request_with_partials,
    };
    use crate::app::app_state::search_state::worker::SearchFileIdentity;
    use crate::app::domain::TextDocument;
    use crate::app::services::search::SearchOptions;
    use std::assert_matches;

    #[test]
    fn recommended_limit_bounds_previews_and_unlimited_preserves_all_matches() {
        use crate::app::app_state::search_state::MAX_SEARCH_RESULTS;
        for (count, limit) in [
            (1, MAX_SEARCH_RESULTS),
            (4, MAX_SEARCH_RESULTS),
            (1, usize::MAX),
            (4, usize::MAX),
        ] {
            let document =
                TextDocument::new("needle ".repeat(MAX_SEARCH_RESULTS / count + 1)).snapshot();
            let request = SearchRequest {
                result_limit: limit,
                generation: 1,
                query: "needle".into(),
                options: SearchOptions::default(),
                include_file_names: false,
                targets: (0..count)
                    .map(|index| SearchTargetSnapshot {
                        file_identity: SearchFileIdentity::Untitled(index as u64),
                        tab_index: index,
                        view_id: index as u64,
                        buffer_id: index as u64,
                        tab_label: "tab".into(),
                        buffer_label: "buffer".into(),
                        document_snapshot: document.clone(),
                        search_range: None,
                    })
                    .collect(),
            };
            let result = process_search_request_with_partials(
                request,
                &AtomicU64::new(1),
                Some(&mut |partial| assert!(partial.matches.len() <= limit)),
            )
            .unwrap();
            if limit == usize::MAX {
                assert_matches!(result.status, SearchStatus::Ready);
                assert_eq!(
                    result.matches.len(),
                    (MAX_SEARCH_RESULTS / count + 1) * count
                );
            } else {
                assert_matches!(result.status, SearchStatus::Error(_));
                assert_eq!(result.matches.len(), limit);
                assert!(!result.result_groups.is_empty());
            }
        }
    }
}

#[cfg(test)]
mod unreadable_tests;
