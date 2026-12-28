//! Tab and Shift+Tab on list items: they move one level in or out whole,
//! wherever the caret is in them, and keep how they are nested.

use super::super::types::CursorRange;
use super::line_break::{LineKind, line_kind};
use super::{apply_edits, selected_line_starts};
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::domain::markdown::{
    DocumentFences, columns, indentation, indentation_of, item_width,
};
use crate::app::domain::{BufferState, PieceSource};
use crate::app::services::settings_store::IndentationStyle;
use std::borrow::Cow;
use std::ops::Range;

/// Chars at the start of a line that are looked at for its marker.
const START_CHARS: usize = 512;
/// Lines above an item that are looked at for the one it goes under.
const LINES_ABOVE: usize = 256;
/// More indentation than this past an item's text makes code of a line.
const MAX_EXTRA_COLUMNS: usize = 3;

/// The start of one line, as far as nesting goes by it.
struct LineStart {
    char: usize,
    /// Its spaces and tabs.
    indentation: String,
    columns: usize,
    /// The width of its marker, if it is a list item.
    item: Option<usize>,
    blank: bool,
}

impl LineStart {
    fn read(tree: &PieceTreeLite, line: usize) -> std::io::Result<Self> {
        let info = tree.try_line_info(line)?;
        let end = info.start_char + info.char_len.min(START_CHARS);
        let text = tree.try_extract_range(info.start_char..end)?;
        let text = text.trim_end_matches(['\r', '\n']);
        let indentation = indentation(text);
        Ok(Self {
            char: info.start_char,
            columns: columns(indentation),
            item: item_width(text),
            blank: indentation.len() == text.len(),
            indentation: indentation.to_owned(),
        })
    }

    /// Whether the line can be a later one of a list: an item, a blank line
    /// or an indented one.
    fn may_continue(&self) -> bool {
        self.item.is_some() || self.blank || self.columns > 0
    }

    /// The edit that puts the line `to` columns in, as chars removed after
    /// the indentation they leave, and the text put there.
    fn moved(&self, to: usize, tabs: bool) -> (Range<usize>, String) {
        let new = indentation_of(to, tabs || self.indentation.contains('\t'));
        let old = self.indentation.as_bytes();
        let same = old.iter().zip(new.as_bytes()).take_while(|(a, b)| a == b);
        let same = same.count();
        let kept = self.char + same;
        (kept..self.char + old.len(), new[same..].to_owned())
    }
}

/// Moves the list items the caret or selection is in. `None`: these lines
/// are no list items (or cannot be read), and nothing was done.
pub(in crate::app::ui::editor_content::native_editor) fn apply_list_nesting(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    fences: &mut DocumentFences,
    outdent: bool,
    (style, width): (IndentationStyle, u8),
) -> Option<CursorRange> {
    fences.catch_up(buffer.document_mut());
    let tree = buffer.document().piece_tree();
    let first = tree
        .try_line_index_at_offset(cursor.sorted_indices().0)
        .ok()?;
    let last = first + selected_line_starts(buffer, cursor).len() - 1;
    // A block of code moves with its item; part of one does not.
    if [first, last]
        .map(|line| line_kind(fences, tree, line))
        .contains(&LineKind::Code)
    {
        return None;
    }
    let mut lines = Vec::new();
    for line in first..=last {
        let line = LineStart::read(tree, line).ok()?;
        if !line.may_continue() {
            return None;
        }
        lines.push(line);
    }
    lines.retain(|line| !line.blank);
    let own_width = lines.first()?.item?;
    let above = items_above(tree, first);
    let from = lines[0].columns;
    let to = if outdent {
        let limit = lines.iter().map(|line| line.columns).min()?;
        outdented(above, from, (style, usize::from(width))).max(from - limit)
    } else {
        indented(above, from, own_width, (style, usize::from(width)))
    };
    let tabs = style == IndentationStyle::TabCharacter;
    let moved = lines.iter().rev().map(|line| {
        let (range, text) = line.moved(line.columns + to - from, tabs);
        (range, Cow::Owned(text))
    });
    let mut edits: Vec<_> = moved.collect();
    let next = moved_cursor(*cursor, &edits);
    if to == from {
        return Some(*cursor);
    }
    apply_edits(buffer, &mut edits, (*cursor, next), PieceSource::Edit).then_some(next)
}

/// The list items above `line`, the nearest first, as far as their list may
/// go: columns and marker width of each.
fn items_above(tree: &PieceTreeLite, line: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
    (line.saturating_sub(LINES_ABOVE)..line)
        .rev()
        .map_while(|line| LineStart::read(tree, line).ok())
        .take_while(LineStart::may_continue)
        .filter_map(|line| Some((line.columns, line.item?)))
}

/// Columns of an item `from` columns in once it is under the item above it:
/// as far as the settings say, but where Markdown takes it for nested. With
/// no item to go under it stays: more indentation would make code of it.
fn indented(
    above: impl Iterator<Item = (usize, usize)>,
    from: usize,
    own_width: usize,
    (style, width): (IndentationStyle, usize),
) -> usize {
    let mut above = above.peekable();
    if above.peek().is_none_or(|&(columns, _)| columns < from) {
        return from;
    }
    let sibling = above.find(|&(columns, _)| columns <= from);
    let text = sibling
        .filter(|&(columns, _)| columns == from)
        .map_or(own_width, |(_, width)| width);
    match style {
        IndentationStyle::TabCharacter => from + columns("\t"),
        IndentationStyle::Spaces => from + width.clamp(text, text + MAX_EXTRA_COLUMNS),
    }
}

/// Columns of an item `from` columns in once it is beside the item it was
/// under.
fn outdented(
    mut above: impl Iterator<Item = (usize, usize)>,
    from: usize,
    (style, width): (IndentationStyle, usize),
) -> usize {
    let parent = above.find(|&(columns, _)| columns < from);
    let step = match style {
        IndentationStyle::TabCharacter => columns("\t"),
        IndentationStyle::Spaces => width,
    };
    parent.map_or(from.saturating_sub(step), |(columns, _)| columns)
}

/// `cursor` after `edits` of the indentation of lines, the last line first.
/// An end inside the text keeps its place there.
fn moved_cursor(mut cursor: CursorRange, edits: &[(Range<usize>, Cow<'_, str>)]) -> CursorRange {
    for end in [&mut cursor.primary, &mut cursor.secondary] {
        let index = end.index;
        for (range, text) in edits.iter().filter(|(range, _)| range.start <= index) {
            // Before the text of its line it stays before it.
            let removed = range.len().min(index - range.start);
            let added = if index >= range.end { text.len() } else { 0 };
            end.index = end.index + added - removed;
        }
    }
    cursor
}
