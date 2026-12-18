//! Typing in one cell of a document with thousands of small grid tables,
//! all of them already found by the table locator (the document was
//! scrolled through): per-keystroke work must not grow with the number of
//! tables the locator holds.
use super::super::support::install_profile_tab;
use super::table_input::set_caret;
use crate::ScratchpadApp;
use crate::app::domain::markdown::SliceLines;
use crate::app::domain::{BufferState, WorkspaceTab};

/// Tables in the document.
pub(crate) const MANY_TABLES: usize = 5_000;
/// One table and the blank line after it.
const TABLE: &str = "| key | value |\n|---|---|\n| a | 1 |\n\n";
const TABLE_LINES: usize = 4;
/// Lines per slice when the document is scrolled through, about a window's.
const SLICE_LINES: usize = 80;

/// The document's bytes.
#[must_use]
pub(crate) fn document_bytes() -> usize {
    TABLE.len() * MANY_TABLES
}

pub(super) fn install(app: &mut ScratchpadApp) {
    let mut buffer = BufferState::new(
        "editor_frames_many_tables.md".to_owned(),
        TABLE.repeat(MANY_TABLES),
        None,
    );
    buffer.markdown = true;
    install_profile_tab(app, WorkspaceTab::new(buffer), |_| ());
}

/// Untimed, after the fence index is complete: every slice of the document
/// is looked up once, as scrolling through it does, so the locator holds
/// every table; then the caret goes after the `a` of the first table's body
/// row.
pub(super) fn prepare(app: &mut ScratchpadApp) {
    let Some(tab) = app.tab_manager.active_tab() else {
        return;
    };
    let buffer = tab.active_buffer();
    let id = buffer.id;
    let text = buffer.text();
    let registry = &mut app.state.background_io.markdown_fences;
    if let Some(mut fences) = registry.take(id) {
        let lines: Vec<&str> = text.split('\n').collect();
        let tree = buffer.document().piece_tree();
        for (index, slice) in lines.chunks(SLICE_LINES).enumerate() {
            let slice = slice.join("\n");
            let _ = fences.grid_tables(
                tree,
                SliceLines {
                    text: &slice,
                    first_line: index * SLICE_LINES,
                },
            );
        }
        assert_eq!(
            fences.tables().cached_tables(),
            MANY_TABLES,
            "every table is cached"
        );
        registry.put_back(id, fences);
    }
    set_caret(app, TABLE_LINES - 2, "| a".len());
}
