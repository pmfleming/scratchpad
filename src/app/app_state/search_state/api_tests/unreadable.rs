//! A file that cannot be read ends the search with an error in every scope.
use super::{
    ScratchpadApp, SearchCommand, app_with_second_tab, search, set_query, set_replacement,
    tab_texts, wait_for_search_results,
};
use crate::app::app_state::search_state::{
    SearchReplaceAvailability, SearchScope, SearchStatus, replace,
};
use crate::app::commands::{AppCommand, WorkspaceCommand, handle_command};
use std::assert_matches;

fn highlighted_ranges(app: &ScratchpadApp) -> usize {
    let views = app
        .tab_manager
        .tabs
        .iter()
        .flat_map(|tab| &tab.layout.views);
    views.map(|view| view.search_highlights.ranges.len()).sum()
}

fn activate(app: &mut ScratchpadApp, index: usize) {
    let activate = WorkspaceCommand::ActivateTab { index };
    handle_command(app, AppCommand::Workspace(activate));
}

#[test]
fn an_unreadable_file_clears_the_results_and_blocks_replace_all() {
    for scope in [
        SearchScope::ActiveBuffer,
        SearchScope::ActiveWorkspaceTab,
        SearchScope::AllOpenTabs,
    ] {
        let mut app = app_with_second_tab("foo one", "foo two foo");
        app.state.app_settings.search.include_file_names = true;
        search(&mut app, SearchCommand::OpenAndReplace);
        search(&mut app, SearchCommand::SetSearchScope { scope });
        set_query(&mut app, "foo");
        set_replacement(&mut app, "X");
        wait_for_search_results(&mut app);
        assert!(highlighted_ranges(&app) > 0, "{scope:?}");
        let allowed = SearchReplaceAvailability::Allowed;
        assert_eq!(app.state.search_state.replace_availability(), allowed);

        activate(&mut app, 0);
        let unreadable = app.tab_manager.tabs[0].active_buffer().document();
        unreadable.piece_tree().inject_read_failure_for_test();
        for query in ["o", "one"] {
            set_query(&mut app, query);
            wait_for_search_results(&mut app);
            let state = &app.state.search_state;
            let SearchStatus::Error(message) = &state.runtime.status else {
                panic!("{scope:?}: {:?}", state.runtime.status);
            };
            assert!(message.contains("one.txt"), "{scope:?}: {message}");
            assert!(message.contains("injected"), "{scope:?}: {message}");
            assert!(state.results.matches.is_empty() && state.results.result_groups.is_empty());
            assert_eq!(state.results.names.len(), 0, "{scope:?}");
            let blocked = SearchReplaceAvailability::Blocked(message.clone());
            assert_eq!(state.replace_availability(), blocked);
            assert_eq!(highlighted_ranges(&app), 0, "{scope:?}");
            assert!(!search(&mut app, SearchCommand::ReplaceAllMatches));
        }
        assert_eq!(tab_texts(&app), ["foo one", "foo two foo"]);

        // A search that leaves the file out works again.
        activate(&mut app, 1);
        let scope = SearchScope::ActiveBuffer;
        search(&mut app, SearchCommand::SetSearchScope { scope });
        set_query(&mut app, "foo");
        wait_for_search_results(&mut app);
        assert_matches!(app.state.search_state.runtime.status, SearchStatus::Ready);
        assert_eq!(app.search_match_count(), 2);
    }
}

/// Text can become unreadable after the search that found the matches.
#[test]
fn matches_in_text_that_became_unreadable_are_listed_and_not_replaced() {
    for preserve_case in [false, true] {
        let mut app = app_with_second_tab("foo one", "foo two foo");
        search(&mut app, SearchCommand::OpenAndReplace);
        let scope = SearchScope::ActiveBuffer;
        search(&mut app, SearchCommand::SetSearchScope { scope });
        app.state.search_state.query.preserve_case = preserve_case;
        set_query(&mut app, "foo");
        set_replacement(&mut app, "X");
        wait_for_search_results(&mut app);
        assert_eq!(app.search_match_count(), 2);
        let matched = app.state.search_state.results.matches[1].clone();
        let shown = replace::matched_text_for_search_match(&app, &matched);
        assert_eq!(shown.as_deref(), Some("foo"));

        let unreadable = app.tab_manager.tabs[1].active_buffer().document();
        unreadable.piece_tree().inject_read_failure_for_test();
        let entry = app.search_result_entry_at(1).unwrap();
        assert_eq!(entry.line_number, None);
        assert_eq!(entry.preview, "Text unavailable");
        assert_eq!(replace::matched_text_for_search_match(&app, &matched), None);
        for command in [
            SearchCommand::ReplaceCurrentMatch,
            SearchCommand::ReplaceAllMatches,
        ] {
            assert!(!search(&mut app, command));
        }
        assert_eq!(tab_texts(&app), ["foo one", "foo two foo"]);
    }
}
