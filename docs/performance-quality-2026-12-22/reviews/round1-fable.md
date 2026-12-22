# Scratchpad review, round 1 (Fable)

Read-only review. Nothing was built, run or measured: every finding below was verified by reading the code, and every cost figure is an estimate from counting the work, unless it quotes a number from a commit message or a doc. `target/analysis/lens.db` has no benchmark or resource rows, so I could not check estimates against data.

The three highest-ranked findings share one feature: the cost only appears with file-backed tabs or large file-backed documents, and no bench or probe I found exercises that path at the application level. Areas 1 and 2 come from commit `a3519a46` (2026-11-12), which landed after the last promise campaign (`docs/performance-2026-11-07`). The implementer should run the many-file probe before changing anything, to confirm the regression is as large as the code suggests.

## 1. Opening a file compares it with every open file through the filesystem (performance)

**Evidence**
- `src/app/path_identity.rs:133-156`: `CanonicalPathKey::compare` re-resolves both keys with `std::fs::canonicalize` (line 100) before it compares anything. When the spellings differ it calls `same_file` (`src/app/platform/file_identity.rs:9-13`), which opens both paths and stats both. There is no fast path, even for two identical spellings.
- `src/app/domain/tab_manager.rs:382-400`: `path_owner` confirms a hash hit with `matches` (two canonicalize calls). On a miss, which is the normal case for a new file, it runs `matches` against every value in `path_tab_index`.
- `src/app/services/file_controller/support.rs:103-124`: `reserve_pending_open_path` runs that scan again, then `pending_open_file_paths.iter().any(|p| p.matches(key))` over every path reserved so far. `release_pending_open_path` does a `retain` over the whole set per path.
- `src/app/services/file_controller/open.rs:195-207` and `336-343`: the batch loop calls `find_tab_by_path` per path, and `accept_cold_file_shell` does `queued_paths.iter().any(|q| q.matches(&path_key))` plus another `find_tab_by_path`.
- `a3519a46` replaced `HashMap::get` and `HashSet::contains` with these scans. `LAZY_OPEN_BATCH_THRESHOLD` is 4 under `cfg(test)` (`open.rs:19-21`), so no test opens a large batch.

**Problem**
Opening N new files into a workspace with M file tabs costs about N×M + N² `compare` calls on the UI thread, each at least two `realpath`, two `open` and two `fstat`. Part of this runs in `prepare_open_batch`, before any background work is queued, so it delays first-visible too. For N = 10,000 into an empty workspace that is on the order of 10⁸ compares. This is the Many Files promise.

**Change**
1. In `compare`, answer from the stored fields when they decide it: equal `requested` spellings return `SameLocation` with no syscalls (same result as today).
2. Add a second map in `TabManager`, canonical path (`comparison`) to owner, maintained wherever `path_tab_index` is (`index_tab`, `remove_tab_buffers`, the shift and remap helpers). `path_owner` tries exact spelling, then canonical spelling, and confirms a hit with one `compare`.
3. Replace the miss scan, which exists to catch hard links and other same-file aliases, with an identity lookup: for a batch, stat each open file-backed buffer once into a transient `HashMap<(device, inode), owner>` (volume serial and file index on Windows, via a new function in `crates/windows_file_identity`), stat each candidate once, and run the authoritative live-handle `compare` only on a hit. The map lives for the call, so no identity is retained.
4. Make `pending_open_file_paths` and `queued_paths` hash lookups again (exact and canonical spelling), with the alias check going through the same identity map. `release_pending_open_path` becomes a `remove`.

**Gain and risk**
From O(N·(N+M)) multi-syscall compares to O(N+M) single stats. Estimated, unmeasured. The risk is alias semantics: a miss in the transient map can only be wrong if a file is replaced during the call, the same race the current code documents. These sources are under the `path-key-newtype-v1` design review in `rqlens.toml`, so the review record needs refreshing, and the Windows half cannot be tested locally.

**Verify**
- `capacity_probe` scenarios `many_file_first_visible_ceiling` and `many_file_background_hydration_ceiling` (2,048, 10,000 and 50,000 files), before and after.
- A test-only compare counter in `path_identity` (like `BUFFER_LOOKUPS` in `app_state/markdown_fences.rs:391`) asserting that opening K new files does O(K) compares.
- Existing alias tests: `path_identity/tests.rs`, `tab_manager/tests.rs`, `file_controller/open/tests.rs`, `save/tests.rs`.

**Size**: large. Step 1 alone is small and could be its own commit.

## 2. Loading one restored tab re-checks every file tab against every other (performance)

**Evidence**
- `src/app/domain/tab_manager.rs:402-421`: `dedupe_duplicate_path_owners` walks every tab.
- `src/app/domain/tab.rs:171-188`: for each tab, `remove_duplicate_path_buffers` first does `seen.clone()` (a copy of every path key seen so far, two `PathBuf`s each), then for each buffer whose key is new, which is the normal case, `exact_seen.iter().any(|other| other.matches(&key))`.
- It is called from `replace_restored_tab` (`tab_manager.rs:286-302`, reached from `install_hydrated_tab`, `app_state/background_io.rs:728`) every time a cold tab is first shown, from `append_restored_tab` (`tab_manager.rs:120-126`, `background_io.rs:506`) for each streamed tab, and from `set_tabs` (`services/session_manager.rs:286`). The first two also call `rebuild_buffer_tab_index`.

**Problem**
With F file-backed tabs, one call does about F²/2 key copies and F²/2 `compare` calls with their syscalls. It runs on the UI thread each time the user first activates a tab of a restored session. At F = 100 that is about 5,000 compares per activation; at F = 1,000 about 500,000. Untitled tabs carry no path key, so fixtures built from untitled tabs do not show it. This is Session Restore and Many Tabs.

**Change**
- `replace_restored_tab` and `append_restored_tab` check only the incoming tab's path keys against the index (`path_owner`, O(1) after area 1) and index only that tab with `index_tab_buffers`, instead of deduping and re-indexing the workspace.
- `remove_duplicate_path_buffers` drops `seen.clone()`: detect aliases against `seen` plus this tab's own keys, through the identity lookup of area 1.
- `set_tabs` keeps one full pass, now linear.

**Gain and risk**
Hydration goes from O(F²) syscalls to O(buffers in the tab). Estimated, unmeasured. Risk: something may rely on the whole-workspace pass to repair an earlier inconsistency; the restored-alias tests added in `a3519a46` cover the intended behaviour.

**Verify**
The compare counter from area 1: hydrating one tab among K file-backed tabs does a constant number of compares. `resource_probe` session restore with a file-backed fixture. `capacity_probe` visible restore at 10,000 tabs unchanged.

**Size**: medium. Depends on area 1.

## 3. Undo and redo hash the whole document on the UI thread (performance)

**Evidence**
- `src/app/domain/buffer/state.rs:671-691`: after a history replay, `mark_dirty_after_local_edit` sets `is_dirty` by calling `self.document.try_content_digest()` whenever the buffer has a saved digest (any file-backed buffer). That is a blake3 over every span (`snapshot.rs:95-101`), and `try_content_digest` takes a snapshot first (`document.rs:252-254`), which copies the piece tree when the document has anchors.
- The editor's Ctrl+Z runs synchronously unless `history_needs_preparation` (`interactions/keyboard.rs:551-573`). That test looks at the size of the history entries (`document.rs:466-488`), not the document. The edit is then finalised through `ui/editor_area/mod.rs:358-362` into `finalize_active_buffer_text_mutation` (`app_state/workspace/mutation.rs:46-60`).
- `navigate_text_history` gates on 256 KiB (`mutation.rs:101-106`), but below it `mark_dirty_after_local_edit` runs twice (`state.rs:536` and `mutation.rs:123`).
- `benches/promise_latency.rs:246-271` measures `TextDocument::undo_last_operation`, below `BufferState`, so the hash is not in any bench.

**Problem**
Type one character in a 1 GiB file and press Ctrl+Z: the UI thread hashes 1 GiB, and reads it back from the store if it is not resident. Every undo and redo keystroke pays this. This is Large Text Mutation ("undo, redo should stay fast on huge buffers").

**Change**
Decide the common cases in O(1) and keep the hash only for the ambiguous one:
- Record the decoded text's byte length, and the history node, when `disk_content_digest` is recorded (`sync_to_disk_state`, `state.rs:640-656`, and the save and reload paths that set the digest).
- In the navigating branch: a different length means dirty; the same node and the same length means clean (a save seals the history group at `state.rs:641`, so later typing cannot grow that node unnoticed, and the length check covers any path that does not seal).
- Otherwise hash inline up to the 256 KiB bound the history panel already uses; above it, set dirty now and send the comparison to the background lane, clearing the flag when the result arrives for the same revision.
- Remove the duplicate call at `mutation.rs:123`.

**Gain and risk**
Removes a whole-document hash from every undo and redo on large file-backed documents: hundreds of milliseconds at 1 GiB, estimated. Risk: for a large document undone to its saved text by a different route, the dirty mark clears a moment later instead of at once. `BufferState` grows by 8 to 16 bytes, so `src/app/domain/tab/size_tests.rs` needs updating.

**Verify**
A new bench at `BufferState` level: undo of a one-character edit on a 64 MiB file-backed buffer through `undo_last_text_operation` and `mark_dirty_after_local_edit`. Tests: undo back to the saved text clears the dirty flag; a same-length different text stays dirty.

**Size**: medium.

## 4. Asking a document for its revision key copies its piece tree (both)

**Evidence**
- `src/app/domain/buffer/snapshot.rs:45-51`: `DocumentSnapshot::from_shared` calls `clone_without_anchors` whenever the tree has live anchors. `piece_tree/anchor.rs:358-362` implements that as a full `self.clone()` followed by clearing.
- A shown document has anchors: cursor anchors (`domain/view/anchors.rs`) and two per highlighted search match (`domain/view.rs:396-437`).
- `state.rs:34-36`: `storage_revision` is `self.document.snapshot().revision_key()`.
- Per frame: each visible search result row calls `matched_text_for_search_match` (`ui/search_replace/results.rs:448-464` and `502-513`, into `app_state/search_state/replace.rs:147-158`), which does a linear `tab_manager.buffer_by_id` and then `document_snapshot().revision_key()`.
- Also `replace.rs:28` and `:74`, `replace/replace_all.rs:61-73` (once per target, from `transaction.rs:33` and `:157`), `acknowledge_capture` into `acknowledge_storage` for every buffer on every save acknowledgement (`session_manager.rs:170-185`, `state.rs:37-43`), and `storage_health.rs:194, 221, 234, 325`.

**Problem**
With the search panel open, every visible hit row copies the matched document's whole piece tree, and every anchor, each frame, to compare a pointer and a counter. A 1 GiB document has at least 4,096 leaves (`MAX_LEAF_BYTES`), so that is over 12,000 allocations per row per frame. This is Search and Large Files.

**Change**
Add `TextDocument::snapshot_revision(&self) -> SnapshotRevision` returning `SnapshotRevision::new(&self.content.piece_tree)`. It is the same value: `from_shared` computes `source_revision` from the original `Arc` before stripping (`snapshot.rs:46`). Use it in `storage_revision` and in the six `document_snapshot().revision_key()` comparisons. Nothing else changes.

**Gain and risk**
Removes the copy entirely on those paths. The size is estimated; no bench has the search panel open with results. Risk is very low.

**Verify**
A unit test that `snapshot_revision()` equals `snapshot().revision_key()` before an edit, after an edit, and after an anchor-only change. Callgrind on a frame with the results list visible over a document with highlights, before and after. `search_speed` unchanged.

**Size**: small.

## 5. The tab strip hashes every tab name every frame (performance)

**Evidence**
- `src/app/ui/tab_strip/entries.rs:16-27`, called at `:36` and `:46` each frame: a `HashMap` with capacity for every tab is allocated and every name hashed into it. The strip itself is virtualised (`entries/shared.rs:52-83`), so this is its one remaining per-tab cost.
- Commit `392dc114` stopped copying the names and reported 11.1 to 6.5 million instructions per frame at 10,000 tabs; `95bee3fb` reached 6.04 million. The hashing and the table allocation remain.
- The same count is rebuilt with cloned names at `app_state/search_state/runtime.rs:203-208`, and `app_state/workspace.rs:361-377` does a linear name scan per call.

**Problem**
An idle frame still scales with tab count. This is Many Tabs.

**Change**
Keep the duplicate-name map in `TabManager` with a validity key and rebuild only when the key changes. The key is `path_index_generation` (already bumped by every structural change, `tab_manager.rs:303-336`) plus a name generation bumped where a buffer's name changes: `file_controller/rename.rs:198`, `file_controller/support.rs:222`, `state.rs:433` and `replace_from_loaded_buffer`. Route those writes through one `BufferState::set_name`. In debug builds, assert each frame that the cached map equals a fresh count, so every UI test checks the invalidation. Use the cached map at the three sites above.

**Gain and risk**
My estimate is around 2 million of the 6 million instructions per frame at 10,000 tabs. Risk: a missed invalidation shows a stale folder suffix on a tab label; the debug assertion is the guard.

**Verify**
Callgrind on the 10,000-tab frame case used for `392dc114`. `frame_budget` and `editor_frames` idle cases unchanged at small tab counts. Pair with alternating probe timing, since the saving includes a per-frame allocation that instruction counts understate.

**Size**: medium.

## 6. Search collects a snapshot for every view, twice, and keeps one per file (performance)

**Evidence**
- `src/app/app_state/search_state/runtime.rs:299-309` passes the tab's views in layout order chained with all its views again.
- `search_state/helpers.rs:69-93` builds a full target for every view yielded and only then discards duplicates by file identity.
- Each build (`helpers.rs:180-199`) takes `buffer.document_snapshot()`, which is a tree copy when the document has anchors (area 4), plus three string copies.

**Problem**
A tab with 1,000 views of one file takes 2,000 snapshots on the UI thread per search submission, and keeps one. This is Many Views and Search.

**Change**
In `collect_search_targets_for_views`, keep a small set of buffer ids already built and skip a view whose buffer is in it before calling `build_search_target_from_view`. Within one tab, the same buffer means the same file identity, so the result is unchanged.

**Gain and risk**
From 2V snapshots to one per buffer. Estimated. Risk is low; ordering is decided afterwards by `ordered_unique_file_identities`.

**Verify**
The existing tests in `helpers.rs` (same targets, same order). The `capacity_probe` many-views sweep with a search submitted, before and after. `search_speed` unchanged.

**Size**: small.

## 7. The status bar scans a one-line document for tabs every frame (performance)

**Evidence**
- `src/app/ui/status_bar/model.rs:113` calls `buffer.has_visible_control_substitutions()` each frame.
- `state.rs:317-325`: it returns early for more than one line or known control characters; otherwise it walks every span looking for `'\t'`.

**Problem**
A document with a single line and no tab is scanned in full every frame while it is the active tab. That is trivial for a short note, but a large single-line file (minified JSON, base64) is exactly the case the editor has a long-line window for (`layout.rs:375-423`). This is Large Files.

**Change**
Memoise the answer in the status bar's state, keyed by buffer id and `document().revision_key()`, and recompute only when the key changes. The two event-driven callers (`state/metadata.rs:20`, `unicode_menu.rs:128`) stay as they are.

**Gain and risk**
Removes a whole-document scan per frame for single-line documents. One scan per edit remains; removing that needs a "has tab" flag maintained by the metadata scan, which I did not design. No behaviour change.

**Verify**
A test that two consecutive calls to `collect_active_status_details` on an unchanged single-line buffer scan once (test counter). `editor_frames` idle unchanged for ordinary documents.

**Size**: small.

## 8. A session capture leaves the live piece tree shared, so the next keystroke copies it (performance)

**Evidence**
- `src/app/services/session_store/model.rs:193` takes `history_snapshot()`, which shares the live `Arc` with its anchors (`document/history_ops/persistence.rs:136-144`).
- `session_store/capture.rs:364-381` then takes `document_snapshot()`, which copies the tree because of the anchors.
- With the live `Arc` shared, the next `piece_tree_mut()` (`document.rs:230-232`, `Arc::make_mut`) copies it again. That is the next keystroke, cursor move or scroll-anchor update.
- The worker's `history.snapshot()` (`capture.rs:71`) copies a third time off-thread.
- Captures run every second while typing (`SESSION_SNAPSHOT_INTERVAL`, `session_manager.rs:17-43`) and on every tab close (`session_manager.rs:372`).

**Problem**
Each capture costs the edited document two whole-tree copies on the UI thread, one of them on the input path. This is typing in Large Files.

**Change**
Take the `DocumentSnapshot` first and build the `HistorySnapshot` over its anchor-free `Arc` (a `DocumentSnapshot::shared_tree()` accessor and a `history_snapshot_over(tree)` constructor). The live `Arc` stays unique. Revision identity is preserved, because a tree clone keeps `runtime.revision` (`piece_tree/runtime.rs:14-22`).

**Gain and risk**
One UI-thread tree copy and one worker copy fewer per capture. The copy removed is what `snapshot_shared_fragmented_edit_latency/20000` measures: 1.23 to 1.56 ms per edit per `docs/fredbuf-performance-experiments.md`. This is not that doc's rejected Experiment 2: no node becomes reference-counted and no structure changes. Risk is low.

**Verify**
A test that after `CapturedSessionTab::capture` of a buffer with a cursor anchor, the document's tree is not shared. A bench variant of `snapshot_shared_edit_latency` that captures and then edits. `resource_probe` session save `snapshot_capture_ns` no higher.

**Size**: medium.

## 9. Five ways to find a buffer by id, four of them a scan of every tab (both)

**Evidence**
- Linear: `TabManager::buffer_by_id` (`tab_manager.rs:243-251`), `ScratchpadApp::buffer_by_id_mut` (`app_state/background_io.rs:693-699`), `save_deltas.rs:271-277`, `background_io/preparation.rs:34-39`, `workspace.rs:120-124`.
- Indexed with a validated fallback: `find_buffer_mut` (`app_state/markdown_fences.rs:390-408`) and `mutation::tab_index_for_buffer` (`workspace/mutation.rs:190-203`), both over `buffer_tab_index`.

**Problem**
Each metadata-refresh, encoding-check and line-compare result walks the tabs up to the target, as does each search result row per frame. Replace All validates each target with a scan (`replace_all.rs:61-73`), so 10,000 targets visit about 5×10⁷ tabs on the UI thread. The duplicated logic also differs in whether it trusts the index.

**Change**
Make `TabManager::buffer_by_id`, and a new `TabManager::buffer_by_id_mut`, use `buffer_tab_index` with the validate-then-scan fallback from `markdown_fences.rs`, and delete the other copies in favour of these two.

**Gain and risk**
O(tabs) to O(1) per lookup. Small per call, large for Replace All across many tabs. Estimated. Risk: a stale index entry, which the fallback handles exactly as the Markdown path does today.

**Verify**
`tab_manager/tests.rs` index tests after insert, close and reorder. The lens clone rule. Callgrind on a 10,000-tab frame and `search_speed` unchanged.

**Size**: small to medium.

## 10. `shortcut_keymap::definition` as a checked table (quality)

**Evidence**
`src/app/shortcut_keymap.rs:108-155`: a 45-arm match. `lens.db` has it at cyclomatic 45 and hotspot 108.3 (limits 20 and 70). Its comment states the purpose: one exhaustive dispatch ties each persisted key to both platform defaults.

**Change**
- Give `ShortcutDefinition` an `action` field.
- Put the definitions in `const DEFINITIONS: [ShortcutDefinition; ShortcutAction::ALL.len()]` in declaration order, and make `definition` return `&DEFINITIONS[self as usize]`.
- Keep the compile-time tie with a const assertion: `const _: () = { let mut i = 0; while i < DEFINITIONS.len() { assert!(DEFINITIONS[i].action as usize == i); i += 1; } };`. A missing or misordered row then fails the build, as a missing match arm does now.

**Gain and risk**
The function drops to cyclomatic 1. An array index costs no more than the match's jump table. If the lens attributes the const block's loop to a function, move the check into a unit test and accept that it is then a test-time guarantee.

**Verify**
`rqlens enforce` for this function. `shortcut_keymap/tests.rs`.

**Size**: small.

## Real, but outside the ten

- **`clone_without_anchors`** (`piece_tree/anchor.rs:358-377`) copies every leaf's anchor list, the anchor registry and the leaf index, then clears them. Building the anchor-free tree directly would make every snapshot of an anchored document cheaper, most of all with many search highlights.
- **`capture_session`** captures every tab on every capture and on every tab close (`session_manager.rs:145-168`, `372`). An incremental capture is a larger design; `docs/recent-capacity-regression-review.md` (Finding 3) already names it.
- **`visual_column_at_cursor`** (`native_editor/editing.rs:296-310`) extracts the line up to the caret, which is O(line length) per Tab press with space indentation.
- **The other two known function breaches**, with designs:
  - `PieceTreeSlice::next_with` (`piece_tree/slice.rs:104-160`): split into `next_overlapping_piece` (the skip loop) and `clip_span` (the range arithmetic), both `#[inline]`.
  - `line_lookup_in_leaves` (`piece_tree/support/lookup.rs:5-34`): move the inner leaf loop into `scan_node_for_line`.
  - Both are on the hottest read path, so each needs callgrind and `search_speed` before and after.

## Looked at and judged fine

- Tab strip virtualisation (`entries/shared.rs`) and the keyed inactive-tab cleanup (`tab_manager.rs:95-109`).
- Markdown fence upkeep by due list, and the save-delta settle and debounce logic (`save_deltas.rs`).
- The layout cache keyed by revision with paragraph reuse (`native_editor/layout.rs`, `layout/build.rs`). The per-frame slice extraction and tab-offset scan before the cache lookup are bounded by the viewport.
- Search highlight anchors, re-resolved only when the history token changes (`domain/view/search.rs`).
- History capture sharing through `PersistentVector`, and lazy line samples.
- File-watch directory refresh, gated by `path_index_generation` (`app_state/file_watch.rs:25-36`).

## Could not check

- Any timing. No bench, probe or lens was run, and I found no compiler on the PATH for a standalone microbench.
- Whether the many-tab and restore fixtures use file-backed tabs. Areas 1 and 2 stay invisible if they use untitled ones.
- Windows behaviour of the path identity code.
- Areas I did not read in depth: chunk store internals, session store SQL, the watcher crates, the Markdown domain and scrolling.
- Whether the infallible span iterator used by `has_visible_control_substitutions` (`piece_tree/slice.rs:162-167`, `expect("infallible pinned loader")`) can be reached without a pin on store-backed text.
- `lens.db` line numbers are from an earlier measurement and some have moved. I did not look at the six remaining clone groups.
