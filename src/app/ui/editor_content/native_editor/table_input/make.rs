//! "Make this a table" at the view's caret or selection (the rules are in
//! `domain::markdown::table_make`): one undo step, for text that no grid
//! was drawn for. Works out the edit afresh from the current text each time.
use super::commands::replace_in_lines;
use super::navigation::try_line_start;
use crate::app::domain::markdown::{DocumentFences, MakeTable, PointedLines, make_table};
use crate::app::domain::{BufferState, EditorViewState};

/// Whether "Make this a table" can change the lines at the view's caret or
/// selection; `None` when they hold no pipe, and it is not offered.
pub(crate) fn can_make_table(
    buffer: &mut BufferState,
    view: &EditorViewState,
    fences: &mut DocumentFences,
) -> Option<bool> {
    plan(buffer, view, fences).map(|plan| plan != MakeTable::Refused)
}

/// Makes the lines at the view's caret or selection a table. The caret
/// stays with the text it was at. False, with nothing changed, if they
/// cannot become one.
pub(crate) fn make_table_at_caret(
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    fences: &mut DocumentFences,
) -> bool {
    let Some(MakeTable::Possible(made)) = plan(buffer, view, fences) else {
        return false;
    };
    let tree = buffer.document().piece_tree();
    let (Some(start), Some(cursor)) = (try_line_start(tree, made.lines.start), view.cursor_range)
    else {
        return false;
    };
    let caret = match cursor.primary.index.checked_sub(start) {
        Some(at) => start + made.moved(at),
        None => cursor.primary.index,
    };
    let lines = made.lines.clone();
    let applied = replace_in_lines(buffer, view, lines, start, made.into_replacements(), caret);
    if applied {
        view.drawn_grids = None;
    }
    applied
}

fn plan(
    buffer: &mut BufferState,
    view: &EditorViewState,
    fences: &mut DocumentFences,
) -> Option<MakeTable> {
    if buffer.is_preparing_text() || buffer.is_loading_preview {
        return None;
    }
    let pointed = pointed_lines(buffer, view)?;
    fences.catch_up(buffer.document_mut());
    make_table(buffer.document().piece_tree(), fences.index(), &pointed)
}

/// The selected lines if there are several (one that the selection only
/// reaches the start of is not), else the caret's.
fn pointed_lines(buffer: &BufferState, view: &EditorViewState) -> Option<PointedLines> {
    let cursor = view.cursor_range?;
    let tree = buffer.document().piece_tree();
    let (start, end) = cursor.sorted_indices();
    let first = tree.try_line_index_at_offset(start).ok()?;
    let mut last = tree.try_line_index_at_offset(end).ok()?;
    if last > first && try_line_start(tree, last)? == end {
        last -= 1;
    }
    Some(if last > first {
        PointedLines::Selected(first..last + 1)
    } else {
        PointedLines::Caret(first)
    })
}
