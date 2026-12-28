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

/// A query against the three named targets: the expected name hits as
/// (name, matched part), the names with a text match, and how many groups
/// are there for their name alone.
struct Case {
    query: &'static str,
    options: SearchOptions,
    names: &'static [(&'static str, &'static str)],
    texts: &'static [&'static str],
    name_only: usize,
}

fn check_names_on(label: &str, case: &Case, result: &SearchResult) {
    let (names, texts) = summary(result);
    let expected = case
        .names
        .iter()
        .map(|(n, p)| (n.to_string(), p.to_string()));
    assert_eq!(names, expected.collect::<Vec<_>>(), "{label}");
    assert_eq!(texts, case.texts, "{label}");
    assert_eq!(result.displayed_match_count, case.texts.len(), "{label}");
    assert_eq!(result.name_hits.name_only, case.name_only, "{label}");
    let groups = case.texts.len() + case.name_only;
    assert_eq!(result.result_groups.len(), groups, "{label}");
    let status = if groups == 0 {
        SearchStatus::NoMatches
    } else {
        SearchStatus::Ready
    };
    assert_eq!(result.status, status, "{label}");
}

/// With names off, the same request lists the text matches alone.
fn check_names_off(label: &str, on: &SearchResult, off: &SearchResult) {
    assert!(off.name_hits.hits.is_empty(), "{label}");
    let text_groups = on.result_groups.iter().filter(|g| g.total_match_count > 0);
    assert_eq!(
        off.result_groups,
        text_groups.cloned().collect::<Vec<_>>(),
        "{label}"
    );
    assert_eq!(summary(off).1, summary(on).1, "{label}");
    let ranges = |r: &SearchResult| {
        r.matches
            .iter()
            .map(|m| m.range.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ranges(off), ranges(on), "{label}");
}

#[test]
fn names_match_with_the_query_options_and_never_become_matches() {
    let with = |mode, match_case, whole_word| SearchOptions {
        mode,
        match_case,
        whole_word,
        ignore_accents: false,
    };
    let plain = SearchOptions::default();
    let cases = [
        (
            "plain",
            Case {
                query: "readme",
                options: plain,
                names: &[("README.md", "README")],
                texts: &["notes.txt"],
                name_only: 1,
            },
        ),
        (
            "case",
            Case {
                query: "README",
                options: with(SearchMode::PlainText, true, false),
                names: &[("README.md", "README")],
                texts: &[],
                name_only: 1,
            },
        ),
        (
            "whole word",
            Case {
                query: "read",
                options: with(SearchMode::PlainText, false, true),
                names: &[],
                texts: &[],
                name_only: 0,
            },
        ),
        (
            "regex",
            Case {
                query: r"\.(md|txt)$",
                options: with(SearchMode::Regex, false, false),
                names: &[("README.md", ".md"), ("notes.txt", ".txt")],
                texts: &[],
                name_only: 2,
            },
        ),
        (
            "untitled",
            Case {
                query: "untitled",
                options: plain,
                names: &[("Untitled 2", "Untitled")],
                texts: &[],
                name_only: 1,
            },
        ),
        (
            "name and text",
            Case {
                query: "not",
                options: plain,
                names: &[("notes.txt", "not")],
                texts: &["README.md"],
                name_only: 1,
            },
        ),
    ];
    for (name, case) in &cases {
        for padding in [0, 5] {
            let label = format!("{name}, {} targets", 3 + padding);
            let on = run(request(case.query, case.options, true, padding));
            check_names_on(&label, case, &on);
            let off = run(request(case.query, case.options, false, padding));
            check_names_off(&format!("{label}, off"), &on, &off);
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

#[test]
fn tab_and_all_tabs_as_default_scope_keep_name_search_on() {
    use crate::app::services::settings_store::{AppSettings, DefaultSearchScope};
    for (scope, forced) in [
        (DefaultSearchScope::LastUsed, false),
        (DefaultSearchScope::File, false),
        (DefaultSearchScope::Tab, true),
        (DefaultSearchScope::AllTabs, true),
    ] {
        for include_file_names in [false, true] {
            let mut settings = AppSettings::default().search;
            (settings.default_scope, settings.include_file_names) = (scope, include_file_names);
            assert_eq!(
                settings.searches_file_names(),
                forced || include_file_names,
                "{scope:?}, setting {include_file_names}"
            );
        }
    }
}
