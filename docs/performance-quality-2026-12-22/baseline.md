# Baseline for the plan of 22 December 2026

Taken on 22 and 23 December 2026 at commit 29deadeb, whose product code is that of f37d4fb1: the commits between add tests, probes and benches only. NixOS, Linux 6.18, 16 hardware threads, 58 GiB of memory, `/tmp` on the NVMe disk.

**Every figure is from one fast pass:** one launch of each probe or bench. Repeats inside a launch are shown where the probe makes them. No compiler ran during any figure given here; a browser and the desktop were open. A difference of a few percent from a figure here means nothing until alternating launches agree.

The binaries are kept in `target/perf-quality-2026-12-22/item0/` on the machine that took these figures. `target/perf-quality-2026-12-22/save-binaries.sh <name>` builds and keeps the same set for another commit, so before and after can be launched in turn. Commands below start with `P=target/perf-quality-2026-12-22/item0` and run inside the dev shell. Run a kept Criterion binary with `--bench`, or it only checks that its cases run.

## What stands out

- **Opening files is quadratic, and it is the path comparisons.** 1,000 distinct files cost 1.5 million `CanonicalPathKey::compare` calls on the streamed path and 1.0 million as cold shells, each with two canonicalizations and an identity check. That is the count the plan set as confirmation that `a3519a46` is the Many Files regression.
- **Restoring a session of open files is cubic, and worse than opening them.** 200 file tabs take 47 s of UI-thread time to restore; 1,000 do not finish in 120 s (448 shells installed) and one frame lasted 50 s. 1,000 untitled tabs take 0.2 s. The plan had no figure for this.
- **The first save of open files is quadratic on the database thread.** 1,000 files take 6.6 s, 10,000 take 661 s, nearly all in the content phase, which holds the path release of items 13 and 14. Untitled tabs take 1.3 s for 10,000.
- **Search with match-case off is about 90 times slower as soon as a text holds one non-ASCII character:** 18.6 ms against 0.20 ms for 1 MiB (item 26). One 256 MiB file with such characters among 15 small ones takes 4.3 s to its first and last result.
- **The paste is inside its gate here.** The plan quotes 248 ms against 150 ms for `production_paste`; publication took 132 ms at 128 MiB. Into a CR LF document it took 290 ms.
- **Undo in a 64 MiB file costs a full hash each time:** a 14 ms frame with the app's scan cache holding the text, about 70 ms per step when the text comes from the store.

## Lens

`../rust-quality-lens/target/release/rqlens measure static --config rqlens.toml`, then `rqlens check --fail-on limits --config rqlens.toml`, which exits 1. The list is every row over a limit, from `target/analysis/lens.db`. The commits of item 0 add none.

**Does the gate count inline tests (item 8a)?** Yes, with wider limits: they warn at the project limits and block above hotspot 105, cognitive 16 or effort 150,000. Of the functions below, one blocks: `profile_retained_history_timeline` (hotspot 141.0, cognitive 22). The other inline-test rows are warnings. The mean module locality score of project code, 86.27 against 97, is a limit the gate fails too.

```text
== hotspots (score>70, cyclomatic>20, cognitive>11): class, path, function, score, cyclomatic, cognitive
project | src/app/domain/buffer/piece_tree/slice.rs | next_with | 75.5 | 10 | 12
project | src/app/domain/buffer/piece_tree/support/lookup.rs | line_lookup_in_leaves | 79.9 | 8 | 15
project | src/app/shortcut_keymap.rs | definition | 108.3 | 45 | 1
inline_tests | src/app/app_state/background_io/tests.rs | typing_keeps_one_encoding_check_per_buffer_and_checks_the_latest_revision | 67.7 | 6 | 12
inline_tests | src/app/app_state/lifecycle_tests/retained.rs | startup_external_changes_keep_one_document_and_dirty_conflicts_keep_the_path | 68.8 | 7 | 12
inline_tests | src/app/domain/buffer/document/tests.rs | keystrokes_group_into_undo_entries | 80.9 | 12 | 11
inline_tests | src/app/domain/buffer/document/tests/replay_model.rs | profile_edit_tree_navigation_and_capture | 73.0 | 7 | 13
inline_tests | src/app/domain/markdown/tests/index_shift.rs | moving_edit_sites_and_batches_in_flight_match_a_reference | 77.4 | 7 | 13
inline_tests | src/app/domain/markdown/tests/table_locator.rs | the_byte_cap_counts_only_the_line_breaks_that_are_there | 83.7 | 6 | 15
inline_tests | src/app/services/chunk_store/cache.rs | indexed_cache_matches_reference_lru_under_touches_and_budget_changes | 84.7 | 8 | 16
inline_tests | src/app/services/search.rs | matcher_matrix_preserves_ranges_limits_and_compiled_search | 71.2 | 6 | 10
inline_tests | src/app/services/session_store/database/test_fixture.rs | validate | 73.8 | 12 | 6
inline_tests | src/app/ui/dialogs/text_history/tests/performance.rs | profile_retained_history_timeline | 141.0 | 11 | 22
inline_tests | src/app/ui/dialogs/text_history/tests/redraw.rs | distant_history_edits_stay_visible_while_history_or_scrubber_keeps_focus | 67.4 | 7 | 12
inline_tests | src/app/ui/dialogs/text_history/timeline/tests.rs | assert_edit_presentation | 53.9 | 11 | 12
inline_tests | src/app/ui/editor_content/native_editor/table_tests/budget.rs | adjacent_tables | 63.5 | 6 | 13
inline_tests | src/app/ui/editor_content/native_editor/table_tests/commands.rs | every_command_at_the_edges | 79.3 | 7 | 14
inline_tests | src/app/ui/editor_content/native_editor/table_tests/exits.rs | fixtures | 65.1 | 6 | 14
inline_tests | src/app/ui/editor_content/native_editor/table_tests/geometry.rs | wide_tables_keep_check_4_geometry_at_every_scale | 84.3 | 6 | 16
inline_tests | src/app/ui/settings/tests.rs | both_previews_are_right_aligned_and_vertically_centered_without_clipping | 87.9 | 6 | 16
inline_tests | src/app/ui/settings/tests.rs | controls_share_right_edge_and_sliders_align_within_their_groups | 78.6 | 7 | 11
inline_tests | src/app/ui/settings/tests/resolved_appearance.rs | large_settings_fonts_fit_narrow_and_wide_layouts | 82.2 | 6 | 13
inline_tests | src/app/ui/settings/tests/typography.rs | labels_tabs_and_both_previews_share_the_configured_font | 81.0 | 8 | 12
inline_tests | src/profile/editor_frames/tests.rs | table_fixtures_draw_a_grid_at_the_caps | 76.8 | 7 | 13
inline_tests | src/profile/editor_frames/tests.rs | the_wide_table_fixture_widens_the_canvas_and_scrolls_sideways | 83.7 | 7 | 15
== halstead effort over 100000
inline_tests | src/app/domain/markdown/tests/edit_log.rs | app::domain::markdown::tests::edit_log::run_every_edit_kind | 109926.0
inline_tests | src/app/services/chunk_store/cache.rs | app::services::chunk_store::cache::tests::indexed_cache_matches_reference_lru_under_touches_and_budget_changes | 129735.0
inline_tests | src/app/services/search.rs | app::services::search::tests::matcher_matrix_preserves_ranges_limits_and_compiled_search | 119409.0
inline_tests | src/app/services/session_store/restore/tests.rs | app::services::session_store::restore::tests::streaming_restores_active_first_preserves_cold_payloads_and_honors_cancellation | 142683.0
inline_tests | src/app/ui/dialogs/text_history/tests/performance.rs | app::ui::dialogs::text_history::tests::performance::profile_retained_history_timeline | 139882.0
inline_tests | src/app/ui/editor_area/tile/context_menu/zoom/tests.rs | app::ui::editor_area::tile::context_menu::zoom::tests::zoom_menu_targets_clicked_pane_and_stays_open_for_repeated_adjustments | 100170.0
inline_tests | src/app/ui/editor_content/native_editor/table_tests/commands.rs | app::ui::editor_content::native_editor::table_tests::commands::every_command_at_the_edges | 107521.0
inline_tests | src/app/ui/settings/tests.rs | app::ui::settings::tests::controls_share_right_edge_and_sliders_align_within_their_groups | 114050.0
== ast clones
project | 4775faa4 | src/app/ui/dialogs/status_history/list.rs | 248 | 255 | severity_icon
project | 4775faa4 | src/app/ui/editor_area/tile/scroll_input.rs | 16 | 25 | scrollbar_policy_from_egui
project | 49b746f9 | src/app/domain/buffer/analysis/line_endings.rs | 16 | 24 | label
project | 49b746f9 | src/app/ui/tab_strip/context_menu/menu_ui.rs | 254 | 262 | tab_order_mode_label
project | 512cccb2 | crates/windows_file_identity/src/lib.rs | 13 | 17 | same_file
project | 512cccb2 | src/app/platform/file_identity.rs | 9 | 13 | same_file
project | 8e4d30ba | src/app/domain/panes.rs | 153 | 158 | leaf_view_id
project | 8e4d30ba | src/app/domain/panes/split.rs | 227 | 232 | split_axis
project | b3540835 | src/app/services/background_io/dispatcher.rs | 169 | 175 | lane_name
project | b3540835 | src/app/ui/dialogs/status_history/model.rs | 105 | 111 | severity_name
project | c6e9c975 | src/app/fonts.rs | 34 | 41 | label
project | c6e9c975 | src/app/services/settings_store/model.rs | 166 | 173 | label
project | c6e9c975 | src/app/ui/dialogs/status_history/model.rs | 127 | 134 | empty_message
inline_tests | 1f46cd9a | src/app/domain/buffer/analysis/tests.rs | 104 | 108 | encoding_label_names_known_windows_ansi_encoding
inline_tests | 1f46cd9a | src/app/domain/buffer/analysis/tests.rs | 111 | 118 | format_warning_text_combines_format_warnings
inline_tests | 68c4b845 | src/app/services/search/matchers/word_boundary.rs | 106 | 113 | unicode_whole_word_treats_letters_digits_and_underscore_as_word_characters
inline_tests | 68c4b845 | src/app/services/search/matchers/word_boundary.rs | 125 | 132 | unicode_byte_range_whole_word_checks_adjacent_scalars
== policy
rust.design.required-review | 0 | 3 | 0 | exceeded
rust.project.license | 0 |  | 0 | incomplete
rust.reliability.expect | 10 | 19 | 73 | exceeded
rust.reliability.panic | 3 | 0 | 4 | passed
rust.reliability.unwrap | 0 | 14 | 93 | exceeded
rust.safety.missing-safety-docs | 0 | 0 | 0 | passed
rust.safety.undocumented-unsafe | 0 | 0 | 0 | passed
```

## Path work of opening many files

`$P/lib_tests path_work --ignored --nocapture` (from source: `cargo test --release --lib path_work -- --ignored --nocapture`)

| path | files | compares | canonicalized | identity checks | filesystem probes | ms |
|---|---:|---:|---:|---:|---:|---:|
| streamed | 200 | 59900 | 121200 | 59900 | 360800 | 486 |
| streamed | 1000 | 1499500 | 3006000 | 1499500 | 9004000 | 11488 |
| cold shells | 200 | 39800 | 80600 | 39800 | 239800 | 334 |
| cold shells | 1000 | 999000 | 2003000 | 999000 | 5999000 | 7623 |

Filesystem probes count one per canonicalization and two opens and two stats per identity check. The time includes reading the files.

## Capacity probe

`$P/capacity_probe --scenario <scenario>`, three repeats in one launch. Limits: 300 s for the two many-file scenarios, 600 s for the others.

| scenario | size | repeat | ms | peak RSS |
|---|---:|---:|---:|---:|
| `many_file_first_visible_ceiling` | 2048 | 0 | 18978.46 | 71 MiB |
| `many_file_first_visible_ceiling` | 2048 | 1 | 19012.09 | 95 MiB |
| `many_file_first_visible_ceiling` | 2048 | 2 | 19047.57 | 98 MiB |
| `many_file_background_hydration_ceiling` | 2048 | 0 | 38721.43 | 71 MiB |
| `many_file_background_hydration_ceiling` | 2048 | 1 | 38574.52 | 97 MiB |
| `many_file_background_hydration_ceiling` | 2048 | 2 | 40018.88 | 97 MiB |
| `tab_count_ceiling` | 32 | 0 | 0.03 | 12 MiB |
| `tab_count_ceiling` | 32 | 1 | 0.02 | 12 MiB |
| `tab_count_ceiling` | 32 | 2 | 0.02 | 12 MiB |
| `tab_count_ceiling` | 512 | 0 | 0.61 | 38 MiB |
| `tab_count_ceiling` | 512 | 1 | 0.47 | 38 MiB |
| `tab_count_ceiling` | 512 | 2 | 0.51 | 38 MiB |
| `tab_count_ceiling` | 4096 | 0 | 5.98 | 234 MiB |
| `tab_count_ceiling` | 4096 | 1 | 4.61 | 234 MiB |
| `tab_count_ceiling` | 4096 | 2 | 5.25 | 234 MiB |
| `tab_count_ceiling` | 10000 | 0 | 11.4 | 556 MiB |
| `tab_count_ceiling` | 10000 | 1 | 11.32 | 556 MiB |
| `tab_count_ceiling` | 10000 | 2 | 11.51 | 556 MiB |
| `tab_count_ceiling` | 20000 | 0 | 21.96 | 1103 MiB |
| `tab_count_ceiling` | 20000 | 1 | 22.19 | 1103 MiB |
| `tab_count_ceiling` | 20000 | 2 | 22.3 | 1103 MiB |
| `paste_size_ceiling` | 8388608 | 0 | 17.18 | 61 MiB |
| `paste_size_ceiling` | 8388608 | 1 | 12.24 | 66 MiB |
| `paste_size_ceiling` | 8388608 | 2 | 12.29 | 67 MiB |
| `paste_size_ceiling` | 67108864 | 0 | 69.04 | 195 MiB |
| `paste_size_ceiling` | 67108864 | 1 | 62.97 | 251 MiB |
| `paste_size_ceiling` | 67108864 | 2 | 40.39 | 251 MiB |
| `paste_size_ceiling` | 134217728 | 0 | 126.5 | 444 MiB |
| `paste_size_ceiling` | 134217728 | 1 | 120.97 | 573 MiB |
| `paste_size_ceiling` | 134217728 | 2 | 118.37 | 576 MiB |
| `search_target_count_ceiling` | 100 | 0 | 3.07 | 41 MiB |
| `search_target_count_ceiling` | 100 | 1 | 2.74 | 42 MiB |
| `search_target_count_ceiling` | 100 | 2 | 2.75 | 42 MiB |
| `search_target_count_ceiling` | 1000 | 0 | 4.48 | 55 MiB |
| `search_target_count_ceiling` | 1000 | 1 | 4.21 | 56 MiB |
| `search_target_count_ceiling` | 1000 | 2 | 4.28 | 57 MiB |
| `search_target_count_ceiling` | 10000 | 0 | 24.45 | 188 MiB |
| `search_target_count_ceiling` | 10000 | 1 | 20.3 | 206 MiB |
| `search_target_count_ceiling` | 10000 | 2 | 21.74 | 219 MiB |
| `search_file_size_ceiling` | 1048576 | 0 | 1.02 | 34 MiB |
| `search_file_size_ceiling` | 1048576 | 1 | 0.45 | 34 MiB |
| `search_file_size_ceiling` | 1048576 | 2 | 0.37 | 34 MiB |
| `search_file_size_ceiling` | 67108864 | 0 | 52.88 | 113 MiB |
| `search_file_size_ceiling` | 67108864 | 1 | 15.92 | 114 MiB |
| `search_file_size_ceiling` | 67108864 | 2 | 15.61 | 114 MiB |
| `search_file_size_ceiling` | 268435456 | 0 | 201.34 | 378 MiB |
| `search_file_size_ceiling` | 268435456 | 1 | 66.81 | 378 MiB |
| `search_file_size_ceiling` | 268435456 | 2 | 65.83 | 379 MiB |
| `search_file_size_ceiling` | 1073741824 | 0 | 824.87 | 1415 MiB |
| `search_file_size_ceiling` | 1073741824 | 1 | 280.32 | 1416 MiB |
| `search_file_size_ceiling` | 1073741824 | 2 | 283.51 | 1416 MiB |
| `many_file_first_visible_ceiling` | 10000 | | timed out at 300 s for the scenario | |
| `many_file_background_hydration_ceiling` | 10000 | | timed out at 300 s for the scenario | |

`many_file_*` at 2,048 files opens cold shells. The 10,000 and 50,000 steps were not reached or not finished.

## Resource probe

`$P/resource_probe --scenario <scenario>`. The four `session` and `startup` scenarios ran in one launch. Limit 600 s.

| scenario | size | ms | allocated | peak live heap |
|---|---:|---:|---:|---:|
| `many_file_lazy_open_tracking` | 1000 | 14281.66 | 606 MiB | 9 MiB |
| `many_file_lazy_open_tracking` | 2048 | 38734.26 | 1677 MiB | 29 MiB |
| `tab_count_resource_tracking` | 128 | 1.46 | 1 MiB | 7 MiB |
| `tab_count_resource_tracking` | 512 | 5.95 | 4 MiB | 27 MiB |
| `tab_count_resource_tracking` | 4096 | 45.8 | 29 MiB | 219 MiB |
| `tab_count_resource_tracking` | 10000 | 109.18 | 70 MiB | 536 MiB |
| `tab_split_targeted` | 128 | 0.17 | 0 MiB | 7 MiB |
| `tab_split_targeted` | 512 | 0.74 | 1 MiB | 27 MiB |
| `tab_split_targeted` | 4096 | 5.78 | 9 MiB | 219 MiB |
| `tab_split_targeted` | 10000 | 14.44 | 21 MiB | 536 MiB |
| `tab_combine_targeted` | 128 | 0.01 | 0 MiB | 7 MiB |
| `tab_combine_targeted` | 512 | 0.02 | 0 MiB | 27 MiB |
| `tab_combine_targeted` | 4096 | 0.48 | 0 MiB | 219 MiB |
| `tab_combine_targeted` | 10000 | 0.93 | 0 MiB | 536 MiB |
| `tab_strip_frame_rendering` | 128 | 17.98 | 10 MiB | 2 MiB |
| `tab_strip_frame_rendering` | 1000 | 33.14 | 17 MiB | 9 MiB |
| `tab_strip_frame_rendering` | 10000 | 1623.94 | 89 MiB | 73 MiB |
| `production_paste` | 67108864 | 399.95 | 431 MiB | 132 MiB |
| `production_paste` | 134217728 | 726.83 | 845 MiB | 261 MiB |
| `session_persist_cost` | 100 | 30.59 | 27 MiB | 4 MiB |
| `session_steady_persist_cost` | 100 | 1.89 | 1 MiB | 4 MiB |
| `session_restore_cost` | 100 | 3.54 | 4 MiB | 5 MiB |
| `startup_visible_restore_cost` | 100 | 4.6 | 2 MiB | 5 MiB |
| `session_persist_cost` | 1000 | 130.82 | 172 MiB | 22 MiB |
| `session_steady_persist_cost` | 1000 | 7.8 | 8 MiB | 23 MiB |
| `session_restore_cost` | 1000 | 26.1 | 33 MiB | 29 MiB |
| `startup_visible_restore_cost` | 1000 | 5.82 | 2 MiB | 21 MiB |
| `session_persist_cost` | 10000 | 1310.3 | 1699 MiB | 175 MiB |
| `session_steady_persist_cost` | 10000 | 104.85 | 71 MiB | 168 MiB |
| `session_restore_cost` | 10000 | 287.71 | 342 MiB | 240 MiB |
| `startup_visible_restore_cost` | 10000 | 19.36 | 2 MiB | 142 MiB |
| `many_file_lazy_open_tracking` | 10000 | timed out at 600 s | | |

- `many_file_lazy_open_tracking` waits at most 30 s and fails a run that is not finished, but one batch of cold shells is applied in a single call that nothing interrupts, so 2,048 files finish late rather than fail.
- `tab_strip_frame_rendering` is the whole scenario; per frame it is 0.26 ms, 0.27 ms and 0.50 ms at 128, 1,000 and 10,000 tabs.
- `production_paste` is the whole workflow with the flush. Publication, which the gate judges, took 70.3 ms at 64 MiB and 132.2 ms at 128 MiB.

## App workflows

`$P/workflow_probe restore_<fixture> --tabs <n> --limit-s 120`, `$P/workflow_probe search_one_huge_target search_late_first_match` and `$P/workflow_probe paste_crlf`. Outer limit 300 s. Times are in ms after the app started; UI thread and longest frame are the app's logic passes, which apply the background results, without drawing.

| restored session | tabs | UI thread | longest frame | first visible | last shell | last tab loaded |
|---|---:|---:|---:|---:|---:|---:|
| untitled | 1000 | 200.1 | 4.7 | 29.4 | 89.9 | 1303 |
| untitled | 10000 | 36446.5 | 131.8 | 155.3 | 7307.8 | 59266.7 |
| files | 200 | 46885 | 7719.9 | 3198.9 | 12534.1 | 49901.7 |
| files_hard_linked | 200 | 44773.2 | 7728.6 | 3274.7 | 12624.2 | 47845.1 |
| files | 1000 | 133081.8 | 50091 | 3191.6 | not in 120 s | not in 120 s |
| files_hard_linked | 1000 | 131475.6 | 49970.5 | 3119.6 | not in 120 s | not in 120 s |
| files | 10000 | no result in 300 s | | | | |
| files_hard_linked | 10000 | no result in 300 s | | | | |

| search | dispatch | first result | first rendered | completion | CPU |
|---|---:|---:|---:|---:|---:|
| `search_one_huge_target` | 0.35 | 4339.04 | 4341.75 | 4341.76 | 9430 |
| `search_late_first_match` | 8.41 | 97.98 | 103.07 | 136.05 | 1110 |

`paste_crlf`, 128 MiB: publication 289.6 ms, longest frame 5.6 ms.

`$P/profile_search_all_tabs` (the plan's `profile_search_all_tabs`): 0.19 s for the process, 32,520 matches.

## Saving open files

`$P/session_save_profile file_backed --ignored --nocapture --test-threads 1` (from source: `cargo test --release --test session_save_profile -- --ignored --nocapture`), ms. Limit 900 s for both tests: the 10,000-file hard-linked fixture and `warm_save_costs_at_ten_thousand_tabs` were not reached.

| files | set | save | total | capture | prepare | content | rows |
|---:|---|---|---:|---:|---:|---:|---:|
| 1000 | Distinct | first-save | 6567.822 | 2.827 | 35.851 | 6427.153 | 22.317 |
| 1000 | Distinct | unchanged | 10.799 | 1.151 | 9.034 | 0.000 | 0.000 |
| 1000 | Distinct | type-in-one-file | 32.628 | 1.022 | 7.477 | 14.227 | 7.436 |
| 1000 | HardLinked | first-save | 6481.300 | 1.021 | 34.718 | 6403.774 | 21.116 |
| 1000 | HardLinked | unchanged | 10.846 | 1.194 | 9.035 | 0.000 | 0.000 |
| 1000 | HardLinked | type-in-one-file | 28.048 | 0.965 | 7.654 | 14.320 | 3.662 |
| 10000 | Distinct | first-save | 661051.793 | 32.440 | 424.514 | 660361.571 | 184.639 |
| 10000 | Distinct | unchanged | 121.958 | 13.641 | 93.184 | 0.000 | 0.000 |
| 10000 | Distinct | type-in-one-file | 304.024 | 11.297 | 90.927 | 147.788 | 13.774 |

## `search_speed`

`$P/search_speed --bench`. The 32-target completion and one-target first response were noisy.

| case | time | low | high |
|---|---:|---:|---:|
| `search_active_file_size/16384` | 2.8832 µs | 2.8049 µs | 2.9706 µs |
| `search_active_file_size/131072` | 20.082 µs | 19.980 µs | 20.253 µs |
| `search_active_file_size/1048576` | 163.37 µs | 162.15 µs | 164.81 µs |
| `search_current_files_completion/1` | 2.7561 µs | 2.6853 µs | 2.8073 µs |
| `search_current_files_completion/8` | 21.426 µs | 21.344 µs | 21.555 µs |
| `search_current_files_completion/32` | 89.645 µs | 89.221 µs | 90.101 µs |
| `search_current_files_first_response/1` | 2.7019 µs | 2.6857 µs | 2.7294 µs |
| `search_current_files_first_response/8` | 2.7301 µs | 2.7119 µs | 2.7754 µs |
| `search_current_files_first_response/32` | 2.6604 µs | 2.6492 µs | 2.6763 µs |
| `search_all_tabs_completion/1` | 2.7528 µs | 2.7368 µs | 2.7846 µs |
| `search_all_tabs_completion/8` | 21.750 µs | 21.504 µs | 22.078 µs |
| `search_all_tabs_completion/32` | 162.47 µs | 140.63 µs | 172.14 µs |
| `search_all_tabs_first_response/1` | 5.2092 µs | 4.3674 µs | 6.1336 µs |
| `search_all_tabs_first_response/8` | 3.0105 µs | 2.9969 µs | 3.0281 µs |
| `search_all_tabs_first_response/32` | 2.8571 µs | 2.8270 µs | 2.8788 µs |
| `search_file_names_hit/10000` | 508.10 µs | 499.87 µs | 513.91 µs |
| `search_file_names_miss/10000` | 476.11 µs | 473.08 µs | 481.31 µs |
| `search_case_insensitive/ascii` | 202.95 µs | 200.82 µs | 206.17 µs |
| `search_case_insensitive/mostly_ascii` | 18.634 ms | 18.581 ms | 18.747 ms |
| `search_case_insensitive/non_ascii` | 15.457 ms | 15.334 ms | 15.570 ms |
| `search_case_insensitive_non_ascii_query/ascii` | 26.360 ms | 26.275 ms | 26.457 ms |
| `search_case_insensitive_non_ascii_query/mostly_ascii` | 26.374 ms | 26.305 ms | 26.496 ms |
| `search_case_insensitive_non_ascii_query/non_ascii` | 21.030 ms | 21.022 ms | 21.038 ms |

## `promise_latency`

`$P/promise_latency --bench`, the second of two passes (a compiler ran during the first, whose figures agree but for the session and capture cases, which vary by a third).

| case | time | low | high |
|---|---:|---:|---:|
| `tab_reorder_latency/1000` | 19.648 µs | 19.627 µs | 19.693 µs |
| `tab_reorder_latency/10000` | 259.22 µs | 255.19 µs | 264.14 µs |
| `paste_stress_latency/134217728` | 214.54 ms | 207.92 ms | 222.17 ms |
| `paste_insert_phase/134217728` | 28.691 ms | 28.088 ms | 29.378 ms |
| `paste_metadata_phase/134217728` | 171.24 ms | 169.05 ms | 173.58 ms |
| `snapshot_shared_edit_latency/16777216` | 129.78 µs | 127.42 µs | 133.89 µs |
| `snapshot_shared_fragmented_edit_latency/20000` | 839.62 µs | 807.18 µs | 901.33 µs |
| `dense_line_lookup_latency/4194304` | 92.072 µs | 91.833 µs | 92.432 µs |
| `reverse_character_walk_latency/8192` | 60.932 µs | 60.464 µs | 61.556 µs |
| `fragmented_tree_edit_latency/20000` | 14.242 µs | 10.808 µs | 17.319 µs |
| `large_paste_undo_latency/16777216` | 8.2185 µs | 8.0541 µs | 8.5322 µs |
| `buffer_undo_redo_latency/67108864` | 138.99 ms | 136.47 ms | 141.74 ms |
| `session_capture_latency/anchored` | 579.80 µs | 529.98 µs | 618.28 µs |
| `session_capture_latency/unanchored` | 63.287 µs | 51.676 µs | 73.027 µs |
| `type_after_capture_latency/anchored` | 809.26 µs | 696.20 µs | 871.18 µs |
| `type_after_capture_latency/unanchored` | 960.17 µs | 863.80 µs | 1.0930 ms |
| `session_restore_latency/10000` | 10.772 ms | 10.498 ms | 10.935 ms |
| `session_restore_background_completion/10000` | 310.63 ms | 301.56 ms | 319.50 ms |
| `session_persist_latency/10000` | 90.049 ms | 88.889 ms | 91.328 ms |

`buffer_undo_redo_latency` is an undo and a redo together, and reads the text from the store, without the scan cache the app has. `type_after_capture_latency` is the edit alone, `session_capture_latency` the capture before it.

## `frame_budget`

`$P/frame_budget --bench`

| case | time | low | high |
|---|---:|---:|---:|
| `` | 104.67 µs | 103.11 µs | 106.41 µs |
| `viewport_extraction_latency/1048576` | 200.89 µs | 196.72 µs | 204.97 µs |
| `viewport_extraction_latency/4194304` | 740.41 µs | 728.93 µs | 751.69 µs |
| `scroll_stress_latency/1048576` | 1.6668 ms | 1.6515 ms | 1.6830 ms |
| `scroll_stress_latency/4194304` | 2.2314 ms | 2.1890 ms | 2.2802 ms |

## `editor_frames`

`$P/editor_frames --bench`, ms per frame. Every second frame of `jump_up` is the jump, so p95 is its cost: 20,000 lines in the store file, about 1,100 in the prose one.

| case | frames | p50 | p95 | p99 | max |
|---|---:|---:|---:|---:|---:|
| `editor_frame_scroll/prose` | 25791 | 0.229 | 0.265 | 0.285 | 1.763 |
| `editor_frame_scroll/store_64mib` | 9252 | 0.599 | 0.694 | 0.802 | 2.122 |
| `editor_frame_scroll/shared_views_5` | 15920 | 0.346 | 0.392 | 0.433 | 2.070 |
| `editor_frame_scroll/tabs_10000` | 9472 | 0.489 | 0.630 | 0.781 | 4.836 |
| `editor_frame_scroll/markdown_prose` | 27331 | 0.210 | 0.248 | 0.289 | 1.825 |
| `editor_frame_scroll/markdown_store_64mib` | 26946 | 0.214 | 0.253 | 0.298 | 1.917 |
| `editor_frame_scroll/markdown_prose_off` | 29476 | 0.187 | 0.223 | 0.253 | 1.775 |
| `editor_frame_scroll/markdown_store_64mib_off` | 29146 | 0.197 | 0.225 | 0.244 | 1.775 |
| `editor_frame_scroll/markdown_table_40x8` | 18780 | 0.218 | 0.753 | 1.287 | 3.004 |
| `editor_frame_scroll/markdown_table_80x4` | 19550 | 0.210 | 0.787 | 0.844 | 1.864 |
| `editor_frame_scroll/markdown_table_100x3` | 20210 | 0.209 | 0.676 | 0.719 | 1.360 |
| `editor_frame_scroll/markdown_table_40x8_off` | 27276 | 0.202 | 0.345 | 0.451 | 1.787 |
| `editor_frame_scroll/markdown_table_80x4_off` | 25131 | 0.209 | 0.448 | 0.588 | 2.148 |
| `editor_frame_scroll/markdown_table_100x3_off` | 25736 | 0.207 | 0.418 | 0.520 | 1.975 |
| `editor_frame_typing/prose` | 18890 | 0.258 | 0.331 | 0.418 | 1.908 |
| `editor_frame_typing/store_64mib` | 15315 | 0.350 | 0.484 | 0.601 | 2.551 |
| `editor_frame_typing/shared_views_5` | 12785 | 0.466 | 0.574 | 0.616 | 2.195 |
| `editor_frame_typing/tabs_10000` | 8647 | 0.564 | 0.902 | 1.275 | 21.543 |
| `editor_frame_typing/markdown_prose` | 27276 | 0.197 | 0.302 | 0.323 | 1.874 |
| `editor_frame_typing/markdown_store_64mib` | 19440 | 0.259 | 0.307 | 0.346 | 2.157 |
| `editor_frame_typing/markdown_prose_off` | 28761 | 0.178 | 0.292 | 0.367 | 2.087 |
| `editor_frame_typing/markdown_store_64mib_off` | 20485 | 0.239 | 0.298 | 0.364 | 2.171 |
| `editor_frame_typing/markdown_table_40x8` | 16635 | 0.285 | 0.366 | 0.455 | 2.116 |
| `editor_frame_typing/markdown_table_80x4` | 19330 | 0.259 | 0.293 | 0.319 | 1.696 |
| `editor_frame_typing/markdown_table_100x3` | 19660 | 0.261 | 0.329 | 0.361 | 1.921 |
| `editor_frame_typing/markdown_table_40x8_off` | 27001 | 0.212 | 0.248 | 0.285 | 1.760 |
| `editor_frame_typing/markdown_table_80x4_off` | 26561 | 0.211 | 0.255 | 0.287 | 1.817 |
| `editor_frame_typing/markdown_table_100x3_off` | 25681 | 0.214 | 0.271 | 0.304 | 3.749 |
| `editor_frame_selection_drag/prose` | 25956 | 0.231 | 0.309 | 0.344 | 1.996 |
| `editor_frame_selection_drag/store_64mib` | 16085 | 0.309 | 0.390 | 0.608 | 2.199 |
| `editor_frame_selection_drag/shared_views_5` | 13280 | 0.439 | 0.588 | 0.651 | 2.308 |
| `editor_frame_selection_drag/tabs_10000` | 8207 | 0.545 | 0.854 | 1.211 | 4.895 |
| `editor_frame_selection_drag/markdown_prose` | 31786 | 0.156 | 0.200 | 0.228 | 1.810 |
| `editor_frame_selection_drag/markdown_store_64mib` | 31401 | 0.169 | 0.223 | 0.272 | 1.801 |
| `editor_frame_selection_drag/markdown_prose_off` | 33766 | 0.153 | 0.201 | 0.228 | 1.563 |
| `editor_frame_selection_drag/markdown_store_64mib_off` | 32226 | 0.159 | 0.204 | 0.258 | 1.608 |
| `editor_frame_selection_drag/markdown_table_40x8` | 13940 | 0.378 | 0.559 | 1.167 | 2.394 |
| `editor_frame_selection_drag/markdown_table_80x4` | 17185 | 0.302 | 0.434 | 0.685 | 2.502 |
| `editor_frame_selection_drag/markdown_table_100x3` | 17350 | 0.283 | 0.385 | 0.582 | 2.224 |
| `editor_frame_selection_drag/markdown_table_40x8_off` | 26011 | 0.222 | 0.262 | 0.342 | 1.886 |
| `editor_frame_selection_drag/markdown_table_80x4_off` | 26506 | 0.215 | 0.250 | 0.305 | 1.796 |
| `editor_frame_selection_drag/markdown_table_100x3_off` | 27661 | 0.206 | 0.247 | 0.285 | 1.667 |
| `editor_frame_resize/prose` | 26946 | 0.212 | 0.247 | 0.290 | 1.720 |
| `editor_frame_resize/store_64mib` | 3498 | 1.471 | 2.057 | 2.387 | 3.827 |
| `editor_frame_resize/shared_views_5` | 13170 | 0.439 | 0.531 | 0.632 | 2.177 |
| `editor_frame_resize/tabs_10000` | 10242 | 0.451 | 0.616 | 0.887 | 4.552 |
| `editor_frame_resize/markdown_prose` | 19055 | 0.258 | 0.287 | 0.325 | 1.973 |
| `editor_frame_resize/markdown_store_64mib` | 16690 | 0.322 | 0.430 | 0.638 | 2.591 |
| `editor_frame_resize/markdown_prose_off` | 18780 | 0.249 | 0.314 | 0.350 | 2.023 |
| `editor_frame_resize/markdown_store_64mib_off` | 16745 | 0.305 | 0.383 | 0.417 | 1.959 |
| `editor_frame_resize/markdown_table_40x8` | 20485 | 0.237 | 0.267 | 0.296 | 1.973 |
| `editor_frame_resize/markdown_table_80x4` | 25241 | 0.231 | 0.257 | 0.283 | 1.894 |
| `editor_frame_resize/markdown_table_100x3` | 25736 | 0.224 | 0.248 | 0.274 | 2.031 |
| `editor_frame_resize/markdown_table_40x8_off` | 7217 | 0.748 | 0.823 | 0.902 | 2.552 |
| `editor_frame_resize/markdown_table_80x4_off` | 8152 | 0.647 | 0.702 | 0.788 | 2.436 |
| `editor_frame_resize/markdown_table_100x3_off` | 8647 | 0.598 | 0.647 | 0.712 | 2.307 |
| `editor_frame_idle/markdown_table_40x8` | 35361 | 0.143 | 0.178 | 0.234 | 1.860 |
| `editor_frame_idle/markdown_table_80x4` | 32501 | 0.141 | 0.187 | 0.274 | 1.676 |
| `editor_frame_idle/markdown_table_100x3` | 37396 | 0.136 | 0.161 | 0.189 | 1.552 |
| `editor_frame_idle/markdown_table_40x8_off` | 36131 | 0.136 | 0.181 | 0.222 | 1.837 |
| `editor_frame_idle/markdown_table_80x4_off` | 38001 | 0.133 | 0.182 | 0.223 | 1.655 |
| `editor_frame_idle/markdown_table_100x3_off` | 35361 | 0.130 | 0.163 | 0.216 | 1.527 |
| `editor_frame_cold/markdown_table_40x8` | 1135 | 4.630 | 4.852 | 5.180 | 7.148 |
| `editor_frame_cold/markdown_table_80x4` | 1556 | 3.849 | 4.203 | 4.344 | 5.914 |
| `editor_frame_cold/markdown_table_100x3` | 1666 | 3.539 | 3.682 | 3.927 | 4.237 |
| `editor_frame_cold/markdown_table_40x8_off` | 4433 | 1.150 | 1.325 | 1.487 | 3.066 |
| `editor_frame_cold/markdown_table_80x4_off` | 4268 | 1.139 | 1.433 | 1.776 | 2.833 |
| `editor_frame_cold/markdown_table_100x3_off` | 4433 | 1.089 | 1.334 | 1.559 | 2.166 |
| `editor_frame_table_typing/markdown_table_40x8` | 15480 | 0.336 | 0.407 | 0.479 | 0.749 |
| `editor_frame_table_typing/markdown_table_80x4` | 17680 | 0.291 | 0.348 | 0.394 | 0.688 |
| `editor_frame_table_typing/markdown_table_100x3` | 18780 | 0.270 | 0.315 | 0.347 | 0.850 |
| `editor_frame_table_typing/markdown_table_40x8_off` | 27386 | 0.201 | 0.246 | 0.293 | 0.692 |
| `editor_frame_table_typing/markdown_table_80x4_off` | 27881 | 0.202 | 0.283 | 0.359 | 1.792 |
| `editor_frame_table_typing/markdown_table_100x3_off` | 30136 | 0.188 | 0.248 | 0.299 | 2.061 |
| `editor_frame_table_typing/markdown_table_overcap` | 24636 | 0.238 | 0.291 | 0.358 | 1.229 |
| `editor_frame_table_typing/markdown_table_overcap_off` | 28486 | 0.188 | 0.255 | 0.328 | 1.722 |
| `editor_frame_table_typing_widest/markdown_table_40x8` | 4543 | 0.436 | 3.194 | 3.534 | 5.072 |
| `editor_frame_table_typing_widest/markdown_table_80x4` | 6392 | 0.339 | 2.519 | 2.918 | 4.224 |
| `editor_frame_table_typing_widest/markdown_table_100x3` | 6722 | 0.359 | 2.288 | 2.606 | 3.666 |
| `editor_frame_table_navigation/markdown_table_40x8` | 27331 | 0.196 | 0.248 | 0.297 | 0.657 |
| `editor_frame_table_navigation/markdown_table_80x4` | 29861 | 0.179 | 0.218 | 0.248 | 0.632 |
| `editor_frame_table_navigation/markdown_table_100x3` | 30521 | 0.173 | 0.221 | 0.274 | 0.628 |
| `editor_frame_table_add_row/markdown_table_40x8` | 12180 | 0.485 | 1.545 | 1.722 | 2.593 |
| `editor_frame_table_add_row/markdown_table_80x4` | 12400 | 0.492 | 1.548 | 1.872 | 3.446 |
| `editor_frame_table_add_row/markdown_table_100x3` | 12400 | 0.471 | 1.525 | 1.699 | 3.490 |
| `editor_frame_table_typing/many_tables_5000` | 25901 | 0.226 | 0.284 | 0.341 | 1.034 |
| `editor_frame_idle/markdown_table_wide_40x8` | 31346 | 0.171 | 0.215 | 0.290 | 0.731 |
| `editor_frame_idle/markdown_table_wide_40x8_off` | 35031 | 0.143 | 0.177 | 0.205 | 0.519 |
| `editor_frame_scroll/markdown_table_wide_40x8` | 16085 | 0.241 | 0.942 | 1.781 | 3.106 |
| `editor_frame_scroll/markdown_table_wide_40x8_off` | 20210 | 0.224 | 0.428 | 0.580 | 1.489 |
| `editor_frame_sideways_scroll/markdown_table_wide_40x8` | 29751 | 0.175 | 0.237 | 0.304 | 1.079 |
| `editor_frame_sideways_scroll/markdown_table_wide_40x8_off` | 34701 | 0.143 | 0.179 | 0.218 | 0.504 |
| `editor_frame_table_typing/markdown_table_wide_40x8` | 13940 | 0.392 | 0.540 | 0.732 | 1.682 |
| `editor_frame_table_typing/markdown_table_wide_40x8_off` | 25351 | 0.219 | 0.290 | 0.374 | 0.883 |
| `editor_frame_cold/markdown_table_wide_40x8` | 970 | 6.451 | 7.734 | 8.905 | 11.692 |
| `editor_frame_cold/markdown_table_wide_40x8_off` | 7877 | 0.671 | 0.786 | 0.940 | 1.635 |
| `editor_frame_table_insert_row_above_apply/markdown_table_40x8` | 6612 | 0.341 | 0.525 | 0.723 | 2.090 |
| `editor_frame_table_insert_row_above_apply/markdown_table_80x4` | 6502 | 0.322 | 0.520 | 0.759 | 2.043 |
| `editor_frame_table_insert_row_above_apply/markdown_table_100x3` | 7217 | 0.306 | 0.515 | 0.733 | 2.433 |
| `editor_frame_table_insert_row_above_layout/markdown_table_40x8` | 6062 | 0.354 | 0.581 | 0.774 | 2.344 |
| `editor_frame_table_insert_row_above_layout/markdown_table_80x4` | 5787 | 0.361 | 0.641 | 0.886 | 1.647 |
| `editor_frame_table_insert_row_above_layout/markdown_table_100x3` | 6007 | 0.337 | 0.516 | 0.670 | 1.903 |
| `editor_frame_table_insert_row_below_apply/markdown_table_40x8` | 6447 | 0.357 | 0.573 | 0.777 | 2.583 |
| `editor_frame_table_insert_row_below_apply/markdown_table_80x4` | 6557 | 0.343 | 0.581 | 0.789 | 1.856 |
| `editor_frame_table_insert_row_below_apply/markdown_table_100x3` | 6447 | 0.358 | 0.550 | 0.732 | 3.317 |
| `editor_frame_table_insert_row_below_layout/markdown_table_40x8` | 5787 | 0.381 | 0.614 | 0.810 | 2.000 |
| `editor_frame_table_insert_row_below_layout/markdown_table_80x4` | 6007 | 0.360 | 0.524 | 0.698 | 2.137 |
| `editor_frame_table_insert_row_below_layout/markdown_table_100x3` | 6062 | 0.350 | 0.513 | 0.691 | 1.960 |
| `editor_frame_table_insert_column_left_apply/markdown_table_40x8` | 4268 | 0.575 | 0.786 | 0.936 | 2.263 |
| `editor_frame_table_insert_column_left_apply/markdown_table_80x4` | 3333 | 0.734 | 0.923 | 1.103 | 1.672 |
| `editor_frame_table_insert_column_left_apply/markdown_table_100x3` | 3278 | 0.784 | 0.874 | 0.970 | 1.468 |
| `editor_frame_table_insert_column_left_layout/markdown_table_40x8` | 4598 | 0.310 | 0.372 | 0.436 | 1.072 |
| `editor_frame_table_insert_column_left_layout/markdown_table_80x4` | 3498 | 0.344 | 0.528 | 0.713 | 1.739 |
| `editor_frame_table_insert_column_left_layout/markdown_table_100x3` | 2893 | 0.423 | 1.380 | 1.802 | 4.510 |
| `editor_frame_table_insert_column_right_apply/markdown_table_40x8` | 1831 | 1.461 | 1.957 | 3.581 | 5.932 |
| `editor_frame_table_insert_column_right_apply/markdown_table_80x4` | 1245 | 1.274 | 2.003 | 2.276 | 4.957 |
| `editor_frame_table_insert_column_right_apply/markdown_table_100x3` | 2436 | 0.908 | 1.095 | 1.272 | 2.622 |
| `editor_frame_table_insert_column_right_layout/markdown_table_40x8` | 4048 | 0.381 | 0.482 | 0.576 | 1.948 |
| `editor_frame_table_insert_column_right_layout/markdown_table_80x4` | 3223 | 0.501 | 0.725 | 0.835 | 1.056 |
| `editor_frame_table_insert_column_right_layout/markdown_table_100x3` | 2271 | 0.437 | 0.617 | 0.884 | 4.568 |
| `editor_frame_table_delete_row_apply/markdown_table_40x8` | 6447 | 0.370 | 0.581 | 0.840 | 2.587 |
| `editor_frame_table_delete_row_apply/markdown_table_80x4` | 6392 | 0.362 | 0.543 | 0.759 | 2.016 |
| `editor_frame_table_delete_row_apply/markdown_table_100x3` | 6557 | 0.326 | 0.466 | 0.687 | 1.889 |
| `editor_frame_table_delete_row_layout/markdown_table_40x8` | 6172 | 0.324 | 0.466 | 0.711 | 5.659 |
| `editor_frame_table_delete_row_layout/markdown_table_80x4` | 6337 | 0.336 | 0.518 | 0.740 | 2.476 |
| `editor_frame_table_delete_row_layout/markdown_table_100x3` | 6337 | 0.316 | 0.431 | 0.566 | 1.118 |
| `editor_frame_table_delete_column_apply/markdown_table_40x8` | 4818 | 0.508 | 0.618 | 0.728 | 2.171 |
| `editor_frame_table_delete_column_apply/markdown_table_80x4` | 3663 | 0.701 | 0.823 | 0.949 | 2.360 |
| `editor_frame_table_delete_column_apply/markdown_table_100x3` | 3388 | 0.781 | 1.008 | 1.488 | 4.149 |
| `editor_frame_table_delete_column_layout/markdown_table_40x8` | 4488 | 0.328 | 0.384 | 0.446 | 0.710 |
| `editor_frame_table_delete_column_layout/markdown_table_80x4` | 3443 | 0.373 | 0.573 | 0.811 | 2.556 |
| `editor_frame_table_delete_column_layout/markdown_table_100x3` | 3223 | 0.360 | 0.447 | 0.527 | 2.070 |
| `editor_frame_idle/idle_markdown_tabs_1000` | 27056 | 0.206 | 0.238 | 0.269 | 1.442 |
| `editor_frame_typing/idle_markdown_tabs_1000` | 17845 | 0.284 | 0.322 | 0.352 | 1.677 |
| `editor_frame_table_jump/adjacent_tables_40x8` | 1135 | 4.291 | 5.565 | 6.765 | 8.572 |
| `editor_frame_scroll/adjacent_tables_40x8` | 4378 | 1.309 | 1.580 | 1.849 | 3.858 |
| `editor_frame_resize/adjacent_tables_40x8` | 15315 | 0.359 | 0.460 | 0.584 | 2.037 |
| `editor_frame_idle/adjacent_tables_40x8` | 29366 | 0.185 | 0.246 | 0.307 | 1.679 |
| `editor_frame_jump_up/prose` | 1025 | 0.783 | 9.050 | 10.113 | 11.410 |
| `editor_frame_jump_up/store_64mib` | 141 | 4.648 | 117.809 | 123.510 | 124.550 |
| `editor_frame_undo_redo/prose` | 13280 | 0.460 | 0.523 | 0.623 | 2.215 |
| `editor_frame_undo_redo/store_64mib` | 457 | 14.364 | 15.697 | 16.871 | 20.336 |

## Added for items 18, 21 and 22

Taken on 23 December after item 17, two launches, idle frames unless named otherwise. `target/perf-quality-2026-12-22/frames.sh` runs `editor_frames` cases of kept builds in turn.

| case | p50 | p95 | max |
|---|---:|---:|---:|
| `search_results` | 0.37 to 0.39 | 0.39 to 0.40 | 0.8 |
| `search_results_20000_pieces` | 9.5 to 9.6 | 10.5 to 10.6 | 13.8 to 17.6 |
| `one_line_256kib` | 0.10 | 0.11 | 0.4 |
| `one_line_64mib` | 3.5 | 3.5 to 3.6 | 4.5 to 5.4 |
| `one_line_256kib`, typing | 0.21 | 3.4 to 3.5 | 3.7 to 4.6 |
| `tabs_10000` | 0.40 to 0.42 | 0.49 to 0.51 | 4.4 to 4.6 |
| `tabs_10000_repeated_names` | 0.50 | 0.58 to 0.59 | 4.4 to 4.5 |
| `tabs_10000`, just renamed | 0.41 to 0.42 | 0.49 to 0.51 | 4.6 to 5.0 |
| `tabs_10000_repeated_names`, just renamed | 0.50 | 0.59 to 0.62 | 4.5 |

Found while taking them, and in no item: typing in the 64 MiB line took 13 s per frame once Enter had split it. The editor cuts a window out of a long line only when the slice is that one line (`long_line_viewport_window`); with two lines it lays out all of both. The 3.4 ms of the 256 KiB line are the same.

## Scenario names

Every scenario the plan names exists under that name. The new ones: `workflow_probe` (`restore_*`, `search_one_huge_target`, `search_late_first_match`, `paste_crlf`), `search_case_insensitive*` in `search_speed`, `editor_frame_jump_up` and `editor_frame_undo_redo` in `editor_frames`, `buffer_undo_redo_latency`, `session_capture_latency` and `type_after_capture_latency` in `promise_latency`, `file_backed_save_costs` in `tests/session_save_profile.rs`, and the ignored lib test `path_work_of_opening_many_files`.
