#![forbid(unsafe_code)]

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use scratchpad::app::services::search::{SearchMode, SearchOptions, SearchProgram, search_program};
use scratchpad::profile::support::count_file_name_hits;
use std::hint::black_box;

const QUERY: &str = "needle";
const FILE_SIZES: &[usize] = &[16 * 1024, 128 * 1024, 1024 * 1024];
const TARGET_COUNTS: &[usize] = &[1, 8, 32];
const BYTES_PER_TARGET: usize = 16 * 1024;
const FILE_NAME_TARGETS: usize = 10_000;
const CASE_INSENSITIVE_BYTES: usize = 1024 * 1024;

fn plain_options() -> SearchOptions {
    SearchOptions {
        mode: SearchMode::PlainText,
        match_case: true,
        whole_word: false,
        ignore_accents: false,
    }
}

fn make_search_text(target_bytes: usize) -> String {
    let line = "alpha beta gamma delta needle epsilon zeta eta theta\n";
    let mut text = String::with_capacity(target_bytes + line.len());
    while text.len() < target_bytes {
        text.push_str(line);
    }
    text.truncate(target_bytes);
    text
}

fn count_matches(text: &str, program: &SearchProgram) -> usize {
    search_program(text, program).matches.len()
}

fn count_matches_across_targets(targets: &[String], program: &SearchProgram) -> usize {
    targets
        .iter()
        .map(|target| count_matches(target, program))
        .sum()
}

fn bench_active_file_size(c: &mut Criterion) {
    let program = SearchProgram::compile(QUERY, plain_options()).expect("valid search query");
    let mut group = c.benchmark_group("search_active_file_size");
    for bytes in FILE_SIZES {
        let text = make_search_text(*bytes);
        group.bench_with_input(BenchmarkId::from_parameter(bytes), bytes, |b, _| {
            b.iter(|| black_box(count_matches(black_box(&text), black_box(&program))));
        });
    }
    group.finish();
}

fn bench_current_files_completion(c: &mut Criterion) {
    bench_aggregate_completion(c, "search_current_files_completion");
}

fn bench_all_tabs_completion(c: &mut Criterion) {
    bench_aggregate_completion(c, "search_all_tabs_completion");
}

fn bench_aggregate_completion(c: &mut Criterion, group_name: &str) {
    let program = SearchProgram::compile(QUERY, plain_options()).expect("valid search query");
    let mut group = c.benchmark_group(group_name);
    for count in TARGET_COUNTS {
        let targets = make_targets(*count);
        group.bench_with_input(BenchmarkId::from_parameter(count), count, |b, _| {
            b.iter(|| {
                black_box(count_matches_across_targets(
                    black_box(&targets),
                    black_box(&program),
                ))
            });
        });
    }
    group.finish();
}

fn bench_current_files_first_response(c: &mut Criterion) {
    bench_first_response(c, "search_current_files_first_response");
}

fn bench_all_tabs_first_response(c: &mut Criterion) {
    bench_first_response(c, "search_all_tabs_first_response");
}

fn bench_first_response(c: &mut Criterion, group_name: &str) {
    let program = SearchProgram::compile(QUERY, plain_options()).expect("valid search query");
    let mut group = c.benchmark_group(group_name);
    for count in TARGET_COUNTS {
        let targets = make_targets(*count);
        group.bench_with_input(BenchmarkId::from_parameter(count), count, |b, _| {
            b.iter(|| {
                let first = targets.first().expect("at least one target");
                black_box(count_matches(black_box(first), black_box(&program)))
            });
        });
    }
    group.finish();
}

/// The extra worker step of a search with file names included: one name per
/// target, matched once (here 10,000 targets, every name a hit or none).
fn bench_file_names(c: &mut Criterion) {
    let program = SearchProgram::compile(QUERY, plain_options()).expect("valid search query");
    for (group_name, stem) in [
        ("search_file_names_hit", "needle"),
        ("search_file_names_miss", "notes"),
    ] {
        let names = (0..FILE_NAME_TARGETS)
            .map(|index| format!("{stem}-{index}-draft.md"))
            .collect::<Vec<_>>();
        let mut group = c.benchmark_group(group_name);
        let id = BenchmarkId::from_parameter(FILE_NAME_TARGETS);
        group.bench_with_input(id, &names, |b, names| {
            b.iter(|| black_box(count_file_name_hits(black_box(names), black_box(&program))));
        });
        group.finish();
    }
}

fn make_targets(count: usize) -> Vec<String> {
    // Exact fixture sizes are part of the throughput contract. These are scanner
    // component benchmarks, not workspace dispatch or user-visible first results.
    (0..count)
        .map(|_| make_search_text(BYTES_PER_TARGET))
        .collect()
}

/// One MiB of lines holding one `needle` each, whose other words are ASCII, a
/// word with an accent on every 16th line, or no ASCII letters at all.
fn case_insensitive_texts() -> [(&'static str, String); 3] {
    let repeated = |line: &dyn Fn(usize) -> &'static str| {
        let mut text = String::with_capacity(CASE_INSENSITIVE_BYTES + 128);
        for index in 0.. {
            if text.len() >= CASE_INSENSITIVE_BYTES {
                break;
            }
            text.push_str(line(index));
        }
        text
    };
    const ASCII: &str = "alpha beta gamma delta needle epsilon zeta eta theta\n";
    [
        ("ascii", repeated(&|_| ASCII)),
        (
            "mostly_ascii",
            repeated(&|index| {
                if index.is_multiple_of(16) {
                    "alpha beta café delta needle epsilon zeta eta theta\n"
                } else {
                    ASCII
                }
            }),
        ),
        (
            "non_ascii",
            repeated(&|_| "привет мир 東京 каша needle вечер утро ночь день\n"),
        ),
    ]
}

/// Search with match-case off, the app's default, by an ASCII query and by one
/// that is not ASCII. Every other search bench and probe has it on.
fn bench_case_insensitive(c: &mut Criterion) {
    let options = SearchOptions {
        match_case: false,
        ..plain_options()
    };
    let texts = case_insensitive_texts();
    for (group_name, query) in [
        ("search_case_insensitive", QUERY),
        ("search_case_insensitive_non_ascii_query", "вечер"),
    ] {
        let program = SearchProgram::compile(query, options).expect("valid search query");
        let mut group = c.benchmark_group(group_name);
        for (name, text) in &texts {
            group.bench_with_input(BenchmarkId::from_parameter(name), text, |b, text| {
                b.iter(|| black_box(count_matches(black_box(text), black_box(&program))));
            });
        }
        group.finish();
    }
}

/// Search that ignores accents, over the same texts.
fn bench_ignoring_accents(c: &mut Criterion) {
    let options = SearchOptions {
        match_case: false,
        ignore_accents: true,
        ..plain_options()
    };
    let program = SearchProgram::compile(QUERY, options).expect("valid search query");
    let mut group = c.benchmark_group("search_ignoring_accents");
    for (name, text) in &case_insensitive_texts() {
        group.bench_with_input(BenchmarkId::from_parameter(name), text, |b, text| {
            b.iter(|| black_box(count_matches(black_box(text), black_box(&program))));
        });
    }
    group.finish();
}

criterion_group! {
    name = benches;
    config = Criterion::default().sample_size(10);
    targets =
        bench_active_file_size,
        bench_current_files_completion,
        bench_current_files_first_response,
        bench_all_tabs_completion,
        bench_all_tabs_first_response,
        bench_file_names,
        bench_case_insensitive,
        bench_ignoring_accents
}
criterion_main!(benches);
