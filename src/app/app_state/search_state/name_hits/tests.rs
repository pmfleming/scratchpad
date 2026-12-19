use super::super::worker::{
    SearchFileIdentity, SearchRequest, SearchResult, SearchTargetSnapshot, process_search_request,
};
use super::{NameHit, included};
use crate::app::app_state::search_state::{MAX_SEARCH_RESULTS, SearchScope, SearchStatus};
use crate::app::domain::TextDocument;
use crate::app::services::search::{SearchMode, SearchOptions};
use std::sync::atomic::AtomicU64;

/// One target per (shown name, text); the first three come from tabs, any
/// more pad the request past the parallel threshold.
fn request(query: &str, options: SearchOptions, include: bool, padding: usize) -> SearchRequest {
    let files = [
        ("README.md", "nothing to see"),
        ("notes.txt", "a readme here"),
        ("Untitled 2", "draft"),
    ];
    let padding = (0..padding).map(|_| ("zzz.log", "zzz"));
    let targets = files
        .into_iter()
        .chain(padding)
        .enumerate()
        .map(|(index, (name, text))| SearchTargetSnapshot {
            file_identity: SearchFileIdentity::Untitled(index as u64),
            tab_index: index,
            view_id: index as u64,
            buffer_id: index as u64,
            tab_label: name.to_owned(),
            buffer_label: name.to_owned(),
            document_snapshot: TextDocument::new(text.to_owned()).snapshot(),
            search_range: None,
        })
        .collect();
    SearchRequest {
        result_limit: MAX_SEARCH_RESULTS,
        generation: 1,
        query: query.to_owned(),
        options,
        include_file_names: include,
        targets,
    }
}

fn run(request: SearchRequest) -> SearchResult {
    process_search_request(request, &AtomicU64::new(1)).expect("current search")
}

/// Each name hit as (name, matched part), and the name of each text match.
fn summary(result: &SearchResult) -> (Vec<(String, String)>, Vec<String>) {
    let names = result
        .name_hits
        .hits
        .iter()
        .map(|NameHit { group, range }| {
            let name = &result.result_groups[*group].buffer_label;
            let part = name.chars().skip(range.start).take(range.len()).collect();
            (name.clone(), part)
        })
        .collect();
    let texts = result
        .matches
        .iter()
        .map(|m| m.buffer_label.to_string())
        .collect();
    (names, texts)
}

#[test]
fn names_match_with_the_query_options_and_never_become_matches() {
    let plain = SearchOptions::default();
    let options = |mode, match_case, whole_word| SearchOptions {
        mode,
        match_case,
        whole_word,
    };
    let regex = options(SearchMode::Regex, false, false);
    for (case, query, options, names, texts, name_only) in [
        (
            "plain",
            "readme",
            plain,
            &[("README.md", "README")][..],
            &["notes.txt"][..],
            1,
        ),
        (
            "case",
            "README",
            options(SearchMode::PlainText, true, false),
            &[("README.md", "README")],
            &[],
            1,
        ),
        (
            "whole word",
            "read",
            options(SearchMode::PlainText, false, true),
            &[],
            &[],
            0,
        ),
        (
            "regex",
            r"\.(md|txt)$",
            regex,
            &[("README.md", ".md"), ("notes.txt", ".txt")],
            &[],
            2,
        ),
        (
            "untitled",
            "untitled",
            plain,
            &[("Untitled 2", "Untitled")],
            &[],
            1,
        ),
        (
            "name and text",
            "not",
            plain,
            &[("notes.txt", "not")],
            &["README.md"],
            1,
        ),
    ] {
        for padding in [0, 5] {
            let label = format!("{case}, {} targets", 3 + padding);
            let result = run(request(query, options, true, padding));
            let (found_names, found_texts) = summary(&result);
            let expected = names.iter().map(|(n, p)| (n.to_string(), p.to_string()));
            assert_eq!(found_names, expected.collect::<Vec<_>>(), "{label}");
            assert_eq!(found_texts, texts, "{label}");
            assert_eq!(result.displayed_match_count, texts.len(), "{label}");
            assert_eq!(result.name_hits.name_only, name_only, "{label}");
            let groups = names.len() + texts.len() - (names.len() - name_only);
            assert_eq!(result.result_groups.len(), groups, "{label}");
            let found = !names.is_empty() || !texts.is_empty();
            let status = if found {
                SearchStatus::Ready
            } else {
                SearchStatus::NoMatches
            };
            assert_eq!(result.status, status, "{label}");

            let off = run(request(query, options, false, padding));
            assert!(off.name_hits.hits.is_empty(), "{label}: off");
            let text_groups = result
                .result_groups
                .iter()
                .filter(|group| group.total_match_count > 0)
                .cloned()
                .collect::<Vec<_>>();
            assert_eq!(
                off.result_groups, text_groups,
                "{label}: off lists text alone"
            );
            assert_eq!(summary(&off).1, found_texts, "{label}: off");
            let ranges = |r: &SearchResult| {
                r.matches
                    .iter()
                    .map(|m| m.range.clone())
                    .collect::<Vec<_>>()
            };
            assert_eq!(ranges(&off), ranges(&result), "{label}: off");
        }
    }
}

#[test]
fn only_tab_and_all_tabs_search_names_and_only_when_asked() {
    for (scope, searched) in [
        (SearchScope::SelectionOnly, false),
        (SearchScope::ActiveBuffer, false),
        (SearchScope::ActiveWorkspaceTab, true),
        (SearchScope::AllOpenTabs, true),
    ] {
        assert_eq!(included(true, scope), searched, "{scope:?}");
        assert!(!included(false, scope), "{scope:?} with the setting off");
    }
}

#[test]
fn the_setting_is_off_unless_the_settings_file_turns_it_on() {
    use crate::app::services::settings_store::parse_toml_settings;
    for (case, toml, expected) in [
        ("no search table", "", false),
        ("no key", "[search]\nrecent_searches = 5\n", false),
        ("on", "[search]\ninclude_file_names = true\n", true),
    ] {
        let settings = parse_toml_settings(toml).unwrap();
        assert_eq!(settings.search.include_file_names, expected, "{case}");
    }
}
