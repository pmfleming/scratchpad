# Scratchpad review, round 1 (Opus): 10 areas to improve

Reviewed at f37d4fb1, read-only. I built and ran nothing in the repository.

How sure each claim is:
- **Read**: I followed the code path.
- **Measured**: a number from an earlier document, or from a standalone micro-program I ran outside the repository.
- **Estimated**: my arithmetic from those two.

| # | Area | Kind | Size |
|---|---|---|---|
| 1 | File alias checks compare every pair of files on disk | performance | medium |
| 2 | A caret jump upwards lays out everything down to the old view | performance | small |
| 3 | Every save of an edited file re-checks every stored path | performance | medium |
| 4 | Each restored or hydrated tab reworks the whole tab set | performance | medium |
| 5 | UTF-8 documents are read in full to answer a question that is always "no" | performance | small |
| 6 | Bulk close runs one full session save per tab | performance | medium |
| 7 | All-tabs search splits targets into fixed blocks and searches a huge file on one thread | performance | medium |
| 8 | Session capture copies every tab on the UI thread | performance | large |
| 9 | The tab strip counts every tab name every frame | performance | small |
| 10 | The last three function breaches and six clone groups | quality | medium |

Do 1 before 4; they touch the same functions. 2 and 5 are the cheapest wins.

---

## 1. Check file aliases against an identity index, not pair by pair (performance)

**Evidence (read).**
- `CanonicalPathKey::matches` (`src/app/path_identity.rs:133-160`) canonicalises both paths, then opens and stats both files if they differ.
- It runs once per pair in all of these:
  - `WorkspaceTab::remove_duplicate_path_buffers` (`src/app/domain/tab.rs:171-196`) compares each path with every earlier one. It also clones the whole `seen` set for each tab.
  - `TabManager::path_owner` (`src/app/domain/tab_manager.rs:382-400`) falls back to all open paths when the key is not indexed. That is the normal case when opening a new file.
  - `is_open_or_pending_path` (`src/app/services/file_controller/support.rs:118-125`).
  - `accept_cold_file_shell` (`src/app/services/file_controller/open.rs:332-346`).
  - `retained_tab_by_path` (`src/app/services/session_store/database/documents.rs:74-95`), over every stored document, per opened path.
- Git shows the pairwise dedupe came in with `a3519a46` (12 November 2026).

**Problem.**
- *Opening files.* This very likely is work package P1 in `docs/lens-worklist.md`: 1,000 files take 6.5 s of CPU, 10,000 files time out at 180 s, and it regressed after cycle 25. About a million pairs at 6.5 µs matches the 6.5 s.
- *Startup.* `append_restored_tab` and `replace_restored_tab` run the full dedupe for each streamed tab and again for each hydrated tab. With N file-backed tabs that is about N³/6 comparisons to restore and N³/2 to hydrate, on the UI thread.
- *Cost.* A standalone copy of the comparison took 16 µs per pair on this machine; the probe's figure implies 6.5 µs. So 100 file tabs cost roughly 1–3 s to restore plus 3–8 s of hydration stalls. 300 file tabs cost minutes (estimated).
- No probe covers this. The session fixtures use untitled tabs and call `SessionStore` directly, not the app.

**Change.**
- Add `AliasIndex` in `path_identity`, valid for one batch only. It maps the exact requested path, and the file's identity from one stat (`(dev, ino)`), to an owner.
- On a hit, confirm with the existing `matches`, so both handles are still compared while open. On a miss, there is no alias.
- Where no inode is available, key on the canonical path. On Windows, add an identity function beside `same_file` in `crates/windows_file_identity`.
- `dedupe_duplicate_path_owners` builds one index for its pass and drops the `seen.clone()`. The open batch and the cold-shell batch build one each and add to it as they accept files. `path_owner` keeps its exact-key fast path and stats each open file once on a miss.
- `append_restored_tab` checks only the new tab, against an index held in `PendingStartupRestoreAction`. The existing final `reorder_tabs_by_original_indices` pass re-checks everything with fresh observations.
- `retained_tab_by_path` tries rows whose `path_key` equals the hint first, then uses an index; a batch open builds that index once.

**Gain and risk.**
- N²/2 comparisons become N stats. Measured: 1,000 files stat and index in 1.3–1.5 ms.
- Risk: weakening the "never trust a cached identity" rule. The index must not outlive its batch.
- `path_identity.rs` and `platform/file_identity.rs` are named in the human design reviews in `rqlens.toml`; editing them makes those records stale.

**Verify.**
- `many_file_lazy_open_tracking`, `many_file_first_visible_ceiling`.
- The hard-link and retargeted-symlink tests in `tab_manager/tests.rs`, unchanged.
- A new test that counts comparisons for 200 distinct files.
- A new app-level restore probe with file-backed tabs, which area 4 also needs.

**Size:** medium.

## 2. Bound the slice laid out when the caret jumps upwards (performance)

**Evidence (read).** `viewport_text_slice` (`src/app/ui/editor_content/native_editor/layout.rs:312-319`): when the caret is below the view, both ends of the slice move. When it is above, only `start_line` moves and `end_line` stays at the old view. `src/profile/editor_frames/adjacent_tables.rs:9-13` documents this and leaves the upward jump untimed.

**Problem.**
- Ctrl+End then Ctrl+Home, or find-previous near the top, pins, copies and lays out the whole document in one frame.
- It is item M6 in `docs/outstanding-quality-performance-work.html`: 6–8 ms for 1,807 lines (measured). That is filed as "too close to budget", but the cost is linear in the distance jumped. 100,000 lines is about 0.4 s (estimated).
- On a 1 GiB file it reads the entire file into memory through foreground pins and then lays it out: a hang or an out-of-memory failure. This breaks the Large Files promise.

**Change.**
- Extract the line-range arithmetic into `slice_lines(...) -> Range<usize>`.
- When the caret is above the slice by more than about two view heights, end the slice at `cursor_line + visible_lines + below`. Nearer than that, keep today's union, so PageUp and line-by-line movement do not change.
- Extracting is required: `viewport_text_slice` scores 69.72 against a limit of 70.

**Gain and risk.** The jump becomes constant-time. Risk: one frame painted at the old scroll offset holds no text, which is what a downward jump already does. Check it on the hidden screen.

**Verify.** A unit test on `slice_lines` for near, far, up and down. An upward-jump group in `benches/editor_frames.rs` on `prose` and `store_64mib`. Scroll and typing groups unchanged.

**Size:** small.

## 3. Release stored paths only when a document's path changed, and once per save (performance)

**Evidence (read).**
- `write_document` (`src/app/services/session_store/database/persist.rs:773-787`) says "a changed path first releases the retained document that held it". The condition is that *any* metadata differs.
- Editing changes `is_dirty`, `has_recorded_edits` or the line counts, so ordinary typing qualifies.
- `release_retained_path` (`documents.rs:11-43`) then selects every other document that has a path and canonicalises and compares each one.
- All of this is inside `BEGIN IMMEDIATE` on the only database thread.
- New file-backed documents never take the bulk path either (`bypasses_release`, `persist.rs:63-65`).

**Problem.**
- One save per second while typing in a file costs D comparisons, where D counts every stored document with a path, including closed ones. At 6.5–16 µs each, 10,000 documents cost 65–160 ms per edited document per save (estimated).
- The first save after opening N files costs about N²/2 comparisons: seconds at 1,000 files, minutes at 10,000 (estimated).
- Meanwhile chunk writes, hydration, closes and exit wait behind that thread.
- `session_persist_cost` uses pathless tabs, so it cannot see this.

**Change.**
- Release only if the previous `document_cache` row is missing or its `path` or `path_key` differs.
- For the documents that remain, read the candidates once per transaction into a map from requested path and canonical path to document ids. Update the map as rows are written.
- Keep the present rule that only `SameLocation` releases, so other hard-link names keep their association.
- Then let new file-backed documents with no holder use `insert_new_documents`.

**Gain and risk.** Typing saves drop the scan entirely. A first save does D canonicalisations instead of N×D comparisons. Risk: a missed release would let a closed document win a later path lookup. Cover Save As over a closed file, a rename, and a retargeted symlink.

**Verify.** `tests/session_save_profile.rs` with a file-backed variant (first save, one edit). Existing retained-path tests. The pathless scenarios must stay within 6%.

**Size:** medium.

## 4. Install a restored or hydrated tab without reworking the whole tab set (performance)

**Evidence (read).**
- For each streamed tab, `apply_session_tab_restored_result` (`src/app/app_state/background_io.rs:480-516`) moves every tab into a new vector (dedupe), rebuilds both indexes, and walks every buffer in `refresh_startup_restore_conflicts`.
- `install_hydrated_tab` (`background_io.rs:722-738`) does the same for each hydrated tab. Hydration continues in the background until no cold tab is left.
- Each rebuild changes `path_index_generation`. On the next frame that makes `evict_inactive_tab_state` walk all tabs and `sync_watched_file_directories` (`src/app/app_state/file_watch.rs:24-54`) canonicalise every parent directory on the UI thread.
- `find_cold_session_tab_index` builds a `Vec` for each cold tab it compares.

**Problem.** Restoring and hydrating N tabs is quadratic on the UI thread even with no files involved. A `WorkspaceTab` is 936 bytes, so at 10,000 tabs each installation moves about 19 MB and faults in a fresh 9 MB vector. Over a whole session that is tens of seconds of UI-thread work after startup (estimated, never measured). It affects Session Restore and Many Tabs.

**Change.**
- `append_restored_tab`: push, check the new tab with area 1's index, call `index_tab_buffers`.
- `replace_restored_tab`: if the buffer ids and requested paths equal the shell's, swap the tab in place and refresh only its index entries. Otherwise take today's path.
- `refresh_startup_restore_conflicts` takes the affected tab index. The one-shot restore keeps the full walk.
- Change the watcher's generation only when a path was added or removed. Clear the new tab's own transient view state directly instead of evicting all tabs.
- Look the cold tab up through `buffer_tab_index`.

**Gain and risk.** Each installation becomes proportional to that tab. Risk: a stale index entry. In debug builds and tests, compare the incremental indexes with a full rebuild.

**Verify.** The app-level restore probe from area 1 with 1,000 and 10,000 untitled tabs, reporting total UI-thread time and the longest frame. Tests in `lifecycle_tests/restore.rs`. `editor_frame_*/tabs_10000`.

**Size:** medium. Do it after area 1.

## 5. Do not read UTF-8 documents to look for characters UTF-8 cannot hold (performance)

**Evidence (read).**
- `TextFormatMetadata::has_non_compliant_characters` (`src/app/domain/buffer/analysis.rs:315-326`) returns `false` for UTF-8 without looking at the text.
- `refresh_encoding_compliance` (`src/app/services/background_io/worker/analysis_lane.rs:298-316`) still loads every span of the document first.
- The check is queued whenever `encoding_compliance_stale` is set. `apply_text_metadata_fields` (`src/app/domain/buffer/state/metadata.rs:25`) sets it after a newline, after any edit in a document holding one non-ASCII or control character, and after a deferred metadata refresh.
- On a read error the flag stays set, so the check is queued again on the next frame, without end.

**Problem.** One such read of a 1 GiB file takes 0.92–1.54 s (measured, `docs/markdown-headings-and-tables-plan.md`). Commit `d56f2440` limited it to one check at a time but kept the read. The check also holds a document snapshot, so the next edit must copy the piece-tree root. Large UTF-8 files pay in background I/O and in typing cost.

**Change.**
- Add `TextFormatMetadata::represents_all_text()`: true when `encoding.output_encoding()` is UTF-8, which also covers UTF-16.
- Where the flag is set, call one helper. For these encodings it sets `has_non_compliant_characters = false` and leaves the flag clear.
- On a failed check, record the revision so it is retried only after another edit.
- `src/profile/markdown_fences.rs:374-379` uses this check as its "one full read" timer; make it read spans directly. `typing_keeps_one_encoding_check_per_buffer...` needs a Windows-1252 buffer.

**Gain and risk.** Removes the whole read, the queued request and the snapshot for the common encoding. Adds one comparison per metadata update. Risk is low.

**Verify.** A test that a UTF-8 buffer queues nothing after a newline and a Windows-1252 buffer still does. `editor_frame_typing/store_64mib`, with a newline-typing variant.

**Size:** small.

## 6. Commit a bulk close as one session save (performance)

**Evidence (read).**
- `close_display_slots` (`src/app/ui/tab_strip/context_menu/close.rs:52-93`) closes tabs one at a time. With a healthy store each close only queues an intent.
- `poll_close_intents` (`src/app/services/session_manager.rs:358-386`) takes one intent, captures the entire session, commits it, and starts the next when that finishes.
- Each completed close also shifts every index. With recent files on, it writes the settings file on the UI thread (`src/app/app_state/workspace/lifecycle.rs:328-359`).

**Problem.** With 10,000 tabs a capture takes about 8 ms of UI thread and a one-tab close about 148 ms in total (measured). Close Others on 10,000 tabs is therefore about 10,000 saves, over ten minutes, with tabs vanishing one by one (estimated). Even 100 tabs out of 10,000 takes about 15 s. This breaks "manipulate huge tab sets quickly".

**Change.**
- `poll_close_intents` drains the queue into one request. Validate each target as now and call `request.close_tab` in descending index order. View closes can stay single.
- `PendingSessionPersistAction.close` becomes a list.
- On success, re-check each target and remove the accepted ones in one `TabManager::close_tabs(&[usize])` pass. Then record the recently closed files and write settings once.
- A target edited meanwhile stays open, as today.

**Gain and risk.** K saves become two: the first intent leaves at once, the rest together. Risk: a failed commit now keeps the whole batch open, which is the safe direction. Bound a batch by captured bytes if the transaction grows too long.

**Verify.** A test that closes 50 of 100 tabs and counts at most two commits. A test that edits one of them during the commit. The existing `close_during_a_writer_pause...` test. A bulk-close case in `session_save_profile`.

**Size:** medium.

## 7. Share out search targets as workers free up, and split huge ones (performance)

**Evidence (read).**
- `process_search_targets_parallel` (`src/app/app_state/search_state/worker/processing.rs:166-226`) cuts the targets into one contiguous block per worker.
- `search_target_chunk` (`:228-272`) searches each target with an intra-document parallelism of 1.
- `collect_parallel_outcomes` (`:274-303`) publishes only in target order.

**Problem.**
- One 1 GiB file and three small ones: the large file is searched on one thread, while the same file on its own gets up to eight.
- 10,000 files: everything the user can see comes from the first block, so one worker, until that block ends. The other seven only fill a buffer. This affects both "first matches quickly" and "finish quickly".
- I found no earlier attempt at this in `docs/`.

**Change.**
- Keep the targets in one slice. Each worker claims the next index with an atomic counter and borrows the target instead of owning it.
- A target of at least four fragments (the existing `INTRA_BUFFER_PARALLELISM_MIN_CHUNKS`) runs with the full `intra_buffer_parallelism()` behind one mutex, so at most one such cohort runs at a time while the other workers continue with small targets.
- Ordering, result limits and cancellation stay as they are.

**Gain and risk.** The mixed case should approach the single-file time; first results should arrive up to eight times sooner when early files hold no matches (both estimated). Uniform sets should not change. Cost: one atomic operation per target. Risk: briefly up to 15 threads.

**Verify.** `search_speed` all-tabs completion and first response, unchanged or better. A new skewed fixture (one 256 MiB file, 15 small). The streamed-prefix and limit tests.

**Size:** medium.

## 8. Reuse the captures of tabs that did not change (performance)

**Evidence (read).** `maybe_persist_session` captures the session on the UI thread up to once a second while anything changes. `capture_with_cold_tabs` (`src/app/services/session_store/capture.rs:220-251`) rebuilds every tab: names, path, format, digests, views and pane tree, or a deep clone of a cold tab. `acknowledge_capture` then builds a map of every revision and walks every buffer.

**Problem.** Capture alone takes about 8 ms at 10,000 tabs (measured, `docs/markdown-headings-and-tables-plan.md`, session save section). That is a full 8.33 ms frame, once a second, while typing in one tab. Freeing the old capture and the acknowledgement come on top.

**Change.**
- Make the request hold `Arc<CapturedSessionTab>` and keep the last capture of each *inactive* tab by layout id.
- Before capturing, call `CapturedSessionTab::describes(&tab)`, an allocation-free comparison of every captured field. Destructure `SessionBuffer` exhaustively in it, so a new field cannot be forgotten.
- If it matches, clone the `Arc`. The writer takes its own copy where it needs to change one.
- Do not keep the active tab's capture: its snapshot would force a piece-tree copy on the next keystroke.
- Acknowledge only tabs whose capture was new.

**Gain and risk.** From about 8 ms to perhaps 1–3 ms (estimated; the walk still touches every tab). Adds roughly 1 KB per idle tab (estimated), so check the 10,000-tab memory gate. The main risk is a stale capture losing a change, hence the exhaustive comparison. If the memory gate moves, drop this area.

**Verify.** `capture_ms` in `session_save_profile`. Alternating timed runs, not only instruction counts. Peak memory in the tab-count resource probe. A test that changes each captured field in turn and expects a fresh capture.

**Size:** large.

## 9. Keep the tab strip's duplicate-name counts between frames (performance)

**Evidence (read).** `duplicate_name_counts` (`src/app/ui/tab_strip/entries.rs:16-27`) hashes every tab's name into a new map sized for all tabs, every frame. `392dc114` stopped it copying the names; the pass over all tabs remains.

**Problem.** With 10,000 tabs, every frame reads 10,000 tab structs and 10,000 separate strings. That commit left such a frame at 6.5 million instructions, and before it a typing frame took 1.07 ms against 0.29 ms with few tabs (both measured). I have not measured how much of the remainder is this pass; instruction counts understate it because it is mostly cache misses.

**Change.**
- Cache the map as `Arc<HashMap<String, usize>>` in `ChromeState`, keyed by `(path_index_generation, names_epoch)`.
- `names_epoch` is a process-wide counter, raised by a new `BufferState::set_name` and by `WorkspaceTabBuffers::sync_active_buffer_to` when it swaps the active buffer.
- Make `name` writable only through the setter. Outside constructors it is written in three places: `state.rs:433`, `support.rs:222`, `rename.rs:198`.

**Gain and risk.** An idle, typing or scrolling frame does no per-tab work here; a tab change costs what it does today. Risk: a missed update shows a stale folder suffix, which the private field prevents.

**Verify.** `editor_frame_*/tabs_10000` with alternating timed runs. A test that rename, Save As, close and switching the active view each refresh the counts.

**Size:** small.

## 10. Clear the last three function breaches and six clone groups (quality)

**Evidence.** From `lens.db`: `ShortcutAction::definition` (score 108.3, cyclomatic 45), `line_lookup_in_leaves` (79.9, cognitive 15), `PieceTreeSlice::next_with` (75.5, cognitive 12), and six syntax-tree clone groups in project code.

**Problem.** The owner requires the whole project to meet the limits. These are the open breaches your brief names. `lens.db` also lists 22 inline test functions over a function limit; check whether the current lens still counts those before calling this finished.

**Change.**
- `definition` (`src/app/shortcut_keymap.rs:108`): a `const DEFINITIONS: [(ShortcutAction, ShortcutDefinition); 44]` indexed by `self as usize`. A `const` assertion checks that every row's action equals its index and that the last variant is row 43. Lookup stays constant-time, and a missing or misplaced row fails to compile.
- `line_lookup_in_leaves` (`support/lookup.rs:5`): move the inner loop to `scan_leaves(tree, &[PieceTreeLeaf], ...)`. Call it once for the first node from `address.leaf_index`, then loop over the remaining nodes with the whole-node skip. This keeps the fast path for very long lines and removes the per-node `leaf_start` branch.
- `next_with` (`slice.rs:105`): split into `next_piece`, which returns the piece, its start and the local range, and `PieceTreeSpan::cut`, which slices loaded text and holds the test-only `byte_span` code. Mark both `#[inline]`.
- Clones:
  - One `severity_presentation` returning name and icon replaces `severity_name` and `severity_icon`; that ends two groups.
  - `tab_order_mode_label` and two of the three four-way labels (`fonts.rs`, `settings_store/model.rs`, `empty_message`) become label arrays.
  - `split_axis` (`panes/split.rs:227`) folds into its caller.
  - The Unix `same_file` becomes one expression.
- While there: `menu_ui.rs:260` shows users "Editted"; it should be "Edited".

If the diff is hard to review, split it into the two piece-tree functions and the tables.

**Gain and risk.** No speed gain intended. The piece-tree functions are hot, so reject any version that adds instructions.

**Verify.** `rqlens measure hotspots` and `clones`. Callgrind on scrolling and typing frames. The dense-line and reverse-walk benches in `promise_latency`. `search_speed`. The piece-tree model tests.

**Size:** medium.

---

## Looked at and judged fine

- The editor frame's layout cache, paragraph reuse, highlight slicing and primary-selection publishing: no per-frame work that grows with the document.
- Markdown fence upkeep and unsaved-change tracking: only changed or shown documents are visited.
- The analysis lane's scheduling and back-pressure for fence scans.
- Search partial results: geometric growth keeps copying linear.
- The chunk store's single-reader claim, the separation of viewport and scan caches, and the choice to recover from poisoned locks.
- Session failure handling: failed restores are not overwritten, and a failed commit drops its caches.
- Path-copying piece-tree nodes: tried and rejected in `docs/fredbuf-performance-experiments.md`; I found nothing new to justify a retry.

## Not checked

- I ran no bench, probe, lens or test in the repository. Estimates are arithmetic from documented figures and one micro-program.
- `lens.db` was read as found; its figures may predate the latest commit.
- Windows code, the broker, settings pages, history dialogs, tab dragging and the recovery tools were skimmed or not read.
- Module locality (mean 93 against 97 in the 9 December notes) is the largest remaining lens gap. It is an architecture programme, not one commit, so I left it out.
- I did not trace where the first frame after an upward jump gets its scroll offset; area 2 needs a visual check.
