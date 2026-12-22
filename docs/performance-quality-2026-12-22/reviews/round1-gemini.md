# Scratchpad Performance & Quality Review (Round 1)

Reviewed repository: `/home/laufan/Projects/scratchpad` at `HEAD` (`f37d4fb1`), cross-referenced against [rqlens.toml](/home/laufan/Projects/scratchpad/rqlens.toml), [splens.toml](/home/laufan/Projects/scratchpad/splens.toml), [docs/Project Promises.txt](/home/laufan/Projects/scratchpad/docs/Project%20Promises.txt), `target/analysis/lens.db` (Dec 22 00:10 snapshot), and prior performance/quality reports ([docs/performance-lessons-report-2026-05-12.md](/home/laufan/Projects/scratchpad/docs/performance-lessons-report-2026-05-12.md), [docs/fredbuf-performance-experiments.md](/home/laufan/Projects/scratchpad/docs/fredbuf-performance-experiments.md), [docs/performance-2026-11-07/results.md](/home/laufan/Projects/scratchpad/docs/performance-2026-11-07/results.md), [docs/outstanding-quality-performance-work.html](/home/laufan/Projects/scratchpad/docs/outstanding-quality-performance-work.html)). All findings below were verified directly in current source code and `lens.db`.

---

## 1. Eliminate $O(N^2)$ Filesystem-Syscall Path Ownership & Deduplication Scans in `TabManager` and Cold-File Opening

- **Kind**: Performance
- **Evidence**:
  - [src/app/domain/tab_manager.rs:382-400](/home/laufan/Projects/scratchpad/src/app/domain/tab_manager.rs:382-400) (`TabManager::path_owner`): looks up `key` in `self.path_tab_index` (keyed by exact `requested` spelling), and on **every cache miss** falls back to linearly scanning `self.path_tab_index.values()`, calling `stored.matches(key)` -> [CanonicalPathKey::compare](/home/laufan/Projects/scratchpad/src/app/path_identity.rs:133-153). Each `compare` executes two `std::fs::canonicalize` calls plus `same_file` ([src/app/platform/file_identity.rs:9-31](/home/laufan/Projects/scratchpad/src/app/platform/file_identity.rs:9-31): two `open(O_PATH)` + two `fstat` syscalls).
  - [src/app/services/file_controller/open.rs:338-347](/home/laufan/Projects/scratchpad/src/app/services/file_controller/open.rs:338-347) (`accept_cold_file_shell`): for every incoming file in a batch, linearly scans `batch.queued_paths: Vec<CanonicalPathKey>` calling `queued.matches(&path_key)`, then calls `app.tab_manager.find_tab_by_path(&shell.path)` (triggering `path_owner`'s full-table scan), and then `recover_claimed_cold_paths` ([open.rs:431-450](/home/laufan/Projects/scratchpad/src/app/services/file_controller/open.rs:431-450)) calls `path_owner` a second time.
  - [src/app/domain/tab.rs:171-188](/home/laufan/Projects/scratchpad/src/app/domain/tab.rs:171-188) (`WorkspaceTab::remove_duplicate_path_buffers`), called in a loop over every tab by [TabManager::dedupe_duplicate_path_owners](/home/laufan/Projects/scratchpad/src/app/domain/tab_manager.rs:402-419): clones the entire growing `seen: HashSet<CanonicalPathKey>` per tab (`let mut exact_seen = seen.clone()`), then linearly scans `exact_seen.iter().any(|other| other.matches(&key))`.
  - [TabManager::append_restored_tab](/home/laufan/Projects/scratchpad/src/app/domain/tab_manager.rs:120-126) and [TabManager::replace_restored_tab](/home/laufan/Projects/scratchpad/src/app/domain/tab_manager.rs:286-301): invoke full-workspace `dedupe_duplicate_path_owners()` + `rebuild_buffer_tab_index()` on every single streamed or hydrated tab ([src/app/app_state/background_io.rs:506,728](/home/laufan/Projects/scratchpad/src/app/app_state/background_io.rs:506)).
- **The problem and who feels it**:
  - Directly explains the severe **Many Files** regression (`P1` in `docs/outstanding-quality-performance-work.html`: 10,000-file lazy-open times out at 180 s; 1,000 files burn 6.5 s of CPU; introduced in commit `a3519a46`). Opening $N = 10{,}000$ distinct files executes ~50,000,000 pairwise `matches()` calls (~200–300 million filesystem syscalls).
  - Also hits **Session Persistence Restore** (`set_tabs` and streamed restore) and **Many Tabs** (progressive cold-tab hydration) with $O(N^2)$ `HashSet` clones, `PathBuf` clones, and syscalls.
- **Proposed change**:
  - **Work removed**: Eliminates $O(N^2)$ pairwise `CanonicalPathKey::matches` syscalls and $O(N^2)$ `HashSet` clones across `path_owner`, `accept_cold_file_shell`, `dedupe_duplicate_path_owners`, `append_restored_tab`, and `replace_restored_tab`.
  - **Work added**: One ephemeral `stat` / file-ID probe per newly indexed/opened path (never persisted in session state, preserving the `path_identity.rs` contract) plus $O(1)$ hash lookups; live `stored.matches(key)` is still executed to confirm every candidate hit.
  - Specifically:
    1. Add `pub(crate) fn probe_file_id_hint(path: &Path) -> Option<FileIdHint>` in [src/app/platform/file_identity.rs](/home/laufan/Projects/scratchpad/src/app/platform/file_identity.rs) (Unix: `(dev, ino)` from `open(O_PATH)` + `metadata()`; Windows: `(volume_serial, file_id_128)` in [crates/windows_file_identity/src/lib.rs](/home/laufan/Projects/scratchpad/crates/windows_file_identity/src/lib.rs)). Never serialize or store this in session state.
    2. In `TabManager` ([tab_manager.rs](/home/laufan/Projects/scratchpad/src/app/domain/tab_manager.rs)), add ephemeral in-memory secondary hint maps alongside `path_tab_index`: `canonical_path_index: HashMap<PathBuf, Vec<BufferId>>`, `file_id_hint_index: HashMap<FileIdHint, Vec<BufferId>>`, and `symlink_or_unresolved_owners: Vec<BufferId>` (only populated for tabs where `key.requested_path() != key.as_path()` or resolution is not `Resolved`, which is empty in normal 10k-file sets). Update `path_owner` to check: (a) `path_tab_index.get(key)`, (b) `canonical_path_index.get(key.as_path())`, (c) `file_id_hint_index.get(&hint)`, and (d) `symlink_or_unresolved_owners` — confirming every candidate with `confirms(owner)` (`stored.matches(key)`). This preserves exact behavior for hard links (even newly created ones, because `(dev, ino)` matches), replaced files (confirmed live), and retargeted symlinks (`symlink_or_unresolved_owners`).
    3. Introduce a call-scoped `BatchPathDedup` helper (holding temporary `requested`, `comparison`, and `FileIdHint` sets/maps, confirming collisions with `matches()`) and use it in both `FileController::accept_cold_file_shell` (replacing `batch.queued_paths: Vec<CanonicalPathKey>` and removing the duplicate `path_owner` check in `recover_claimed_cold_paths` for the already-checked path) and `TabManager::dedupe_duplicate_path_owners` / `WorkspaceTab::remove_duplicate_path_buffers` (removing the per-tab `seen.clone()` and linear scan).
    4. Make `append_restored_tab` and `replace_restored_tab` deduplicate only the newly added/replaced tab's buffers against the existing `TabManager` indices and update `buffer_tab_index`/`path_tab_index`/hint maps incrementally instead of rebuilding the whole workspace.
- **Expected gain & risk**:
  - **Estimated**: >100× speedup on 10,000-file lazy-open (from >180 s timeout back toward <1 s) and large reduction in file-backed 10,000-tab `set_tabs` / progressive hydration CPU time.
  - **Risk**: Medium. Subtle filesystem edge cases (e.g., an already-open normal file whose *parent directory* is later replaced by a symlink). Mitigated by keeping `symlink_or_unresolved_owners` for any symlinked/unresolved path and always live-confirming candidate matches with `CanonicalPathKey::matches`. Does not grow `WorkspaceTab`, `BufferState`, or `EditorViewState` (all maps live on `TabManager`).
- **How to verify**:
  - `cargo test tab_manager file_controller` (especially `path_owner_rechecks_hard_links_after_replacement`, `restored_aliases_keep_independent_edits_as_recovered_copies`, and `path_owner_does_not_trust_a_retargeted_symlink_cache`).
  - Add a unit test verifying opening/deduping 1,000 distinct files stays $O(N)$ (e.g., instrumented comparison count or sub-50 ms budget).
  - Run `resource_probe` / `capacity_probe` many-file lazy-open, first-visible, and 10k-tab restore scenarios; check `tabs_views_and_buffers_are_no_larger_than_measured`.
- **Size**: Large (a day).

---

## 2. Eliminate Per-Document No-Op SQL Queries, Row-by-Row Content Inserts, and Full-Table Path Scans in `session_store`

- **Kind**: Performance
- **Evidence**:
  - [src/app/services/session_store/database/content.rs:101-135](/home/laufan/Projects/scratchpad/src/app/services/session_store/database/content.rs:101-135) (`prepare_content`): unconditionally executes 3 individual SELECTs (`read_block_rows`, `read_tail`, `read_piece_parts`) per document even when `!self.stored_snapshot(id)`. On a 10,000-tab first save, that is **30,000 guaranteed-empty SQL queries** inside `content_prepare_ns` (measured as ~390 ms of the ~1.2 s first save in `P2`).
  - [src/app/services/session_store/database/persist.rs:477-554](/home/laufan/Projects/scratchpad/src/app/services/session_store/database/persist.rs:477-554) (`prime_document_misses`, `prime_layout_misses`, `prepare_history_deltas`): `prepare_history_deltas` executes 1 individual `read_history_positions(id)` SELECT per new document (**10,000 more empty SQL queries** when `!inventory.buffers.contains(id)`), and `prime_document_misses`/`prime_layout_misses`/`prime_history_caches` serialize and query 10,000 IDs via `json_each` even when `inventory.buffers` is empty.
  - [src/app/services/session_store/database/content.rs:149-227](/home/laufan/Projects/scratchpad/src/app/services/session_store/database/content.rs:149-227) (`write_prepared_content`) and [persist.rs:800-814](/home/laufan/Projects/scratchpad/src/app/services/session_store/database/persist.rs:800-814): inserts `document_text`, `document_tail`, and `document_pieces` **one row at a time**, plus runs an unconditional `DELETE FROM document_tail WHERE temp_id=?` and redundant `UPDATE document_pieces SET bytes=? WHERE id=? AND part=0 AND bytes<>?` on every brand-new document (~40,000–50,000 Turso VM calls instead of reusing [Database::insert_rows](/home/laufan/Projects/scratchpad/src/app/services/session_store/database/insert.rs:6-33) 32-row batches).
  - [src/app/services/session_store/database/documents.rs:11-37](/home/laufan/Projects/scratchpad/src/app/services/session_store/database/documents.rs:11-37) (`release_retained_path`) and [documents.rs:75-100](/home/laufan/Projects/scratchpad/src/app/services/session_store/database/documents.rs:75-100) (`retained_tab_by_path`): ignore the existing `CREATE INDEX documents_path ON documents(path_key)` ([document_rows.rs:37](/home/laufan/Projects/scratchpad/src/app/services/session_store/database/document_rows.rs:37)), executing full table scans (`WHERE path IS NOT NULL`) and calling `CanonicalPathKey::from_path` + `compare()`/`matches()` on every row. Because [bypasses_release](/home/laufan/Projects/scratchpad/src/app/services/session_store/database/persist.rs:63-65) returns `false` whenever `path_key.is_some()`, saving 10,000 new file-backed tabs skips `insert_new_documents` and runs `release_retained_path` 10,000 times inside `BEGIN IMMEDIATE` ($O(N^2)$ SQL scans + syscalls).
  - [src/app/services/session_store/database/read.rs:180-202](/home/laufan/Projects/scratchpad/src/app/services/session_store/database/read.rs:180-202) (`validate_contents` for `ReadScope::All`): runs `SELECT id FROM document_pieces WHERE part=0` **twice** back-to-back (once in `validate_document_pieces` at [read.rs:346](/home/laufan/Projects/scratchpad/src/app/services/session_store/database/read.rs:346) and again at [read.rs:199](/home/laufan/Projects/scratchpad/src/app/services/session_store/database/read.rs:199)), allocating two 10,000-element `HashSet<String>`s for the same check.
- **The problem and who feels it**:
  - Directly causes **Session Persistence Restore** and **Many Tabs** failures (`P2`: 10,000-tab first FULL persist 1.2–1.45 s vs 180 ms gate; full restore 250–329 ms vs 180 ms gate) and degrades **Many Files** when reopening retained paths or saving large file-backed workspaces.
- **Proposed change**:
  - **Work removed**: ~40,000 no-op SELECTs in `prepare_content`/`prepare_history_deltas`, ~20,000 no-op DELETE/UPDATEs in `write_prepared_content`, ~32× fewer SQL executions for new content rows, duplicate `document_pieces` scan on `ReadScope::All`, and $O(N^2)$ full-table scans in `release_retained_path`/`retained_tab_by_path`.
  - **Work added**: One-time check of `self.stored_snapshot(id)` / `inventory.buffers.is_empty()`, 32-row batched inserts via existing `insert_rows`, and indexed `WHERE path_key = ?` lookup before any fallback scan.
  - Specifically:
    1. In `prepare_content` (`content.rs:113-119`), when `!self.stored_snapshot(id)`, skip `read_block_rows`, `cache_tail_checkpoint`, and `read_piece_parts` (empty `old_blocks`/`old_pieces`, `replace_tail = false` since nothing exists to delete).
    2. In `prepare_history_changes` / `prepare_history_deltas` (`persist.rs:466-554`), when `inventory.buffers.is_empty()` skip `prime_document_misses`, `prime_layout_misses`, and `prime_history_caches`; for any `!inventory.buffers.contains(id)`, seed `history_positions` with `(0, 0, 0, 0)` without querying `document_history`.
    3. In `write_prepared_snapshots` (`persist.rs:800-814`) and `content.rs`, partition `prepared.contents` into proven-new (`!inventory.snapshots.contains(id)`) vs existing; bulk-insert proven-new `document_text`, `document_tail`, and `document_pieces` rows via `Database::insert_rows` (32-row batches, skipping the redundant `DELETE FROM document_tail` and `UPDATE document_pieces`), while keeping `write_prepared_content` for updates.
    4. In `documents.rs` (`release_retained_path` and `retained_tab_by_path`), first query `WHERE path_key = ?1` using the `documents_path` index (confirming with `same_location`/`matches`). Only fall back to scanning rows with `path IS NOT NULL AND path <> path_key` (symlinks / legacy folded keys) when an indexed lookup does not already resolve ownership; and in `persist.rs:63`, allow new file-backed documents to use bulk `insert_new_documents` whenever `inventory.buffers.is_empty()` (no prior retained documents exist to release).
    5. In `database/read.rs:174-204`, have `validate_document_pieces` return the `HashSet<String>` of present IDs so `ReadScope::All` passes it directly to `validate_required` without executing a second query.
- **Expected gain & risk**:
  - **Estimated**: 40–65% speedup on 10,000-tab first FULL persist (from ~1.2–1.45 s toward ~450–700 ms; turning file-backed first save from $O(N^2)$ to $O(N)$) and ~10–25 ms reduction on 10,000-tab full restore.
  - **Risk**: Medium. Session DB invariants, quarantine protection, and rollback safety are tightly tested; every optimization stays strictly inside the existing single-writer Turso transaction model (no rejected two-connection or PRAGMA hacks).
- **How to verify**:
  - `cargo test session_store` (including `documents_tests`, `incremental_tests`, `fault_tests`, `recovery_tests`, `inventory_tests`).
  - `benches/promise_latency.rs` session persist & restore benchmarks; `resource_probe` 10,000-tab first-save, full-restore, and aged-store scenarios (`P2`, `P6`).
- **Size**: Large (a day).

---

## 3. Cache `duplicate_name_counts` Across Frames Instead of Scanning All Tabs Every Frame in `tab_strip`

- **Kind**: Performance
- **Evidence**:
  - [src/app/ui/tab_strip/entries.rs:16-48](/home/laufan/Projects/scratchpad/src/app/ui/tab_strip/entries.rs:16-48) (`duplicate_name_counts`, `show_tab_region`, `show_vertical_tab_region`): on **every single rendered frame**, allocates `HashMap::<&str, usize>::with_capacity(tabs.len())`, loops through every `WorkspaceTab` in `app.tab_manager.tabs`, hashes every `tab.buffers.buffer.name`, and builds a second `HashMap<String, usize>` of duplicates — even though [collect_slot_entries](/home/laufan/Projects/scratchpad/src/app/ui/tab_strip/entries/shared.rs:52-82) virtualizes widget rendering to only the ~10–30 visible slots.
- **The problem and who feels it**:
  - Violates **Many Tabs** (10,000 tabs) and the 120 Hz frame budget (8.33 ms). With 10,000 tabs open, every idle frame walks ~9.4 MiB of `WorkspaceTab` memory (thrashing L2/L3 cache) and allocates/frees a 10,000-slot hash table 120 times per second. Also directly affects the 1,000-idle-tabs frame spikes noted in `M5` (`docs/outstanding-quality-performance-work.html`).
- **Proposed change**:
  - **Work removed**: Removes $O(\text{tabs})$ iteration and two `HashMap` allocations on every steady frame in `show_tab_region` and `show_vertical_tab_region`.
  - **Work added**: A `u64` generation bump (`tab_names_generation`) on tab add/remove/replace/rename/active-buffer-swap, and an $O(1)$ integer comparison per frame.
  - Specifically:
    1. Add a `tab_names_generation: u64` field (and bump helper `note_tab_names_changed()`) on `TabManager`, bumped in `rebuild_buffer_tab_index`, `index_tab_buffers`, `remove_tab_buffers`, tab rename commit, and `WorkspaceTab::activate_view` / `sync_active_buffer_to_active_view` (or wherever `tab.buffers.buffer.name` changes).
    2. Cache `(u64, HashMap<String, usize>)` on `ChromeState` (or `TabManager`) and expose `duplicate_name_counts(&mut self) -> &HashMap<String, usize>`, rebuilding only when the cached generation differs from `tab_names_generation`.
    3. Update `show_tab_region` and `show_vertical_tab_region` in [entries.rs:32-48](/home/laufan/Projects/scratchpad/src/app/ui/tab_strip/entries.rs:32-48) to borrow the cached map instead of allocating and scanning all tabs each frame.
- **Expected gain & risk**:
  - **Estimated**: Saves ~1–4 ms per frame at 10,000 tabs (~0.1–0.4 ms at 1,000 tabs) and eliminates ~320 KiB/frame of allocator churn at 10,000 tabs.
  - **Risk**: Low. Must ensure every path that mutates a tab's active buffer name bumps `tab_names_generation` (easily verified by a unit test comparing cached counts to fresh counts across open, close, rename, split-focus switch, and restore). No growth to `WorkspaceTab`, `BufferState`, or `EditorViewState`.
- **How to verify**:
  - `cargo test tab_strip tab_manager`, plus a new test covering rename/switch/close cache invalidation.
  - `benches/frame_budget.rs` (`ui_render_frame_120hz`), `src/bin/profile_tab_strip_frame.rs` at 1,000 and 10,000 tabs, and `src/profile/editor_frames/idle_markdown_tabs.rs`.
- **Size**: Small (under an hour to 1.5 hours).

---

## 4. Eliminate Redundant Full-Buffer Scans and Per-Chunk Reallocations in 128 MiB Bulk Paste Preparation

- **Kind**: Performance
- **Evidence**:
  - Tracing a single 128 MiB paste through [PrepareTextRequest::prepare](/home/laufan/Projects/scratchpad/src/app/domain/buffer/state/preparation.rs:77-180) -> [TextDocument::replace_reference_range](/home/laufan/Projects/scratchpad/src/app/domain/buffer/document/reference_edits.rs:104-147) -> [AddTextStorage::append](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/storage.rs:586-614):
    1. [preparation.rs:81](/home/laufan/Projects/scratchpad/src/app/domain/buffer/state/preparation.rs:81) (`normalize_replacements`): scans all 128 MiB in `normalize_inserted_text_line_endings`.
    2. [preparation.rs:163](/home/laufan/Projects/scratchpad/src/app/domain/buffer/state/preparation.rs:163) (`apply_replacements`): scans all 128 MiB with serial `text.chars().count()`.
    3. [reference_edits.rs:116-118](/home/laufan/Projects/scratchpad/src/app/domain/buffer/document/reference_edits.rs:116-118): runs `normalize_inserted_text_line_endings` a **second** time over all 128 MiB (already normalized in step 1!) and `normalized.chars().count()` a **second** time.
    4. [storage.rs:590](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/storage.rs:590) (`AddTextStorage::append`): runs `text.chars().count()` a **third** time over all 128 MiB, then copies 128 MiB in 256 KiB slices by pushing 512 empty `Arc::new(String::new())` chunks ([storage.rs:600-603](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/storage.rs:600-603)) and filling each on the next iteration via `Arc::make_mut(tail).push_str(...)` before sealing on the third iteration.
    5. [preparation.rs:96](/home/laufan/Projects/scratchpad/src/app/domain/buffer/state/preparation.rs:96): runs `text.chars().count()` a **fourth** time over all 128 MiB to build `changes`.
  - Additionally, [Metadata::measure](/home/laufan/Projects/scratchpad/src/app/services/chunk_store/mod.rs:45-54) and [verified_text](/home/laufan/Projects/scratchpad/src/app/services/chunk_store/readers.rs:366-384) call `text.chars().count()` unconditionally even when `text.is_ascii()` is true (`char_len == text.len()`).
- **The problem and who feels it**:
  - Directly drives the **Large Text Mutation** budget miss (`P5` / `docs/performance-2026-11-07/results.md`: 128 MiB production paste publication 248.1 ms and paste stress 199 ms against the 150 ms gate). Four redundant serial 128 MiB UTF-8 char-count passes + one redundant 128 MiB line-ending scan (~640 MiB of wasted serial memory bandwidth) + 512 empty-String reallocations run on the critical paste publication path.
- **Proposed change**:
  - **Work removed**: Eliminates 4 full-buffer serial `chars().count()` passes and 1 duplicate `normalize_inserted_text_line_endings` pass on every bulk paste, eliminates 512 empty `Arc<String>` allocations + extra loop trips in `AddTextStorage::append`, and eliminates `chars().count()` on ASCII chunks in `Metadata::measure` and `readers::verified_text`.
  - **Work added**: None (reuses `inserted_chars` already computed in parallel by [build_chunked_pieces](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/support/build.rs:60-71) and checks `is_ascii()` before `chars().count()`).
  - Specifically:
    1. Add a `fast_char_count(s: &str) -> usize` helper (`if s.is_ascii() { s.len() } else { s.chars().count() }`) and use it in `Metadata::measure` ([chunk_store/mod.rs:45-54](/home/laufan/Projects/scratchpad/src/app/services/chunk_store/mod.rs:45-54)) and `verified_text` ([readers.rs:374](/home/laufan/Projects/scratchpad/src/app/services/chunk_store/readers.rs:374), checking `is_ascii()` first).
    2. Add an internal `replace_normalized_references` method on `TextDocument` (called by `PrepareTextRequest::apply_replacements` after `self.normalize_replacements()`) that skips re-normalizing, uses the `inserted_chars` returned by `PieceTreeLite::insert_with_source` (computed in parallel in `build_chunked_pieces`), and returns the per-replacement inserted char counts so `PrepareTextRequest::prepare` reuses them for both `next` cursor calculation (`preparation.rs:163`) and `changes` (`preparation.rs:96`).
    3. In `AddTextStorage::append` ([storage.rs:586-614](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/storage.rs:586-614)), avoid computing `text.chars().count()` when unused (`insert_pinned_with_source` only reads `add_span.start_byte` at [piece_tree/edit.rs:60](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/edit.rs:60); only `append_history_text` needs `char_len`, which can use `fast_char_count`). When the current tail is sealed/full and `remaining.len() >= ADD_TAIL_BYTES`, allocate `Arc::new(remaining[..take].to_owned())` directly with exact capacity and seal it in one step instead of pushing an empty `String::new()`, mutating it, and sealing on the next iteration.
- **Expected gain & risk**:
  - **Estimated**: 40–90 ms reduction on 128 MiB paste preparation/publication (bringing 199–248 ms close to or under the 150 ms gate) and faster chunk sealing/verification on ASCII workloads.
  - **Risk**: Low. Must preserve exact `next` cursor placement when `self.next.is_none()` and exact `ByteSpan.char_len` in `append_history_text`. Existing bulk-paste, Unicode, CRLF, and undo/redo tests directly validate invariants.
- **How to verify**:
  - `cargo test buffer::state::preparation buffer::document buffer::piece_tree chunk_store`.
  - `benches/promise_latency.rs` (`paste_stress_latency`), `src/bin/profile_paste_stress.rs`, and `resource_probe` 128 MiB paste publication & allocation probes (`P5`).
- **Size**: Medium (2–4 hours).

---

## 5. Replace the $O(N \times M)$ + 8×-Allocation Unicode Case-Insensitive Search Matcher with a Streaming Fast-Skip Matcher

- **Kind**: Performance
- **Evidence**:
  - [src/app/services/search/matchers.rs:34-49](/home/laufan/Projects/scratchpad/src/app/services/search/matchers.rs:34-49) (`plain_text_matches`) and [matchers.rs:232-276](/home/laufan/Projects/scratchpad/src/app/services/search/matchers.rs:232-276) (`find_matches_unicode_case_insensitive_impl`, `char_to_byte_map`):
    - Whenever `!options.match_case` (the default!) and EITHER `text` OR `query` contains a single non-ASCII character, `plain_text_matches` enters `find_matches_unicode_case_insensitive_impl`.
    - `char_to_byte_map(text)` allocates a `Vec<usize>` (8 bytes per char = 2 MiB per 256 KiB search window = **~8 GiB of heap churn per 1 GiB UTF-8 search**).
    - Then for every character position `0..=char_count - query_char_len`, it calls `matches_unicode_case_insensitive(&text[start_byte..end_byte], query)`, re-lowercasing **both** `candidate` and `query` character-by-character ($O(N \times M)$).
- **The problem and who feels it**:
  - Directly drives the **Search** promise failure on non-ASCII documents (`P4`: 1 GiB search is 312 ms total; in `docs/performance-2026-11-07/results.md:126`, 1 GiB resident Unicode search takes **254.4 ms** vs **136.8 ms** ASCII — explicitly flagged as an unresolved CPU bottleneck). Any UTF-8 document with even one smart quote, em-dash, or accented character takes this slow path on default case-insensitive search.
- **Proposed change**:
  - **Work removed**: Eliminates the 8× `Vec<usize>` `char_to_byte_map` allocation per window and eliminates $O(N \times M)$ repeated lowercasing of `query` and non-matching text.
  - **Work added**: One-time lowercasing of `query` before the loop and incremental `ByteToCharCursor` advancement only on actual matches (same pattern already used by case-sensitive UTF-8 search at [matchers.rs:179-195](/home/laufan/Projects/scratchpad/src/app/services/search/matchers.rs:179-195)).
  - Specifically in [src/app/services/search/matchers.rs](/home/laufan/Projects/scratchpad/src/app/services/search/matchers.rs):
    1. **ASCII query in UTF-8 text fast path**: When `query.is_ascii()` and `!query.as_bytes().iter().any(|&b| b == b'k' || b == b'K')` (the only non-ASCII char whose `char::to_lowercase` produces an ASCII char is Kelvin `K` `\u{212A}` -> `'k'`), scan `text.as_bytes()` directly with the existing SIMD `memchr2_iter` ASCII case-insensitive byte matcher, checking `WholeWordMatcher::allows_byte_range` and translating only matched byte offsets to char offsets via `ByteToCharCursor`. (Because valid UTF-8 continuation/lead bytes are `>= 0x80`, an ASCII byte sequence can never spuriously match inside a multibyte character.)
    2. **General Unicode case-insensitive path** (non-ASCII query or query containing `k`/`K`): precompute `query_lower: Vec<char>` once, collect the exact UTF-8 byte patterns of the characters whose lowercase starts with `query_lower[0]` (or stream over `text.char_indices()` maintaining a small rolling window / `ByteToCharCursor`), and only invoke full `matches_unicode_case_insensitive` when the first character matches. Zero `char_to_byte_map` allocation!
- **Expected gain & risk**:
  - **Estimated**: 5–20× speedup on case-insensitive UTF-8 search with ASCII queries (closing the ~117 ms gap between 1 GiB resident Unicode 254 ms and ASCII 137 ms, bringing resident 1 GiB Unicode search under the 180 ms budget) and 3–10× speedup with non-ASCII queries, plus elimination of gigabytes of temporary `Vec<usize>` allocations.
  - **Risk**: Low. Must preserve exact `char::to_lowercase` semantics (including `K`/`k`, `İ` -> `i\u{307}`, and multi-char expansions) and cancellation checks (`INTERRUPT_CHECK_INTERVAL`).
- **How to verify**:
  - `cargo test services::search search_state::fragments`, adding differential tests comparing old vs new behavior across ASCII-in-UTF-8, Kelvin `K`, Turkish `İ`, CJK, emoji, and `whole_word = true`.
  - `benches/search_speed.rs` and `src/bin/residency_probe.rs` (1 GiB resident ASCII and Unicode trials).
- **Size**: Medium (2–3 hours).

---

## 6. Fix Upward Far Caret Jumps Laying Out the Whole Distance (`M6`) and Skip Redundant Per-Frame `DisplaySnapshot` Rebuilds

- **Kind**: Performance
- **Evidence**:
  - [src/app/ui/editor_content/native_editor/layout.rs:312-319](/home/laufan/Projects/scratchpad/src/app/ui/editor_content/native_editor/layout.rs:312-319) (`viewport_text_slice`):
    - Downward jump (`cursor_line > end_line`) resets **both** `start_line` and `end_line` to a bounded window around `cursor_line`.
    - Upward jump (`cursor_line < start_line`) sets `start_line = cursor_line.saturating_sub(overscan_lines)` **without updating `end_line`**. Jumping from line 50,000 to line 1 pins, extracts, and shapes all 50,000+ intervening lines in a single frame! (`docs/outstanding-quality-performance-work.html` `M6` already measured 6–8 ms on just 256 KiB / 1,807 lines.)
  - [src/app/ui/editor_content/native_editor/mod.rs:310,537-551](/home/laufan/Projects/scratchpad/src/app/ui/editor_content/native_editor/mod.rs:537-551) (`store_latest_snapshot`) -> [src/app/ui/scrolling/display.rs:43-80](/home/laufan/Projects/scratchpad/src/app/ui/scrolling/display.rs:43-80) (`DisplaySnapshot::from_galley`): on **every single editor frame** — even on a `LayoutCache` hit where `galley` is an identical `Arc` from the previous frame — unconditionally allocates 3 fresh `Vec`s (`row_tops`, `row_logical_lines`, `row_char_ranges`) and walks all `galley.rows`.
- **The problem and who feels it**:
  - Breaks **Large Files** and the 120 Hz frame budget (8.33 ms) whenever the user jumps upward via Find Previous, Go To Line, `Ctrl+Home`, or History Jump (turning an $O(\text{viewport})$ frame into an $O(\text{document})$ stall).
  - Adds unnecessary per-frame heap allocation and row traversal on every steady-state editor frame.
- **Proposed change**:
  - **Work removed**: Eliminates $O(\text{jump distance})$ pinning/extraction/shaping on upward caret jumps, and eliminates 3 `Vec` allocations + $O(\text{visible rows})$ scan on every cache-hit editor frame.
  - **Work added**: One line clamping `end_line` on upward jump, and one pointer/metadata equality check before rebuilding `DisplaySnapshot`.
  - Specifically:
    1. In [layout.rs:313-315](/home/laufan/Projects/scratchpad/src/app/ui/editor_content/native_editor/layout.rs:313-315), when `cursor_line < start_line`, set both `start_line = cursor_line.saturating_sub(overscan_lines)` and `end_line = (cursor_line + visible_lines + below).min(line_count.saturating_sub(1))` (keeping a full viewport + below overscan around the target line so reveal scrolling has complete lines below the caret).
    2. Cache the `DisplaySnapshot` identity (e.g., `(galley_ptr: usize, char_offset_base, logical_line_base, top_offset.to_bits(), row_height.to_bits())` stored inside `DisplaySnapshot` or inside `LayoutCache`'s heap-backed state so `EditorViewState` stays `<= 712` bytes per `tabs_views_and_buffers_are_no_larger_than_measured`). In `store_latest_snapshot`, return early when `view.latest_display_snapshot` already matches `(&*context.galley, revision, bases, top_offset, row_height)`.
    3. Add an upward far-jump scenario to [benches/editor_frames.rs](/home/laufan/Projects/scratchpad/benches/editor_frames.rs), which currently only benchmarks downward jumps.
- **Expected gain & risk**:
  - **Measured / Estimated**: Saves 6–8 ms on 256 KiB upward jumps (measured in `M6`) and tens to hundreds of milliseconds on multi-megabyte / 1 GiB files; removes 3 allocations/frame on every steady editor frame.
  - **Risk**: Low. Must verify cursor-reveal scroll-to-caret still lands cleanly after upward jumps (matching the existing downward-jump behavior).
- **How to verify**:
  - `cargo test native_editor scrolling tab_manager::tabs_views_and_buffers_are_no_larger_than_measured`, plus a new unit test asserting `viewport_text_slice` bounds on a 10,000-line upward jump and `DisplaySnapshot` pointer reuse across identical frames.
  - `benches/editor_frames.rs` (including new upward jump) and `benches/frame_budget.rs` (`ui_render_frame_120hz`, `viewport_extraction_latency`).
- **Size**: Small (under an hour).

---

## 7. Replace Remaining $O(\text{tabs})$ Linear Scans (`buffer_by_id`, `evict_inactive_tab_state`, `find_cold_session_tab_index`) with $O(1)$ Indexed Lookups

- **Kind**: Performance
- **Evidence**:
  - [src/app/domain/tab_manager.rs:243-251](/home/laufan/Projects/scratchpad/src/app/domain/tab_manager.rs:243-251) (`TabManager::buffer_by_id`): linearly scans `self.tabs.iter().find_map(...)` even though `self.buffer_tab_index: HashMap<BufferId, usize>` already exists on [line 31](/home/laufan/Projects/scratchpad/src/app/domain/tab_manager.rs:31). Called in hot multi-tab paths including [search_state/replace/replace_all.rs:65,93](/home/laufan/Projects/scratchpad/src/app/app_state/search_state/replace/replace_all.rs:65), [replace.rs:25,72,151](/home/laufan/Projects/scratchpad/src/app/app_state/search_state/replace.rs:25), [limited.rs:33,103](/home/laufan/Projects/scratchpad/src/app/app_state/search_state/replace/limited.rs:33), and [save_deltas.rs:236,244](/home/laufan/Projects/scratchpad/src/app/app_state/save_deltas.rs:236).
  - Duplicate linear mutable scans exist in [background_io.rs:694-700](/home/laufan/Projects/scratchpad/src/app/app_state/background_io.rs:694-700), [save_deltas.rs:272-278](/home/laufan/Projects/scratchpad/src/app/app_state/save_deltas.rs:272-278), [search_state/selection.rs:19,60](/home/laufan/Projects/scratchpad/src/app/app_state/search_state/selection.rs:19), and [search_state/replace/transaction.rs:47,358](/home/laufan/Projects/scratchpad/src/app/app_state/search_state/replace/transaction.rs:47).
  - [src/app/app_state/background_io.rs:740-750](/home/laufan/Projects/scratchpad/src/app/app_state/background_io.rs:740-750) (`find_cold_session_tab_index`): linearly scans every entry of `cold_session_tabs()`, allocating a `Vec<BufferId>` per cold tab on every hydrated tab callback ($O(N^2)$ over 10,000 progressive hydrations).
  - [src/app/domain/tab_manager.rs:95-109](/home/laufan/Projects/scratchpad/src/app/domain/tab_manager.rs:95-109) (`evict_inactive_tab_state`): whenever `active_tab_index` or `path_index_generation` changes (every tab switch, open, close, or background hydration), loops over **all** `self.tabs` calling `tab.clear_transient_view_state()`, even though only the previously active tab (or newly installed inactive tab) can carry transient state.
- **The problem and who feels it**:
  - Degrades **Many Tabs** (10,000 tabs), **Many Files** (background hydration), and **Search** (Replace All across thousands of tabs). Switching tabs or receiving background I/O completions touches all 10,000 `WorkspaceTab` entries unnecessarily.
- **Proposed change**:
  - **Work removed**: Eliminates $O(N)$ linear tab scans in `buffer_by_id`, `buffer_by_id_mut`, `evict_inactive_tab_state`, and $O(N^2)$ scans + `Vec` allocations in `find_cold_session_tab_index`.
  - **Work added**: One `HashMap::get` lookup in `buffer_tab_index` (with safe fallback only if stale, matching the existing pattern in [markdown_fences.rs:390-408](/home/laufan/Projects/scratchpad/src/app/app_state/markdown_fences.rs:390-408)) and tracking `last_evicted_active_tab: Option<usize>` on `TabManager`.
  - Specifically:
    1. Upgrade `TabManager::buffer_by_id` to use `self.buffer_tab_index`, add `TabManager::buffer_by_id_mut` and `TabManager::buffer_location(BufferId) -> Option<(usize, &BufferState)>`, and route `background_io.rs`, `save_deltas.rs`, `search_state/selection.rs`, `search_state/replace/transaction.rs`, and `markdown_fences.rs` through them (also removing duplicated lookup helpers).
    2. Rewrite `find_cold_session_tab_index` (`background_io.rs:740-750`) to look up `expected_buffer_ids.first()` via `self.tab_manager.tab_index_for_buffer(id)` in $O(1)$ and verify `cold_session_tabs().get(&index)` matches `expected_buffer_ids` (only falling back to scan if missing).
    3. In `TabManager`, track `previous_active_tab: Option<usize>` and clear transient state directly inside `replace_restored_tab` / `append_restored_tab` when `index != active_tab_index`; then `evict_inactive_tab_state` only needs to clear `previous_active_tab` (and full-sweep only after `set_tabs`), reducing tab switches from $O(N)$ to $O(1)$.
- **Expected gain & risk**:
  - **Estimated**: $O(N^2) \to O(N)$ for 10,000-tab progressive hydration and multi-tab Replace All; $O(N) \to O(1)$ on every tab switch and background metadata/compare completion at 10,000 tabs.
  - **Risk**: Low. Directly covered by `activation_and_background_installation_evict_inactive_views` ([tab_manager.rs:580](/home/laufan/Projects/scratchpad/src/app/domain/tab_manager.rs:580)) and `buffer_tab_index_tracks_tab_mutations`.
- **How to verify**:
  - `cargo test tab_manager background_io search_state save_deltas markdown_fences`.
  - `benches/promise_latency.rs` (`tab_reorder_latency`), `src/bin/profile_tab_operations.rs`, and `resource_probe` 10,000-tab scenarios.
- **Size**: Small–Medium (1–2 hours).

---

## 8. Replace Flat Doubling `Vec` in Markdown `FenceEntries` with Chunked Storage (`M3`)

- **Kind**: Both (Performance & Quality)
- **Evidence**:
  - [src/app/domain/markdown/fence_index/entries.rs:41-60](/home/laufan/Projects/scratchpad/src/app/domain/markdown/fence_index/entries.rs:41-60) (`FenceEntries`) and [src/app/domain/markdown/fence_index.rs:483-517](/home/laufan/Projects/scratchpad/src/app/domain/markdown/fence_index.rs:483-517) (`admit`, `charge`):
    - `FenceEntries` stores 16-byte `Stored` entries in a single flat `Vec<Stored>` whose `capacity() * 16` is charged to the shared 16 MiB `BudgetCategory::MarkdownFenceIndex`.
    - `admit()` doubles capacity up to the budget ceiling. As documented in `docs/outstanding-quality-performance-work.html` (`M3`), a 64 MiB list-heavy document with 11.2 MiB of actual entries doubles from 8 MiB to **16 MiB**, reserving 100% of the global budget and starving every subsequent Markdown tab of fence indexing. (`shrink_to_fit` was already rejected because copying cost 2–4 ms on the UI thread.)
    - Furthermore, `Vec` doubling triggers up to 8 MiB single-frame realloc/memcpy spikes on the UI thread during `apply_batch`.
- **The problem and who feels it**:
  - Functional & frame-latency problem for **Large Files** and **Many Tabs** with Markdown enabled: one large Markdown document permanently pins up to 8 MiB of unused reserve (leaving other large Markdown tabs unstyled plain text) and causes UI-thread realloc spikes while scanning.
- **Proposed change**:
  - **Work removed**: Eliminates $O(N)$ realloc/copy spikes on `FenceIndex::apply_batch` growth and eliminates up to 50% (8 MiB) stranded budget reserve per large document.
  - **Work added**: One chunk-table indirection (`chunks[i >> 12][i & 4095]`) on `get`/`partition` (<5 ns).
  - Specifically in [src/app/domain/markdown/fence_index/entries.rs](/home/laufan/Projects/scratchpad/src/app/domain/markdown/fence_index/entries.rs) and [fence_index.rs](/home/laufan/Projects/scratchpad/src/app/domain/markdown/fence_index.rs):
    1. Replace `entries: Vec<Stored>` with `chunks: Vec<Vec<Stored>>` of fixed chunk size `CHUNK_LEN = 4096` (64 KiB per chunk), allocated via `Vec::with_capacity(CHUNK_LEN)` only as each chunk fills.
    2. Keep `get(index)` $O(1)$, `partition` $O(\log N)$ (binary search chunk first-entry lines with lazy `split`/`tail_delta`, then binary search within the single chunk), `push` $O(1)$ with zero existing-entry copies, and `truncate` immediately dropping trailing empty chunks to return freed bytes to `BudgetCategory::MarkdownFenceIndex` without copying.
    3. Update `FenceEntries::capacity()` to sum chunk capacities (so unused reserve is bounded to at most 64 KiB per document — 0.4% of the 16 MiB budget) and simplify `FenceIndex::admit()` to allocate whole 64 KiB chunks as needed within `admissible_entries()`.
- **Expected gain & risk**:
  - **Estimated**: Reclaims up to ~4.8–8 MiB of stranded `MarkdownFenceIndex` budget per large Markdown document (fixing `M3`) and eliminates 2–8 MiB UI-thread reallocation spikes during background fence scanning. Lookup latency stays effectively identical (well under 1 µs per frame).
  - **Risk**: Medium. `splice` and `move_split` across chunk boundaries must preserve exact index invariants; existing randomized reference-model tests (`index_shift::moving_edit_sites_and_batches_in_flight_match_a_reference`) provide strong safety coverage.
- **How to verify**:
  - `cargo test domain::markdown`, plus a new test opening two 10 MiB-entry Markdown documents under a 16 MiB budget verifying both complete indexing and a test asserting zero realloc copies on push.
  - `benches/editor_frames.rs` Markdown groups and `src/profile/markdown_fences.rs`.
- **Size**: Medium (3–5 hours).

---

## 9. Prune Unbounded `ChunkStoreHandle` `Core.restored` Weak Map and Clear Production `unwrap()` / `expect()` RQL Gate Failures

- **Kind**: Both (Quality & Performance)
- **Evidence**:
  - **Unbounded memory leak**: [src/app/services/chunk_store/mod.rs:107,561-594](/home/laufan/Projects/scratchpad/src/app/services/chunk_store/mod.rs:561-594): `Core.restored: Mutex<HashMap<(i64, u64), Weak<Chunk>>>` inserts an entry for every restored chunk and is **never pruned anywhere** (`rg "\.restored\b" src/app/services/chunk_store/` hits only line 564). In long sessions with tab close/reopen cycles, dead weak entries accumulate indefinitely.
  - **Real panic bug**: [src/app/commands/tab_transfer.rs:28-36,193-203](/home/laufan/Projects/scratchpad/src/app/commands/tab_transfer.rs:28-36): `try_combine_tabs` calls `source_tab.take().expect(...)` before `combine_with_tab`; if `combine_with_tab` returns `None`, line 33 calls `source_tab.expect("source tab should remain available on combine failure")` and unconditionally panics!
  - **Failing RQL `configured-rules` policies** (`lens.db` `policy_rule`: `rust.reliability.unwrap` observed **14** vs max **0**; `rust.reliability.expect` observed **19** vs max **10**):
    - `unwrap` sites: [database/mod.rs:281,285,313,354](/home/laufan/Projects/scratchpad/src/app/services/session_store/database/mod.rs:281) (`self.statements.lock().unwrap()`), [chunk_store/readers.rs:42,343](/home/laufan/Projects/scratchpad/src/app/services/chunk_store/readers.rs:42) (+ 5 in `#[cfg(test)]` method `panic_foreground_for_test` at lines 161-180), [piece_tree/storage.rs:288](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/storage.rs:288) (`#[cfg(test)]` method inside non-test `impl`), and [zoom_scrubber.rs:98-99](/home/laufan/Projects/scratchpad/src/app/ui/dialogs/zoom_scrubber.rs:98-99).
    - `expect` sites easily eliminated (11+ of 19): [windows_file_watch/src/lib.rs:76,91](/home/laufan/Projects/scratchpad/crates/windows_file_watch/src/lib.rs:76) (panics instead of emitting `FileWatchEvent::WatchError` like `linux_file_watch`), [database/history.rs:64](/home/laufan/Projects/scratchpad/src/app/services/session_store/database/history.rs:64) (runs `serde_json` `enum_name(entry.source).expect(...)` on every history entry hash instead of a `const fn as_str()`!), [history.rs:201](/home/laufan/Projects/scratchpad/src/app/domain/buffer/history.rs:201) and [export.rs:42](/home/laufan/Projects/scratchpad/src/app/domain/buffer/document/history_ops/persistence/export.rs:42) (`[..8].try_into().expect(...)` replaceable with `first_chunk::<8>()` / pattern match), [piece_tree/slice.rs:167](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/slice.rs:167) (`Infallible`), [tab_transfer.rs:33,197](/home/laufan/Projects/scratchpad/src/app/commands/tab_transfer.rs:33), [entries/shared.rs:182](/home/laufan/Projects/scratchpad/src/app/ui/tab_strip/entries/shared.rs:182), [tab_cell.rs:208](/home/laufan/Projects/scratchpad/src/app/ui/tab_strip/tab_cell.rs:208), [preparation.rs:216](/home/laufan/Projects/scratchpad/src/app/domain/buffer/state/preparation.rs:216), and [storage.rs:213](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/storage.rs:213).
- **The problem and who feels it**:
  - Blocks `rqlens` `configured-rules` policy compliance (`unwrap` and `expect`), leaves real panic paths (`zoom_scrubber`, `tab_transfer`, Windows watch thread spawn), leaks memory in `Core.restored` over long sessions, and wastes `serde_json` serialization per history entry in `hash_scalars`.
- **Proposed change**:
  - **Work removed**: Removes `Core.restored` unbounded growth, removes per-entry `serde_json` allocation in `database/history.rs:63`, and removes panic paths across production code.
  - **Work added**: Dead-weak retention pass on `Core.restored` inside `ChunkStoreHandle::live_row_ids()` (already runs periodically during idle chunk GC, off the UI thread).
  - Specifically:
    1. In [chunk_store/mod.rs:627-639](/home/laufan/Projects/scratchpad/src/app/services/chunk_store/mod.rs:627-639), prune `self.0.restored.lock()...retain(|_, weak| weak.strong_count() > 0)` alongside `handles.retain(...)` (and shrink when sparse).
    2. Replace `statements.lock().unwrap()` in `database/mod.rs` with a helper using `unwrap_or_else(PoisonError::into_inner)`; fix `readers.rs:42,343` with `unwrap_or_else(PoisonError::into_inner)` and `let statement = cached.get_or_insert(...)`; move `#[cfg(test)]` test-only helpers (`panic_foreground_for_test`, `inject_read_failure_for_test`) into `#[cfg(test)] mod` / `#[cfg(test)] impl` blocks; guard `zoom_scrubber.rs:98-99` with `let Some(factor) = ... else { close(ctx, app); return; };`.
    3. Eliminate >=10 production `expect()`s: report `WatchError` on thread spawn failure in `windows_file_watch`; add `PieceSource::as_str()` replacing `enum_name().expect()` in `database/history.rs:64`; use `let [b0..b7, ..] = *hash.as_bytes()` in `history.rs:201` & `export.rs:42`; make `PieceTreeSlice::next_with` generic over `E` with `Infallible` in `slice.rs:167`; fix `combine_with_tab` rollback ownership in `tab_transfer.rs` (return `Err(source_tab)` on failure instead of dropping it!); replace UI `expect()`s with safe fallbacks in `entries/shared.rs:182` and `tab_cell.rs:208`.
- **Expected gain & risk**:
  - **Measured/Verified**: Brings `rust.reliability.unwrap` from 14 -> **0** and `rust.reliability.expect` from 19 -> **<= 8** (clearing both RQL error gates), fixes a real rollback panic bug in `tab_transfer.rs`, stops unbounded `Core.restored` growth, and slightly speeds up history fingerprinting (`database/history.rs:63`).
  - **Risk**: Low — straightforward error-handling and ownership fixes with zero hot-path overhead.
- **How to verify**:
  - `cargo test chunk_store session_store tab_transfer zoom_scrubber tab_strip piece_tree`, plus a new test verifying `Core.restored` drops dead weak entries on `live_row_ids()` and a test for failed `combine_with_tab` rollback.
  - Run `rqlens` verifying `rust.reliability.unwrap == 0` and `rust.reliability.expect <= 10`; verify `benches/promise_latency.rs` session save & line lookup benches do not regress.
- **Size**: Medium (2–3 hours).

---

## 10. Clear All Remaining Production Function-Limit Violations (`shortcut_keymap::definition`, `line_lookup_in_leaves`, `PieceTreeSlice::next_with`) and SIMD-Accelerate Line Lookup

- **Kind**: Both (Quality & Performance)
- **Evidence**:
  - `target/analysis/lens.db` (`function_hotspot` where `code_class = 'project'`) shows **only 3 production functions** in the entire repository still exceed RQL limits (hotspot <= 70, cyclomatic <= 20, cognitive <= 11):
    1. [src/app/shortcut_keymap.rs:108-155](/home/laufan/Projects/scratchpad/src/app/shortcut_keymap.rs:108-155) (`ShortcutAction::definition`): score **108.3**, cyclomatic **45** (> 20). A 44-arm `match` over a fieldless C-like enum that already has `ALL: [Self; 44]`.
    2. [src/app/domain/buffer/piece_tree/support/lookup.rs:5-34](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/support/lookup.rs:5-34) (`line_lookup_in_leaves`): score **79.86**, cognitive **15** (> 11), due to nested node/leaf loops and conditionals. Furthermore, its helper [scan_piece_for_line_lookup](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/support/lookup.rs:119-137) scans UTF-8 text **one `char` at a time** instead of using `memchr::memchr_iter(b'\n', ...)`.
    3. [src/app/domain/buffer/piece_tree/slice.rs:105-160](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/slice.rs:105-160) (`PieceTreeSlice::next_with`): score **75.49**, cognitive **12** (> 11), Halstead effort **86,680**. Mixes range filtering, piece loading, full-piece fast path, and partial-piece char-to-byte slicing inside one `while` loop.
- **The problem and who feels it**:
  - These 3 functions are the **only remaining production function-hotspot blockers** failing the RQL `limits` gate.
  - `line_lookup_in_leaves` / `scan_piece_for_line_lookup` is directly on the hot path of viewport extraction, scrolling, cursor mapping, and search window boundary planning (**Large Files**, **Many Views**, **Search**); scalar `.chars()` scanning burns unnecessary CPU between the 64-newline lazy samples and on long lines.
- **Proposed change**:
  - **Work removed**: Eliminates scalar per-character UTF-8 decoding in `scan_piece_for_line_lookup` (especially on ASCII pieces where byte offsets == char offsets) and removes 44-way match complexity in `ShortcutAction::definition`.
  - **Work added**: None on hot paths (`#[inline]` helpers keep identical inlined codegen; `DEFINITIONS[self as usize]` is a single $O(1)$ table load).
  - Specifically:
    1. In [shortcut_keymap.rs](/home/laufan/Projects/scratchpad/src/app/shortcut_keymap.rs): add `#[repr(usize)]` to `ShortcutAction`, define `const DEFINITIONS: [ShortcutDefinition; 44] = [OPEN_USER_MANUAL, ...];` in exact variant order, and replace the 44-arm `match` in `definition(self)` with `DEFINITIONS[self as usize]` (cyclomatic **45 -> 1**, score **108.3 -> <10**). Add a `const` assertion / unit test checking `ShortcutAction::ALL[i] as usize == i` and every `config_key` matches.
    2. In [piece_tree/support/lookup.rs](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/support/lookup.rs): extract `#[inline] fn scan_node_for_line_lookup(tree, node, leaf_start, safe_line, cursor) -> Option<(usize, usize)>` (dropping `line_lookup_in_leaves` cognitive complexity from **15 -> ~4**), and rewrite `scan_piece_for_line_lookup` to accept `piece.is_ascii` and scan newlines via `memchr::memchr_iter(b'\n', piece_text.as_bytes())` — computing char offsets in $O(1)$ from byte offsets when `is_ascii` is true, and counting UTF-8 chars only for the skipped prefix and target line when non-ASCII.
    3. In [piece_tree/slice.rs](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/slice.rs): extract `#[inline] fn build_piece_span<'a>(piece, piece_start_char, local_start, local_end, text) -> PieceTreeSpan<'a>` out of `next_with` (dropping cognitive complexity from **12 -> ~5** and Halstead effort from **86.7k -> ~35k**).
- **Expected gain & risk**:
  - **Measured / Estimated**: Quality: **0 production functions over RQL limits** (clearing the production `limits` gate). Performance: estimated 3–8× speedup inside `scan_piece_for_line_lookup` on ASCII/long-line pieces; `shortcut_keymap::definition` and `PieceTreeSlice::next_with` flat or marginally faster.
  - **Risk**: Low. Variant-to-table index drift in `shortcut_keymap.rs` is prevented by a `const` / unit test asserting every variant against its expected `config_key`; `scan_piece_for_line_lookup` edge cases (empty lines, multi-piece lines, non-ASCII lines without trailing `\n`) are covered by existing randomized piece-tree line-lookup tests.
- **How to verify**:
  - `cargo test shortcut_keymap piece_tree`, `benches/promise_latency.rs` (`dense_line_lookup_latency/4194304`), `benches/frame_budget.rs` (`viewport_extraction_latency`), `benches/editor_frames.rs`, and `rqlens` function hotspot check (0 `project` functions over limits).
- **Size**: Small–Medium (1–2 hours).

---

## Looked At and Judged Fine

- **Markdown fence upkeep (`src/app/app_state/markdown_fences.rs`)**: Well-designed notice-driven architecture; idle Markdown documents are never visited per frame (`take_due` reuses its `Vec` allocation and drains `mpsc::Receiver::try_iter`).
- **Save delta tracking (`src/app/app_state/save_deltas.rs`)**: Only visits the active tab's buffers per frame in $O(1)$, throttles disk compares with `SETTLE` (150 ms) and `COMPARE_LIMIT` (32 MiB), and caches background-derived colors.
- **Search result partial streaming & accumulator (`src/app/app_state/search_state/worker/processing.rs`, `results.rs`)**: Geometric prefix publication bounds cumulative cloning to linear work; `Arc<str>` label sharing avoids per-match label allocations.
- **Piece tree structural balance & metrics (`piece_tree/edit.rs`, `piece_tree/support/build.rs`, `fredbuf` Experiments 1, 3, 4, 5, 6)**: Revision-shared add chunks, thresholded Fenwick upper-level index, seekable char cursor, bounded undo checkpoints, and lazy tree-level line-start samples are sound and cleanly integrated.
- **Struct size budgets (`tab_manager/tests.rs:211-227`)**: `EditorViewState` (<=712 B), `LayoutCache` (<=40 B), `WorkspaceTab` (<=936 B), `BufferState` (<=848 B), `TextDocument` (<=264 B), and `PaneNode` (<=24 B) are actively regression-guarded.
- **Grid table width measurement & frame budgeting (`native_editor/layout/table/measure.rs`, `budget.rs`, `geometry.rs`)**: Zero-allocation `FxHasher` width cache with bounded `MAX_CACHED_WIDTHS`, per-frame `COLD_CELLS_PER_FRAME` budgeting, and pixel-snapped grid rendering are clean (splitting one cap-sized wide table over two frames — `M1`/`M2` — trades visual flicker of source text for a ~0.36 ms tail overshoot and is lower priority than the items above).
- **The 6 remaining AST clone groups (`lens.db`)**: All 6 are tiny 3–5 line enum-to-label matches or the 3-line Unix/Windows `same_file` wrappers (`open`/`open`/`compare`); removing them is mechanical RQL hygiene rather than a meaningful architectural or runtime improvement, so they did not displace the top 10.
- **Linux file watcher (`crates/linux_file_watch/src/lib.rs`)**: Clean, safe `rustix::fs::inotify` wrapper with zero `unsafe`, proper error reporting via `WatchError`, and queue-overflow recovery. (Minor note: `src/app/app_state/file_watch.rs:86-123` re-canonicalizes all watched parent directories on the UI thread every 5 seconds; acceptable for typical directory counts, worth offloading only if users open files across thousands of distinct directories.)

## Could Not Check

- **Runtime measurements & benchmarks**: Per ground rules, no `cargo build`, `test`, `bench`, `clippy`, `rqlens`, `splens`, `capacity_probe`, `resource_probe`, or callgrind runs were executed; all performance gains are analytical estimates grounded in code inspection and prior campaign baselines in `docs/`.
- **Windows compilation and runtime behavior**: Could not compile or run `crates/windows_file_watch` or `crates/windows_file_identity` on this Linux host (static code review only).
- **Remaining inline-test function hotspots & module locality (`R28`)**: `lens.db` still lists 22 `inline_tests` functions over hotspot limits and mean module locality below 97 (`app_state.rs`, `buffer/state.rs`, `tab.rs`, `view.rs`); locality redesign requires modeling the RQL dependency-graph score first, which was out of scope for a single self-contained commit.
