# Performance and quality plan, 22 December 2026

Base commit: f37d4fb1 on master.

Four reviewers (Astra 6.3, Gemini Neon, Fable 5.2, Opus 5.6) each listed ten areas to improve. The lists were merged into a draft, each reviewer then checked the draft against the code, and this plan is the result. The eight reports are in `reviews/` beside this file. Each item below gives its number in the draft as "(draft N)", which is the number the round-2 reviews use, so the evidence and line numbers can be found there. Nothing in the reviews was built, run or measured: every cost figure is an estimate until step 0 produces a baseline.

Each numbered item is one commit unless it says otherwise. They are implemented in the order given.

## Rules for every item

1. **Nothing gets slower and quality does not drop.** An item that cannot be shown neutral or better on the paths it touches is dropped and recorded here as dropped, with the reason. It is not merged in a weaker form.
2. **Lens limits hold for the whole project,** new helpers included: function hotspot <= 70, cyclomatic <= 20, cognitive <= 11, Halstead effort <= 100000, no syntax-tree clone groups in project code, `unwrap` 0, `expect` <= 10, `panic` <= 3. Run the static lens measurement before each commit and check every function the commit touched. Functions with little room today: `viewport_text_slice` (69.7, effort 94,548), `build_editor_galley` (effort 95,103), `render_editor_frame` (97,170), `process_search_targets_serial` (68.8), `process_open_tab_result` (67.8, cognitive 10), `push_tab` (66.5), `prepare_contents` (64.8), `search_target_chunk` (cognitive 10), `replace/transaction.rs` `start_kind` (95,670), `replace/limited.rs` `start` (93,152), `windows_watch_loop` (68.5, cognitive 11).
3. **Speed checks, fast first.** Run each affected case once and compare it with the step 0 baseline and with the parent commit. Repeat a case, or run the full check, only when a result is unexpected. A single fast-screen reading of an I/O case is noise until alternating launches agree.
4. **Instruction counts are not enough** where the cost is copying, page faults, cache misses or struct size. Items that say "alternating timing" need before and after builds launched in turn. `tabs_views_and_buffers_are_no_larger_than_measured` (`src/app/domain/tab_manager/tests.rs:213-227`) is the only guard on struct size, and `BufferState` (848 bytes) and `WorkspaceTab` (936) are at their bounds: no item may grow them.
5. **Counting tests for anything that was quadratic.** A timing at 1,000 tabs can look fine and still be quadratic. Items 11 to 15 and 25 need a test that counts the work (compares, filesystem probes, tab visits, commits).
6. **Each commit:** a focused regression test, `cargo fmt --all -- --check`, `cargo clippy --lib --all-features -- -D warnings`, the affected test modules, then `cargo test --all-features` before committing. A CHANGELOG line where a user can see the change. Commit messages carry no AI or LLM attribution of any kind.
7. **Files under human design review** (`rqlens.toml`): `src/app/mod.rs`, `src/app/path_identity.rs`, `src/app/path_identity/encoding.rs`, `src/app/platform/file_identity.rs`, `crates/windows_file_watch/src/lib.rs`. Touch the path identity files only in items 10 and 11 and say in those commit messages that the review record is stale. Do not touch the Windows watcher at all.
8. **Gates the engineer cannot close:** the three design reviews (already unmet before this plan) and `rust.project.license`. Report their state; do not work around them, and do not change `rqlens.toml` or `splens.toml`.

## Stage 0. Baseline and fixtures

**0. Baseline, counters and the missing fixtures.** Measurement only, no behaviour change.

- Fresh lens run. Save the list of every breach (`function_hotspot`, `halstead`, `clone_instance` with `engine='ast'`, and the `policy_rule` counts for `unwrap`, `expect`, `panic`), so later runs are compared with a list. Record whether `rqlens check --fail-on limits` counts the inline-test functions that the stored data shows over a limit (about 25); if it does, see item 8a.
- Baseline, each case once: `capacity_probe` (`many_file_first_visible_ceiling`, `many_file_background_hydration_ceiling`, `tab_count_ceiling`, `paste_size_ceiling`, `search_target_count_ceiling`), `resource_probe` (`many_file_lazy_open_tracking`, `tab_count_resource_tracking`, `tab_split_targeted`, `tab_strip_frame_rendering`, `session_persist_cost`, `session_steady_persist_cost`, `session_restore_cost`, `startup_visible_restore_cost`, `production_paste`), `editor_frames`, `search_speed`, `promise_latency`, `tests/session_save_profile.rs`.
- Fix the lazy-open probe before trusting it: `run_many_file_lazy_open_profile` (`src/profile.rs:573-582`) waits at most 1 s and returns a count that adds cold tabs to tabs, so it can report partial work as finished. Wait with a real timeout and assert the installed tab count, as the first-visible probe does (`src/profile.rs:148-175`). Record the 10,000-file run as "timed out" if it does, and use 1,000 files (streamed path) and 2,048 files (cold-shell path, `LAZY_OPEN_BATCH_THRESHOLD`, `open.rs:18-21`) for ratios. They are different code.
- Test-only counters, kept out of timed builds: `CanonicalPathKey::compare` calls, and filesystem probes (`canonicalize`, stat, open) in `path_identity` and `platform/file_identity`. Model them on `BUFFER_LOOKUPS` in `app_state/markdown_fences.rs:391`. About a million compares for 1,000 files confirms that commit `a3519a46` is the Many Files regression without a bisect.
- New fixtures and benches, because today's cannot see the findings:
  - File-backed fixtures with real files, one variant with 1 file in 50 hard-linked. File-backed "first save", "unchanged save" and "type in one file" scenarios in `tests/session_save_profile.rs` (every path there is `None` today).
  - An app-level restore probe that drives streamed shells through the real background result handler, at 1,000 and 10,000 tabs, untitled and file-backed. It reports total UI-thread time, longest frame, first visible, and time to the last hydrated tab.
  - `search_speed` group with `match_case: false` over ASCII, mostly-ASCII with a few non-ASCII characters, and non-ASCII text. Every search bench and probe sets `match_case: true` today, while the app default is false.
  - Upward-jump group in `editor_frames` on `prose` and `store_64mib`.
  - `BufferState`-level undo and redo bench on a 64 MiB file-backed buffer (`promise_latency` stops at `TextDocument`).
  - Paste into a document whose preferred line ending is CRLF.
  - "Capture the session, then type one character" on the 20,000-piece fixture.
  - A skewed search fixture (one 256 MiB file and 15 small ones) and one where the first 1,250 of 10,000 targets hold no match.
- A failing-direction alias test that today's code passes and a wrong design would fail: open `a`; rename over `a` a file that has a second hard link `b`; `find_tab_by_path(b)` must return `a`'s tab.

**Outcome (item 0).** Done as three commits: counters and the alias test, probe fix and fixtures, and the record, `baseline.md`. No product code changed. Findings later items should know:
- 1,000 files make 1.5 million compares streamed and 1.0 million as cold shells, so the comparison is confirmed as the Many Files regression.
- Restoring open files (item 12) is worse than opening them: 47 s of UI-thread time for 200 file tabs, and 1,000 do not finish in 120 s. The first save of 10,000 open files (items 13 and 14) takes 661 s on the database thread, 1,000 take 6.6 s.
- `production_paste` publishes in 132 ms, inside its 150 ms gate, not the 248 ms item 29 quotes.
- The gate counts inline-test functions, but blocks only above wider limits, and one function is over them: `profile_retained_history_timeline` in `text_history/tests/performance.rs`. Item 8a is that one function. The gate also fails on mean module locality (86.27 against 97), so clearing items 3 to 8a does not make it pass.
- The counters needed hooks in `path_identity.rs`, which rule 7 reserves for items 10 and 11. They are test-only; the review record was already stale. `file_identity.rs` is untouched: an identity check is counted where it is called, as two opens and two stats.
- The new workflows are in their own binary, `workflow_probe`, so the scenario tables the performance lens reads did not change. `many_file_lazy_open_tracking` gained a step at 2,048 files.
- One full test run in several failed once in `startup_restore_completes_without_a_single_ui_pass` with "chunk read deadline exceeded": the 250 ms limit of a foreground text read, met with 16 test threads on a busy disk. It passed alone and in every later full run.

## Stage 1. Correctness

**1. Combining or splitting tabs keeps unloaded tabs in place** (new; found in round 2 by Opus and Astra independently, read only, not reproduced).
- Mechanism: `src/app/commands/tab_transfer.rs:70,72,80,97,138,167,208` remove and insert tabs directly and then call `rebuild_buffer_tab_index`, which never touches `cold_session_tabs` (a map keyed by tab index, `tab_manager.rs:33`). While a restored session still has unloaded tabs, every cold entry past the change would be off by one; the next save would capture the wrong payload at each index (`capture.rs:236-246`) and the next hydration would replace whichever tab sits there.
- **Write the test first:** six tabs, tabs 2 to 5 cold with distinct text; combine 0 into 1, save, reload, compare every tab's id and text. Repeat for the multi-tab combine and for promoting files to tabs. If the test passes on today's code, record that here and skip the cold-map part.
- Fix: `TabManager::remove_tab_at(index)` and `insert_tab_at(index, tab, cold)` that shift both indexes and the cold map, used at all seven sites. Hydrate source and target before combining; if either fails, refuse the combine and leave both tabs alone.
- Same commit, same file: `combine_with_tab` destructures the source tab before `split_view_with_node` can fail (`tab/layout.rs:174-196`), so on failure the tab's buffers are already dropped and the `expect` at `tab_transfer.rs:33` then panics; the multi-tab version discards a tab silently (`let _ =`, `tab_transfer.rs:146`). Resolve the target leaf before consuming the source, or return the source in `Err`. Test by injecting a missing leaf: both commands keep text, active layout and order.

**Outcome (item 1).** Done; the bug is real and was reproduced before the fix. With tabs 2 to 5 of six unloaded, four of the five combines tried left the session unable to save ("same document appears in more than one tab"), and combining 4 into 2 saved a session without the sixth document. Splitting a tab into its files failed the same way, and a layout without a place for the active view hit the `expect` panic.
- Different from the plan: the helpers take and insert several tabs at once (`TabManager::remove_tabs`, `insert_tabs`), because moving every index once per tab would have made a large combine quadratic. Item 25 can use `remove_tabs` as its one-pass close.
- All tabs that take part are loaded before any is installed (`ScratchpadApp::load_tabs`), so one unreadable tab leaves every tab alone, and loading several costs one path check of the workspace instead of one each. The same guard is on opening files into an unloaded tab and on moving a view out of one.
- `combine_with_tab` hands the source tab back when its layout has no place for it. Both commands check every tab first and refuse the whole combine.
- At 10,000 tabs, two passes each: combining one tab 0.41 and 0.51 ms before, 0.16 and 0.17 ms after; combining 1,000 tabs 163 and 207 ms before, 38 and 38 ms after. Tab open, close, reorder, split, tab list frames and session restore are level in alternating launches. The first version drew the tab list 60 % slower (10 frames in 8 ms against 5) after opening 10,000 tabs one by one, because each insert went through temporary lists; single inserts do not any more.
- Lens: no new breach, `expect` 19 to 17.
- Left for item 12: `dedupe_duplicate_path_owners` still drops tabs without moving the unloaded ones, and combining tabs while shells are still streaming in makes the final reorder skip, as a rejected tab does.

**2. A failed search ends with an error** (draft 19).
- Read errors become `None` at `search_state/fragments.rs:43,137,413`. The serial worker then returns nothing for the current generation (`worker/processing.rs:69-84`), so the search never finishes. The parallel path sets `stale` on a read error, passes the generation check at `:220-225`, and finishes a partial prefix as Ready or NoMatches, which makes Replace All available on incomplete results.
- Window planning is part of this: `next_line_boundary_after` (`domain/buffer/snapshot.rs:212-224`) uses infallible reads, and `ChunkText::load` (`piece_tree/text_cache.rs:68-71`) panics on an unreadable store-backed chunk. The search thread has no recovery (`worker.rs:62-85`), so search stops working until restart. Use the fallible reads (`piece_tree/slice.rs:56`) and keep the scan cache policy, so nothing lands in the foreground cache.
- Design: one outcome type with completed, cancelled, limit reached and read error. The first read error of the current generation produces one terminal error naming the target and cause, clears partial groups, names and highlights, and disables Replace All. Stale generations stay silent. `overflow_preview` (`processing.rs:72-116`) keeps the error too. Put the outcome handling in its own helper: `process_search_targets_serial` has no room.
- Verify: inject an unreadable first, middle, boundary-planning and overflow chunk, with one and several workers, in all three modes. Assert one error, cleared partials, a successful next query, silent cancellation. `search_speed` and the `search_file_size_ceiling` read volume unchanged.

**Outcome (item 2).** Done; all three failures were reproduced before the fix: a search that never ends (first chunk unreadable), a panic that stops the search thread (any later chunk, met while a window is planned), and matches missing from a finished result.
- The outcome type is `Result<T, SearchStop>` with `Cancelled`, `LimitReached` and `Failed(cause)` (`search_state/stop.rs`), so completion is `Ok` and `?` carries the rest. `StopSignal` tells the threads of one search to stop and keeps the first failure, which neither a limit nor a cancellation can hide. `search_target` holds what the serial and the parallel path share; `process_search_targets_serial` went from hotspot 68.8 to 57.2.
- Tests: an unreadable first, middle and last chunk in one, three and twelve files, first, middle and last file, plain and regex; planning failures; the preview over the limit; a replaced search staying silent; and the three scopes through the app with results, name hits, highlights and Replace All.
- Windows are planned with `PieceTreeLite::try_next_line_start`, which reads outside the foreground cache. The windows hold the text of their last nine boundaries, because without the foreground cache, and with no scan cache under memory pressure, each chunk would be read two to three times (179 reads of 73 chunks); with it a scan reads every chunk once, as before. Before, one scan filled 4 MiB of the foreground cache. The existing planning test read nothing from the store, its file being under the 16 MiB that is stored in chunks; it is larger now.
- The first version planned non-ASCII windows 30 % slower than the cached line samples did, so `byte_index_for_char_offset` now counts characters in blocks. `search_file_size_ceiling`, three alternating launches: 1 GiB 852 to 868 ms before and 111 to 113 ms after on the first scan, 289 to 307 ms and 109 to 111 ms on later ones. Target counts, the two search fixtures, `search_speed`, `frame_budget`, and scroll, typing and resize frames are level or better.
- Lens: no new breach.
- Not covered: a panic in a thread that searches whole files side by side still ends the search thread. No unreadable text leads there now, but the overlapping-match panic of item 26 does, until that item is done.

## Stage 2. Lens gate

Done early so the lens is a pass or fail signal for everything after it.

**3. `ShortcutAction::definition` without a 44-arm match** (draft 22). Score 108.3, cyclomatic 45 (`shortcut_keymap.rs:108-155`). Today a variant with no arm fails to compile; a plain table loses that, because a const assertion cannot enumerate variants. Preferred: generate the enum, `ALL` and the definitions table from one `macro_rules!` list, so a variant cannot exist without a row; `definition` returns `&DEFINITIONS[self as usize]`. Check how the lens scores the macro. Fallback if it scores badly: `#[repr(usize)]`, a table sized by `ALL.len()`, a const assertion that each row's action equals its index, and a test over `ALL`; say in the commit that omission from `ALL` is then caught at test time only. Keep the key checks in `shortcut_keymap/tests.rs:60`.

**Outcome (item 3).** Done with the fallback, in two commits; the first (ded16729) used the preferred macro and the second replaced it.
- The macro scored well as a function but badly as evidence: the lens cannot see what an item macro generates, so hotspots, clones, locality and reliability became "partial", and the counts of `unwrap`, `expect` and `panic` were no longer given at all. This was noticed only after item 6. Items 4 to 6 were measured in that state; measured again with the table, their results stand. Nothing later may add an item macro, and a lens run is only good if those four are not in its list of partial ones.
- Now `DEFINITIONS` is one table with a row per action, `ALL` is built from it, and a row out of order does not compile (`cargo build`; `cargo check` does not evaluate it).
- An action without a row compiles, as the plan feared, and would fail on first use. A new test catches it: it compares `ALL` with the names of all variants, which serde lists when it refuses one. Both guards were tried by breaking them.
- The key test is unchanged and passes. Highest score in the file 53.6.
- 30 warm-up frames on `prose` are level: scroll 78.7 to 78.5 million instructions, typing 123.2 to 123.5, against a spread of 0.4 between launches. Frame times on `prose` and `tabs_10000` are level or slightly better.

**4. `PieceTreeSlice::next_with` split** (draft 24). Cognitive 12, effort 86,680 (`piece_tree/slice.rs:105-160`). Split into piece selection and span construction, both `#[inline]`. Preserve the whole-piece return with its ASCII metadata, advancement on a resident miss, and terminal failure for the fallible iterator. The pinned iterator then needs no `expect` at `:167`. Reject any version that adds instructions: callgrind on scroll, typing and search frames, `search_speed`, the piece-tree model tests.

**Outcome (item 4).** Done. `next_piece` moves to the next piece touching the range and says which part is inside; `SelectedPiece::span` builds the span from the text; the three iterators each load their own way in between. The pinned iterator has no `expect` left (17 to 16), and the scan of resident text no longer makes an I/O error to say "not in memory".
- Three shapes were counted, because the first two cost the fallible iterator 3 to 8 instructions a call: they built the span beside the return slot and copied it. Kept: 118 instructions a call against 119. The pinned iterator itself takes about 7 % fewer in scroll frames, and with everything it calls it is level or lower on `prose` and `shared_views_5` and level on `store_64mib`, which varies by more than the difference.
- 30 warm-up frames, scroll and typing on `prose`, `store_64mib` and `shared_views_5`: level within the variation of repeated launches (up to 2 % on `store_64mib` scroll, in both builds). Frame times level in one pass. `search_file_size_ceiling`, three alternating launches: 1 GiB in 108 to 121 ms both ways.
- `search_speed` never runs these iterators, only the string matcher, whose source and instruction count are unchanged (2.476 against 2.477 million for the 32-target case); its times moved by up to 4 % between the two builds, which is where the linker put the code.
- Tests: the model test compares the three iterators span by span; a new one loses a chunk in the middle of a file and checks that a resident scan passes over it in place and a reading scan ends with one error.
- Lens: the highest in the file is now `try_next_line_start` at 56.8, cognitive 9.

**5. `line_lookup_in_leaves` split** (draft 23). Cognitive 15 (`piece_tree/support/lookup.rs:5-34`). Move the inner leaf loop into an inline helper with identical logic. Keep the whole-node skip for the first node when its leaf index is 0, the first partial leaf skip and the strict newline comparison. Same rejection rule; add `dense_line_lookup_latency`, the reverse-walk bench and `viewport_extraction_latency`.

**Outcome (item 5).** Done, without the inline helper. Two versions with one (returning the line, then a flag) cost 90 to 97 more instructions per dense lookup, about 8 % of the function, because the second `&mut` cursor left redundant copies of its fields in the character loop. Kept: `scan_leaf_for_line_lookup` makes its own whole-leaf skip, and the first node's leaf index is taken once, so later nodes start at 0. The same comparisons run in the same order.
- `line_lookup_in_leaves` in `dense_line_lookup_latency`: 1,209,028 to 1,186,692 instructions. With what it calls: `prose` scroll 8.337 to 8.334 million, `prose` typing 10.831 to 10.826 million, `store_64mib` scroll and `viewport_extraction_latency` level, reverse walk identical.
- Times, two alternating passes: `viewport_extraction_latency` 3 to 4 % faster, reverse walk, scroll stress and frames level. `dense_line_lookup_latency` 89 µs against 86, which says nothing: the builds of items 0 to 4 have the same source for it and read 85 to 92 µs.
- No test noticed when later nodes were entered at the first node's leaf. One does now.
- Lens: cognitive 15 to 9, score 79.9 to 53.0. No project function is over a limit any more.
- One full test run failed `edits_made_outside_the_editor_reach_the_index_on_the_next_frame` after its 60 s wait. It passed alone, in every other full run and under disk load, where this build and the one of item 2 behaved alike. A read that misses its 250 ms limit ends a scan for good and would look like this, as in the item 0 note, but that was not shown to be the cause.

**6. Six syntax-tree clone groups, and a typo** (draft 25). `severity_name` (`status_history/model.rs:105`) and `severity_icon` (`status_history/list.rs:248`) become one function; the label matches become label arrays (`tab_order_mode_label` has five labels); `split_axis` (`panes/split.rs:227`) folds into its caller. Take the exact groups from the step 0 lens run, since each pairs functions that only look alike (`severity_icon` with `scrollbar_policy_from_egui`, `leaf_view_id` with `split_axis`), and check that a merged function does not form a new pair. The Unix `same_file` group moves to item 11. Fix "Editted" at `tab_strip/context_menu/menu_ui.rs:260`, with a CHANGELOG line. Two more groups sit in inline tests (`analysis/tests.rs:104-118`, `matchers/word_boundary.rs:106-132`); clear them here too.

**Outcome (item 6).** Done as two commits: the menu and position labels with the spelling, then the other groups. One project group is left, the Unix `same_file`, which item 11 takes.
- Only two of the matches became label arrays, `TAB_ORDER_CHOICES` and `TabListPosition::CHOICES`: both menus already listed their choices by hand, so nothing the compiler checked is lost. An array read by index would have failed at run time for a new variant, so the others stay exhaustive: `severity_mark` gives a severity's name and icon, `EditorFontPreset::bundled` a font's label, name and bytes. `split_axis` is a pattern in its caller. No new pair formed.
- "Editted" is "Edited". A new test clicks the labels of both submenus where they are shown and checks the setting; the menus and the Settings row were also looked at in the running app.
- Found on the way, not changed: the rows of the tab order submenu have no accessible name (`selectable_menu_button` paints its label and does not announce it).
- Lens: no inline-test groups either. `policy_rule` in `lens.db` is written by `rqlens check`, not by `measure`, so read it only after a check.
- Scroll and typing frames on `prose` and `tabs_10000` are level in one pass.

**7. No `unwrap` in project code** (draft 26). Stored count 14 against 0. Eight are product code: `session_store/database/mod.rs:281,285,313,354` (statement cache lock), `chunk_store/readers.rs:42,343`, `ui/dialogs/zoom_scrubber.rs:98,99`. Decide each by its failure meaning: a poisoned database statement cache is invalidated, not reused blindly; the reader cache keeps miss-only preparation and invalidation on error; the zoom scrubber closes when its id is missing. The other six are test helpers inside non-test impls (`readers.rs:161-180`, `storage.rs:288`), recorded as lens item L06 in `docs/lens-worklist.md:333`; move them into real test modules and say in the commit that this works around the lens misreading them. Tests: poison, retry, zoom.

**Outcome (item 7).** Done; the count is 14 to 0.
- Statement cache: after a panic with the lock held all prepared statements are dropped and prepared again, and the poison is cleared. The test poisons the lock and saves and loads again.
- Reader: the path of its I/O counters is written once, before the reader is shared, so it needs no lock. The statement is still prepared only when there is none and dropped after a failed query; a new test does that with a duplicate row (fails with the cursor open) and a missing one.
- Zoom scrubber: it closes when its view is not in the layout. The test panics on the old code.
- The six in test helpers moved into real test modules (`readers.rs`, `storage.rs`). They were never product code: the lens enters test scope for functions and modules, not for `#[cfg(test)]` methods in an ordinary `impl` (L06). This is a workaround for that.
- Two alternating passes: `session_persist_latency` 76.6 to 76.4 ms, `session_restore_latency` and its background completion level. 1 GiB from the store in 107 to 110 ms both ways; one launch of the parent took 2.4 to 2.8 s, seen once and not looked into.

**8. `expect` at or under the limit** (draft 26). Stored count 19 against 10. Remove at least nine: `tab_transfer.rs:33,197` and `slice.rs:167` (gone with items 1 and 4), `domain/buffer/history.rs:201` and `history_ops/persistence/export.rs:42` (`first_chunk::<8>()` or a pattern), `session_store/database/history.rs:64` (a `const fn as_str` in place of `serde_json` per history entry), `tab_strip/entries/shared.rs:182`, `tab_strip/tab_cell.rs:208`, and `src/profile.rs:140,145` (the policy excludes `src/profile/**`, which does not match that file; fix the two lines, not the policy). Leave the two in `crates/windows_file_watch/src/lib.rs`, and leave `text_cache.rs:70` and `storage.rs:494-495`, which guard hot read paths.

**Outcome (item 8).** Done; the count is 16 to 9 against a limit of 10. Items 1 and 4 had taken three of the sites named here, so seven were removed: the two digests (one helper, `short_digest`, with a pattern that cannot fail), the history source, the tab presentation, the rename draft (a cell without a draft is drawn as a button) and the two in `src/profile.rs`.
- `PieceSource::as_str` replaces `serde_json` for both the fingerprint and the stored row of a history entry. Stored values are the same; a test compares every source with serde's name for it.
- `as_str` formed a new clone pair with `VerticalAction::id_key`. That one is gone: the button's key is the action itself.
- Left, nine: two in the Windows watcher, `text_cache.rs:70`, three in `storage.rs`, `document.rs:341`, `state/preparation.rs:216`, `search_state/helpers.rs:112`. **There is room for one more.**
- Two alternating passes of saving, restoring and capturing 10,000 tabs, and one of scroll and typing frames, are level.
- `tab_strip_frame_rendering` at 10,000 tabs reads either about 1.40 s or about 1.47 s, depending on whether the compiler inlines the loop over all tabs in `activity::record_installed`, which the probe's set-up runs once per tab. Builds of items 0, 4, 5 and 8 are in the slow state, 1, 2, 3, 6 and 7 in the fast one. Compare instruction counts by function before reading anything into that probe.

**8a. Only if step 0 shows the gate counts them:** split the inline-test functions that are over a limit. One commit per module group.

**Outcome (item 8a).** Done. `profile_retained_history_timeline` is split into the closed tabs, the page reads, the saves, the scrolling and the report; its score goes from 141.0 to 7.8, cognitive 22 to 1. It reports the same fields and the same counts (100 first rows, 6 pages, 12 queries), with times in the same range in two runs each.
- `assert_spans_match` in the piece tree tests had to be split too: the comparison of iterators added in item 4 took it to effort 156,886, over the 150,000 at which an inline test blocks. That was overlooked until this item, because the listing used for items 4 to 8 left inline tests out.
- **The gate after this stage** blocks on two limits: one clone group (the Unix `same_file`, item 11) and mean module locality, 86.204 against 97 (86.199 at the start of the stage). `unwrap` 0, `expect` 9, `panic` 0. No function of the project is over a limit and no inline test over a blocking one; 28 warnings for inline tests remain, as in the baseline.
- End of the stage against item 2, two alternating passes and one for frames: nothing slower. Against the baseline one case is: `search_case_insensitive/mostly_ascii`, 17.9 to 24.3 ms. It came with the build of item 1, without a change to the search code, and has 7 % more instructions, so it is how the compiler lays that function out. Item 26 replaces it and should compare with both figures.

## Stage 3. Many Files and session restore

**9. One indexed buffer lookup** (draft 4). `TabManager::buffer_by_id` (`tab_manager.rs:243-251`) scans all tabs although `buffer_tab_index` exists, and there are copies at `app_state/background_io.rs:693-699`, `background_io/preparation.rs:34-39`, `save_deltas.rs:271-277`, `workspace.rs:120-124`, `search_state/selection.rs:19,60`, `replace/transaction.rs:47,358` and `storage_health.rs` (`refusal_owner_unchanged`). Make `buffer_by_id`, a new `buffer_by_id_mut` and a `buffer_location(id) -> Option<(usize, &BufferState)>` use the index with the validate-then-scan fallback from `markdown_fences.rs:390-408`, and delete the copies. Keep the fallback: `tabs` is public and tests change it without the index. The doc comment promises tab order while the index holds the last occurrence (`:430`); keep first-owner behaviour or establish that ids are unique. Do not merge in `mutation::tab_index_for_buffer` (`workspace/mutation.rs:190-203`), which rebuilds the index and so changes `path_index_generation`. Keep the `BUFFER_LOOKUPS` counter. Tests: stale and missing entries; Replace All validation across 1,000 tabs counting lookups.

**Outcome (item 9).** Done. `buffer_location`, `buffer_by_id` and `buffer_by_id_mut` share one lookup that trusts the index only for the tab it names and searches when that tab does not hold the buffer. The copies are gone, and two more in the history window (`text_history.rs`, `footer.rs`).
- Tab order and first owner: ids are unique, so there is one owner to find. New ids are counted on from the highest one in the store (`register_existing_buffer_id`), and every way of opening a stored document refuses one that is open. The comment on the lookup says so.
- The fence tests keep their `BUFFER_LOOKUPS`; a second test-only counter counts the tabs looked at. Replace All in 1,000 tabs looks at 6 tabs per target, where every scan before went through half the tabs on average.
- Tests: an index with every entry stale, with entries missing, and a closed buffer.
- 10,000 tabs, two alternating passes against item 8: combine, reorder, tab list frames and the four `tabs_10000` frame cases level. The split probe read 14.0 to 14.2 ms with item 8 and 14.6 to 14.9 with this build in four more passes (item 7: 14.2 to 14.5, baseline 14.4), with the same instructions, 19.510 against 19.509 billion: it does not run this code, so that is where the linker put things.
- Lens: no new breach, no project function over a limit.

**10. Equal spellings compare without touching the disk** (draft 10, first part).
- `CanonicalPathKey::compare` (`path_identity.rs:133-160`) canonicalises both sides even for identical requested spellings. Return at once when the requested spellings are equal: `SameLocation` if absolute, `Uncertain` if not. That is today's result.
- `release_pending_open_path` (`file_controller/support.rs:111-116`) becomes `remove(&key)`; equality and hash are already by requested spelling (`path_identity.rs:56-66`).
- Resolve each opened path once and pass the key along; today find, reserve, release and accept each resolve it again.

**Outcome (item 10).** Done.
- Equal spellings are decided before any lookup, in `compare` and in `paths_match`, which used to resolve both paths into keys and then `compare` resolved them again. A comparison of two spellings now observes each side once. The answers for equal, missing, invalid and relative paths are pinned by a test that also counts the filesystem work.
- `release_pending_open_path` removes one key and returns it, so a delivery resolves its path once; `prepare_open_batch` resolves each requested path once and hands the place where it is open to the caller. `OpenPathDecision` and `ExistingOpenHerePath` were only there to look things up twice and are gone.
- 1,000 streamed files: 1,499,500 to 1,000,000 compares, 9.0 to 6.0 million filesystem probes, 11.5 to 7.9 s; `many_file_lazy_open_tracking` at 1,000 files 13.7 to 9.2 s (item 9 against this, one pass). Cold shells keep their 999,000 compares and 38.5 s at 2,048 files, and restoring 200 files its 45 s: those compare different paths, which is item 11 and 12.
- The review record of `path_identity.rs` is stale, as before. Lens: no breach; mean module locality 86.204 to 86.193.

**11. File alias checks through an index that lives for one batch** (draft 10, second part).
- Today `matches` runs pair by pair in `path_owner` on every miss (`tab_manager.rs:382-400`), in `remove_duplicate_path_buffers` with a `seen.clone()` per tab (`tab.rs:171-196`), in `reserve_pending_open_path` (`support.rs:103-124`), in `accept_cold_file_shell` (`open.rs:332-346`), in `recover_claimed_cold_paths` (`open.rs:431-458`), in `process_open_tab_result` (`open.rs:551,576`) and in `reopen.rs:60`.
- **Decision on the open question: transient, never persistent.** All four reviewers agree, including the one who proposed persistent maps. The contract says identity is "never cached" (`platform/file_identity.rs:1`) and that decisions recheck symlinks and replacements (`path_identity.rs:38-42,130-131`). A hit can be confirmed live; a miss cannot. An ordinary save writes a new file and renames it over the old one (`document_write.rs:59,70`), so a stored inode goes stale through the app's own saves, and the next hard link to that file would open as a second writable owner.
- **What a batch is.** The index is built and consulted inside one synchronous sweep and never carried across a return to the event loop: one `prepare_open_batch` call, one `drain_background_io_results` call (up to 64 results; streamed opens arrive one per message, so an index per result would still be quadratic), one `apply_async_cold_file_shells_result` call, one full `dedupe_duplicate_path_owners` pass, or one single operation (Save As, rename) built only when the exact key misses. One exception: a streamed session restore holds it in `PendingStartupRestoreAction`, because the final reorder pass re-checks everything with fresh observations (item 12 makes that pass unconditional). As a second guard the index records the `path_index_generation` it reflects and is rebuilt if the tab manager's differs.
- **Design.** `AliasIndex` in a new file under `path_identity/`. It stores `BufferId`, never a tab index (`activate_existing_path` can hydrate and replace tabs inside a batch). Three maps: requested spelling, freshly resolved canonical path, and file identity from one stat per participant (`(dev, ino)` with inode 0 excluded; volume serial and 128-bit file id on Windows through a new function beside `same_file` in `crates/windows_file_identity`). Several candidates per key. Every non-exact hit is confirmed with the existing live `matches`. A failed probe or an unresolvable path falls back to today's comparison for that participant. Every tab opened during the batch is added to the batch's index. Nothing is retained in session state or persisted.
- Fold the Unix `same_file` clone (one expression, both handles still alive) into this commit so the reviewed files change once.
- The Windows half cannot run here: require the cross-target compile (`./scripts/check-targets.sh`) and keep `same_file` as the only confirmer.
- Expect a partial result: the last audit before the regression measured about 1.0 s for the lazy-open probe against a 180 ms budget (`docs/lens-worklist.md:442`). This item should return to about that.
- Verify: the step 0 counters show O(K) compares and probes for 200 distinct files on both open paths (the test threshold is 4, so drive `process_open_tab_result` directly or make the threshold injectable); the existing hard-link, replacement and symlink tests unchanged; the step 0 rename-then-hard-link test; parent directory retargeted; missing spellings; failed probes; split reopen. `many_file_first_visible_ceiling`, `many_file_background_hydration_ceiling`, `many_file_lazy_open_tracking` at 1,000, 2,048 and 10,000 files.

**Outcome (item 11).** Done. `path_identity/alias_index.rs` holds `ObservedPath` (one resolution and one identifier read) and `AliasIndex`; `tab_manager/path_owners.rs` holds the path lookups of the tab manager and `OpenFileAliases`, the index of the open files for one sweep. It is a local of `drain_background_io_results`, `prepare_open_batch`, the shell batch and the "open here" delivery, handed down as a parameter, so nothing can keep it. The full dedupe pass and a reopened tab's check against claimed paths use an `AliasIndex` of their own. `OpenFileAliases` starts empty and looks at the open files on the first path that needs it.
- One pass each, the 2,048 and 10,000 probes with three repeats inside it:

| | before | after |
|---|---:|---:|
| compares, 1,000 files streamed / cold shells | 1,499,500 / 999,000 | 1,000 / 0 |
| filesystem probes, same | 9.0 / 6.0 million | 25,360 / 4,000 |
| `many_file_first_visible_ceiling`, 2,048 / 10,000 files | 19.0 s / none in 300 s | 16 to 19 ms / 57 to 92 ms |
| `many_file_background_hydration_ceiling`, 2,048 / 10,000 | 39 s / none in 300 s | 99 to 117 ms / 0.56 to 0.58 s |
| `many_file_lazy_open_tracking`, 1,000 / 2,048 / 10,000 | 14.3 s / 38.7 s / none in 600 s | 0.10 / 0.15 / 0.61 s |
| restore of 200 file tabs, UI thread | 45 to 47 s | 0.24 s |

- Better than the expected 1.0 s: the lazy-open probe is inside its 180 ms budget, and 50,000 files hydrate in 2.9 s. The compares left are one per file against the settings file. What is left of the square is one look at every open file per 64 streamed results.
- Different from the plan: a path that is missing is an answer, not a failed probe. Nothing can match it but its own spelling, so it is not compared with every other path; otherwise a session whose drive is gone would have stayed quadratic. Every other failure (no permission, an I/O error) falls back to comparing with all, and a filesystem without identifiers is matched by place, as before. Save As to a new name now looks at no open file at all.
- Different: a saved file ends the index of a turn, because a save puts a new file in the place of the open one.
- Found on the way: a stored split in a batch of cold shells was checked against the open tabs but not against the shells accepted before it, so two of them could own one file under two names. It is checked against both, and an archive with one file under two names is reduced to one owner. Tested in `a_cold_split_does_not_bring_a_second_owner_of_a_file_in_its_batch`.
- Tests: other names, missing spellings, stale candidates, failed looks on either side, a path without an absolute form; files opened, closed and moved during a sweep, with a count that only the new file is looked at; a retargeted parent directory; 200 files on both open paths with the counts. The hard-link, replacement, symlink and restored-alias tests pass unchanged, and so does the rename-then-hard-link test of item 0. `process_open_tab_result` takes the index as a parameter now, and its test passes one.
- Windows: `file_id` beside `same_file` in the crate, which still confirms every match. Both targets pass `check-targets.sh --require-all` with a MinGW on the path, and the crate's tests type-check; none ran.
- With 10,000 untitled tabs, two alternating passes against item 9: split, combine, reorder, restore and frames level; the tab strip probe 1.39 and 1.40 to 1.47 and 1.47 s, its other known state (item 8).
- Reviewed files: `path_identity.rs`, `platform/file_identity.rs` changed; their record is stale. Lens: **no clone group left** in the project, no function over a limit, mean module locality 86.191.
- For item 15: `ClaimedFiles` in `reopen.rs` looks at every open file once per reopened tab, on the loading threads. That is linear per file, so reopening many retained files beside many open ones is still a square there, a third of what it was.

**12. Install a restored or hydrated tab without reworking the whole set** (draft 11).
- Today each streamed tab (`background_io.rs:480-516`) and each hydrated tab (`:722-738`) runs the full dedupe, rebuilds both indexes and walks every buffer in `refresh_startup_restore_conflicts`.
- `append_restored_tab`: push, check only the incoming tab against the restore's index, index only that tab. Keep today's rule: an exact spelling already seen is a duplicate, an alias is detached as a recovered copy. `path_owner` answers a different question; do not reuse it unchanged.
- `replace_restored_tab` (hydration): when the buffer ids and requested paths equal the shell's, swap in place with no filesystem calls and re-insert the tab's path entries (the stored `ViewId` can differ). Otherwise take today's path. **Behaviour change to state in the commit and pin with a test:** an alias created on disk between restore and hydration is no longer caught at hydration. Tabs that are already open have the same exposure today.
- **Existing bug to fix here:** `streamed_tab_indices.push` (`background_io.rs:497`) runs before `append_restored_tab` can reject the tab, so the lengths differ and `reorder_tabs_by_original_indices` returns early (`tab_manager.rs:202-204`), skipping the reorder, the final dedupe and the index rebuild. Push only for admitted tabs, remap saved focus, and run the final dedupe whether or not the reorder applies. `dedupe_duplicate_path_owners` (`tab_manager.rs:402-421`) also drops tabs without shifting the cold map; fix that with item 1's helpers.
- **Generations.** `path_index_generation` has three readers: `evict_inactive_tab_state` (`tab_manager.rs:95-109`), the watcher (`file_watch.rs:24-36`) and search highlight clearing (`search_state/visual.rs:309-319`). Keep raising it on every install. Add a `watched_paths_generation` for the watcher, raised only when the set of (buffer id, path) pairs changes. For eviction: if the cleanup key was current before the install, clear the installed tab directly when it is inactive and advance the key; otherwise leave it stale so the full walk runs. Keep the full sweep after `set_tabs` (`activation_and_background_installation_evict_inactive_views` pins both).
- `refresh_startup_restore_conflicts` takes the affected tab. **Second behaviour change to state and pin:** today any hydration turns any dirty buffer whose file has gone missing into an untitled one (`restore_conflict.rs:36-41`); limiting the check to the affected tab ends that side effect.
- `find_cold_session_tab_index` (`background_io.rs:740-750`) looks the first expected id up through `buffer_tab_index` and validates the whole id sequence.
- Check that incremental indexes equal a full rebuild in tests, not in a debug assertion on every install (that would make debug builds quadratic again).
- Verify: the step 0 restore probe in all four variants; tests for rejected and partial splits, shifted indices, cancellation, focus, recovery and restart; `editor_frames` `tabs_10000`; alternating timing.

**Outcome (item 12).** Done. `tab_manager/restored.rs` holds the installs: `install_streamed_tab` checks one tab against the index of the restore, `replace_restored_tabs` swaps a loaded tab in place, and `settle_restored_tabs` ends a restore. `StreamedTabs` is what `PendingStartupRestoreAction` keeps between results: the saved position of each document and the index.
- The probe, ms, one launch each. The 10,000-file rows need twelve minutes of set-up (the first save, items 13 and 14); the two ran overlapping.

| session | tabs | UI thread before | after | longest frame before | after | last tab loaded before | after |
|---|---:|---:|---:|---:|---:|---:|---:|
| untitled | 1,000 | 200 | 12 | 4.7 | 0.4 | 1,303 | 1,108 |
| untitled | 10,000 | 36,447 | 451 | 132 | 1.7 | 59,267 | 22,649 |
| files | 200 | 46,885 | 4 | 7,720 | 0.9 | 49,902 | 286 |
| files | 1,000 | not in 120 s | 25 | 50,091 | 4.8 | not in 120 s | 1,179 |
| files | 10,000 | no result in 300 s | 707 | | 56 | | 22,947 |
| hard-linked | 200 | 44,773 | 4 | 7,729 | 1.1 | 47,845 | 234 |
| hard-linked | 1,000 | not in 120 s | 26 | 49,971 | 4.7 | not in 120 s | 1,179 |
| hard-linked | 10,000 | no result in 300 s | 704 | | 55 | | 22,915 |

  Item 11 alone: 6.7 s of UI thread for 1,000 files. The longest frame is the last look at all files. About 2 ms per loaded tab are left, one background round trip each, with one tab loading at a time.
- Counted for 200 tabs in `a_restore_looks_at_each_file_twice_and_at_no_other_tab`: each file is looked at when its tab streams in and once more at the end, none is compared, and loading the tabs makes no filesystem call and visits no other tab.
- **Behaviour change 1:** a second name given to a file between the restore and the loading of its tab is not noticed by loading it. Pinned in `loading_a_tab_does_not_look_at_the_names_of_its_file_again`. **Behaviour change 2:** loading a tab no longer detaches the changed documents of other tabs whose file has gone. Pinned in `loading_a_tab_does_not_detach_the_missing_file_of_another`.
- The saved order: positions are kept by document, not by the order of arrival, so rejected, closed, combined and newly opened tabs do not stop the reorder. Tabs opened during the restore go after the saved ones. The focus goes to the document that had it, not to the saved number. A restore that fails after some tabs came through settles them as well.
- The unloaded content behind a shell now gives up a file when its shell does, as cold opens already did. Without it each alias would have taken the slow path on loading, and saving before loading stored the path again. It is found by any of its documents, since a split can have lost its first.
- `watched_paths_generation` is called `open_files_generation`: the alias index uses it too, so loading a tab in the middle of a batch does not make it look at every file again. The watcher has it; `path_index_generation` is raised as before.
- The full pass moves unloaded content and the active tab along when it drops a tab (`give_each_file_one_owner`, with `remove_tabs` of item 1).
- Tests: rejected tabs and partial splits, aliases, order, focus, moved indexes, tabs opened, combined and closed during the restore, a file linked during it, a failed restore, and in each case the indexes against a full rebuild, loading, saving and restarting.
- 10,000 open files, two alternating runs of a throwaway test against item 9: rebuilding the indexes 1.5 to 1.0 ms, looking for a file that is not open 81 to 39 ms, 100 lookups of open ones 0.59 to 0.21 ms, a reorder level. The many-file probes are level with item 11 in four alternating launches (0.10, 0.14 and 0.61 s).
- 10,000 untitled tabs, two alternating passes against item 11: combine, reorder, the store's restore benches and `tabs_10000` frames level, the tab strip in its fast state (1.36 s). The split probe reads 14.6 to 15.1 against 13.6 to 13.9 ms, with the same instructions and none of this code in it: over all kept builds it moves between 12.7 and 15.1, and in three passes the baseline (14.5 to 14.8) and this build (14.1 to 14.7) are level.
- Not changed: `queue_next_progressive_session_hydration` goes through all unloaded tabs for the nearest one. It is inside the 0.45 s for 10,000 tabs.
- Lens: no function over a limit, no clone group. Mean module locality 86.186, against 86.204 before item 9: a few callers have one dependency more. With inline tests and the design reviews as before, that mean is the one limit the gate still blocks on.

**13. Candidates for path release are read once per transaction** (draft 12, first part; no behaviour change). `release_retained_path` (`session_store/database/documents.rs:11-43`) selects every other stored document with a path, and canonicalises and compares each, per changed document, inside `BEGIN IMMEDIATE`. Read the non-quarantined candidates once per transaction into two maps (requested spelling, freshly resolved canonical path) to document ids; update the maps when a row is written and when one is released; skip the read when the inventory has no buffers. Release every `SameLocation` holder, not the first; other hard-link names keep their association, as now. Do not use the indexed `path_key` lookup here: the stored key is the canonical path at the last save and misses a retargeted symlink. New file-backed documents with no holder in the maps then go through `insert_new_documents` (`bypasses_release`, `persist.rs:63-65`). Verify with the file-backed save profile at 1,000 and 10,000 files, a statement count, and tests for Save As over a closed file, a rename, two files swapping names in one save, a hard link (not released), a retargeted symlink (released), rollback and restart.

**Outcome (item 13).** Done. `database/path_holders.rs` reads the stored paths at most once per transaction, and only when a row with a path is written and the store holds documents. A row is found by its stored spelling or by the place it leads to now; every hit is then compared live, as before, and every holder is released. The map follows each row that is written or released.
- Where the path of an open document leads was already read for its own row in the same save, so only the paths of closed documents are looked at.
- New documents go in with `insert_new_documents` when their path is held by nobody and no other row of the same save names it. Two new documents of one file (a closed tab and an open one) are still written one by one, so the outcome is that of today: the higher document id keeps the path.
- Missing and unresolvable paths follow item 11: they are held by their own spelling only.
- Tests, all but the counts passing on the old code too: renaming over a closed file, two files swapping names, a chain of three renames with every order of writing, two holders at once, two new documents of one file, a missing file under two spellings, a protected document, a hard link beside a retargeted symlink, a refused save and its retry, most with a restart and the text of every document.
- `statement_counts` counts the statements of a test. 200 files, and then 100 open beside 100 closed:

| save | statements before | after | path compares before | after | resolutions before | after |
|---|---:|---:|---:|---:|---:|---:|
| first save of 200 | 3,247 | 1,488 | 19,900 | 0 | 60,100 | 200 |
| 100 open files edited | 1,411 | 1,312 | 19,900 | 0 | 59,900 | 200 |
| one file edited | 25 | 25 | 199 | 0 | 698 | 200 |

- File-backed saves, ms, one pass each (10,000 before is the baseline; its parent was not run again):

| files | set | save | before | after |
|---:|---|---|---:|---:|
| 1,000 | distinct | first | 6,570 | 115 |
| 1,000 | distinct | type in one | 77 (baseline 33) | 21 |
| 1,000 | hard-linked | first | 6,604 | 115 |
| 1,000 | hard-linked | type in one | 40 (baseline 28) | 17 |
| 10,000 | distinct | first | 661,052 | 1,969 |
| 10,000 | distinct | unchanged | 122 | 124 |
| 10,000 | distinct | type in one | 304 | 231 |
| 10,000 | hard-linked | first | not measured | 1,293 |
| 10,000 | hard-linked | unchanged | not measured | 119 |
| 10,000 | hard-linked | type in one | not measured | 186 |

- `warm_save_costs_at_ten_thousand_tabs`, which the baseline did not reach, first round of the item 12 build against this one: unchanged 77 and 77 ms, one tab replaced 198 and 166, first closed 199 and 152, last closed 148 and 150; the second pass has the high values the other way round.
- 10,000 untitled tabs, two alternating passes against item 12: first save 1.18 against 1.17 to 1.18 s (one launch of item 12 read 2.25), steady save 81 and 81 to 82 ms, `session_persist_latency` 76.2 to 76.5 and 76.3 to 77.0, restores level.
- Lens: no function over a limit, no clone group, mean module locality 86.186 to 86.201.

**14. Release runs only when the document's path changed** (draft 12, second part; conditional). `write_document` (`persist.rs:773-787`) releases whenever any metadata differs. Gate it on the cached row being missing or its `path` or `path_key` differing; `DocumentRow` resolves `path_key` again on every save (`document_rows.rs:84-88`), so the active document's own retarget still triggers it. Reviewers disagree on whether this is safe: today any metadata change also repairs a closed document whose symlink was later retargeted onto an unchanged active path. Write that test first. Merge only if the closed document cannot win a later lookup for the active path with the gate in place; otherwise drop this item and record why.
**Outcome (item 14).** Dropped, by its own condition. The test was written first and passes on the code of item 13; with the gate in place the closed document wins the lookup of the open file's path.
- The case, `a_link_turned_onto_an_open_file_is_released_by_the_next_change_of_that_file`: a document of a symlink that leads to `target` is closed and stored with that place as its key. The link is turned to another file, and an older, still untitled document is saved as `target`, which releases nothing because the link leads elsewhere. The link is turned back. The next change of the open document does not change its path or its key, so the gate skips the release. Both rows then have the key `target`, and of equal keys the newer row wins: opening `target` after a restart gives the text of the closed document.
- When the link led elsewhere before, the closed row keeps an old key and the open document wins, but the closed one still holds a path that leads to the open file, which `a_hard_link_is_kept_and_a_retargeted_link_is_released` refuses too.
- What it would have saved is small after item 13: one read of the stored paths in a save that changes a row with a path, and one look at each closed file. The content phase that holds it takes 32 ms with 10,000 files, where it took 148.
- The test stays, so the gate cannot come back unnoticed.

**15. Reopening files asks the store once per batch** (draft 10, third part). `retained_tab_by_path` (`documents.rs:74-100`) loads every stored row per path, and `stream_cold_file_shells` crosses to the database worker once per path (`path_lane.rs:138-153`). Query `path_key = ?` first (matching keys already sort first, so the winner is unchanged), and add one worker call that takes the whole list of paths for the misses, keeping hint-then-rowid priority and bounding how long the worker is held. Measure distinct and alias-heavy reopens against empty and populated stores.
**Outcome (item 15).** Done, with the looking moved off the database thread. `reopen/batch.rs` holds `ReopenBatch`, which the requests of one batch share: it reads the list of stored paths with one statement, finds the document of each opened path on the threads that load the files (`reopen/stored_files.rs`), and reads the tabs found by id, 32 per call for a batch of shells and one per call for streamed files. A lone path is asked for by its key first, on the index, so reopening one file does not read the list.
- The winner is unchanged: a document whose key is where the path leads now, newest first, and then the newest of the others. Each is still compared live. A missing file is found by its own spelling only, as in item 11.
- Different from the plan: no worker call takes the paths of the batch. Looking at 10,000 stored files takes about 40 ms, and a save would have waited for it. The worker is now held for one plain read of the list and for 32 tabs at a time.
- The list ages while the batch loads. A document found in it is taken only if it still has that path, or else looked for again in a new list. A document that gets its path during the batch is not found, and the file is opened from disk; the next save then releases that document as a recovered copy, as it does today when a save falls between the lookup and the opening.
- `ClaimedFiles` (`reopen/claimed_files.rs`) belongs to the batch too, so the open files are looked at once per batch and not once per reopened tab. What it misses because it aged is found when the tab arrives, where `install_archive_among` looks at every path again. That function no longer copies the id of every open document for each arriving tab.
- Found on the way: checking that a document has stored text read the whole table of pieces for each document (`validate_tab_text`), because the ids of `json_each` were not cast. That was 2 ms per reopened or restored tab at 10,000 documents. It seeks the index now, with a test of the query plan, and it is most of what was left of item 12: the last of 10,000 restored tabs is loaded after 12 s instead of 22 to 23.
- Counted for 100 paths in `a_batch_looks_at_each_file_once`: one read of the list, one look at each opened, stored and open file, one compare per file found and none for new files.
- 200 paths, ms, one pass each (`measure_opening_two_hundred_files`, ignored). "Streamed" is the path of fewer than 2,048 files, "beside open" the same with as many open files as there are stored ones:

| stored documents | opened | | before | after |
|---:|---|---|---:|---:|
| 0 | new files | streamed / shells | 2.2 / 6.8 | 1.7 / 5.2 |
| 1,000 | new files | streamed / shells | 2,072 / 2,046 | 6.8 / 8.2 |
| 10,000 | new files | streamed / shells | 21,080 / 20,970 | 53 / 53 |
| 10,000 | new files | one path | 109 | 49 |
| 10,000 | stored files | streamed / beside open / shells | 1,272 / 1,885 / 882 | 21 / 85 / 13 |
| 10,000 | stored files | one path | 8.5 | 2.2 |
| 10,000 | hard links of stored files | streamed / beside open / shells | 21,174 / 21,551 / 20,686 | 62 / 123 / 54 |

- Opening files with an empty store, alternating launches: 0.10 s for 1,000 both ways, 0.12 against 0.14 for 2,048, 0.53 against 0.62 to 0.72 for 10,000; the first visible file is level (at 50,000 files both builds read either 0.3 or 0.5 s).
- Lens: no function over a limit, no clone group, mean module locality 86.207.

**16. First save does not query for rows that cannot exist** (draft 13; up to three commits: read elision, batched inserts, validation reuse).
- A document is new only if it is in neither `inventory.buffers` nor `inventory.snapshots`. The content tables reference `documents(id)` with cascade and foreign keys on (`database/mod.rs:101-104,202`), so no child row can exist then. A missing first piece alone is not proof (`documents.rs:31-36`).
- For new documents skip the three reads in `prepare_content` (`content.rs:113-119`) and the empty `json_each` priming (`persist.rs:484,510`). The history read is already avoided for misses (`history.rs:359`): one reviewer's count of four empty queries per document is one too many, so expect about three.
- Insert their `document_text`, `document_tail` and `document_pieces` rows through `Database::insert_rows`, bounded by bytes as well as by 32 rows (a tail can be 256 KiB). Preserve offsets, part order, tail and part-zero data.
- `validate_contents` for `ReadScope::All` selects the piece ids twice (`read.rs:199,346`); reuse the set. `protect_damaged` runs between the two and writes only the quarantine table; confirm in `quarantine.rs`.
- Expect a partial gain: content preparation is about 390 ms of a 1.2 s first save (`docs/lens-worklist.md:469`).
- Verify: statement count on a 10,000-document first save, `content_prepare_ns`, FULL save and reopen on mixed multipart, damaged, quarantined and faulted stores, the session store fault and recovery suites, `session_persist_latency` and `session_restore_latency`.
**Outcome (item 16).** Done as three commits.
- **Reads.** `ContentInventory::is_new` is the strict rule: in neither set. For such a document the three questions about its text are not asked, and its metadata and history are not looked for either; those two queries are skipped when nothing in the save can be stored, as are the empty layout queries of a save that adds no layout. An old tail is taken from the cache only for a document that can have one. The first save of 200 untitled documents, half of them typed in, runs 1,602 statements instead of 2,204. 10,000 files: preparing 432 to 361 ms, the whole save 1.11 to 1.04 s. `session_persist_latency` 76.1 to 76.9 before, 74.3 to 74.6 after in two alternating passes; replacing one of 10,000 tabs prepares in 59 to 61 ms instead of 74 to 93. Saves that change nothing and restores are level.
- **Inserts.** The rows of text of new documents go in with `insert_rows`, which now also ends a statement at 1 MiB of text, so 32 full tails are not copied at once; the large summaries and packed spans of histories get the same bound. The delete of an old tail and the update of the length are gone for them, since there is nothing to delete and the first piece brings the length. A new document that the same transaction released from its path already has an empty text, so it is written as before; `two_new_documents_of_one_file_leave_one_owner_and_both_texts` would fail to save otherwise. The first save of the 200 files of item 13 is down from 1,488 statements to 100, that of ten untitled documents from 138 (106 after the first commit) to 70. Writing the content of 10,000 files takes 350 to 363 ms instead of 410 to 424 in ten and ten alternating saves, and the whole save 0.95 to 0.97 s instead of 1.00 to 1.05; four of the ten saves of each build took 1.3 to 1.9 s, with the time in the phases that wait for the disk. `session_persist_latency` 74.4 to 74.8 before, 73.6 to 74.0 after.
- **Validation.** A full read lists the documents that have text once instead of twice. `protect_damaged` runs in between and writes the quarantine table only (`quarantine.rs`), and a document it protects is still refused. The restore figures are level: one more list of 10,000 ids is lost in them.
- Tests: every stored shape (empty, one block, typed tail, several blocks, a full tail, a piece map of three parts) through a first save, edits, restarts and new documents beside old ones; a refused insert into each table and the retry; documents that lost their first piece, which are not new and are read as before; and that a new document is not asked about. Two more pin the number of insert statements, one with twelve large tails, and one that a full read lists the texts once and still protects a missing one.
- **End of stage 3 against item 12,** one pass each, two for untitled tabs. First save of 1,000 files 6.6 s to 0.10, of 10,000 from 661 s (baseline) to 0.95 to 1.9, a change of one file 18 ms and 0.19 to 0.23 s, unchanged saves 10 and 120 ms as before. 10,000 untitled tabs: `session_persist_latency` 76.2 to 76.5 before, 74.9 after; replacing a tab 164 to 211 ms before, 145 to 148 after; steady save and restores level; `session_restore_latency` 9.8 to 9.9 ms before, 7.8 to 7.9 after. 10,000 files are opened in 0.48 to 0.50 s instead of 0.61 to 0.63, and the last of 10,000 restored tabs is loaded after 11.3 to 12.0 s.
- Not done: `prepare_contents` and the chunk writes still take 360 ms of the first save of 10,000 documents, two statements and a lookup for each new chunk body.
- Lens: no function over a limit, no clone group, `expect` 9, `unwrap` 0, mean module locality 86.182 (86.186 at the end of item 12).

## Stage 4. Small changes with a clear mechanism

**17. Bound the layout slice on an upward caret jump** (draft 1). `viewport_text_slice` (`native_editor/layout.rs:312-319`) moves both ends for a downward jump but only `start_line` for an upward one, so Ctrl+Home from far down pins and lays out everything in between: linear in the distance, and a whole-file read on a 1 GiB file. In the `cursor_line < start_line` arm add `end_line = end_line.min(cursor_line + 2 * visible_lines + below)`: a caret up to one view height above the top changes nothing, so PageUp and arrow movement are identical. Extract the range arithmetic into its own function (the function has no lens room). Update the comment at `src/profile/editor_frames/adjacent_tables.rs:9-13`. A far jump leaves `visible` and table warming at the old viewport (`layout.rs:354,448`); check table priority. Look at the jump frame and the next one on the hidden screen: if the frame flashes empty, fix both directions together, do not ship one as a flicker. Verify with the step 0 upward-jump group, a unit test for near, far, up, down and Markdown overscan, and bounded pins with wrapping on and off.

**Outcome (item 17).** Done, with both directions fixed together: the frame did flash, before this item too.
- Seen in the running app on a hidden screen, every frame recorded, 60,000 lines: the old build shows one or more empty frames for Ctrl+End, Ctrl+Home and each Page Down in a file with word wrap off. A jump down never had text at the old offset, and a long jump up lost it too. A cap alone would have made every jump up flash.
- Now a pass that lays out text only around a far caret asks egui to discard it (`request_discard`, which panels that fit their content already use). Its scroll is applied in the second pass of the same frame, so the frame the key arrives in shows the lines it lands on. In three recordings of eight key presses there is no empty frame. A jump the app makes, to a search result or a line, is covered as well.
- Different from the plan: a far caret above gets the lines around it, as one below always did, instead of `cursor + 2 views + below`. The union with the old viewport is kept while the caret is within one view and `below` lines of its top, so arrow keys and Page Up are unchanged. Past that the cap would have cut the old viewport in two, and the pass is not shown.
- The slices beside a viewport the caret jumps away from are not laid out ahead any more. Table priority: the discarded pass orders tables by the old viewport, the shown one by the new, and both share the frame's budget of table cells.
- ms per frame, alternating launches of the parent and this build:

| | parent p50 / p95 / max | this p50 / p95 / max |
|---|---|---|
| `jump_up/prose` | 0.44 / 7.21 / 7.54 | 0.33 / 0.34 / 1.32 |
| `jump_up/store_64mib` | 1.82 / 79.1 / 80.1 | 0.42 / 0.44 / 1.34 |
| `table_jump/adjacent_tables_40x8` | 3.96 to 3.98 / 5.05 to 5.06 / 6.47 to 7.00 | 3.56 to 3.65 / 6.24 to 6.35 / 6.78 to 7.42 |

- **One figure is higher:** p95 of the jump into tables nothing has measured, by 1.2 ms. The jump frame now does what took it and the next one, instead of showing nothing. All frames together take a third less time (1,666 against 1,135 to 1,190 frames in the same time), and none is over the 8.33 ms budget.
- Scroll, typing, selection drag and idle on `prose`, `store_64mib`, `shared_views_5`, `tabs_10000`, `markdown_prose` and the adjacent tables, two alternating launches each: level.
- Tests: the range for carets near, far, above, below and outside the document; Markdown's extra lines; the lines and chunks held in memory for a jump over 150,000 lines with word wrap on and off; no warming after a jump; and that the frame of a jump draws a full pane and the frames after it run one pass.
- Not covered: a far jump sideways in one very long line (End, with word wrap off) is cut to a window of its own (`long_line_viewport_window`) and may still show an empty frame. It is as before.
- Lens: `viewport_text_slice` 69.7 to 23.6, effort 94,548 to 42,045; `build_editor_galley` effort 95,103 to 93,594; no function over a limit, no clone group.

**18. Revision key without copying the piece tree** (draft 2). `DocumentSnapshot::from_shared` (`snapshot.rs:45-51`) copies the whole tree when it has live anchors, which every shown document has. `BufferState::storage_revision` (`state.rs:35`) and four direct sites (`search_state/replace.rs:28,74,152`, `replace/replace_all.rs:68`) take a snapshot only to read its revision; the result rows call one of them per visible row per frame. Add `TextDocument::snapshot_revision()` returning `SnapshotRevision::new(&piece_tree)`, the same value, and route all five through it. `TextDocument::revision_key()` already exists with a different type; say in a comment why both exist. Verify with a unit test of equality before an edit, after an edit, after an anchor-only change, on divergent clones and after reload; alternating timing on a frame with the results list open.

**Outcome (item 18).** Done. `TextDocument::snapshot_revision` reads the revision from the tree; `BufferState::storage_revision` and the four sites in the search window go through it. The comments on it and on `revision_key` say why there are two: one names a state of this document object, the other a text, whoever holds it.
- No case showed a results list, so a commit before this one gives the frame bench one, and the cases items 21 and 22 need; the first figures are in `baseline.md`.
- ms per idle frame with the results listed, two alternating launches each: `search_results` p50 0.37 to 0.38 before, 0.23 after; `search_results_20000_pieces`, the same document in 20,000 pieces, 9.4 to 9.5 before, 0.29 after. p95 10.1 to 10.8 before, over the budget of a frame, and 0.30 after.
- Scroll and typing frames on `prose` and `store_64mib` and typing at 10,000 tabs are level.
- Test: the revision equals that of a snapshot for a new document, after an anchor, an edit with a snapshot held, on a clone, on a clone and its original after different edits of the same generation, and after a reload.
- Lens: no function over a limit, no clone group.

**19. No full read to check encoding compliance when the encoding can hold any text** (draft 3). `has_non_compliant_characters` (`analysis.rs:315-326`) answers false for UTF-8 without looking, yet `refresh_encoding_compliance` (`analysis_lane.rs:298-316`) loads every span first, and an `Err` leaves the flag set so the check is queued again every frame (`background_io.rs:606-625`). Add `TextFormatMetadata::represents_all_text()`, which must give today's answer for every supported encoding (test across the list), and one helper used at both `state/metadata.rs:25` and `state.rs:441-445` that for such encodings sets `has_non_compliant_characters = false` and leaves the stale flag clear. On a failed check for the current revision, clear the stale flag and keep the previous answer; the next edit sets it again. No new field on `BufferState`. Reject a late result after a format change (bind the pending check to revision and encoding). Check whether `typing_keeps_one_encoding_check_per_buffer_and_checks_the_latest_revision` (`background_io/tests.rs:577`) and the full-read timer in `src/profile/markdown_fences.rs` depend on the read; reviewers disagree, so read them.

**Outcome (item 19).** Done. `TextFormatMetadata::represents_all_text` is true for the encodings that are written through UTF-8: UTF-8, UTF-16LE and BE, and the label `replacement`, for which the check never found anything either. One helper, `encoding_compliance_unknown`, serves a changed text and a changed encoding; for those encodings it says "nothing lost" at once and queues nothing.
- **The two things the reviewers disagreed on:** neither depends on the read. The typing test already has a windows-1252 document, and the full-read timer of `src/profile/markdown_fences.rs` reads the spans itself. What changes is `typing_queue_drain_ms` in that profile, which waited for the last check of a UTF-8 file; its comment says so now.
- A check that could not read the text keeps the last answer and is not repeated until the text or its encoding changes. **Not foreseen by the plan:** a full analysis lane was reported as a failed check too, so with this rule a busy moment would have ended the check for good. It now counts as "not checked", and is asked again on the next frame as before.
- The pending check knows its encoding. One for another encoding is marked superseded, and its answer is not used, also when the check was under way before the document became UTF-8.
- ms per typed frame, two alternating launches each, p50 / p95: `store_64mib` 0.32 / 0.34 before, 0.26 to 0.27 / 0.28 to 0.29 after; `markdown_store_64mib` 0.24 / 0.26 to 0.28 before, 0.19 / 0.20 after; `shared_views_5` 0.44 before, 0.43 after; `prose` 0.24 before, 0.23 after. At 10,000 tabs and for scrolling level. What typing in a large file no longer does beside the frames, a read of the whole file on another thread after each pause, is not in these figures.
- Tests: the rule against the encoder for all 40 encodings and an unknown label, over a sample of every script and the one character gb18030 lacks; Unicode encodings never queue a check while typing and clear an old warning; a check that comes back for another encoding, both ways; an unreadable document, and a lane that takes no request.
- Not changed: `apply_text_metadata_refresh` has the same gap for the format. A count of line endings that was queued before the encoding was changed brings the old encoding back if the text is still the same (seen in the code, not reproduced).
- `fence_index_on_a_large_store_backed_file`, an ignored profile, fails on its count of fence entries, on the parent as well.

**20. Search target collection builds one snapshot per buffer** (draft 5). `collect_search_targets_for_views` (`search_state/helpers.rs:69-93`) builds a target for every view, twice (`runtime.rs:299-309`), then discards duplicates; and the iterator calls the linear `tab.layout.view(view_id)` (`tab.rs:553`) per pane, about a million steps at 1,000 views. Skip a view whose buffer already has a target, and stop consuming once every buffer in the tab has one; use a direct path for a single-view tab. Output order, active-file rotation and cross-tab dedupe unchanged. Verify with counters on `build_search_target_from_view` and on view lookups (`tab.rs:554` has `count_view_lookup`) at 1,000 shared views, through the runtime entry point.

**Outcome (item 20).** Done. `collect_search_targets_in_tab` first finds the files of a tab, each with the view that stands for it, and then takes one snapshot per file. A tab with one view goes a direct way; any other one looks its buffers and views up in maps, and the walk through the layout stops once every buffer has been seen.
- Different from the plan: the views are not looked up one by one at all, so a tab with many different files is no longer quadratic either, only stopping early would have left that. The parameters for the views and for a search range had one value at every caller and are gone.
- Collecting the targets, µs, median of 200, two alternating launches each of the same throwaway test on both builds. "Tab" and "All" are the search scopes:

| workspace | before, Tab / All | after, Tab / All |
|---|---:|---:|
| one view | 1.0 to 1.1 / 1.3 to 1.4 | 0.4 / 0.8 |
| five views of one document | 4.0 to 4.2 / 2.5 to 2.6 | 1.1 / 1.4 to 1.5 |
| four files | 1.5 to 2.5 / 1.9 to 3.2 | 1.4 to 2.4 / 1.8 |
| 1,000 views of one document | 665 to 675 / 659 to 680 | 34 to 35 / 33 to 35 |
| 1,000 files in one tab | 1,449 to 1,452 / 1,520 to 1,534 | 547 to 548 / 636 to 637 |
| 10,000 tabs | 4.8 / 5,981 to 6,060 | 4.6 to 4.7 / 3,654 to 3,664 |

- Tests: against the old way of collecting, for one view, one document in four, seven documents in sixteen, and several buffers of one path, with each buffer first in turn; and through `collect_search_targets` that 1,000 views of one document cost one snapshot and 200 files 200, with at most one view lookup.
- Lens: no function over a limit, no clone group.

**21. Duplicate tab names cached between frames** (draft 6). `duplicate_name_counts` (`tab_strip/entries.rs:16-27`) hashes every tab name into a new map each frame, for both strip orientations; the same count is rebuilt with cloned names at `search_state/runtime.rs:203-208`. Cache a duplicate-only map in `ChromeState`, keyed by `path_index_generation` (still raised on every membership change after item 12) and a process-wide names counter. The counter is raised by a new `BufferState::set_name` (writers at `state.rs:433`, `file_controller/rename.rs:198`, `support.rs:222`), by both primary-buffer swaps (`sync_active_buffer_to` and `take_by_id`, `tab.rs:416,436`), and wherever a whole `BufferState` is replaced (`state.rs:390,412`, `tab/layout.rs:37`). A debug assertion compares the cached map with a fresh count each frame, so every UI test checks the invalidation. Do not hold a borrow of the map across mutable UI calls. Verify by alternating timing on `tab_strip_frame_rendering` and `editor_frame_typing/tabs_10000`, with unique and repeated names, warm and just-invalidated; tests for rename, Save As, close, restore, combine, split and switching the active view.

**Outcome (item 21).** Done. `ChromeState::duplicate_names` keeps the map with the key it was counted under: `path_index_generation`, which every opening, closing, combining and restoring still raises after item 12, and a count of name changes. The tab strip in both orientations and the all-tabs search ask the same place. It hands out a shared map, so nothing stays borrowed while the strip changes the app.
- Which generation: `open_files_generation` would be wrong here, since an untitled tab has a name and no file.
- `buffer/name_changes.rs` holds the count, raised by `BufferState::set_name` (rename, Save As, recovery), by both replacements of a whole buffer and by both ways another buffer takes a tab's first place. `tab/layout.rs:37` goes through those two.
- **Different from the plan:** the count is kept per thread, not for the process. All tabs belong to the thread that draws them, and a buffer changed elsewhere has to be installed there. With one count for the process, tests running side by side would raise it for each other and hide a raise that is missing.
- The debug assertion compares every kept answer with a fresh count. The library tests give 7,364 kept answers in about 150 tests, most of them frames of the whole app; the tests of streamed restores ask after every step. Each of the five raises was taken out in turn, and a test failed every time. A further test changes a name behind the count and expects the assertion.
- ms per frame at 10,000 tabs, p50, five alternating launches for the idle and renamed cases and two for the others, some with other programs busy:

| | before | after |
|---|---:|---:|
| idle, unique names | 0.41 to 0.48 | 0.20 to 0.23 |
| idle, ten tabs of each name | 0.51 to 0.55 | 0.20 to 0.21 |
| scroll | 0.43 to 0.47 | 0.22 to 0.26 |
| typing | 0.48 to 0.50 | 0.26 to 0.30 |
| the frame after a rename, unique names | 0.42 to 0.47 | 0.43 to 0.45 |
| the frame after a rename, ten of each name | 0.51 to 0.56 | 0.53 to 0.65 |

  The last row is the same count as before; in three launches each on an idle machine it is 0.52 to 0.55 before and 0.53 to 0.54 after. With 1,000 tabs a typed frame goes from 0.26 to 0.27 to 0.23 to 0.24. `prose` and `shared_views_5` are level.
- `tab_strip_frame_rendering` at 10,000 tabs, two alternating launches: its ten frames take 4.7 to 5.0 ms before and 2.8 to 2.9 after. The whole scenario takes 1.38 s of processor time before and 1.51 after: this build has the loop of `record_installed` in its slow form (item 8), seen in the symbols of the two binaries, and that is the set-up.
- Tests: rename, Save As, close, another active view, closing the active file, combining, taking apart, new tabs, a document loaded again in both ways, recovery, and a file taken out of a tab.

**22. Status bar does not rescan a single-line document each frame** (draft 7). `has_visible_control_substitutions` (`state.rs:317-325`) walks every span for a tab character when the document has one line, each frame (`status_bar/model.rs:113`), and uses the infallible iterator, which panics on an unreadable unpinned chunk and pulls every chunk into the foreground cache. Switch to the fallible iterator. Memoise tab presence only, by buffer id and document revision, held by the caller (`collect_active_status_details` takes `&ScratchpadApp`) or in `ChromeState`, not on `BufferState`; evaluate line count and artifact flags each time. Never cache a failed read as "no tab". If the last answer was "no tab" and the edit inserted none, keep it; otherwise say in the commit that one scan per edit remains. Tests: two status collections on an unchanged single-line buffer scan once; an injected read failure does not panic.

**Outcome (item 22).** Done. `ChromeState::tab_characters` keeps whether the active document holds a tab character, for one text; the line count and the known control characters are asked every time. The status bar and the Unicode submenu of the editor's context menu use it.
- **Different from the plan:** the key is the snapshot revision of item 18, not buffer id and document revision. The number of the document revision starts again when a document is loaded, so a reloaded line could have been answered for by the text it replaced; a test has that case.
- The look through the text uses the fallible iterator, which does not fill the foreground cache. A text that cannot be read counts as having no tab for that frame, is not remembered as such, and does not switch the display of control characters off, which the old way would have had to do.
- **One look per edit remains** in a document of one line. Whether an edit inserted a tab cannot be told from the revision, so an answer of "no tab" is not carried over.
- ms per frame, idle, two launches of the parent and three of this build in turn, p50: `one_line_64mib` 3.4 to 3.9 before, 0.09 to 0.10 after; `one_line_256kib` 0.10 to 0.11 before, 0.09 after. Typing in the 256 KiB line, `tabs_10000`, scroll and typing on `prose` and `store_64mib` and idle frames on a table: level.
- Tests: one look for each text, over anchors, edits, other documents and a reload with the same revision number; two status collections, one look; a lost chunk in the middle of a line, which panics with the old iterator; an injected read failure in the status bar and with control characters shown.
- **End of stage 4 against item 16.** Frames, p50 in ms, from the tables above: far jump up in 64 MiB 1.8 (p95 79) to 0.4 (p95 0.4); listed results 0.37 to 0.23, of a document in pieces 9.5 to 0.3; 10,000 tabs idle 0.41 to 0.20 and typing 0.49 to 0.26; typing in 64 MiB 0.32 to 0.27; one line of 64 MiB 3.5 to 0.09. One figure is higher, p95 of a jump into unmeasured tables (item 17). `search_target_count_ceiling` at 10,000 tabs 21.8 to 28.8 before and 19.7 to 24.5 after, `search_case_insensitive/mostly_ascii` 24.8 and 25.7, `search_one_huge_target` 5.7 to 5.8 s both ways, tab split 18 to 24 and 16 to 22, one launch each except the split, on a machine less quiet than in the morning.
- Lens at the end of the stage: no function over a limit, no clone group, `unwrap` 0, `expect` 9.

## Stage 5. Input path

**23. Undo and redo do not hash the whole document on the UI thread** (draft 15).
- `mark_dirty_after_local_edit` (`state.rs:671-691`) computes a full content digest after every history replay on a file-backed buffer, and history navigation runs it twice (`state.rs:536`, `workspace/mutation.rs:123`). Remove the duplicate call.
- **The draft's "same history node means clean" shortcut is rejected:** it can mark unsaved text as saved. Clearing history resets node ids (`document.rs:271-274`); `save/result.rs:35-41` stores the saved digest even when the user typed during the save; coalescing changes a node (`history_ops.rs:272`); `replace_from_loaded_buffer_source` copies the loaded buffer's fields and puts the old document back (`state.rs:412-418`).
- Design: store beside the digest the byte length of the text that was hashed (in `save/result.rs` that comes from the saved snapshot, not the live buffer). A different length means dirty with no hash. The same length: hash inline up to the 256 KiB bound the history panel uses; above it, mark dirty now and compare in the background, applying the answer only to the same revision, path and disk baseline.
- Route all five writers of the saved digest through one helper: `state.rs:651`, `save/result.rs:41`, `file_service.rs:276`, `file_service/observation.rs:44`, `session_store/restore.rs:158`.
- Box digest and length together in place of `disk_content_digest` (`state.rs:89`), which shrinks `BufferState`.
- Say in the commit: for a large document undone to its saved text, the dirty mark clears a moment later, and an automatic reload in that window becomes a conflict prompt. That is the safe direction.
- Verify with the step 0 bench driven through the real Ctrl+Z path (`interactions/keyboard.rs:551`); tests for undo to the saved text, same length with different text, same length after forgetting history, and an edit during an in-flight save.

**Outcome (item 23).** Done. `SavedText` (`buffer/state/saved_text.rs`) holds the digest of the text last synchronised with disk and its length, boxed; `BufferState::set_saved_text` is the one place that changes it. An undo, a redo or a history jump that ends at another length is changed without reading the text, one of the saved length is hashed at once below 256 KiB, and above that it counts as changed until `saved_text_checks.rs` has compared it on the analysis lane. An answer is taken only for the revision, path and saved digest it was asked for. One comparison runs per document; when the text moves on it stops at its next span.
- `BufferState` 848 to 832 bytes, `WorkspaceTab` 936 to 920; the bounds are lowered.
- ms per frame of alternating Ctrl+Z and Ctrl+Y, p50, two alternating launches against `0a5d89ce`: `store_64mib` 13.0 before (p95 13.2 to 13.3), 0.49 to 0.52 after (p95 0.52 to 0.55); `prose` 0.41 to 0.42 before, 0.37 after. `buffer_undo_redo_latency`, an undo and a redo with the text read from the store, 129 ms before, 0.09 after, one launch each. Typing frames on `prose`, `store_64mib` and `tabs_10000`, tab opening up to 20,000 tabs and the tab split: level.
- **What a user can see:** for a file from 256 KiB on, undone to its saved text, the mark for unsaved changes goes after the comparison, about as long after the undo as the frame took before. A change on disk noticed within that time asks instead of reloading by itself. That is the safe direction.
- Different from the plan: a session restored with unsaved edits does not know the length of its saved text, so its first undo of any length is compared; an answer of "the same" then fixes the length. A wrong length could only leave a file marked as changed, never the other way.
- Different: a history step that was prepared in the background (every jump in the History panel of a file from 256 KiB on) used to stay changed even at the saved text. It asks for the comparison too.
- **Found and fixed:** undoing an edit while its save was being written marked the file as saved, because the text was held against the file as it was before the save; the file on disk then had the edit and the tab did not. Reproduced on `0a5d89ce`. When a save ends and the text is not the one written, it is now held against what was written, which also clears the mark when the edit was redone.
- Tests, each for a short and a long text where both apply: undo and redo to the saved text, another text of the same length, a forgotten history, a comparison overtaken by an edit or by ten more steps, another path or saved text while it runs, undo and redo during a save, a jump in the history, a restored document, an unreadable text, a full lane.
- Lens: no function over a limit, no clone group, `expect` 9. Mean module locality 86.171 to 86.133.

**24. Session capture does not leave the live piece tree shared** (draft 16). `SessionBuffer::capture` takes `history_snapshot()`, which shares the live `Arc` (`session_store/model.rs:193`); `document_snapshot()` then copies the tree because of the anchors (`capture.rs:364-381`); the next keystroke copies it again through `Arc::make_mut`. For buffers that already take a document snapshot, take it once and build the history snapshot over its anchor-free tree (revision identity is preserved, `piece_tree/runtime.rs:14-22`). Reuse it in `CapturedClosedTab::capture` (`capture.rs:258-273`). A clean file-backed buffer with no history takes no snapshot today and keeps sharing as now: do not force a copy there. An unanchored document still shares after capture; say so. Verify with a test that the live tree is unshared after capture of a dirty anchored buffer, the step 0 capture-then-type bench on anchored, unanchored and fragmented documents, acknowledgement and reopen, `capture_ms` no higher.

**Outcome (item 24).** Done, with another design. A capture now copies no piece tree at all: the text and the history share the document's own. The thread that saves copies the trees of shown documents (the ones with anchors) before anything else, also when the store is busy, and hands the originals back (`SessionPersistRequest::leave_documents`). An edit or a move of the caret within that first moment still copies the tree once, as each first one after a capture did before.
- **Why not as planned.** One copy at the capture with the history over it was built and measured first. The next keystroke got cheaper, but the capture got dearer in a document broken up by many edits: 0.76 to 0.84 before, 1.5 to 1.7 ms after with cold caches, so the longest frame grew. The old way copied the live tree after every save, which as a side effect laid it out in order again for the next capture; without that the copy reads a tree scattered over the heap. With a tree in order the two captures were equal. So the copy had to leave the UI thread.
- The document in 20,000 pieces of step 0, two alternating launches against item 23, medians:

| | before | after |
|---|---:|---:|
| capture, anchored | 0.60 to 0.62 ms | 0.001 ms |
| typing after it, anchored | 0.69 to 0.83 ms | 0.13 to 0.16 ms |
| capture, unanchored | 0.04 to 0.06 ms | 0.04 to 0.06 ms |
| typing after it, unanchored | 0.62 to 0.89 ms | 0.63 to 0.87 ms |

  With cold caches, three alternating launches of throwaway builds: capture 0.77 to 0.78 ms before and 0.007 to 0.008 after, typing 0.79 to 0.87 and 0.19 to 0.21; typing before the save has made its copy 1.15 to 1.18, less than the two together before.
- An unanchored document, one that was never shown, is not copied and stays shared while it is saved.
- `capture_ms` of `file_backed_save_costs` at 10,000 files, three alternating launches on a busy machine, and `session_persist_latency`, two: level. No document there is shown.
- Tests: a capture of an open and a closed tab shares the tree until the save starts, then the text and the history stand on one copy with the same revision; a document never shown; and in the app, with the writer held, the tree is free before the save goes on, a later keystroke stays unsaved, and the restarted session has the captured text.
- Lens: no function over a limit, no clone group. Mean module locality 86.133 to 86.102.

**25. A bulk close commits once** (draft 20). `poll_close_intents` (`session_manager.rs:358-386`) takes one intent, captures and commits the whole session, then starts the next, so Close Others on 10,000 tabs is about 10,000 saves.
- Queue every target from `close_display_slots` (`tab_strip/context_menu/close.rs:52-93`) before the first poll, so the batch is one commit, not two.
- Drain only consecutive tab closes; a view close ends the batch.
- The naive loop is quadratic: `request.close_tab` removes one at a time and `add_close` rebuilds a set of all removed documents each call (`capture.rs:140-153`); `register_live` and `activity.retain` check against a `Vec` (`persist.rs:90,106`); `position_in` scans all tabs per target. Add a one-pass `close_tabs` on the request and on `TabManager` (shifting the cold map, item 1), one layout-id map per batch, and a set of removed ids.
- Record recently closed files once, keeping today's order and passing only the last `RECENTLY_CLOSED_FILE_LIMIT` unique paths (each is compared through the filesystem, `workspace/lifecycle.rs:338-348`); write settings once; cancel loading previews once. Route the no-store path through the same bulk removal.
- Keep the revision checks before and after commit: a tab edited meanwhile stays open. A failed commit keeps the whole batch open.
- Verify by closing 9,999 of 10,000 untitled and of 10,000 file-backed tabs in the app, reporting UI time, database time, commit count and tab visits, then reopening; tests for an edit during the commit, a failed commit, a mixed tab and view queue, Close All, and the paused-writer test.

**Outcome (item 25).** Done. `session_manager/closing.rs` holds the closing of tabs and views, split from `session_manager.rs`. The tab menu hands all its tabs over at once (`perform_close_tabs`), the queue gives out the tabs up to the next view as one batch, and a batch is one capture, one commit and one removal: `SessionPersistRequest::capture_without` and `add_closes`, `TabManager::close_tabs` over `remove_tabs` of item 1. A single tab goes the same way. A closing tab is captured once, as closed, and not as an open one first.
- Close Others in the new probe `close_others_*` (`workflow_probe`), ms. The parent once per row, this build two to five launches; the machine was not quiet in all of them:

| tabs | | until the last is gone, before | after | UI thread before | after | longest frame before | after | store before | after | commits before | after |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1,000 | untitled | 25,200 | 30 to 82 | 4,250 | 8 to 40 | 40 | 4 to 22 | 20,600 | 22 to 61 | 999 | 1 |
| 1,000 | files | 28,600 | 42 to 54 | 4,500 | 10 to 30 | 30 | 5 to 16 | 23,900 | 32 to 37 | 999 | 1 |
| 10,000 | untitled | 1,513 closed in 900 s | 290 to 370 | 45,000 in that time | 49 to 94 | 1,300 | 25 to 47 | | 237 to 298 | 1,513 | 1 |
| 10,000 | files | not run | 355 to 377, once 1,114 | | 70 to 101, once 219 | | 34 to 52, once 112 | | 286 to 306, once 969 | | 1 |

- Counted in `many_tabs_close_with_one_commit_in_the_order_given`: 59 of 60 tabs make one commit and 120 tab visits, one look at each tab before the commit and one after it.
- In the app on a hidden screen, with 10,000 untitled notes that were still being loaded and with 10,000 files: Close others leaves one tab within half a second of the click. After a restart the one tab is there, and closed documents reopen with their text.
- **Search of closed documents.** It is not run by closing: only a new query runs it. After the close a query looks through 9,999 documents in 0.43 s after its pause of 0.3 s, without a frame over 0.1 ms, and the close takes no longer with a query beside it. A query typed while the tabs are closing excludes them, as they were open when it was asked, and stays without them until the query changes. That was so before, for each tab; it is not changed here.
- **Loading waits for closes.** A tab of a restored session that is loaded while its close is being saved looks edited and stayed open. With one commit for thousands of tabs that window is long enough to hit many of them, so loading stops for closes and goes on after them. Without it `unloaded_tabs_close_and_stay_with_their_own_text` keeps a tab.
- **Failed saves.** A failed commit keeps the whole batch open and is told once, where each tab was tried and told on its own. The timed save waits its five seconds after it; closing again is tried at once, being asked for. A store that takes nothing more is not asked: what is still queued is kept in memory and closes.
- Removed documents are looked up in sets, in the capture and in the store: they were lists, compared with every activity, open document and closed tab, which many blank notes would have made quadratic. The acknowledged closes likewise.
- Closing one of 10,000 tabs, four alternating launches: 9.7 to 10.1 ms for the click before and 10.0 to 10.6 after, with the capture in it at 8.8 before and 8.3 after in a build that times it; 7.6 to 8.2 ms for the frame that removes the tab in both; a plain save 10.1 to 10.8 in both. The first version collected the captured tabs through a filter, which moved the growing list and made every session save 0.5 ms slower and the click 1.6; it captures by runs of tabs now.
- `session_persist_latency`, `warm_save_costs_at_ten_thousand_tabs`, tab opening up to 20,000 tabs, tab reorder, and scroll and typing frames at 10,000 tabs: level.
- Different from the plan: no layout-id map, but the sorted ids of the batch, since a batch is mostly one tab.
- Tests: an edit while the batch is committed and while it waits, a failed commit and the close after it, a store that stops taking anything with closes queued, tabs and a view and tabs again in the queue with one tab asked for twice, Close All with blank notes and with input on its way, unloaded tabs between kept ones while tabs are being loaded, and closing every subset of six tabs in a random order against closing them one by one. The paused-writer test is unchanged.
- **End of stage 5 against `0a5d89ce`,** one launch each: undo and redo at 64 MiB 13.2 to 0.55 ms a frame; scroll and typing frames on `prose`, `store_64mib` and `tabs_10000` level.
- Lens: no function over a limit, no clone group, `unwrap` 0, `expect` 9, `panic` 0. Mean module locality 86.102 to 86.029, of which the new probe is 0.05; `session_manager.rs` alone went from 17.5 to 40.

## Stage 6. Search and paste

**26. Unicode case-insensitive search without a per-window character map** (draft 17). With match-case off (the default) and any non-ASCII text or query, `find_matches_unicode_case_insensitive_impl` (`services/search/matchers.rs:232-276`) allocates a `usize` per character and re-lowercases candidate and query at every position. The 254 ms against 137 ms figure quoted in round 1 does not belong to this path (that probe runs with match-case on); the step 0 bench is the first measurement.
- ASCII query: scan bytes with `memchr2_iter`. Choose the path on the query as typed (a query of U+212A lowercases to ASCII "k"). Scan the window once for the Kelvin sign and fall back to the general path only if it is present.
- Do not call the existing ASCII matcher as it is: its whole-word check is byte-based (`matchers/ascii.rs:62`) and would accept "foo" inside "fooé". Use `WholeWordMatcher::allows_byte_range`.
- Both matchers report overlapping matches; keep that (no `memmem`). `ByteToCharCursor::byte_range` advances to the match end (`matchers.rs:127-132`) and panics on the next overlapping match: advance to the start only and compute the end as start plus the query's character count.
- General path: lowercase the query once, keep today's window of exactly as many characters as the query (so "i" plus a combining dot does not start matching "İ"), per-character lowercase, no whole-string conversion.
- Differential tests against the old matcher: U+212A as text and as query, İ, ß, Σ and ς, "aa" in "éaaa", whole word beside accented letters, CJK, emoji, result limits, cancellation.

**Outcome (item 26).** Done. An ASCII query goes over the bytes with the matcher ASCII text already had (`find_ascii_case_insensitive_matches`, which now takes the whole-word check and the counting of characters as a parameter); only a window that holds a Kelvin sign, for a query with a "k", and a query that is not ASCII take the general way, which compares character by character without a map of the text.
- `search_speed`, 1 MiB, five alternating launches against `2e077c15`:

| without match-case | before | after |
|---|---:|---:|
| ASCII query, ASCII text | 181 to 188 µs | 176 to 182 µs |
| ASCII query, mostly ASCII | 24.3 to 24.6 ms | 0.32 to 0.33 ms |
| ASCII query, other scripts | 21.9 to 22.2 ms | 0.19 ms |
| Cyrillic query, ASCII text | 35.9 to 36.4 ms | 1.75 ms |
| Cyrillic query, mostly ASCII | 35.9 to 36.1 ms | 1.97 to 1.98 ms |
| Cyrillic query, other scripts | 27.1 to 27.2 ms | 6.9 to 7.0 ms |

- Through the app, three alternating launches: one file of 256 MiB beside 15 small ones 5.4 to 5.5 s before and 0.024 s after (0.032 in one launch), 10,000 files whose first 1,250 have no match 154 to 162 ms before and 16 to 17 after, the first result 123 to 132 ms before and 9.6 to 9.9 after.
- **Different from the plan: the search with match-case was touched too.** Its source was unchanged at first, but the compiler no longer built it into its callers and it got slower, by 3 % in a text with a match on every line and by a third for file names. The functions concerned are now marked for it, and the finder of the query is made once for a search instead of once for each text. File names, 10,000: 452 to 466 µs before and 242 to 253 after when all match, 427 to 428 and 181 to 183 when none does. The other cases with match-case are level; 1 MiB with 20,000 matches reads 144 to 148 µs before and 148 to 149 after. `search_file_size_ceiling` and `search_target_count_ceiling` are level.
- **Search of closed documents.** It uses this matcher, through `search_target_prefix`, on one thread of its own. `closed_search_timing` over 4,096 documents, 512 MiB, three alternating launches: with ASCII text 0.70 to 0.74 s before and 0.69 to 0.79 after, with an accent on every 16th line 12.7 to 13.2 s before and 0.66 to 0.72 after. `build_a_closed_store` can make such a store now.
- The panic on overlapping matches the plan expected could not happen in the old code: what `byte_range` was given never overlapped. The new caller moves its cursor to the start of a match only.
- An empty query finds nothing. It used to match at every character of a text that is not ASCII and to panic in one that is; the app never asks for one.
- Tests: the old matcher, kept in the tests, against both ways, over the cases above and 20,000 random texts of letters with a special case, each with whole words, every kind of limit; that no other character has an ASCII letter as its lower case; cancellation; and through the windows of a document of several chunks, for one and four threads and for the list of the closed documents, against the matches in the whole text.
- Lens: no function over a limit, no clone group. Mean module locality 86.029, as before.

**27. Search workers claim targets as they free up** (draft 18, first part). `process_search_targets_parallel` (`worker/processing.rs:166-226`) cuts targets into one contiguous block per worker, so everything the user sees first comes from one worker. Keep the targets in one slice and let each worker claim the next index from an atomic counter, borrowing the target. Ordering, limits, cancellation and the bounded reorder backlog unchanged. Put the claim loop in its own function. Measure this alone: `search_speed` all-tabs, `search_target_count_ceiling`, `profile_search_all_tabs`, and the two step 0 search fixtures; record first rendered result, finish, thread count, RSS, cancellation and limit parity.

**Outcome (item 27).** Done. `SharedSearch` is what the threads of one search share: the request, and the number of the next file that none has taken. A thread claims files until none is left or the search ends. Results are still put in order by the collecting thread, which borrows the files too, as do the serial path and the preview over the result limit.
- Measured alone, against item 26, with the same number of threads (one for each file, up to 8). Search workflows, five alternating launches, ms:

| | before | after |
|---|---:|---:|
| `search_late_first_match`, first result | 9.5 to 10.6 | 4.5 to 4.7 |
| the same, first drawn | 13.3 to 14.1 | 8.4 to 8.6 |
| the same, finished | 16.4 to 17.4 | 11.8 to 12.6 |
| `search_one_huge_target`, first result | 20.6 to 21.2 | 20.7 to 21.6 |
| the same, finished | 23.4 to 24.1 | 23.6 to 24.6 |

- `search_target_count_ceiling`, three alternating launches of three repeats: 100 files 2.6 to 3.8 ms before and 2.6 to 3.1 after, 1,000 files 3.5 to 4.2 and 3.5 to 3.8, 10,000 files 16.1 to 21.7 and 12.2 to 18.6. `profile_search_all_tabs` level at 0.03 s, `search_speed` level in one launch; it does not go through the threads. Peak memory 182 MiB before and 175 to 180 after for 10,000 files, 297 and 299 to 301 for the huge one.
- Two changes make the gain. The claiming alone, measured with a build that still copies the list of files, brings the first result from 9.1 to 10.5 ms to 6.6 to 7.1 and the finish from 15.4 to 16.8 to 14.0 to 14.6; the rest (5.2 to 5.4 and 12.5 to 12.9 in the same five launches) is that copy, which every search with a result limit, the default, made for a preview it seldom needs. There is one list now.
- A huge first file still holds back the results after it, since they are shown in order. That is item 28.
- **Item 2 is kept.** The first file that cannot be read stops the others at their next claim and ends the search with its error; a new query is noticed at each claim and inside a file as before. The tests of item 2 with 12 files side by side pass unchanged.
- **Search of closed documents:** the claim loop does not apply. It runs on one thread, in the order the documents were closed, over 16 documents at a time that it asks of the store, and stops at 2,000 matches.
- Tests: one thread alone searches every file, takes up where others are, and stops at a replaced query. Order, partial results, limits and cancellation had tests.
- Two tests of the editor failed now and then because they read a count of layouts that other tests raise. It was so before; they count their own now, in a commit before this one.
- Lens: no function over a limit, no clone group, mean module locality 86.029.

**28. One huge target among small ones uses the idle workers** (draft 18, second part; conditional). A target of at least four fragments is searched with full intra-document parallelism, one such cohort at a time, guarded with `try_lock`: if the lock is taken, that target runs on one thread, so a second huge file never blocks a worker or delays cancellation. One reviewer warns this can oversubscribe cores and slow medium files. Merge only if the skewed fixture improves and the uniform sets do not regress; otherwise drop and record.

**Outcome (item 28).** Kept, with a stricter condition than the plan's. A file is searched by several threads when it is longer than one thread's even share of all the text to search (`longest_for_one_thread`), and never below four windows. One file at a time, taken with `try_lock`: a second long file goes on with its one thread and waits for nothing.
- **The plan's condition was built first and fails its own test.** With every file of four windows allowed, 64 files of 4 MiB, the new case `search_medium_targets`, got slower in five alternating launches: finished in 8.7 to 9.1 ms before and 9.7 to 10.6 after, the first result 1.9 to 2.7 against 2.1 to 4.4. The reviewer who warned of it was right: where every thread has files of its own, a second set of threads only gets in the way. With the even share as the bound no such file qualifies.
- As kept, against item 27, alternating launches, ms. The word that is not ASCII takes the slower matcher of item 26 and was measured with a throwaway build that could switch the item off, three launches each:

| | before | after |
|---|---:|---:|
| one file of 256 MiB beside 15 small ones, finished | 23.2 to 24.6 | 16.1 to 16.8 |
| the same, a word that is not ASCII | 627 to 636 | 174 to 176 |
| 64 files of 4 MiB, finished | 8.5 to 9.1 | 8.7 to 9.5 |
| the same, a word that is not ASCII | 101 to 107 | 98 to 102 |
| 10,000 files, finished | 12.1 to 13.5 | 11.8 to 13.4 |

- `search_target_count_ceiling`, three launches: level at 100, 1,000 and 10,000 files.
- With fewer processors, by `taskset`. Eight: the long file 23.0 to 23.7 before and 18.8 to 19.9 after, with the slower matcher 626 to 628 and 252 to 260. **Four: 22.6 to 23.3 before and 23.6 to 24.6 after,** since the fast matcher is then limited by memory and not by threads; with the slower matcher 626 to 631 and 511 to 523. The medium files are level in both.
- While a long file is searched up to 15 threads work instead of 8; peak memory 295 to 301 MiB before and 300 to 306 after.
- Tests: the bound for equal files and for short ones; a long file while another has the threads; a long file, first and last among short ones, with all matches in order, over the result limit, and with an unreadable chunk at its start, middle and end, which ends the search with its error.
- Lens: no function over a limit, no clone group, mean module locality 86.024.

**29. Bulk paste counts and normalises once** (draft 14). On a 128 MiB paste the character count runs at `state/preparation.rs:96`, `document/reference_edits.rs:118` and `piece_tree/storage.rs:590` (unused on this path, `edit.rs:58-60`), and at `preparation.rs:163` when `next` is `None`; the text is normalised twice (`preparation.rs:81`, `reference_edits.rs:116`), which for a CRLF document rewrites into a new string each time (`inspection.rs:23-36`).
- `insert_with_source` already returns the inserted character count, summed from pieces built in parallel (`edit.rs:92-107`), and `reference_edits.rs:125-126` discards it. Use it for the history span, the cursor after the edit and `changes`. The cursor is computed before the history entry is recorded (`preparation.rs:161-167`); keep that order.
- Pass the normalised text through instead of normalising again. The two passes read different settings (`format.preferred_line_ending_style()` and `content.preferred_line_ending`): assert they agree or set one from the other. Other callers of `replace_char_ranges_with_source` keep their pass. Preserve lazy normalisation and table escaping.
- Not doing: "allocate full chunks directly" (`String::new()` does not allocate and the next `push_str` reserves once), and an ASCII test before counting a whole paste (it adds a pass when the text is not ASCII). Use the ASCII shortcut only where `is_ascii` is already computed (`chunk_store/mod.rs:45-54`, `readers.rs:374-377`).
- Verify by wall clock: `production_paste` (248 ms against a 150 ms gate today), `paste_size_ceiling`, `paste_stress_latency`, allocation bytes, peak RSS; tests for CRLF into LF and LF into CRLF, multibyte seams, descending edits, undo and reopen.

**Outcome (item 29).** Done, all of it; each part takes a pass over the whole text away. The premise is weaker than written: at 128 MiB `production_paste` published in 94 to 126 ms before this item, inside its gate of 150.
- `TextDocument::replace_with_prepared_text` takes text whose line endings are already right and gives back how many characters each replacement inserted, as the pieces counted them. The caret, the moved positions of other views and the history use that; the caret is still known before the history entry is made. The buffer that added text goes into no longer counts it; history text, which needs the count, counts for itself.
- The one normalisation uses the line ending of the document, which decided the result before, because it was the last of the two. That it is the one of the format is a debug assertion, which no test trips. Every other caller of `replace_char_ranges_with_source` normalises as before.
- 128 MiB pasted through the app, alternating launches against item 28. Both builds run in one of two states, told apart by their peak memory of about 305 and 370 MiB, so the states are given apart. Twelve launches after a first set of five for LF, three for CR LF:

| | before | after |
|---|---:|---:|
| LF document, published, 370 MiB | 115 to 126 ms | 95 to 104 ms |
| LF document, published, 305 MiB | 94 ms | 74 to 78 ms |
| CR LF document, published | 284 to 294 ms | 196 to 206 ms |
| CR LF document, peak memory | 431 MiB | 303 MiB |

- `paste_size_ceiling`, five launches of three repeats: 8 MiB 13 to 23 ms before and 12 to 19 after, 64 MiB 40 to 71 and 31 to 57, 128 MiB 73 to 124 and 56 to 105. Allocated bytes of the LF paste are level at 842 MiB. The longest frame is level at 5 to 6 ms.
- **One bench reads higher and is not this code.** `paste_metadata_phase` 162 to 165 ms before and 175 to 177 after, and `paste_stress_latency`, which contains it, 185 to 188 and 195 to 197. It reads the finished text, runs the same source and the same 3.366 billion instructions in both builds, and over ten kept builds of this plan it reads anything from 155 to 175 ms. The inspection inside a real paste is level (13 ms, CR LF 51 to 55 and 54 to 55). `paste_insert_phase` 23 ms before, 20.5 after. Typing, scroll and undo frames are level.
- **A paste in the first moment after a session capture** (item 24) costs nothing more. A bulk paste always works on a copy of the document on another thread, which copies the piece tree whether a save shares it or not. In a throwaway test with 128 MiB into the document of 20,000 pieces, five rounds after the first: prepared in 45 to 50 ms with the tree free and 48 to 51 with the capture held (69 to 73 and 70 to 72 before this item); in the window queueing takes 2 µs and installing 1.3 ms with the tree free, where the old tree is dropped, and 0.005 with it held.
- Tests: text with LF and CR LF into documents with either, long and short, several replacements from the end to the start with one that only deletes, characters of two to four bytes, with a caret given and without: the text, the caret, the counts, undo, redo, and the same after saving and reopening.
- Lens: no function over a limit, no clone group, `unwrap` 0, `expect` 9, `panic` 0. Mean module locality 86.024 to 85.994, from one more dependency each in the document's replace files.
- **End of stage 6 against `2e077c15`,** one launch each: one huge file among small ones 5,497 to 17 ms, 10,000 files with a late first match 155 to 12.5 ms, scroll, typing, undo and idle frames on `prose`, `store_64mib`, `tabs_10000` and the results list level. The search of 1 GiB took 106 to 122 ms in every launch of the stage; the launch of 2.4 to 2.8 s seen in item 7 did not come back.

## Stage 7. Housekeeping

**30. Prune dead entries from the chunk store's restored map** (draft 27). `Core.restored` (`chunk_store/mod.rs:107,561-594`) holds a `Weak<Chunk>` per restored chunk and is never pruned; each dead entry also pins the chunk's allocation. Retain live entries once per idle sweep, **after** `live_row_ids` has dropped the `handles` lock (`:635`): `restored()` locks `restored` then `handles`, so pruning inside the `handles` section inverts the order and can deadlock. Shrink the map when it is mostly empty. Extend `reference_tests.rs:279` with many distinct rows, live reuse and map capacity.

**Outcome (item 30).** Done. `ChunkStoreHandle::forget_unused_restored` drops the entries whose handle nobody uses and gives back the room of a map that is less than a quarter full. The database thread calls it when a sweep of the unreferenced rows is finished, which is after each save and every five seconds.
- **The map grew without end, faster than the plan says.** Every reading of a document has an owner of its own, and the owner is part of the key, so no entry of an earlier reading is ever found again. Closing leaves one entry for each document, and each new query of the search of closed documents, which is newer than the plan, left one more for every closed document. The new workflow `restored_handles` of `workflow_probe` (in a commit before this one) restores 10,000 untitled tabs, loads them, closes all but one and runs three queries. Three alternating launches, all alike in the entries:

| | entries before | room before | entries after | room after | process memory before | after |
|---|---:|---:|---:|---:|---:|---:|
| restored and loaded | 10,000 | 14,336 | 10,000 | 14,336 | 295 to 296 MiB | 298 MiB |
| closed, at once | 10,000 | 14,336 | 9,096 to 10,000 | 14,212 to 14,336 | 373 to 374 | 376 to 386 |
| closed, 7 s later | 10,000 | 14,336 | 1 | 7 | 373 to 374 | 376 to 386 |
| three queries | 39,997 | 57,344 | 29,998 | 57,344 | 418 to 420 | 421 to 432 |
| 7 s later | 39,997 | 57,344 | 1 | 7 | 418 to 420 | 421 to 432 |

- **The memory of the process does not show it at this size.** 10,000 entries are about 1 MB, less than two launches differ, and the allocator keeps what is freed. With 60 queries instead of 3, a throwaway build that can switch the item off, two alternating launches each: 609,940 entries and 1,262 to 1,263 MB with it off, 70,000 at the most and 1,223 to 1,225 MB with it on. So about 40 MB.
- **What holds the rest was found on the way and is not changed.** Those 60 queries make the process grow by more than 800 MB. It is the scan cache: a search of closed documents puts every text it reads there, and since each reading makes new handles none is found again (6 hits before the queries and 6 after them, 614 MB of text held). It is bounded, by an eighth of the free memory and at most 2 GiB, and goes under memory pressure.
- **Lock order,** by reading every place that takes either lock. `restored` is taken in `restored`, `forget_unused_restored` and `restored_observation` (`chunk_store/mod.rs`); `handles` in `seal`, `restored`, `live_row_ids` and `Chunk::for_owner` (the same file) and in `publish` and `copy_live` of `rebind.rs`. Only `restored` holds both, `restored` first. The other holders of `handles` take no other lock inside it: `live_row_ids` upgrades and filters, the rest push or copy. The sweep calls `forget_unused_restored` after `live_row_ids` has returned. No text is dropped inside the lock either, since the map holds weak references. Calling it inside `live_row_ids` was tried: the new test with two threads stops, as the plan says it would.
- **Not on the UI thread.** The sweep runs on the database thread. The lock is wanted there too, by the reading of documents, and otherwise only by the binding of a document to the new store after a session reset. Timed in a throwaway build at 10,000 loaded tabs: 0.02 to 0.11 ms when all entries are in use, 0.9 ms to drop 10,000, 1.8 ms to drop 30,000; `live_row_ids`, which each step of a sweep already ran, takes 2 to 3 ms.
- **A tab being loaded loses nothing.** Its handles are in use from the moment they are made, and an entry without a user could not give one back anyway. Several sweeps ran in the middle of the restore of 10,000 tabs (at 4,276 and 8,866 entries) and dropped none.
- One launch each at 10,000 tabs: restore 11.3 s until the last tab is loaded before and after, longest frame 1.8 and 1.6 ms, files 12.0 and 11.9 s; Close Others 306 and 298 ms, with a search beside it 359 and 301.
- Tests: 500 texts read twice, where the sweep drops the entries of the reading that was let go only at its end, gives every handle in use back as it was, gives back the room when three are left, and reads a forgotten one again; and restoring and sweeping on two threads.
- Lens: no function over a limit, no clone group, `unwrap` 0, `expect` 9, `panic` 0. Mean module locality 85.994 to 85.982, all of it from the probe.

**31. Newline scan in line lookup uses memchr on ASCII pieces** (draft 23, optional part). `scan_piece_for_line_lookup` (`support/lookup.rs:119-137`) walks one character at a time; with long lines the 64-newline samples do not help and one lookup can walk 256 KiB. Its own commit with its own measurement, on a new fixture with 8 KiB lines, ASCII and mixed. Check `docs/fredbuf-performance-experiments.md:134` first. Drop if it does not measure faster.

**Outcome (item 31).** Kept, for text with other characters too. `docs/fredbuf-performance-experiments.md:134` had not tried it: that experiment built the index of every 64th line start, and rejected only building it at once. Nothing there searches the rest of the way by line breaks.
- `find_line_between_newlines` finds the line breaks in the bytes and then counts the characters before the line and in it: their number of bytes in an ASCII piece, a count of the characters in any other. The plan had ASCII pieces only, but the count is fast enough to be worth it in both.
- **Short lines are still walked character by character,** where a piece has fewer than 16 characters per line. Looking for each break costs more than the walk there: without this bound the lookups among lines of one letter, the existing bench, took 158 to 160 µs instead of 84 to 88. The two are equal at about 8 characters.
- 1,024 lookups in 4 MiB, on the new bench `long_line_lookup_latency` (in a commit before this one) and the existing ones, three alternating launches; the lengths between with a throwaway bench, two launches:

| | before | after |
|---|---:|---:|
| lines of 8 KiB, ASCII | 86.0 to 86.2 ms | 1.32 to 1.36 ms |
| lines of 8 KiB, mixed | 89.5 to 90.4 ms | 5.24 to 5.28 ms |
| lines of 16 characters, ASCII | 0.39 ms | 0.16 ms |
| lines of 64 characters, ASCII | 1.35 ms | 0.21 to 0.22 ms |
| lines of 64 bytes in Chinese | 0.92 to 0.94 ms | 0.28 ms |
| `dense_line_lookup_latency`, lines of one letter | 89.9 to 90.3 µs | 91.0 to 91.3 µs |
| `reverse_character_walk_latency` | 48.9 µs | 48.8 to 49.3 µs |

- The new way is a function of its own that is never built into its caller. Built into it, it made the dense case 5 % slower (94.6 to 98.3 µs against 89.3 to 92.8 in four launches); apart, that is 91.0 to 92.8 µs.
- `viewport_extraction_latency` 1 to 3 % faster, `scroll_stress_latency`, scroll, typing and jump frames on `prose`, `store_64mib`, `shared_views_5`, `tabs_10000` and one long line level or up to 5 % faster, two alternating launches. With the text of `prose` in lines of 8 KiB, a throwaway fixture, frames take 7 to 11 % less: scroll 244 to 227 µs, typing 280 to 249.
- **One case reads higher and is not this code.** `editor_frame_undo_redo/prose` 354 to 358 µs before and 395 to 403 after, `store_64mib` 483 to 486 and 531 to 535. `0a5d89ce` and item 29 read 404 to 419 too. All of the difference is in the function that builds the index of line starts, which is unchanged and runs 3.9 million instructions a frame in every build: it is fast where the linker puts it at one alignment (item 30) and slow at another (item 29 and this one have the same). A whole frame runs 2.7 % fewer instructions than before.
- `line_index_at_offset`, the way back from a character to its line, walks the same way and is not changed.
- Tests: lines of 0 to 1,500 characters on both sides of the bound, with ASCII, accented and mixed letters and either line ending, in few and many repeats, before and after edits that cut a line, against the lines of the text as a string.
- Lens: no function over a limit, no clone group. Mean module locality 85.982, as before.

## End of plan

24 December 2026. Items 0 to 13 and 15 to 31 are done, 8a with them. **Item 14 is dropped,** by its own condition. Not started: the two items below the cut line and the six deferred ones, both listed below. Items 23 to 31 are on the branch `perf-quality-2026-12-24`, on top of `0a5d89ce`; the earlier ones are part of that commit.

**The branch at `2f4ac45c` against `0a5d89ce`.** A row that names a number of launches is from that many alternating ones, any other from one launch, where a range is that of its repeats.

| | `0a5d89ce` | branch |
|---|---:|---:|
| scroll frame, `prose`, two launches | 192 to 197 µs | 191 to 193 µs |
| the same, `store_64mib` | 465 to 473 µs | 462 to 467 µs |
| the same, `tabs_10000` | 224 to 225 µs | 225 µs |
| typing frame, `prose`, two launches | 226 to 230 µs | 220 to 222 µs |
| the same, `store_64mib` | 269 to 273 µs | 264 to 270 µs |
| the same, `tabs_10000` | 265 to 267 µs | 263 to 266 µs |
| selection drag frame, `prose`, two launches | 207 to 209 µs | 199 µs |
| the same, `store_64mib` | 287 to 290 µs | 280 to 283 µs |
| the same, `tabs_10000` | 255 to 259 µs | 251 to 253 µs |
| idle frame, `tabs_10000`, two launches | 198 to 200 µs | 199 to 200 µs |
| undo and redo frame, `prose`, two launches | 409 to 411 µs | 410 µs |
| the same, `store_64mib` | 13.0 to 13.1 ms | 0.53 ms |
| `tab_strip_frame_rendering`, 10,000 tabs, three launches | 1,513 to 1,533 ms | 1,382 to 1,394 ms |
| 1 GiB file, first visible, three launches | 8.5 to 12.3 ms | 8.7 to 11.4 ms |
| 1 GiB file, searched, three launches | 107 to 114 ms | 105 to 112 ms |
| 10,000 files searched | 16 to 22 ms | 14 to 18 ms |
| a huge file among small ones, no match-case, finished | 5,404 ms | 16.4 ms |
| 10,000 files whose first 1,250 have no match, finished | 156 ms | 13 ms |
| 10,000 tabs opened, three launches | 12.8 to 14.6 ms | 13.0 to 14.3 ms |
| 1,000 views | 0.06 to 0.07 ms | 0.06 to 0.07 ms |
| tab split, 10,000 tabs, three launches | 13.1 to 13.4 ms | 13.0 to 13.1 ms |
| tab combine, 10,000 tabs, three launches | 0.43 to 0.46 ms | 0.45 to 0.46 ms |
| 128 MiB pasted, LF document, three launches | 97 to 125 ms | 99 to 101 ms |
| 128 MiB pasted, CR LF document, three launches | 294 to 303 ms | 201 to 215 ms |
| save of 10,000 tabs, nothing changed, five launches | 78 to 79 ms | 78 to 79 ms |
| first save of 10,000 files, four launches | 944 to 971 ms | 943 to 969 ms |
| restore of 10,000 tabs, five launches | 253 to 255 ms | 253 to 258 ms |
| restore through the app, last of 10,000 tabs loaded | 11.3 s | 11.3 s |

The other frame cases, tables, search results, long lines and resizing among them, were run once and are level or better. Part of that run stood beside another bench, so the rows above were taken again alone.

Close Others has no figure for `0a5d89ce` here, because its probe is newer: 25 s for 1,000 tabs before item 25, 0.03 s now.

**Figures that are higher on the branch.** No commit was found that makes the program itself slower; three benches read a few percent higher for good.
- `dense_line_lookup_latency` 84 to 85 before and 92 to 93 µs after, five alternating launches, 8 ns a lookup. It came with `caf60c74`, which changes the bench and no other code; item 31 adds about 1 µs to it. The frames that use the lookup are level or faster.
- `search_active_file_size` at 1 MiB 146 to 147 and 149 to 150 µs, at 128 KiB 17.8 to 17.9 and 18.3 to 18.6, three alternating launches. Over all kept builds of the branch it reads 144 to 153 µs, 148 to 153 at items 23 and 24, which did not touch the search, and 144 at item 25. Item 26 changed this code, but the bench runs the same 3.65 to 3.69 million instructions a search in all of them.
- `editor_frame_idle/search_results_20000_pieces` 295 to 297 and 300 to 301 µs, three alternating launches; 292 to 303 over the kept builds, with one launch of 319.
- Higher in the one launch and not in alternating ones: loading 64 MiB to 2 GiB, the 128 MiB paste with its save, the first save of 10,000 files, `tab_reorder_latency`, `snapshot_shared_fragmented_edit_latency`, and the restore and save of 100 and 1,000 tabs. The first two write much to the disk and vary by a factor of two to three in both builds.
- **`paste_metadata_phase` is not slower on the branch.** Five alternating launches: 174 to 176 ms at `0a5d89ce`, 157 to 165 at item 28, 174 to 179 at item 29 and 156 to 157 now. `paste_stress_latency`, which contains it, 197 to 199, 180 to 187, 195 to 200 and 177 to 178. So item 29 read as `0a5d89ce` does, item 28 was the low one, and items 30 and 31, which do not touch that code, brought it down again. It is where the linker puts the code.

**Gates.** The full test suite passes, 1,522 tests; Clippy with the tests is clean; Linux and Windows compile. No function of the project is over a lens limit, there is no clone group, `unwrap` 0 of 0, `expect` 9 of 10, `panic` 0 of 3. The lens gate is still red for the three reasons it was: mean module locality (86.27 at the baseline, 85.98 now, against 97), the three design reviews, and the missing licence. Windows code was compiled and never run.

**Open points for the owner.**
- **The search of closed documents fills memory with text it never uses again,** found in item 30. Every query keeps the text of all documents it reads in the scan cache, up to an eighth of the free memory and at most 2 GiB: 60 queries over 10,000 documents of 1 KiB, 800 MB. The likely fix is small, not to keep texts read for that search, but it is a change of its own.
- Whether to do the two items below the cut line, and whether bounded windows for files without line breaks come back, as one reviewer proposed after items 2 and 26.
- The design reviews: those of the path identity files are out of date since items 10 and 11, and the Windows watcher has an open defect that needs a Windows machine (see Deferred).
- The licence, which the lens asks for.
- Item 28 on four processors: a search with one long file takes 1 ms longer with the fast matcher and 110 ms less with the slow one.
- Seen on the way and left: `line_index_at_offset` still walks long lines character by character (item 31); a count of line endings queued before a change of encoding can bring the old encoding back (item 19, not reproduced); the rows of the tab order submenu have no accessible name (item 6); a far jump sideways in one very long line may show an empty frame (item 17).
- Some tests stop at time limits when the machine is busy: reads of stored text give up after 250 ms. In this stage it hit two tests of `lifecycle_tests::streamed` in one full run; they passed alone and in the later runs.

## Below the cut line

Only after everything above is merged and clean.

- **Cursor maps moved, not cloned** (draft 8). `layout/display_text.rs:282-287` clones both maps when only one of control-character display or replace preview supplies one. It needs a new `editor_frames` fixture with one of them on, or its verification shows nothing.
- **Bulk edit dispatch without walking every tab** (draft 21). `background_io/preparation.rs:7` walks all tabs each frame while a preparation is pending. Cheaper design than the draft's worklist: keep the ids found by the last walk, check the active tab each frame, and walk everything only when a producer sets a flag; set the flag in `queue_history_navigation`.

## Deferred, with reasons

- **Reuse the display snapshot on a layout cache hit** (draft 9). The draft design cannot work: the snapshot is taken out of the view before every frame (`editor_area/tile.rs:284-297`), and a pointer comparison can match a freed galley's reused address. The saving is about a microsecond per frame. A separate idea from the review is worth its own look later: holding the snapshot as `Arc<DisplaySnapshot>` would shrink `EditorViewState` by about 80 bytes.
- **Bounded search windows on newline-free files.** Real: one 1 GiB line still becomes one owned string. Large, and match parity across forced seams is hard to prove. Item 26 removes the worst part (8 bytes per character). One reviewer would bring it back after items 2 and 26.
- **Reuse captures of unchanged tabs.** About 1 KB per idle tab, and a stale capture loses data. Measure `capture_ms` again after items 24 and 25.
- **Cut owned UTF-8 originals from their source slice.** No latency claim, and a changed cut point alters persisted spans.
- **Fair, bounded wait for Windows directory watches.** Cannot be built or measured on this machine and the file is under design review. Recorded as an open defect: failed waits and re-arms are silently ignored (`crates/windows_file_watch/src/lib.rs:181-240`).
- **Chunked storage for Markdown fence entries.** Medium risk in `splice` and `move_split`; the gain is budget headroom for a second very large Markdown document.

## Known gaps this plan does not close

- Every session save resolves every open file's path on the database thread (`document_rows.rs:84-88`), about 30 ms per save at 10,000 files by estimate. Items 13 and 14 depend on the fresh value. Measure it with the file-backed fixture.
- The watcher resolves every watched parent directory on the UI thread every 5 s and on each generation change (`app_state/file_watch.rs:86-123`). Fine for files in one folder; untested with one directory per file.
- Session loading collects all shells before delivering the first (`session_store/restore.rs:76`). Record the first callback separately in the restore probe.
- The default search path (match-case off, ASCII text) anchors on the query's first byte (`matchers/ascii.rs:53`), so a common first letter gives a candidate every few bytes. Unmeasured until step 0.
- A single-line 1 GiB file is still scanned once per edit for a tab character (item 22). Tracking tab presence in the background metadata scan is the full fix.
- Module locality (mean about 93 against 97) is the largest remaining lens gap and is an architecture programme, not a commit.
