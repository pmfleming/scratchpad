//! "Make this a table" at the view's caret or selection (the rules are in
//! `domain::markdown::table_make`): one undo step, for text that no grid
//! was drawn for. Works out the edit afresh from the current text each time.
use super::commands::{command_cell, replace_in_lines};
use super::navigation::try_line_start;
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::domain::markdown::{
    DocumentFences, MadeTable, MakeTable, PointedLines, make_table, plain_text,
};
use crate::app::domain::{BufferState, EditorViewState};

/// Whether "Make this a table" can change the lines at the view's caret or
/// selection; `None` when they hold no pipe, and it is not offered.
pub(crate) fn can_make_table(
    buffer: &mut BufferState,
    view: &EditorViewState,
    fences: &mut DocumentFences,
) -> Option<bool> {
    // The open menu asks in every frame: it does not wait for the disk.
    let shown = |tree: &PieceTreeLite, offset| {
        let position = tree.shown_position(offset)?;
        Some((position.line_index, position.column_index))
    };
    let pointed = pointed_lines(buffer, view, shown)?;
    fences.catch_up(buffer.document_mut());
    let revision = buffer.document_revision();
    fences.can_make_table(buffer.document().piece_tree(), revision, pointed)
}

/// Makes the lines at the view's caret or selection a table. The caret
/// stays with the text it was at. False, with nothing changed, if they
/// cannot become one.
pub(crate) fn make_table_at_caret(
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    fences: &mut DocumentFences,
) -> bool {
    let read = |tree: &PieceTreeLite, offset| {
        let line = tree.try_line_index_at_offset(offset).ok()?;
        Some((line, offset - try_line_start(tree, line)?))
    };
    let Some(pointed) = pointed_lines(buffer, view, read) else {
        return false;
    };
    fences.catch_up(buffer.document_mut());
    let made = make_table(buffer.document().piece_tree(), fences.index(), &pointed);
    let Some(MakeTable::Possible(made)) = made else {
        return false;
    };
    apply(buffer, view, made)
}

/// Makes the table at the view's caret plain text, as one undo step. The
/// caret stays with the text it was at. False, with nothing changed, if it
/// is in no grid drawn for the current text.
pub(crate) fn make_plain_text_at_caret(
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    fences: &mut DocumentFences,
) -> bool {
    let table = command_cell(buffer, view, fences);
    table.is_some_and(|(table, _)| apply(buffer, view, plain_text(&table)))
}

fn apply(buffer: &mut BufferState, view: &mut EditorViewState, made: MadeTable) -> bool {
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

/// The selected lines if there are several (one that the selection only
/// reaches the start of is not), else the caret's; `None` while the text
/// cannot be edited. `position` says the line and column of an offset.
fn pointed_lines(
    buffer: &BufferState,
    view: &EditorViewState,
    position: impl Fn(&PieceTreeLite, usize) -> Option<(usize, usize)>,
) -> Option<PointedLines> {
    if buffer.is_preparing_text() || buffer.is_loading_preview {
        return None;
    }
    let cursor = view.cursor_range?;
    let tree = buffer.document().piece_tree();
    let (start, end) = cursor.sorted_indices();
    let (first, _) = position(tree, start)?;
    let (mut last, column) = position(tree, end)?;
    if last > first && column == 0 {
        last -= 1;
    }
    Some(if last > first {
        PointedLines::Selected(first..last + 1)
    } else {
        PointedLines::Caret(first)
    })
}
