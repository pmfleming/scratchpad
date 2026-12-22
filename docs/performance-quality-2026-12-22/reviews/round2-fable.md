# Round 2 review of the draft plan (Fable)

Read-only. I built, ran and measured nothing. "Confirmed" means I opened the code at f37d4fb1 and followed the mechanism. Lens figures come from `target/analysis/lens.db` (22 December, 00:10); the lines I spot-checked against it still match the source.

## The changes that matter most

1. **Item 10: a batch index is right, but "one call" is too narrow a batch, and the item is three commits.** Below 2,048 files the worker delivers one file per message, so an index rebuilt per call still does about N²/2 stats. The index has to live as long as the pending open or restore action and be tied to `path_index_generation`. A persistent identity map is wrong because a miss cannot be confirmed. Full answer under item 10.
2. **Several verifications cannot see their own item.** Every search bench and probe sets `match_case: true`, while the app default is false, so item 17 is unmeasured and the figure quoted for it does not belong to it. Nothing times undo at `BufferState` level (item 15), an upward jump (item 1), a frame with the results list open (item 2), or a paste into a CRLF document (item 14). The streamed and the cold-shell open paths are different code, and tests only reach one of them at scale. Step 0 has to add these before the fixes, or there is no "before".
3. **Six designs have a flaw that would ship a bug or a slowdown.** Item 9 (pointer identity can go stale: drop it), item 11 (one generation with three readers, a changed recovery rule, and a final pass that is skipped today), item 20 (the proposed loop is quadratic), item 17 (the suggested cursor panics on overlapping matches), item 27 (lock order), item 26 (the "panic" also destroys the tab's text).
4. **Order.** Do the mechanical quality items (22, 25, 26) straight after step 0, so the lens is a usable pass/fail signal for the twenty commits that follow. Put 19 before 18, 6 before 11, and the store half of 10 with 12. Add a lens run to the per-commit checklist; it is not there now.

## Step 0. Baseline and fixtures

**Keep with changes.** Add to the one commit (measurement only, no behaviour change):

- A `search_speed` group with `match_case: false` over ASCII and non-ASCII text. Today `benches/search_speed.rs:17`, `src/profile/residency.rs:181`, `src/bin/profile_search_capacity.rs:12` and `src/profile/support.rs:330` all set it true.
- An upward-jump group in `editor_frames` (`src/profile/editor_frames/adjacent_tables.rs:89`: "every timed jump goes down").
- A `BufferState`-level undo bench on a file-backed 64 MiB buffer.
- Many-file runs on both paths: 1,000 files (streamed, under `LAZY_OPEN_BATCH_THRESHOLD`, `open.rs:19`) and 2,048 or more (cold shells). `resource_probe --scenario many_file_lazy_open_tracking` times out at 10,000 today, so record the compare count there, not a time.
- A paste into a document whose preferred line ending is CRLF.
- The lens baseline: the list of breaches, so later runs are compared against a list and not against "red".
- The missing-direction alias test described under item 10.

The compare counter also settles attribution. `docs/outstanding-quality-performance-work.html:345-349` says the Many Files regression lies in `b964a13..dbccf00` and asks for a bisect; the alias commit is in that range as `e482f7b9` (`a3519a46` on master). About a million compares at 1,000 files confirms it without a bisect.

## Phase 1

**1. Upward caret jump. Keep with changes. Confirmed** (`layout.rs:312-319`; only on reveal frames, `layout.rs:438-441`). This is M6 in the outstanding-work document, same direction.
- Simpler rule with no threshold: in the `cursor_line < start_line` arm add `end_line = end_line.min(cursor_line + 2 * visible_lines + below)`. For a caret up to one view height above the top line this changes nothing, so PageUp and arrows are byte-identical; a far jump is bounded to `overscan + 2 * visible + below` lines.
- Extraction is forced twice over: hotspot 69.72 of 70 and Halstead 94,548 of 100,000. `build_editor_galley` is at 95,103, so do not add to it.
- Check the first frame after the jump on the hidden screen.

**2. Revision key without a tree copy. Keep as written.** Mine; re-read. `TextDocument::revision_key()` already exists and returns a different type (`DocumentRevision`, `document.rs:239`), so keep the new name `snapshot_revision`. No bench has the results list open: use the equality unit test plus alternating timing on a frame with results visible, since the saving is copies and allocations.

**3. Encoding check on UTF-8. Keep with changes. Confirmed** (`analysis.rs:315-326`, `analysis_lane.rs:298-316`, `queue.rs:53-79`; an `Err` leaves the flag set at `background_io.rs:606-625`, so it is queued again next frame).
- The helper must also set `has_non_compliant_characters = false`. The draft wording drops this; it matters when the encoding is changed to UTF-8 (`state.rs:441-445`).
- Do not add a "failed revision" field (`BufferState` is at its 848-byte bound). On `Err` for the current revision, clear `encoding_compliance_stale` and keep the old answer; the next edit sets it again (`metadata.rs:25`).
- Two knock-ons from Opus's report are missing from the draft: `src/profile/markdown_fences.rs:374-379` uses this check as its full-read timer, and `typing_keeps_one_encoding_check_per_buffer_and_checks_the_latest_revision` (`background_io/tests.rs:577`) needs a Windows-1252 buffer.

**4. Indexed buffer lookup. Keep as written. Confirmed** in round 1. A miss (a closed buffer's id) still scans, as today.

**5. One snapshot per buffer in search targets. Keep as written. Confirmed.** The dedupe key is file identity and the first view wins (`helpers.rs:77-85`); skipping by buffer id gives the same winner. Verify with a test that counts snapshot builds; I found no probe that submits a search over many views.

**6. Duplicate names cached. Keep with changes. Confirmed.**
- Do not key on `path_index_generation`: item 11 changes when it moves. Use a dedicated names generation, raised by `set_name` (writers at `state.rs:433`, `rename.rs:198`, `support.rs:222`), by `sync_active_buffer_to` when it swaps (`tab.rs:406-418`), by the three index maintenance points (`tab_manager.rs:303-337`), and by item 11's in-place swap when the primary name differs.
- A whole `BufferState` can be replaced without any setter (`tab/layout.rs:37`), so the debug assertion is the real guard. Do not make `name` private in this commit: 41 non-test read sites.
- Name the checks: `resource_probe --scenario tab_strip_frame_rendering` and `editor_frame_typing/tabs_10000`, by alternating wall-clock timing. The saving is cache misses and one allocation, which instruction counts understate.

**7. Status bar scan. Keep as written.** Mine.

**8. Cursor maps moved. Keep only with a fixture, otherwise drop. Confirmed** (`display_text.rs:282-287`, `layout.rs:107`). It applies only with control characters shown or a replace preview visible (`display_text.rs:108-111`, `158-160`), and the same frame already builds both maps from scratch. No `editor_frames` fixture turns either on, so the draft's verification shows nothing. The edit itself lowers `build_editor_galley`'s Halstead figure.

**9. Display snapshot reuse. Drop. Mechanism confirmed, design unsound, gain negligible.**
- A galley with deferred table parts is not kept in the cache (`layout/build.rs:178-181`). It is freed at the end of the frame, and the next frame's different galley can land at the same address with the same revision and bases. A pointer comparison then keeps stale row tops.
- The snapshot may not hold the `Arc` (`scrolling/display.rs:5-10`). A sound version needs a `Weak<Galley>` in `Drawn` (`layout_cache.rs:108-117`).
- The saving is three small vectors and one pass over the visible rows, roughly a microsecond (my estimate) in a typing frame that Opus's report quotes at about 290 microseconds.

## Phase 2

**10. File alias checks. Keep with changes; split in three. Confirmed.**

*Answer to the open question: an index that lives for one batch, where a batch is one pending open or restore action.*

- **The contract.** `platform/file_identity.rs:1`: "compared while both handles are alive, never cached". `path_identity.rs:41-42`: the request is kept "so decisions can recheck symlinks and replacements rather than trust this cached observation". `path_identity.rs:163-164`: changes after the check remain possible.
- **Why not persistent.** A hit can be confirmed live, and both designs do that. A miss cannot. A persistent identity map answers "no alias" from stats taken when each tab was indexed. Replacing a file by rename, which is how most tools save, gives an open path a new inode with no event the tab manager sees; a later open of a hard link to the new inode misses and creates a second writable owner. Gemini's `symlink_or_unresolved_owners` covers only spellings that were symlinks at index time, not a replaced regular file, nor a parent directory later replaced by a symlink (Gemini lists that risk itself). Today's code catches both.
- **Pin it first.** Existing tests cover only the stale-hit direction (`tab_manager/tests.rs:14-26`). Add the other in step 0: open `a`; rename over `a` a file that has a second link `b`; `find_tab_by_path(b)` must return `a`'s tab.
- **Why not per call.** `stream_load_paths` sends one result per message (`path_lane.rs:216-250`). `process_open_tab_result` (`open.rs:540`) then misses twice per file, at `:551` and `:576`, and a third time in debug builds at `:593`. An index rebuilt per call is M stats per file: 500,000 stats for the 1,000-file probe.

Design:
- `AliasIndex` in a new file under `path_identity/`, owned by `PendingOpenTabsAction` or `PendingStartupRestoreAction`, or a local in the single-call loops (`support.rs:87-99`, `open.rs:304-331`, `dedupe_duplicate_path_owners`).
- Built on the first miss with one `std::fs::metadata` per open file-backed buffer (follows symlinks, opens nothing). Leave out unresolvable paths and inode 0; `compare` answers Uncertain for those today.
- Lookup: exact spelling through `path_tab_index`, else stat the candidate, look up its identity, confirm every hit with `matches`. A miss means no alias.
- It records the `path_index_generation` it reflects. If the tab manager's differs, rebuild. The action's own installs add their key and adopt the new generation. It is dropped with the action.
- A single open still costs M stats; that replaces 2 × M compares.

Commits:
- **10a, no design risk.** (i) In `compare`, equal requested spellings return at once: `SameLocation` if absolute, `Uncertain` if not. That is exactly today's result (`path_identity.rs:92-99`, `136-146`) and removes two `realpath` calls from every exact hit in `path_owner`. (ii) `release_pending_open_path` (`support.rs:111-116`) becomes `remove(&key)`; equality and hash are already by requested spelling (`path_identity.rs:56-66`), and `lifecycle.rs:380` does this. (iii) The compare counter.
- **10b.** The index, the identity function, and the tab-side users.
- **10c.** The store side, `retained_tab_by_path` and the per-path `cold_tab_for_path` at `path_lane.rs:140`. Do it with item 12.

Other notes:
- `rust.design.required-review` is already 3 against 0 in `lens.db`. That gate is red before this plan and only a person can clear it; the plan should say so.
- The Windows function cannot be run here. Require the cross-target compile, and keep `same_file` as the only confirmer.
- Under `cfg(test)` the lazy threshold is 4, so an app-level test cannot scale the streamed path. Drive `process_open_tab_result` directly with K results, or make the threshold injectable.

**11. Install one tab without reworking the set. Keep with changes. Confirmed.**
- **There is no "watcher generation".** `path_index_generation` has three readers: `evict_inactive_tab_state` (`tab_manager.rs:95-109`), the watcher (`file_watch.rs:24-36`) and search highlight clearing (`search_state/visual.rs:309-319`). Keep raising it on every install. Add a `watched_paths_generation` for the watcher, raised only when the set of (buffer id, path) pairs changes. For eviction: if `inactive_cleanup_key` was current before the install, clear the installed tab directly when it is inactive and advance the key; otherwise leave it stale so the full walk runs.
- **A behaviour change the draft glosses over.** `refresh_startup_restore_conflicts` checks every buffer, so today any hydration turns any dirty buffer whose file has gone missing into an untitled one (`restore_conflict.rs:36-41`). Limiting it to the affected tab ends that. Probably the intended rule, but state it and pin it with a test.
- **An existing bug the design leans on.** `streamed_tab_indices.push` is unconditional (`background_io.rs:497`) while `append_restored_tab` can reject the tab (`:506`). Then `reorder_tabs_by_original_indices` returns at its length check (`tab_manager.rs:202-204`) and skips the reorder, the final dedupe and the index rebuild. Record the position only for admitted tabs, and run the final dedupe unconditionally.
- The in-place swap must re-insert the tab's path entries, because the `ViewId` stored in `path_tab_index` can differ.
- An index-equality assertion on every install makes debug builds quadratic again. Check it in tests, or only below a few hundred tabs.
- `process_open_tab_result` is at 67.8 with cognitive 10.

**12. Release a stored path only on a path change. Keep with changes. Confirmed** (`persist.rs:780-784`, `documents.rs:11-37`). The trigger is slightly narrower than "ordinary typing": the first edit, any edit that changes a line count, and every file save (the disk fields change).
- "Try the indexed `path_key` lookup first" does not work for release. The stored key is the canonical path at the last save (`document_rows.rs:84-88`); release must find every holder whose path resolves to the same place now, and release all of them. Use only the once-per-transaction map there.
- The indexed lookup is valid for `retained_tab_by_path`, where matching keys already sort first (`documents.rs:83-84`). Its fallback scan is the normal case for a new file, so it needs the batch map too (10c).
- State the behaviour change: today any metadata change re-runs the release and so repairs a holder that became an alias on disk later. Cover a retargeted symlink, where `path_key` changes and the release must still run.

**13. First save without empty queries. Keep with changes. Confirmed** (`content.rs:113-119`, `persist.rs:545-548`, `read.rs:199` against `:346`).
- "Proven new" must mean `!inventory.buffers.contains(id)`. The three content tables reference `documents(id)` with cascade and foreign keys are on (`database/mod.rs:101-104`, `:202`), so no child row can exist. Gemini's condition, `!stored_snapshot(id)`, is weaker: a document row can exist without a first piece (`documents.rs:31-36`).
- Reusing the id set in `validate_contents` is valid only if `protect_damaged` never writes a first piece between the two reads; confirm in `quarantine.rs:67`.
- `prepare_contents` is at 64.85. Verify with a statement count on a 10,000-document first save, plus the fault tests.

## Phase 3

**14. Bulk paste. Keep with changes. Partly confirmed, partly overstated.**
- Confirmed: counts at `preparation.rs:96` and `reference_edits.rs:118`, and at `storage.rs:590` where the value is not used on this path (`edit.rs:58-60` reads only `start_byte`). `preparation.rs:163` runs only when `next` is `None`.
- Simpler source for the count: `insert_with_source` already returns it, summed from pieces built in parallel (`edit.rs:92`), and `reference_edits.rs:125-126` throws it away.
- The second normalisation is worse than reported for CRLF. For LF text it is two `memchr` scans, but for a CRLF document the function rewrites into a new string even when the text is already CRLF (`inspection.rs:23-36`): two extra 128 MiB copies. Pass the normalised text through instead of calling it again.
- Drop "allocate full chunks directly". `String::new()` does not allocate and the next `push_str` reserves once (`storage.rs:602-609`); this removes about 512 loop trips, and `append` is also the per-keystroke path.
- Take the ASCII shortcut only where `is_ascii` is already computed (`chunk_store/mod.rs:45-54`, `readers.rs:374-377`). Elsewhere it adds a pass in the worst case.
- Checks: `resource_probe --scenario production_paste` (the failing 248 ms figure), `capacity_probe --scenario paste_size_ceiling`, `promise_latency` `paste_stress_latency`, by wall clock.

**15. Undo without a full hash. Keep with changes.** Mine; three things I missed.
- There are five writers of the saved digest, not two: `state.rs:651`, `save/result.rs:41`, `file_service.rs:276`, `file_service/observation.rs:44`, `session_store/restore.rs:158`. Route them through one helper. After a session restore the saved node is unknown, so that case takes the hash path.
- At `save/result.rs:36-41` the digest is the saved snapshot's even when the buffer was edited during the save. Capture node and length when the save starts.
- "Dirty now, cleared by the background compare" can turn an automatic reload into a conflict prompt during that window. It is the safe direction, but say so.
- To avoid growing `BufferState`, fold digest, node and length into one boxed value in place of `disk_content_digest` (`state.rs:89`); that shrinks it by 16 bytes. The bound is in `tab_manager/tests.rs:221`.

**16. Session capture keeps the live tree unshared. Keep with changes.** Mine; re-read.
- Apply it only to buffers that already take a document snapshot (`capture.rs:371-381`). A clean file-backed buffer with no history takes none today; forcing one adds a tree copy at capture time.
- `SessionBuffer::capture` runs before the snapshot (`capture.rs:370`) and is called elsewhere; overwrite `history_capture` in `capture()`. `capture` is at 60.3 and `copy_to_store` at cognitive 11.
- Do it after item 2.

**17. Unicode case-insensitive search. Keep with changes. Mechanism confirmed, quoted gain refuted.**
- The matcher is as described (`matchers.rs:232-274`). But the "254 ms against 137 ms" figure comes from the residency probe, which runs with `match_case: true` (`residency.rs:181`) and never enters it.
- The ASCII fast path reports overlapping matches (`ascii.rs:53-63`, as the Unicode one does). `ByteToCharCursor::byte_range` advances to each match's end (`matchers.rs:128`), so feeding it overlapping matches trips the assertion in debug and panics on the slice in release. Translate the start only and use `start + query.len()` for the end. Test "aa" in "aaa é".
- Use `WholeWordMatcher::allows_byte_range`, not the ASCII helper.
- Do not send every query containing k to the slow path. Scan the window once for the Kelvin sign and fall back only if it is there.
- Equivalence holds otherwise: the Kelvin sign is the only non-ASCII character that lowercases to one ASCII character.

**18. Search target sharing. Keep; move after 19. Confirmed** (`processing.rs:166-226`, intra-document parallelism 1 at `:228-272`).
- A side benefit: the `pending` map (`:284`) stops buffering most outcomes.
- `search_target_chunk` is at cognitive 10 of 11.
- Fifteen threads on eight cores has to be measured on a uniform set too: `capacity_probe --scenario search_target_count_ceiling` and `profile_search_all_tabs`, next to the new skewed fixture.

**19. A failed search ends with an error. Keep; move before 18. Confirmed.** Errors become `None` at `fragments.rs:43`, `137`, `413`. Serial: `processed?` at `processing.rs:81` returns nothing for the current generation. Parallel: the worker sets `stale` (`:253`), the check at `:220` passes because the generation is unchanged, and a prefix is finished as complete. `process_search_targets_serial` is at 68.8, so the outcome type needs an extracted helper.

**20. Bulk close. Keep with changes. Confirmed** (`session_manager.rs:358-386`; one settings write per close at `lifecycle.rs:328-359`).
- "Call `request.close_tab` in descending order" is quadratic: it does `self.tabs.remove(index)` and `add_close` rebuilds a set of all removed documents each time (`capture.rs:140-153`). Add a one-pass `close_tabs` on the request as well as on `TabManager`.
- `position_in` is a linear scan per target (`session_manager.rs:336-338`); build a layout-id map once.
- A view close ends the batch, so order is kept.
- Test closing 5,000 of 10,000, not 50 of 100.

**21. Bulk edit dispatch by id. Move to deferred. Confirmed, but small.** The walk touches about one cache line per tab, and only while a preparation is pending. The stranded-edit path Astra describes needs `follow_focus = false`, and both production callers pass true (`app_state/background_io.rs:76`, `ui/dialogs/text_history.rs:67`). Producers in the UI layer (`keyboard.rs:315`, `350`, `560`; `table_input/edit.rs:199`) cannot reach an app-owned list, so the worklist adds a way to strand an edit for a saving that is hard to show.

## Phase 4

**22. Shortcut table. Keep with changes. Confirmed.** The draft understates one loss. Today a variant without an arm fails to compile. With a table, a variant appended after `MoveTileDown` and left out of `ALL` compiles and panics on first use; the const assertion cannot enumerate variants. Either accept that, with a test over `ALL`, or generate the enum, `ALL` and the table from one `macro_rules!` list. The second needs a lens run to see how it scores.

**23. `line_lookup_in_leaves`. Keep as written. Confirmed.** Keep the logic identical. Opus's variant (scan the first node separately) loses the whole-node skip when the address is the node's first leaf.

**24. `next_with`. Keep as written. Confirmed.** Halstead 86,680. Do it before 26: it removes the `expect` at `slice.rs:167`.

**25. Clone groups. Keep as written. Confirmed:** six `ast` groups in `lens.db`, paired as the draft implies. `same_file` is in a design-review source, so land it next to 10b. Two more `ast` groups sit in inline tests (`analysis/tests.rs:104-118`, `matchers/word_boundary.rs:106-132`); they are not counted as blocking, but are trivial if the owner wants zero.

**26. Reliability rules. Keep with changes; split. Confirmed:** `lens.db` has `unwrap` 14 against 0 and `expect` 19 against 10, and the lines match the source today.
- **Give `tab_transfer` its own commit.** It is more than a panic. `combine_with_tab` destructures the source tab before `split_view_with_node` can fail (`tab/layout.rs:182-196`), so on failure the tab's buffers are already dropped and the `expect` at `tab_transfer.rs:33` fires on top. Check that the target view is in the pane tree before consuming the source, or return the source in `Err`.
- Two of the 19 `expect`s are in `src/profile.rs:140,145`. The exclusion is `src/profile/**`, which does not match that file. Owner's call: fix the glob or fix the two lines.
- Leave the two Windows watcher `expect`s (`lib.rs:76,91`): they cannot be tested here and `windows_watch_loop` is at 68.5 with cognitive 11. Nine others are enough: `tab_transfer.rs:33,197`, `slice.rs:167`, `history.rs:201`, `export.rs:42`, `database/history.rs:64`, `shared.rs:182`, `tab_cell.rs:208`, and one more.
- Six of the 14 `unwrap`s are test helpers inside non-test impls (`readers.rs:161-180`, `storage.rs:288`).

**27. Prune the restored map. Keep with changes. Confirmed** (`chunk_store/mod.rs:561-594`; nothing else touches the field). Each dead entry also pins the chunk's allocation through its `Weak`. `restored()` takes the `restored` lock and then `handles` (`:562-590`), so pruning inside the `handles` section of `live_row_ids` inverts the order. Prune after `drop(handles)` at `:635`.

## The five deferred items

All five stay deferred.
- **Bounded search windows:** agreed, but record it as a known gap; one 1 GiB line still becomes one owned string.
- **Reuse captures:** agreed.
- **UTF-8 originals from the source slice:** agreed.
- **Windows watch fairness:** agreed.
- **Chunked fence entries:** agreed.

Add items 9 and 21 to this list, and item 8 unless it gets a fixture. I would bring nothing back.

## Missing from the plan

- **The default search path is unmeasured.** With match-case off and ASCII text, the matcher anchors on the query's first byte (`ascii.rs:53`), so a query starting with a common letter yields a candidate every few bytes. Once step 0 has the bench, this may be the larger search finding.
- **Every session save canonicalises every file-backed document.** `DocumentRow::capture` calls `CanonicalPathKey::from_path` per buffer (`document_rows.rs:84-88`, from `persist.rs:188`) on the database thread, for unchanged tabs too. The file-backed fixture will show it; the fix belongs with item 12.
- **The per-commit checklist has no lens run.** Functions the plan edits with little room: `viewport_text_slice` 69.7 and 94,548; `build_editor_galley` 95,103; `render_editor_frame` 97,170; `process_search_targets_serial` 68.8; `process_open_tab_result` 67.8; `push_tab` 66.5; `prepare_contents` 64.8; `replace/transaction.rs` `start_kind` 95,670; `replace/limited.rs` `start` 93,152.
- **Two gates the engineer cannot close:** the three unmet design reviews, and `rust.project.license`, which `lens.db` reports as incomplete.
