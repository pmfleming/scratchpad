#![forbid(unsafe_code)]

use criterion::{BatchSize, BenchmarkId, Criterion, criterion_group};
use scratchpad::app::domain::buffer::PieceTreeLite;
use scratchpad::app::domain::{BufferState, PieceSource, TabManager, TextDocument, WorkspaceTab};
use scratchpad::app::services::session_store::SessionStore;
use scratchpad::app::ui::editor_content::native_editor::{
    CharCursor, CursorRange, EditOperation, OperationRecord,
};
use scratchpad::profile::{CaptureTypingFixture, CapturedDocument, HistoryReplayFixture};
use std::hint::black_box;
use std::time::Duration;

const MB: usize = 1024 * 1024;
const TAB_COUNTS: &[usize] = &[1_000, 10_000];
const PASTE_BYTES: usize = 128 * MB;
const SESSION_TABS: usize = 10_000;
const SESSION_BYTES_PER_BUFFER: usize = 4 * 1024;
const SNAPSHOT_SHARED_ADD_BYTES: usize = 16 * MB;
const SNAPSHOT_SHARED_FRAGMENTS: usize = 20_000;
const LARGE_UNDO_BYTES: usize = 16 * MB;
const BUFFER_UNDO_BYTES: usize = 64 * MB;
const REVERSE_WALK_CHARS: usize = 8 * 1024;
const DENSE_LINE_TEXT_BYTES: usize = 4 * MB;
const DENSE_LINE_LOOKUPS: usize = 1024;
const LONG_LINE_BYTES: usize = 8 * 1024;

fn bench_tab_reorder_latency(c: &mut Criterion) {
    let mut group = c.benchmark_group("tab_reorder_latency");
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_secs(2));

    for &tab_count in TAB_COUNTS {
        let mut manager = tab_manager(tab_count);
        let last_index = tab_count - 1;
        group.bench_with_input(
            BenchmarkId::from_parameter(tab_count),
            &tab_count,
            |b, _| {
                b.iter(|| {
                    black_box(manager.reorder_tab(1, last_index));
                    black_box(manager.reorder_tab(last_index, 1));
                });
            },
        );
    }
    group.finish();
}

fn bench_paste_stress_latency(c: &mut Criterion) {
    let mut group = c.benchmark_group("paste_stress_latency");
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_secs(2));

    group.bench_with_input(
        BenchmarkId::from_parameter(PASTE_BYTES),
        &PASTE_BYTES,
        |b, &insert_bytes| {
            b.iter_batched(
                || {
                    (
                        BufferState::new(
                            "paste_benchmark.txt".to_owned(),
                            utf8_text_of_size(MB),
                            None,
                        ),
                        utf8_text_of_size(insert_bytes),
                    )
                },
                |(mut buffer, inserted)| {
                    let midpoint = buffer.document().piece_tree().len_chars() / 2;
                    buffer.document_mut().insert_direct(midpoint, &inserted);
                    buffer.refresh_text_metadata();
                    black_box(buffer.line_count() + buffer.document().piece_tree().len_bytes())
                },
                BatchSize::LargeInput,
            );
        },
    );
    group.finish();

    bench_paste_insert_phase(c);
    bench_paste_metadata_phase(c);
}

fn bench_paste_insert_phase(c: &mut Criterion) {
    let mut group = short_group(c, "paste_insert_phase");
    group.bench_function(BenchmarkId::from_parameter(PASTE_BYTES), |b| {
        b.iter_batched(
            || {
                (
                    BufferState::new(
                        "paste_insert_phase.txt".to_owned(),
                        utf8_text_of_size(MB),
                        None,
                    ),
                    utf8_text_of_size(PASTE_BYTES),
                )
            },
            |(mut buffer, inserted)| {
                let midpoint = buffer.document().piece_tree().len_chars() / 2;
                buffer.document_mut().insert_direct(midpoint, &inserted);
                black_box(buffer.document().piece_tree().len_bytes())
            },
            BatchSize::LargeInput,
        );
    });
    group.finish();
}

fn bench_paste_metadata_phase(c: &mut Criterion) {
    let mut group = short_group(c, "paste_metadata_phase");
    group.bench_function(BenchmarkId::from_parameter(PASTE_BYTES), |b| {
        b.iter_batched(
            || {
                let mut buffer = BufferState::new(
                    "paste_metadata_phase.txt".to_owned(),
                    utf8_text_of_size(MB),
                    None,
                );
                let inserted = utf8_text_of_size(PASTE_BYTES);
                let midpoint = buffer.document().piece_tree().len_chars() / 2;
                buffer.document_mut().insert_direct(midpoint, &inserted);
                buffer
            },
            |mut buffer| {
                buffer.refresh_text_metadata();
                black_box(buffer.line_count())
            },
            BatchSize::LargeInput,
        );
    });
    group.finish();
}

fn bench_snapshot_shared_edit_latency(c: &mut Criterion) {
    let mut group = short_group(c, "snapshot_shared_edit_latency");
    group.bench_function(
        BenchmarkId::from_parameter(SNAPSHOT_SHARED_ADD_BYTES),
        |b| {
            b.iter_batched(
                || {
                    let mut document = TextDocument::new(utf8_text_of_size(MB));
                    let end = document.piece_tree().len_chars();
                    document.insert_direct(end, &utf8_text_of_size(SNAPSHOT_SHARED_ADD_BYTES));
                    let snapshot = document.snapshot();
                    (document, snapshot)
                },
                |(mut document, snapshot)| {
                    let midpoint = document.piece_tree().len_chars() / 2;
                    document.insert_direct(midpoint, "snapshot-shared edit café 東京\n");
                    black_box(snapshot.len_bytes() + document.piece_tree().len_bytes())
                },
                BatchSize::LargeInput,
            );
        },
    );
    group.finish();
}

fn bench_snapshot_shared_fragmented_edit_latency(c: &mut Criterion) {
    let mut base = TextDocument::new(utf8_text_of_size(MB));
    for index in 0..SNAPSHOT_SHARED_FRAGMENTS {
        let len = base.piece_tree().len_chars();
        base.insert_direct((index * 131) % len, "fragment café 東京\n");
    }

    let mut group = short_group(c, "snapshot_shared_fragmented_edit_latency");
    group.bench_function(
        BenchmarkId::from_parameter(SNAPSHOT_SHARED_FRAGMENTS),
        |b| {
            b.iter_batched(
                || {
                    let document = base.clone();
                    let snapshot = document.snapshot();
                    (document, snapshot)
                },
                |(mut document, snapshot)| {
                    let midpoint = document.piece_tree().len_chars() / 2;
                    document.insert_direct(midpoint, "snapshot-shared fragmented edit\n");
                    black_box(snapshot.len_bytes() + document.piece_tree().len_bytes())
                },
                BatchSize::LargeInput,
            );
        },
    );
    group.finish();
}

fn bench_dense_line_lookup_latency(c: &mut Criterion) {
    let tree = PieceTreeLite::from_string("x\n".repeat(DENSE_LINE_TEXT_BYTES / 2));
    let mut group = short_group(c, "dense_line_lookup_latency");
    group.bench_function(BenchmarkId::from_parameter(DENSE_LINE_TEXT_BYTES), |b| {
        b.iter(|| black_box(look_up_distributed_lines(&tree)));
    });
    group.finish();
}

/// Lines so long that the sampled line starts of a piece are far apart or
/// missing, so a lookup walks much of a piece.
fn bench_long_line_lookup_latency(c: &mut Criterion) {
    let mut group = short_group(c, "long_line_lookup_latency");
    for (name, words) in [
        ("ascii", "plain words "),
        ("mixed", "mostly plain words, one café "),
    ] {
        let mut line = words.repeat(LONG_LINE_BYTES / words.len());
        line.push('\n');
        let tree = PieceTreeLite::from_string(line.repeat(DENSE_LINE_TEXT_BYTES / line.len()));
        group.bench_function(BenchmarkId::from_parameter(name), |b| {
            b.iter(|| black_box(look_up_distributed_lines(&tree)));
        });
    }
    group.finish();
}

fn look_up_distributed_lines(tree: &PieceTreeLite) -> usize {
    let line_count = tree.metrics().newlines + 1;
    let mut checksum = 0usize;
    for index in 0..DENSE_LINE_LOOKUPS {
        let info = tree.line_info((index * 104_729) % line_count);
        checksum = checksum.wrapping_add(info.start_char + info.char_len);
    }
    checksum
}

fn bench_reverse_character_walk_latency(c: &mut Criterion) {
    let text = "界".repeat(REVERSE_WALK_CHARS);
    let tree = PieceTreeLite::from_string(text);
    let mut group = short_group(c, "reverse_character_walk_latency");
    group.bench_function(BenchmarkId::from_parameter(REVERSE_WALK_CHARS), |b| {
        b.iter(|| {
            let mut cursor = tree.char_cursor(tree.len_chars());
            let mut checksum = 0usize;
            while let Some(ch) = cursor.previous_char() {
                checksum = checksum.wrapping_add(ch as usize);
            }
            black_box(checksum)
        });
    });
    group.finish();
}

fn bench_fragmented_tree_edit_latency(c: &mut Criterion) {
    let mut tree = PieceTreeLite::from_string(utf8_text_of_size(MB));
    for index in 0..SNAPSHOT_SHARED_FRAGMENTS {
        let len = tree.len_chars();
        tree.insert_with_source(
            (index * 131) % len,
            "fragment café 東京\n",
            PieceSource::Edit,
        );
    }

    let mut group = short_group(c, "fragmented_tree_edit_latency");
    group.bench_function(
        BenchmarkId::from_parameter(SNAPSHOT_SHARED_FRAGMENTS),
        |b| {
            b.iter(|| {
                let midpoint = tree.len_chars() / 2;
                black_box(tree.insert_with_source(midpoint, "x", PieceSource::Edit));
            });
        },
    );
    group.finish();
}

fn bench_large_paste_undo_latency(c: &mut Criterion) {
    let mut document = TextDocument::new(utf8_text_of_size(MB));
    let inserted = utf8_text_of_size(LARGE_UNDO_BYTES);
    let start = document.piece_tree().len_chars() / 2;
    let end = start + inserted.chars().count();
    document.insert_direct_with_source(start, &inserted, PieceSource::Paste);
    document.push_edit_operation_with_source(
        OperationRecord {
            previous_cursor: CursorRange::one(CharCursor::new(start)),
            next_cursor: CursorRange::one(CharCursor::new(end)),
            edits: vec![EditOperation {
                start_char: start,
                deleted_text: String::new(),
                inserted_text: inserted,
                deleted_spans: Vec::new(),
            }],
        },
        PieceSource::Paste,
    );

    let mut group = short_group(c, "large_paste_undo_latency");
    group.bench_function(BenchmarkId::from_parameter(LARGE_UNDO_BYTES), |b| {
        b.iter_batched(
            || document.clone(),
            |mut candidate| {
                black_box(candidate.undo_last_operation());
                black_box(candidate.piece_tree().len_bytes())
            },
            BatchSize::LargeInput,
        );
    });
    group.finish();
}

/// Undo then redo of one typed character in a 64 MiB file on disk, as a buffer
/// replays them, each ending with whether the text equals the file.
fn bench_buffer_undo_redo_latency(c: &mut Criterion) {
    let mut fixture: Option<HistoryReplayFixture> = None;
    let mut group = short_group(c, "buffer_undo_redo_latency");
    group.bench_function(BenchmarkId::from_parameter(BUFFER_UNDO_BYTES), |b| {
        let fixture = fixture.get_or_insert_with(|| HistoryReplayFixture::new(BUFFER_UNDO_BYTES));
        b.iter(|| {
            fixture.undo();
            fixture.redo();
        });
    });
    group.finish();
}

/// The first keystroke while a session capture of the document is still held,
/// on a document of 20,000 pieces, and the capture before it.
fn bench_capture_then_type_latency(c: &mut Criterion) {
    for (name, typed) in [
        ("session_capture_latency", false),
        ("type_after_capture_latency", true),
    ] {
        let mut group = short_group(c, name);
        for document in [CapturedDocument::Anchored, CapturedDocument::Unanchored] {
            let mut fixture: Option<CaptureTypingFixture> = None;
            group.bench_function(BenchmarkId::from_parameter(document.id()), |b| {
                let fixture = fixture.get_or_insert_with(|| {
                    CaptureTypingFixture::new(SNAPSHOT_SHARED_FRAGMENTS, document)
                });
                b.iter_custom(|iterations| {
                    (0..iterations)
                        .map(|_| {
                            let (capture, edit) = fixture.capture_then_type();
                            if typed { edit } else { capture }
                        })
                        .sum()
                });
            });
        }
        group.finish();
    }
}

fn bench_session_restore_latency(c: &mut Criterion) {
    let fixture = session_fixture(SESSION_TABS);

    let mut startup_group = short_group(c, "session_restore_latency");
    startup_group.bench_function(BenchmarkId::from_parameter(SESSION_TABS), |b| {
        b.iter(|| {
            let restored = fixture
                .store
                .load_startup_visible()
                .expect("load startup-visible session")
                .expect("session exists");
            black_box(restored.tabs.len())
        });
    });
    startup_group.finish();

    let mut completion_group = short_group(c, "session_restore_background_completion");
    completion_group.bench_function(BenchmarkId::from_parameter(SESSION_TABS), |b| {
        b.iter(|| {
            let restored = fixture
                .store
                .load_profiled()
                .expect("load complete session");
            black_box(restored.profile.tab_count)
        });
    });
    completion_group.finish();
}

fn bench_session_persist_latency(c: &mut Criterion) {
    let fixture = session_fixture(SESSION_TABS);
    let mut group = short_group(c, "session_persist_latency");
    group.bench_function(BenchmarkId::from_parameter(SESSION_TABS), |b| {
        b.iter(|| {
            let profile = fixture
                .store
                .persist_profiled(&fixture.tabs, 0, 14.0, true)
                .expect("persist session");
            black_box(profile.tab_count)
        });
    });
    group.finish();
}

struct SessionFixture {
    _directory: tempfile::TempDir,
    store: SessionStore,
    tabs: Vec<WorkspaceTab>,
}

fn session_fixture(tab_count: usize) -> SessionFixture {
    let directory = tempfile::tempdir().expect("create session benchmark directory");
    let store = SessionStore::new(directory.path().join("session"));
    let tabs = (0..tab_count)
        .map(|index| {
            WorkspaceTab::new(BufferState::new(
                format!("session_{index}.txt"),
                utf8_text_of_size(SESSION_BYTES_PER_BUFFER),
                None,
            ))
        })
        .collect::<Vec<_>>();
    store
        .persist(&tabs, 0, 14.0, true)
        .expect("prepare session benchmark fixture");
    SessionFixture {
        _directory: directory,
        store,
        tabs,
    }
}

fn short_group<'a>(
    c: &'a mut Criterion,
    name: &str,
) -> criterion::BenchmarkGroup<'a, criterion::measurement::WallTime> {
    let mut group = c.benchmark_group(name);
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_secs(2));
    group
}

fn tab_manager(tab_count: usize) -> TabManager {
    let tabs = (0..tab_count)
        .map(|index| {
            WorkspaceTab::new(BufferState::new(
                format!("tab_{index}.txt"),
                String::new(),
                None,
            ))
        })
        .collect();
    let mut manager = TabManager::new();
    manager.set_tabs(tabs, 0);
    manager
}

fn utf8_text_of_size(target_bytes: usize) -> String {
    const UNIT: &str = "Scratchpad edits UTF-8: café 東京 Привет مرحبا.\n";
    let repeats = target_bytes.div_ceil(UNIT.len());
    let mut text = UNIT.repeat(repeats);
    while !text.is_char_boundary(target_bytes.min(text.len())) {
        text.pop();
    }
    text.truncate(target_bytes.min(text.len()));
    text
}

criterion_group! {
    name = benches;
    // Ten samples unless the command line asks for more.
    config = Criterion::default().sample_size(10);
    targets =
        bench_tab_reorder_latency,
        bench_paste_stress_latency,
        bench_snapshot_shared_edit_latency,
        bench_snapshot_shared_fragmented_edit_latency,
        bench_dense_line_lookup_latency,
        bench_long_line_lookup_latency,
        bench_reverse_character_walk_latency,
        bench_fragmented_tree_edit_latency,
        bench_large_paste_undo_latency,
        bench_buffer_undo_redo_latency,
        bench_capture_then_type_latency,
        bench_session_restore_latency,
        bench_session_persist_latency
}

fn main() {
    keep_freed_heap();
    benches();
    Criterion::default().configure_from_args().final_summary();
}

/// Runs the benches again in a process whose glibc heap keeps what it frees.
///
/// glibc gives a freed heap top back to the kernel once it passes a limit
/// that moves with what the process freed earlier. Whether a 128 MiB paste
/// case then writes into pages the process still holds or into fresh pages
/// the kernel must fault in and zero (about 40 ms more) was decided by where
/// earlier, unrelated allocations had left holes, so it changed with the size
/// of types the case never touches and with which cases ran before it.
/// Fixed limits make every case time the edit, not the kernel. Skipped when
/// the limits are already set and under valgrind, whose instruction counts
/// do not depend on them and which would not follow the new process.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn keep_freed_heap() {
    use std::os::unix::process::CommandExt;
    const LIMITS: &str =
        "glibc.malloc.mmap_threshold=33554432:glibc.malloc.trim_threshold=4294967295";
    let under_valgrind = std::env::var("LD_PRELOAD").is_ok_and(|value| value.contains("vgpreload"));
    let limits_set = std::env::var_os("GLIBC_TUNABLES").is_some_and(|value| !value.is_empty());
    if limits_set || under_valgrind {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let error = std::process::Command::new(exe)
            .args(std::env::args_os().skip(1))
            .env("GLIBC_TUNABLES", LIMITS)
            .exec();
        eprintln!("running with the heap limits unchanged: {error}");
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn keep_freed_heap() {}
