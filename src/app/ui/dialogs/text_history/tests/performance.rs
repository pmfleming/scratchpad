//! Reproducible manual fixture: cached UI frames and durable saves, no timing assertions.
use super::app;
use crate::app::services::session_store::{CapturedClosedTab, SessionPersistRequest, SessionStore};
use crate::app::{
    app_state::{ScratchpadApp, test_support::app_ui_harness},
    domain::{BufferState, WorkspaceTab},
};
use eframe::egui;
use egui_kittest::{Harness, kittest::Queryable};
use std::time::Instant;

const EDITS_PER_TAB: usize = 128;

#[test]
#[ignore = "manual retained Timeline comparison; reports timings without budgets"]
fn profile_retained_history_timeline() {
    for closed in [16, 256] {
        let root = tempfile::tempdir().unwrap();
        let mut app = app(root.path());
        let store = app.state.persistence.session_store.clone();
        let mut live = app.tab_manager.tabs.as_slice().to_vec();
        let mut request = SessionPersistRequest::capture(&live, 0, 16.0, false);
        request.closed_tabs.extend((0..closed).map(closed_tab));
        store.persist_request(request).unwrap();

        let pages = read_pages(&store);
        let save_ms = median_save_ms(&store, &mut live);
        app.state.dialogs.text_history.open();
        let mut h = app_ui_harness(app);
        show_timeline(&mut h);
        let frame_us = average_us(|| h.run_steps(1));
        h.hover_at(egui::pos2(600.0, 500.0));
        let scroll_us = average_us(|| scroll_once(&mut h));
        eprintln!(
            "retained_profile closed={closed} edits={} {pages} save_median_ms={save_ms:.3} frame_us={frame_us} scroll_frame_us={scroll_us} {}",
            closed * EDITS_PER_TAB,
            resident_memory()
        );
    }
}

/// A closed document whose history branches after every 16 edits.
fn closed_tab(index: usize) -> CapturedClosedTab {
    let mut buffer = BufferState::new(format!("closed-{index}.txt"), "baseline".into(), None);
    for edit in 0..EDITS_PER_TAB {
        if edit > 0 && edit % 16 == 0 {
            buffer.navigate_history(2).unwrap();
        }
        buffer
            .document_mut()
            .replace_exact_with_history(&format!("{index}-{edit}"));
    }
    buffer.is_dirty = true;
    CapturedClosedTab::capture(&WorkspaceTab::new(buffer), None)
}

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

/// Reads the first page and up to five older ones; their part of the report.
fn read_pages(store: &SessionStore) -> String {
    let start = Instant::now();
    let page = store
        .timeline_page(None, Vec::new(), String::new())
        .unwrap();
    let first_ms = elapsed_ms(start);
    let first_rows = page.rows.len();
    assert!(first_rows <= 100);
    let start = Instant::now();
    let mut before = page.older;
    let mut pages = 1;
    while pages <= 5
        && let Some(cursor) = before.take()
    {
        let page = store
            .timeline_page(Some(cursor), Vec::new(), String::new())
            .unwrap();
        assert!(page.rows.len() <= 100);
        before = page.older;
        pages += 1;
    }
    let older_ms = elapsed_ms(start);
    format!(
        "first_ms={first_ms:.3} first_rows={first_rows} older_ms={older_ms:.3} pages={pages} metadata_queries={}",
        pages * 2
    )
}

/// The median time of five saves, each after one edit in the first tab.
fn median_save_ms(store: &SessionStore, live: &mut [WorkspaceTab]) -> f64 {
    let mut saves = [0, 1, 2, 3, 4].map(|revision| {
        let buffer = live[0].active_buffer_mut();
        buffer
            .document_mut()
            .replace_exact_with_history(&format!("live edit-{revision}"));
        buffer.is_dirty = true;
        let start = Instant::now();
        store.persist_profiled(live, 0, 16.0, false).unwrap();
        elapsed_ms(start)
    });
    saves.sort_by(f64::total_cmp);
    saves[2]
}

/// Switches to the timeline and waits for its rows.
fn show_timeline(h: &mut Harness<'_, ScratchpadApp>) {
    h.get_by_label("Timeline").click();
    for _ in 0..30 {
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// The average time of 20 calls of `step`.
fn average_us(mut step: impl FnMut()) -> u128 {
    let start = Instant::now();
    for _ in 0..20 {
        step();
    }
    start.elapsed().as_micros() / 20
}

fn scroll_once(h: &mut Harness<'_, ScratchpadApp>) {
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Wheel,
        phase: egui::TouchPhase::Move,
        delta: egui::vec2(0.0, -60.0),
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(1);
}

fn resident_memory() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|line| line.starts_with("VmRSS:"));
    line.unwrap().to_owned()
}
