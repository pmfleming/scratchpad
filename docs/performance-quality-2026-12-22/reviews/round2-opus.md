# Review of the draft plan, round 2 (Opus)

Read-only, at f37d4fb1. I ran no build, test, bench or probe. "Confirmed" means I followed the code path. Costs are estimates unless I name a source.

## The changes that matter most

1. **Add a new item before everything else: combining or splitting out tabs misplaces unloaded tabs.** `src/app/commands/tab_transfer.rs:70,72,80,97,138,167,208` calls `tabs.remove` / `tabs.insert` directly and then `rebuild_buffer_tab_index`, which never touches `cold_session_tabs` (a map keyed by tab index, `tab_manager.rs:33`). While a restored session still has unloaded tabs, every entry past the change is off by one. The next save captures the wrong tab at each index (`capture.rs:236-246`), and the next hydration replaces whatever tab sits there, edits included (`background_io.rs:530-534`, `replace_restored_tab`). No other index-shifting path has this gap, and I found no test that combines tabs while some are cold. Not reproduced, only read.
2. **Item 15 as written can mark unsaved text as saved.** Drop the "same history node means clean" shortcut. Three ways it goes wrong are under item 15. Keep only "different byte length means dirty".
3. **Item 9 cannot work as described; drop it.** The stored snapshot is taken out of the view before every frame (`tile.rs:289-290`), so there is nothing to compare with when it is stored again.
4. **Item 10: use a transient index, but define "batch" precisely, and split the item.** A persistent inode index is wrong, because ordinary saves replace the inode. "One call" is too short a life for streamed opens and restores. Hydration must not use the index at all. The retained-document lookup is a separate commit in the database worker.

Also reorder: 19 before 18, 11 before 6, and 4, 10, 11 and 12 ahead of the rest of Phase 1.

---

## Step 0. Baseline and fixtures: keep with changes

- **The lazy-open probe can stop early.** `run_many_file_lazy_open_profile` (`src/profile.rs:573-582`) calls `wait_for_background_io_idle`, which gives up after 1 s (`background_io.rs:151-153`) and only returns a count. Once item 10 lands, 10,000 files could look finished when they are not. Use `wait_for_background_io_idle_timeout(30 s)` and assert the tab count, as the first-visible probe does at `profile.rs:160-171`.
- **1,000 and 10,000 files take different code paths.** `LAZY_OPEN_BATCH_THRESHOLD` is 2,048 (`open.rs:18-21`). 1,000 files go through streamed `LoadPaths`; 2,048 and up go through cold shells. Baseline both.
- **Take the 10,000-file baseline with a time limit.** It times out today. Record "timed out" and use 1,000 and 2,048 for ratios.
- **`many_file_resource_tracking` does not test aliases.** It only builds `BufferState` values from relative paths that do not exist (`resource_probe.rs:252-271`).
- File-backed fixtures must create real files. Add one variant with 1 in 50 files hard-linked, so index hits are exercised too.
- Put a counter on `stat`/`canonicalize` as well as on `compare`. Replacing N² compares with N×M stats would pass a compare-only counter.
- Restore probe: run it at 1,000 and 10,000 tabs, untitled and file-backed. Report total UI time, the longest frame, first visible, and the time until the last tab is hydrated.
- `tests/session_save_profile.rs:6-12` uses `None` for every path. Add file-backed "first save" and "type in one file" scenarios for item 12.

## New item A. Shift cold tabs when tabs are combined or split out: add, first

- Give `TabManager` two methods, `remove_tab_at(index) -> (WorkspaceTab, Option<ColdSessionTab>)` and `insert_tab_at(index, tab, cold)`, that shift both indexes and the cold map. Use them at all seven sites in `tab_transfer.rs`.
- Hydrate the source and target before combining, because a merged tab cannot be half cold. If either hydration fails, refuse the combine and leave both tabs alone.
- `dedupe_duplicate_path_owners` (`tab_manager.rs:402-421`) also drops tabs without shifting the cold map. Item 11 should fix that.
- Take the `tab_transfer.rs` rollback panic from item 26 in the same commit. `combine_with_tab` consumes the source before it knows the split will succeed (`tab/layout.rs:181-196`). Check that the target view exists first and return the source on failure. The multi-tab version silently discards a tab in that case (`let _ =`, `tab_transfer.rs:146`).
- Test: 6 tabs, tabs 2 to 5 cold with distinct text. Combine 0 into 1, save, reload, and compare every tab's text. Repeat for the multi-tab combine and for "promote files to tabs".

## 1. Upward caret jump: keep with changes. Confirmed (my own)

- The caret line only reaches this function while a reveal is pending (`layout.rs:438-441`), so ordinary scrolling is unaffected.
- **Visible effect to check.** Today an upward jump paints the old view for one frame and then moves. After the change that frame has no text at the old offset, as a downward jump already behaves. Capture the jump frame and the next one on the hidden screen. If it flashes, fix both directions together, for example by discarding the first pass; do not ship one as a flicker.
- Update the comment in `src/profile/editor_frames/adjacent_tables.rs:9-13`, which describes today's behaviour.
- Verify with an upward `jump` group on `store_64mib`, plus a test that counts lines in the slice. The 256 KiB fixture hides most of the cost.

## 2. Revision key without copying: keep. Confirmed

- `SnapshotRevision::new` reads only the tree's identity and generation, and `from_shared` computes it before removing anchors (`snapshot.rs:46`), so the value is the same.
- The site count is off: there is `storage_revision` (`state.rs:35`) and four direct sites (`replace.rs:28,74,152`, `replace_all.rs:68`). `storage_health.rs` goes through `storage_revision`.
- `TextDocument::revision_key()` already exists (`document.rs:239`) and returns a different type, `DocumentRevision`. Name the new one `snapshot_revision` and say in its comment why both exist.

## 3. Encoding compliance: keep with a simpler failure rule. Confirmed (my own)

- UTF-16 also encodes as UTF-8 in `encoding_rs`, so testing `output_encoding()` keeps today's answers.
- Simplest failure rule: on an error, clear the stale flag and keep the previous answer. The next metadata change sets it again. That needs no new field on `BufferState`. If you prefer to record the revision, keep it in `background_io`, not on the buffer.
- `typing_keeps_one_encoding_check_per_buffer...` and `src/profile/markdown_fences.rs:374-379` both depend on the read. Give the test a Windows-1252 buffer and the probe its own span scan.

## 4. One indexed buffer lookup: keep, move before 10. Confirmed

- There are more than four copies. Scans remain at `background_io.rs:693-699`, `background_io/preparation.rs:34-39`, `save_deltas.rs:271-277`, `workspace.rs:120-124`, `search_state/selection.rs:19,60`, `replace/transaction.rs:47,358`, and in `storage_health.rs` (`refusal_owner_unchanged`).
- Keep the scan fallback. `tabs` is public and tests change it without touching the index.
- Do not merge in `mutation::tab_index_for_buffer` (`mutation.rs:190-203`): on a stale entry it rebuilds the index, which changes `path_index_generation`.
- Keep the `BUFFER_LOOKUPS` counter where the fence tests expect it.

## 5. One search snapshot per buffer: keep with one addition. Confirmed

- Skipping the build is not enough. The iterator calls `tab.layout.view(view_id)`, a linear search, for every pane (`runtime.rs:303-306`), so 1,000 views still cost about a million steps.
- Stop consuming the iterator once every buffer in the tab has a target. For a single-buffer tab that means one view.
- Verify with a counter on `build_search_target_from_view` and the many-views sweep with a search submitted. `search_speed` has no many-views case.

## 6. Cached duplicate names: keep, but after 11. Confirmed

- **It conflicts with item 11.** The key relies on `path_index_generation` changing whenever the set of tabs changes. Item 11 proposes to change a generation only when a path changes. If that is done to this same counter, adding an untitled tab leaves the map stale. The counter also keys `evict_inactive_tab_state` (`tab_manager.rs:98`) and search highlight clearing (`visual.rs:310`). Item 11 must add a separate counter for the watcher and leave this one alone.
- The primary buffer changes in two places, `sync_active_buffer_to` and `take_by_id` (`tab.rs:416,436`). My round-1 report named only the first.
- Names are also replaced by `*self = loaded` (`state.rs:390,412`), which no setter sees. Compare the names there and raise the counter.
- A duplicate-only map works for the search runtime too: `display_tab_name_at_slot_with_counts` only asks whether the count is above 1.
- The names counter must be process-wide, since `BufferState` cannot reach `TabManager`. Background threads raising it only cost an extra rebuild.

## 7. Status bar scan: keep with changes. Confirmed

- Use the fallible span iterator. `has_visible_control_substitutions` uses `spans_for_range`, whose loader panics when text is not resident and cannot be read (`text_cache.rs:68-71`).
- The memo still scans the whole document after each keystroke. Extend it: if the last answer was "no tab" and the edit inserted none, the answer is still "no". Otherwise state the limit in the commit.
- `collect_active_status_details` takes `&ScratchpadApp`, so compute the answer in the caller, which can store it.

## 8. Move cursor maps: keep, low priority. Confirmed

- The two maps are separate fields from the borrowed text, so moving them compiles without a redesign.
- The gain applies only with control characters shown or a replace preview open, and removes only the copy. The maps are still rebuilt before the cache check on every frame.

## 9. Reuse the display snapshot: drop. Refuted as designed

- `take_previous_snapshot` moves the snapshot out of the view each frame (`tile.rs:283-297`, called from `render_tile_body_contents`) and lends it to the scroll area. In `store_latest_snapshot` the field is always `None` on this path, so the early return never fires.
- Making it work means passing the old snapshot down and deciding ownership again, plus an identity that cannot be fooled by a reused address (a `Weak`, not a raw pointer).
- The saving is three small vectors for roughly 100 rows, about a microsecond. It is not worth a stale-snapshot risk in scrolling.

## 10. File aliases: keep with changes; split into 10a and 10b. Confirmed (my own)

**Answer to the open question: transient, not persistent.**
- *The contract.* `path_identity.rs:130-131` says neither inode numbers nor Windows file ids are retained in session state. `platform/file_identity.rs:1` says identity is "never cached". A persistent `(dev, ino)` map on `TabManager` breaks both.
- *It would also be wrong in practice.* A hit can be confirmed, but a miss cannot. An ordinary save writes a new file and renames it over the old one (`document_write.rs:59,70`), so the app's own saves make a stored inode stale. The next hard link to that file would miss and open as a second owner.
- *Gemini's `symlink_or_unresolved_owners` list does not close the gap.* It records which paths were symlinks when indexed. It misses a parent directory replaced later by a symlink, and any file replaced on disk.
- A persistent map from *canonical path* is allowed, since `as_path` is documented as an index hint. It still does not make a miss conclusive, so it saves nothing on the common case. Leave it out.

**What "batch" must mean.** One index per:
- `prepare_open_batch` call;
- `drain_background_io_results` call (up to 64 results). Streamed opens below 2,048 files arrive one result at a time, so an index per result would still cost N×M stats;
- `apply_async_cold_file_shells_result` call;
- streamed session restore, held in `PendingStartupRestoreAction`. Rebuilding it on every drain would cost about 780,000 stats at 10,000 file tabs;
- full `dedupe_duplicate_path_owners` pass;
- single operation such as Save As or rename, built only when the exact key misses.

**Design details.**
- Store the `BufferId`, never a tab index. `activate_existing_path` runs inside the open batch and can activate, hydrate and replace tabs.
- Three maps are needed: requested spelling, freshly resolved canonical path, and file identity. Canonical path is still required where the filesystem gives no inode (`file_identity.rs:41-46`) and for missing files.
- Every tab opened during a batch must be added to that batch's index.
- `CanonicalPathKey::compare` can answer equal absolute spellings as `SameLocation` without touching the disk. Keep `Uncertain` for non-absolute ones.
- Resolve each path once and pass the key along. Today one opened path is resolved again in find, reserve, release and accept. `release_pending_open_path` resolves the path only to read back the spelling it was given.
- Fold the Unix `same_file` clone from item 25 into this commit, so the design-reviewed files change once.

**10b, separate commit: retained documents.**
- `retained_tab_by_path` loads every stored row for each path (`documents.rs:84-94`), and `stream_cold_file_shells` calls it once per path (`path_lane.rs:140-153`). With 10,000 stored documents, reopening 10,000 files stays quadratic after 10a.
- Query `path_key = ?` first. The present ordering already prefers those rows, so this keeps the same winner. For misses, add one worker call that takes the whole list of paths.
- Also `reopen.rs:60`, which compares each reopened path with every claimed path. The draft misses it.

**Expect a partial result.** The last audit before the regression measured 1.0 s for this probe against a 180 ms budget (`docs/lens-worklist.md:442`). Item 10 should return it to about that, not pass the gate.

**Verify.** The counters from step 0 for 200 files, in both open paths (the test threshold is 4). The existing hard-link, replacement and symlink tests unchanged. One new test: open A, replace A by rename, hard-link B to it, open B, and expect A to be activated.

## 11. Install one tab at a time: keep with changes. Confirmed (my own)

- **Hydration must not check aliases.** Progressive hydration installs one tab per result, so even an O(tabs) stat pass costs seconds in total at 10,000 files. When buffer ids and requested paths equal the shell's, swap in place with no filesystem calls. Say in the commit that an alias created between restore and hydration is no longer caught at that moment. Tabs already open have the same exposure.
- **A rejected tab loses the saved order (existing bug).** `streamed_tab_indices.push` happens before `append_restored_tab` can refuse the tab (`background_io.rs:497-506`). The lengths then differ and `reorder_tabs_by_original_indices` returns early (`tab_manager.rs:202-204`). Push the index only for accepted tabs.
- That early return also skips the final alias check, for example when a tab was opened or closed during the restore. Run the dedupe whether or not the reorder applies.
- Duplicate detection must keep today's rule: an exact spelling already seen is a duplicate, and an alias is detached as a recovered copy. `path_owner` answers a different question, so do not reuse it unchanged.
- Add a separate watcher counter (see item 6). It must also change when a path moves to a different buffer id, because `WatchDirectories.members` stores buffer ids.
- Clear transient state on the installed tab when it is not active, and keep the full sweep after `set_tabs`. `activation_and_background_installation_evict_inactive_views` pins both.
- `refresh_startup_restore_conflicts` rebuilds the whole index if any buffer changed. The one-tab version should re-index only that tab.

## 12. Release stored paths only on a path change: keep, as its own map. Confirmed (my own)

- The gate is sound. `DocumentRow` resolves `path_key` again on every save (`document_rows.rs:84-88`), so a retargeted symlink still changes the row and triggers the release.
- **Do not stop at an indexed hit.** A release must free every holder. Gemini's "scan only if the indexed lookup finds nothing" can leave a second one behind.
- Only `SameLocation` counts here, so two maps are enough: requested spelling and resolved canonical path. A miss is conclusive, and no file identity is needed.
- Update the map when a row is written *and* when one is released.
- Quarantined documents stay excluded, as now.
- Verify with the new file-backed profile scenarios, and tests for Save As over a closed file, a rename, and two files swapping names in one save.

## 13. First save: keep with changes, after 12. Confirmed

- Count a document as new only if it is in neither `inventory.buffers` nor `inventory.snapshots`. With `snapshots` alone, a damaged document that still has `document_text` rows would hit an insert conflict and every save would fail.
- `insert_rows` holds 32 rows at once. Tails can be 256 KiB each, so also limit a batch by bytes.
- `protect_damaged` can run between the two id queries (`read.rs:346-364`). It writes only the quarantine table, so one id set is safe to reuse.
- Expect a partial gain. Content preparation is about 390 ms of a 1.2 s save (`docs/lens-worklist.md:469`).

## 14. Bulk paste counts: keep the counts, drop two parts. Mostly confirmed

- Confirmed: four counts and two normalisation passes.
- **Drop "allocate full chunks directly".** Filling an empty `String` with 256 KiB makes one exact allocation. The only waste is 512 small `Arc` boxes.
- **Drop the ASCII shortcut for whole pastes.** The standard character count is already vectorised, and checking for ASCII first adds a pass for text that is not ASCII. Keep it in `Metadata::measure`, which computes `is_ascii` anyway.
- `insert_with_source` already returns the inserted character count (`edit.rs:92-107`). Use that.
- The two normalisation passes read different settings: `format.preferred_line_ending_style()` and `content.preferred_line_ending` (`preparation.rs:122-125`, `reference_edits.rs:117`). Before skipping the second, set one from the other or assert that they agree. Other callers of `replace_char_ranges_with_source` still need the second pass.
- Verify with `paste_stress_latency`, `paste_allocation` and the production paste probe, and with CRLF text pasted into an LF document.

## 15. Undo hashing: keep the length check only. Mechanism confirmed, design unsafe

The node shortcut can report "clean" for text that is not on disk, so the app would close it without asking:
- Clearing the history resets node ids to 1 (`document.rs:271-274`; the user can do this through `clear_text_history`). A later node can then have the saved id and the saved length.
- `save/result.rs:35-41` stores the saved digest even when the user typed during the save. Recording the live buffer's node and length there records the wrong text.
- `replace_from_loaded_buffer_source` copies the loaded buffer's fields and then puts the old document back (`state.rs:412-418`), so the node belongs to another document.

**Instead:**
- Store the byte length *of the text that was hashed* beside the digest. In `save/result.rs` that comes from the saved snapshot, not from the live buffer.
- Different length: dirty, no hash. Same length: hash inline up to 256 KiB, otherwise mark dirty and compare in the background. Apply the answer only to the same revision, with the superseded flag the encoding check uses.
- `BufferState` is held to 848 bytes by `tabs_views_and_buffers_are_no_larger_than_measured`. Box the digest and length together: that shrinks the struct instead of growing it.
- The double hash is real for history navigation: `state.rs:536` and `mutation.rs:123`.

**Verify** with a `BufferState`-level bench on a 64 MiB file-backed buffer, plus tests for each of the three cases above.

## 16. Session capture and the shared tree: keep. Confirmed

- `SessionBuffer::capture` shares the live tree (`model.rs:193`), then `document_snapshot()` copies it because of the anchors (`capture.rs:379`).
- Take the snapshot once per buffer and pass it in. When capture skips the snapshot (`capture.rs:371-376`), history must keep sharing as today.
- `CapturedClosedTab::capture` takes a further snapshot for every buffer (`capture.rs:264-273`). Reuse the first.
- An unanchored document still shares its tree after a capture, so its next edit still copies. Say so.
- Existing benches work below `BufferState` and cannot show this. Add "capture, then type one character" on the 20,000-piece fixture.

## 17. Unicode case-insensitive search: keep with changes. Confirmed

- **The existing ASCII matcher cannot be called as it is.** Its whole-word check looks at single bytes (`ascii.rs:62`), so "é" beside a match would count as a word boundary. Use `WholeWordMatcher::allows_byte_range`, and convert byte offsets with `ByteToCharCursor`.
- Both present matchers report overlapping matches ("aaa" contains "aa" twice). Do not use `memmem`, which skips them.
- Choose the fast path on the query as typed. A query of U+212A lowercases to an ASCII "k" and must match "k" in ASCII text.
- On the general path keep today's window of exactly as many characters as the query, so "i" plus a combining dot does not start matching "İ".
- Differential cases: U+212A as text and as query, İ, ß, Σ and ς, overlapping matches, whole word beside accented letters, result limits, and cancellation.
- `search_speed` needs a mostly-ASCII fixture with a few non-ASCII characters. That is the usual slow case and it is not covered.

## 18. Shared search targets: keep, after 19. Confirmed (my own)

- Use `try_lock` for the wide cohort. With a plain lock, a second huge file blocks its worker. If the lock is taken, search that target on one thread.
- `process_search_targets_serial` is at 68.82 of 70, and `parallel` will grow. Put the claim loop in its own function.
- First-result time needs a fixture where the first 1,250 of 10,000 targets have no match. Uniform fixtures will show no change.

## 19. Failed searches: keep, move before 18. Confirmed

- The serial path returns `None` for a current request, so no final result is sent. The parallel path returns `Some(())` when `stale` was set by a read error (`processing.rs:220-225`), and `finish` then reports Ready or NoMatches.
- Include window planning. `next_line_boundary_after` (`snapshot.rs:212-224`) uses infallible reads, so an unreadable chunk panics there. The search thread has no recovery (`worker.rs:62-85`), so search would stop working until restart. Use fallible reads in planning.
- `overflow_preview` must also keep the read error, not turn it into silence.
- This is a correctness bug that enables Replace All on partial results. It should not wait behind paste tuning.

## 20. Bulk close: keep with changes. Confirmed (my own)

Batching the commit exposes loops that are quadratic in the number of closed tabs:
- `add_close` rebuilds a set of all removed documents on every call (`capture.rs:153`).
- `register_live` checks each live document against a `Vec` of removed ones, and `activity.retain` does the same (`persist.rs:90,106`).
- `position_in` scans all tabs for each target.

Further points:
- Build one map from layout id to index per batch, and make the removed ids a set.
- `close_view` uses one index into both the live tabs and the request. Batch only consecutive tab closes and stop at the first view close.
- The path without a working store calls `close_tab_internal` once per tab. Route it through the same bulk removal.
- Record recent files once, keeping the current order.
- Verify by closing 9,999 of 10,000 untitled and of 10,000 file-backed tabs, reporting UI time, database time and commit count. Also test an edit made during the commit, a failed commit, and a mixed tab and view queue.

## 21. Bulk edit dispatch: keep, low priority. Confirmed

- The cost is one walk over the tabs per frame while a paste is pending.
- A cheaper design with less risk: keep the ids found by the last walk, check the active tab each frame, and walk everything only when a producer sets a flag.
- `navigate_text_history` with `follow_focus` false would never dispatch a large step on an inactive tab, because nothing sets the pending flag. No product caller passes false today, so this is a trap, not a live bug. Set the flag in `queue_history_navigation`.

## 22. Shortcut table: keep. Confirmed

`ALL` and the enum both have 44 entries, in the same order. The draft's "45-arm" is the cyclomatic figure.

## 23. `line_lookup_in_leaves`: keep, and do the memchr commit too. Confirmed

- Keep the whole-node skip for the first node when its leaf index is 0. My round-1 wording would have lost it.
- `scan_piece_for_line_lookup` walks one character at a time. For long lines, line samples do not help until 64 newlines have passed, so one lookup can walk up to 256 KiB.
- `dense_line_lookup_latency` cannot show that. Add a fixture with 8 KiB lines, ASCII and mixed.

## 24. `next_with`: keep. Confirmed

Put it after 19, which touches the callers. It also removes one `expect` for item 26.

## 25. Clone groups: keep, minus `same_file`. Confirmed in `lens.db`

- There are six project groups. Each pairs functions that only look alike: for example `severity_icon` with `scrollbar_policy_from_egui`, and `leaf_view_id` with `split_axis`. Check that a merged function does not form a new pair.
- `same_file` moves to 10a. "Editted" (`menu_ui.rs:260`) is a visible fix, so it needs a changelog line.

## 26. Reliability rules: split in three. Counts confirmed

- `lens.db` shows `unwrap` 14 and `expect` 19. Of the 14, only 8 are product code: `readers.rs:42,343`, `database/mod.rs:281,285,313,354`, `zoom_scrubber.rs:98,99`. The other 6 are test helpers the lens misreads, already recorded as L06 in `docs/lens-worklist.md:333`. Moving them is a workaround, so say that in the commit.
- Commits: (a) the tab-combine panic, with new item A; (b) the eight unwraps; (c) at least nine expects.
- Leave `text_cache.rs:70` and `storage.rs:494-495` for last or not at all. They guard hot read paths, and the limit is 10, not 0.

## 27. Prune the restored map: keep. Confirmed

- `restored()` locks `restored` and then `handles` (`mod.rs:561-594`). Prune after `live_row_ids` has dropped its `handles` lock, or the two can deadlock.
- `retain` alone keeps the map's capacity. Shrink it when it is mostly empty.

---

## The five deferred items

- **Bounded search windows:** agree. Item 17 already removes the worst part, a map of 8 bytes per character. A 1 GiB single line can still become one owned string, so keep it on record.
- **Reuse captures of unchanged tabs** (mine): agree. Re-measure `capture_ms` after 16 and 20 first.
- **Cut UTF-8 originals from their slice:** agree.
- **Windows directory watches:** agree for this machine. Record it as an open defect, because failed waits are silently ignored.
- **Chunked Markdown fence entries:** agree.

## Order and cut line

1. Step 0, new item A.
2. 4, 10a, 10b, 11, 12. These carry the broken promises and depend on each other in this order.
3. 19, 20, 15, 16. Correctness and input-path cost.
4. 1, 2, 3, 5, 7, 6. Small, independent, and 6 now follows 11.
5. 17, 18, 14, 13.
6. 22, 24, 23, 25, 26b, 26c, 27.
7. **Cut line.** Below it: 8, 21.
8. Dropped: 9.

If time runs short, cut from group 5 before group 6. The owner's lens limits are a requirement, while 13, 14 and 18 improve cases that will still miss their budgets.

## Does the verification show regressions?

- "Compare with the baseline" is enough for 2, 5, 7 and 22 to 25.
- Items 1, 6, 11 and 16 need alternating timed runs, since their cost is copying and cache misses.
- Items 10, 11, 12 and 20 need counting tests. A timing at 1,000 tabs can look fine and still be quadratic.
- Only `tabs_views_and_buffers_are_no_larger_than_measured` (`tab_manager/tests.rs`) guards struct size. The `domain/tab/size_tests.rs` file named in round 1 does not exist.

## Missing from all four reviews

- **New item A** above.
- **Every save resolves every open file's path.** `DocumentRow` calls `CanonicalPathKey::from_path` per file-backed document (`document_rows.rs:84-88`), about 30 ms or more of database-thread time per save at 10,000 files. It is linear, and item 12 depends on the fresh value, so do not remove it now. Measure it with the file-backed fixture.
- **The watcher resolves every parent directory on the UI thread** every 5 s and on each generation change (`file_watch.rs:116-120`). Fine for files in one folder. Add a fixture with one directory per file before calling Many Files done.

## Not checked

- Anything at run time, including whether item A reproduces.
- Windows behaviour beyond reading `windows_file_identity`.

