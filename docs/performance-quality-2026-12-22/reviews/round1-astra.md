# [Scratchpad review at f37d4fb1](/tmp/claude-1000/-home-laufan-Projects-scratchpad/61648b96-a8b0-4e51-8f33-479cbf7401a2/scratchpad/round1-astra.md)

Ranked by user impact and confidence. Each item is one independent commit. Evidence comes from source and the existing read-only lens database. Gains are estimates of work removed. I measured no new timings.

## 1. Install streamed session tabs incrementally · Both · Large

**Evidence and impact.** [Restore delivery](/home/laufan/Projects/scratchpad/src/app/app_state/background_io.rs:480) appends each shell, then checks every installed buffer for conflicts. [Append](/home/laufan/Projects/scratchpad/src/app/domain/tab_manager.rs:120) deduplicates and reindexes the entire prefix. [Deduplication](/home/laufan/Projects/scratchpad/src/app/domain/tab.rs:171) clones the accumulated path set per tab and checks distinct spellings against earlier owners. Each [comparison](/home/laufan/Projects/scratchpad/src/app/path_identity.rs:133) resolves both paths again. Even 10,000 pathless tabs imply about 50 million tab visits for index construction alone. Distinct file paths can cause cubic pair comparisons across all prefixes.

**Change.** Check only the incoming tab against the existing path index and a small set of owners accepted within that tab. Keep exact duplicate pruning, fresh alias verification and recovery of independently edited aliases. Apply [conflict handling](/home/laufan/Projects/scratchpad/src/app/app_state/workspace/restore_conflict.rs:6) to the accepted tab before indexing it once. Record the saved position and cold payload only for admitted tabs. Keep the final saved-order reconciliation and full validation.

**Gain and risk.** Linear append/index work for pathless sessions and at most quadratic alias comparisons across ordinary file-backed appends. The chief risks are losing an alias, misaligning cold payloads after a rejected tab and changing focus.

**Verify.** Drive 1k and 10k shells through the actual background result handler. Count index visits and comparisons, time first visible and last shell, and check saved order, dirty missing files, hard links, retargeted symlinks, cancellation and reopen. Keep the store-only restore probes as controls.

## 2. Make failed searches finish with an error · Quality · Large

**Evidence and impact.** [Search reads](/home/laufan/Projects/scratchpad/src/app/app_state/search_state/fragments.rs:43) discard I/O errors at lines 43, 137 and 413. The [serial worker](/home/laufan/Projects/scratchpad/src/app/app_state/search_state/worker/processing.rs:69) can return no final result for a current request. The parallel path at lines 220–225 and 245–255 can finish a partial prefix as Ready or NoMatches because it rejects a stale flag only when the generation also changed. This can leave search spinning or make incomplete results available for replacement.

**Change.** Carry distinct cancellation, limit and read-failure outcomes through target, batch and overflow scans. Return the first current-generation failure with target and cause, discard partial matches and send one terminal error. Keep stale generations silent. Cover [window planning](/home/laufan/Projects/scratchpad/src/app/domain/buffer/snapshot.rs:212) too. It uses infallible line reads despite the [pinned loader requirement](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/text_cache.rs:68). Use fallible boundary reads and preserve the background cache policy.

**Gain and risk.** Correct completion and safe replacement eligibility. Carry error data only on failure. Extra reads during planning or blocked workers during cancellation are the main risks.

**Verify.** Inject an unreadable first, middle and overflow chunk with one and multiple workers. Assert one error, cleared partials, disabled Replace All, successful next query and silent cancellation. Compare search_speed, 1 GiB read counts, cache residency and first response.

## 3. Reuse duplicate tab names across unchanged frames · Performance · Medium

**Evidence and impact.** Both [strip orientations](/home/laufan/Projects/scratchpad/src/app/ui/tab_strip/entries.rs:12) allocate a tab-count-sized map, hash every primary name and extract duplicates on every draw. Commit 392dc114 eliminated most string copies but retained the scan. Typing with 10,000 tabs still pays for 10,000 names per strip pass.

**Change.** Keep one lazily rebuilt duplicate-only map in workspace chrome. Invalidate on membership or primary-name changes, including rename, Save As, restore, recovery, combine/split and [primary-buffer swaps](/home/laufan/Projects/scratchpad/src/app/domain/tab.rs:406). Reuse the existing borrowed counter on misses. Share the result with cells, overflow and drag ghost. Path generation alone cannot describe every primary swap.

**Gain and risk.** A warm strip skips the workspace scan and temporary map. Duplicate strings persist until invalidation. A missed mutation produces stale folder suffixes.

**Verify.** Compare against fresh counts after randomized mutations and check both orientations and the drag ghost. Measure warm and first changed frames with editor_frames, the 10k tab-strip resource case, allocations and retained bytes for unique and duplicate-heavy names.

## 4. Bound search windows on newline-free files · Both · Large

**Evidence and impact.** [DocumentChunks](/home/laufan/Projects/scratchpad/src/app/domain/buffer/snapshot.rs:245) advances a nominal window to the next line boundary, which [can be the range end](/home/laufan/Projects/scratchpad/src/app/domain/buffer/snapshot.rs:212). [Multi-piece reads](/home/laufan/Projects/scratchpad/src/app/domain/buffer/snapshot.rs:183) then concatenate the window. One 1 GiB line can become a single owned string before matching or cancellation. The [Unicode insensitive matcher](/home/laufan/Projects/scratchpad/src/app/services/search/matchers.rs:232) also allocates a usize per character.

**Change.** Preserve ordinary line-aligned windows and the existing eight-window worker cohort. Limit forward newline lookahead to one additional core width. For an overlong line, process bounded consecutive cores with the existing query-dependent context. Carry the prior matcher restart position through forced seams, including zero-width regex advancement and assertion context. Use the same seam logic for overflow previews. Filtering by start alone cannot preserve greedy non-overlap on repeated text.

**Gain and risk.** Temporary storage scales with window and pattern size instead of line length. Forced seams add matcher restarts and may reduce parallelism on pathological lines. Match parity is the release condition.

**Verify.** Compare exact ranges with contiguous matching on smaller repeated, Unicode, whole-word, anchored, zero-width and selection fixtures across seams. Run 1 GiB single-line and ordinary multiline capacity cases, recording maximum window, peak RSS, faults, cancellation time and completion. This extends the lazy planner retained in November.

## 5. Dispatch bulk edits by buffer ID · Both · Medium

**Evidence and impact.** [Polling](/home/laufan/Projects/scratchpad/src/app/app_state/background_io.rs:183) checks the active buffer or a pending flag. [Dispatch](/home/laufan/Projects/scratchpad/src/app/app_state/background_io/preparation.rs:7) walks every tab and buffer while that flag is set. [Taking the request](/home/laufan/Projects/scratchpad/src/app/domain/buffer/state/preparation.rs:405) empties a mutex slot but leaves preparation set until completion. A 128 MiB paste can repeat the scan and lock for many frames. [History navigation](/home/laufan/Projects/scratchpad/src/app/app_state/workspace/mutation.rs:139) can also queue without following focus.

**Change.** Register newly queued IDs at editor and command boundaries in an app-owned worklist. Resolve through the existing buffer index, dispatch once and retain only full-queue retries. Track accepted work through pending actions and completion wakeups. Preserve idle and exit checks for accepted input.

**Gain and risk.** Work follows new requests and retries. No extra field per buffer. Missing a producer could strand an edit.

**Verify.** Count visits during a deliberately delayed paste in 10k tabs. Test immediate tab switch, unfocused history, full and disconnected lanes, retry, close and exit. Compare promise_latency, production paste publication and idle frame costs.

## 6. Give Windows directory watches a fair, bounded wait · Both · Medium

**Evidence and impact.** The [Windows loop](/home/laufan/Projects/scratchpad/crates/windows_file_watch/src/lib.rs:181) checks commands between sweeps. [Each group of 64](/home/laufan/Projects/scratchpad/crates/windows_file_watch/src/lib.rs:216) allocates a handle vector and can wait 50 ms. At 10,000 directories, 157 idle waits total 7.85 seconds before the next command check. A continuously signalled early group can starve later ones. Failed waits and rearming are silently ignored.

**Change.** Build handle batches when subscriptions change. For multiple batches, rotate the starting group, use one bounded blocking wait per sweep and poll the others with zero timeout. Check commands between batches. Report failed waits and rearms through WatchError, retire invalid handles and retry with backoff. Preserve single-thread ownership and the existing small-set wait.

**Gain and risk.** Removes repeated handle allocations and cumulative sleeps. More zero-timeout calls may raise idle CPU. Bound the polling cadence and measure it.

**Verify.** Extend [Windows tests](/home/laufan/Projects/scratchpad/crates/windows_file_watch/src/tests.rs:41) with a deterministic fake wait for 157 groups, a hot first group, failures and Stop. On Windows check real last-group delivery, reconfiguration, handle leaks, idle CPU and event latency.

## 7. Build one search snapshot per distinct file before worker submission · Performance · Medium

**Evidence and impact.** [Target collection](/home/laufan/Projects/scratchpad/src/app/app_state/search_state/runtime.rs:289) resolves each pane ID through a [linear lookup](/home/laufan/Projects/scratchpad/src/app/domain/tab.rs:553), then chains all views again. [The helper](/home/laufan/Projects/scratchpad/src/app/app_state/search_state/helpers.rs:69) builds a snapshot and labels before deduplicating. [Anchored snapshots](/home/laufan/Projects/scratchpad/src/app/domain/buffer/snapshot.rs:45) clone the tree without anchors. A normal 1,000-view shared file can therefore trigger 2,000 target constructions for one result.

**Change.** Use a direct single-view path and a temporary view-ID lookup for larger layouts. Select the first representative per borrowed file identity in pane order, including fallback views. Preserve the existing storage-order output and active-file rotation. Materialize labels, paths and snapshots only for winners.

**Gain and risk.** Removes quadratic view lookup and redundant snapshots without persistent per-view storage. Representative selection and output order are separate invariants.

**Verify.** Extend the [existing deduplication test](/home/laufan/Projects/scratchpad/src/app/app_state/search_state/helpers.rs:217) to count snapshot builds and view lookups through the runtime entry point. Check split order, active rotation and selection. Compare search_speed first response, 1,000 anchored views and 10k single-view targets.

## 8. Cut owned UTF-8 originals directly from their source slice · Performance · Medium

**Evidence and impact.** [Utf8Chunks](/home/laufan/Projects/scratchpad/src/app/services/chunk_store/import.rs:72) compacts unread bytes, zero-fills scratch, reads into it and copies the cut body. The [capture](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/storage/persistence.rs:125) and [adoption](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/storage/adopt.rs:54) callers already have a valid str. [November cycle 1](/home/laufan/Projects/scratchpad/docs/performance-2026-11-07/cycle1.md:3) right-sized scratch but kept those copies.

**Change.** Factor out the FastCDC cut calculation. For valid in-memory strings, present the same at-most-256-KiB prefix, retreat to a UTF-8 boundary and advance a borrowed slice. Allocate one owned body only when adopted or reachable. Leave streaming Read validation, cancellation and store admission unchanged.

**Gain and risk.** Removes scratch allocation, refill and compaction from these callers. No durable-latency claim. A changed cut could reduce deduplication or alter persisted spans.

**Verify.** Compare every cut and body with the streaming iterator on empty, threshold, randomized multibyte and split-codepoint inputs. Test unreachable ranges, adoption and FULL reopen. Compare 10k first-save allocation bytes, native latency, peak RSS and streaming import controls.

## 9. Move cursor maps into the editor context · Performance · Small

**Evidence and impact.** [Galley construction](/home/laufan/Projects/scratchpad/src/app/ui/editor_content/native_editor/layout.rs:101) builds mappings before checking the layout cache. [Composition](/home/laufan/Projects/scratchpad/src/app/ui/editor_content/native_editor/layout/display_text.rs:282) clones both usize vectors whenever only control characters or only replacement preview supplies a map. Warm frames pay too.

**Change.** Pass the two map fields by value while borrowing their separate text fields. Return a sole map directly. Keep the existing composition for two maps and the unmapped fast path.

**Gain and risk.** Saves two allocations and roughly 16 bytes copied per mapped source character on 64-bit when lengths are similar. No cache growth. Reversing composition would break cursor and selection mapping.

**Verify.** Check all four combinations with CRLF markers, Unicode, growing and shrinking replacements, hit testing and selections. Compare warm editor_frames allocation bytes and frame time with both features off and individually enabled.

## 10. Separate piece selection from span construction · Quality · Medium

**Evidence and impact.** [PieceTreeSlice::next_with](/home/laufan/Projects/scratchpad/src/app/domain/buffer/piece_tree/slice.rs:105) combines iteration, loading, clipping and test byte metadata. The existing database gives hotspot 75.49 and cognitive 12 against 70 and 11. The pinned iterator at line 167 also uses expect on a loader that cannot return an error.

**Change.** Extract an inline next-overlap helper returning the piece, absolute start and local bounds. Give that descriptor a span constructor retaining the whole-piece return before byte conversion and the ASCII shortcut. The pinned iterator can construct directly. Fallible and resident iterators map their own load results through the same constructor. Preserve advancement on a resident miss and terminal failure for the fallible iterator.

**Gain and risk.** Removes one expect and separates the lens offender without extra reads, allocation or dynamic dispatch. Inlining and boundary arithmetic need verification.

**Verify.** Check empty ranges, exact seams, multibyte clipping, byte spans, a missing resident middle piece and a failed second read. Compare search, scroll and paste instruction counts and native latency. Rerun Rust Quality Lens for all extracted functions and clone groups.

## Checked and left alone

The [chunk cache](/home/laufan/Projects/scratchpad/src/app/services/chunk_store/cache.rs:36) maintains global and owner order with reference-model coverage. [Markdown table lookup](/home/laufan/Projects/scratchpad/src/app/domain/markdown/table_locator/cache.rs:41) uses partition points and tracks charged bytes. [Partial search publication](/home/laufan/Projects/scratchpad/src/app/app_state/search_state/worker/processing.rs:316) already grows geometrically. I found no reason to reverse those choices or retry the rejected second Turso connection or eager line samples.

**Limits.** This was a read-only review. I ran no builds, tests, probes or fresh lens measurements and could not verify Windows timing, hardware limits or current promise compliance. The database may lag HEAD. For every commit, compare interleaved native runs and both lenses, including unchanged workloads. Check allocation traffic, RSS, page faults and the five existing struct-size bounds alongside instruction counts.
