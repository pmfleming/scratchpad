//! Replace never reaches a file name: a name hit is not a match.
use super::{
    ScratchpadApp, SearchCommand, app_with_second_tab, search, set_query, set_replacement,
    tab_texts, wait_for_search_results,
};
use crate::app::app_state::search_state::{SearchReplaceAvailability, SearchScope};
use crate::app::app_state::test_support::tab_names;
use crate::app::services::settings_store::ReviewThreshold;

/// "one.txt" holds "foo one", "two.txt" holds "foo two foo"; All tabs with names.
fn replacing(query: &str) -> ScratchpadApp {
    let mut app = app_with_second_tab("foo one", "foo two foo");
    app.state.app_settings.search.include_file_names = true;
    app.state.app_settings.search.review_matches_above = ReviewThreshold::Count(0);
    assert!(search(&mut app, SearchCommand::OpenAndReplace));
    let scope = SearchScope::AllOpenTabs;
    assert!(search(&mut app, SearchCommand::SetSearchScope { scope }));
    set_query(&mut app, query);
    set_replacement(&mut app, "X");
    wait_for_search_results(&mut app);
    app
}

#[test]
fn replace_all_over_name_only_groups_changes_nothing_and_counts_nothing() {
    let mut app = replacing("txt");
    let results = &app.state.search_state.results;
    assert_eq!((results.names.len(), results.names.name_only), (2, 2));
    assert_eq!(app.search_match_count(), 0);
    assert_eq!(
        app.state.search_state.replace_availability(),
        SearchReplaceAvailability::Disabled
    );
    for _ in 0..2 {
        assert!(!search(&mut app, SearchCommand::ReplaceAllMatches));
        assert!(!search(&mut app, SearchCommand::ReplaceCurrentMatch));
        let replace = &app.state.search_state.replace;
        assert!(replace.pending_replace_all_confirmation.is_none());
    }
    assert_eq!(tab_texts(&app), ["foo one", "foo two foo"]);
    assert_eq!(tab_names(&app), ["one.txt", "two.txt"]);
}

#[test]
fn replace_all_beside_a_name_hit_replaces_the_text_alone() {
    let mut app = replacing("one");
    assert_eq!(app.state.search_state.results.names.len(), 1);
    assert!(!search(&mut app, SearchCommand::ReplaceAllMatches));
    let replace = &app.state.search_state.replace;
    let review = replace.pending_replace_all_confirmation.as_ref().unwrap();
    assert_eq!(
        (review.affected_buffer_count, review.total_match_count),
        (1, 1)
    );
    assert!(search(&mut app, SearchCommand::ReplaceAllMatches));
    wait_for_search_results(&mut app);
    assert_eq!(tab_texts(&app), ["foo X", "foo two foo"]);
    assert_eq!(tab_names(&app), ["one.txt", "two.txt"]);
}

#[test]
fn switching_the_setting_searches_again_with_or_without_names() {
    use crate::app::app_state::settings_controller::set_search_include_file_names;
    let mut app = replacing("txt");
    for (include, names) in [(false, 0), (true, 2)] {
        set_search_include_file_names(&mut app, include);
        wait_for_search_results(&mut app);
        assert_eq!(
            app.state.search_state.results.names.len(),
            names,
            "{include}"
        );
        let saved = app
            .state
            .persistence
            .settings_store
            .load()
            .unwrap()
            .unwrap();
        assert_eq!(saved.search.include_file_names, include);
    }
}

#[test]
fn a_tab_or_all_tabs_default_scope_searches_names_with_the_setting_off() {
    use crate::app::services::settings_store::DefaultSearchScope;
    let mut app = replacing("txt");
    app.state.app_settings.search.include_file_names = false;
    for (scope, names) in [
        (DefaultSearchScope::File, 0),
        (DefaultSearchScope::AllTabs, 2),
        (DefaultSearchScope::LastUsed, 0),
        (DefaultSearchScope::Tab, 2),
    ] {
        app.state.app_settings.search.default_scope = scope;
        crate::app::app_state::search_state::runtime::mark_search_dirty(&mut app);
        wait_for_search_results(&mut app);
        let found = app.state.search_state.results.names.len();
        assert_eq!(found, names, "{scope:?}");
    }
}
