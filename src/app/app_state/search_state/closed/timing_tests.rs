//! Times a search over a store of any size. Build the store and search it in
//! separate runs, so that the search starts with nothing in memory:
//!
//! CLOSED_STORE=<empty directory> CLOSED_DOCUMENTS=8192 CLOSED_BYTES=131072 \
//!   cargo test --release --lib build_a_closed_store -- --ignored --nocapture
//! CLOSED_STORE=<that directory> \
//!   cargo test --release --lib closed_search_timing -- --ignored --nocapture
//!
//! With CLOSED_ACCENTS set, the first of them gives every 16th line a word
//! that is not ASCII.
use super::worker::{ClosedRequest, run};
use crate::app::app_state::test_support::note;
use crate::app::domain::WorkspaceTab;
use crate::app::services::search::{SearchMode, SearchOptions};
use crate::app::services::session_store::SessionStore;
use crate::app::services::session_store::closed_documents::OpenDocuments;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

fn setting(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

/// `bytes` of made-up words, different for each `seed`.
fn words(bytes: usize, seed: u64) -> String {
    let mut text = String::with_capacity(bytes + 16);
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    while text.len() < bytes {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let mut letters = state;
        for _ in 0..2 + state % 8 {
            text.push(char::from(b'a' + (letters % 26) as u8));
            letters /= 26;
        }
        text.push(if state >> 60 == 0 { '\n' } else { ' ' });
    }
    text
}

fn with_accents(text: &str) -> String {
    let lines = text.split_inclusive('\n').enumerate();
    lines
        .flat_map(|(index, line)| [if index % 16 == 0 { "caf\u{e9} " } else { "" }, line])
        .collect()
}

#[test]
#[ignore = "manual performance measurement"]
fn build_a_closed_store() {
    let count: usize = setting("CLOSED_DOCUMENTS").parse().unwrap();
    let bytes: usize = setting("CLOSED_BYTES").parse().unwrap();
    let accents = std::env::var_os("CLOSED_ACCENTS").is_some();
    let tabs: Vec<_> = (0..count)
        .map(|index| {
            let mut text = words(bytes, index as u64 + 1);
            if accents {
                text = with_accents(&text);
            }
            // One in a thousand has the word searched for below.
            if index % 1_000 == 999 {
                text.push_str("\nZanzibar 42");
            }
            WorkspaceTab::new(note(&format!("note {index}"), &text))
        })
        .collect();
    let store = SessionStore::new(PathBuf::from(setting("CLOSED_STORE")));
    store.persist(&tabs, 0, 16.0, false).unwrap();
}

#[test]
#[ignore = "manual performance measurement"]
fn closed_search_timing() {
    let store = SessionStore::new(PathBuf::from(setting("CLOSED_STORE")));
    let mut edited = vec![WorkspaceTab::new(note("open", "text"))];
    let mut save = |store: &SessionStore| {
        let start = Instant::now();
        edited[0]
            .active_buffer_mut()
            .replace_text(format!("{start:?}"));
        store.persist(&edited, 0, 16.0, false).unwrap();
        start.elapsed()
    };
    if std::env::var_os("CLOSED_SAVES").is_none() {
        for (query, mode) in [
            ("zanzibar", SearchMode::PlainText),
            ("zanzibar", SearchMode::PlainText),
            ("zan[a-z]{3,9} \\d\\d", SearchMode::Regex),
            ("the", SearchMode::PlainText),
        ] {
            println!("{query}: {}", timed(&store, query, mode));
        }
        return;
    }
    save(&store);
    let alone: Vec<_> = (0..20).map(|_| save(&store)).collect();
    println!("saves alone: {}", spread(alone));
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let search = scope.spawn(|| {
            let line = timed(&store, "zanzibar", SearchMode::PlainText);
            done.store(true, Ordering::Release);
            line
        });
        let mut during = Vec::new();
        while !done.load(Ordering::Acquire) {
            during.push(save(&store));
            // Typing saves the session once a second.
            std::thread::sleep(Duration::from_secs(1));
        }
        println!("search with saves: {}", search.join().unwrap());
        println!("saves during it: {}", spread(during));
    });
}

fn spread(mut times: Vec<Duration>) -> String {
    times.sort_unstable();
    let count = times.len();
    let (middle, longest) = (times[count / 2], times[count - 1]);
    format!("{count} saves, median {middle:.1?}, longest {longest:.1?}")
}

fn timed(store: &SessionStore, query: &str, mode: SearchMode) -> String {
    let request = ClosedRequest {
        generation: 1,
        query: query.into(),
        options: SearchOptions {
            mode,
            ..Default::default()
        },
        store: store.clone(),
        open: OpenDocuments::default(),
    };
    let start = Instant::now();
    let (mut first_report, mut first_match, mut hits, mut searched) = (None, None, 0, 0);
    let mut end = None;
    run(&request, &AtomicU64::new(1), &mut |report| {
        first_report.get_or_insert_with(|| start.elapsed());
        hits += report.hits.len();
        searched = report.searched;
        end = report.end;
        if hits > 0 {
            first_match.get_or_insert_with(|| start.elapsed());
        }
        true
    });
    let all = start.elapsed();
    format!(
        "{hits} matches, {searched} documents, all {all:.1?}, first report {first_report:.1?}, first match {first_match:.1?}, {end:?}"
    )
}
