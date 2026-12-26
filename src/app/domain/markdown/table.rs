//! Pipe-table rows and delimiter rows (GitHub Flavored Markdown).
//!
//! The classifiers report what a line contains. Whether a run of rows forms a
//! table the editor will show as a grid (outer pipes on every row, equal cell
//! counts, caps) is the table locator's decision, not theirs.
use std::ops::Range;

/// One cell of a row: the text between two cell separators, as written,
/// including any padding spaces and escaped pipes. Ranges are into the line
/// passed to the classifier, in bytes and in chars (the editor's offsets).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TableCell {
    pub(crate) bytes: Range<usize>,
    pub(crate) chars: Range<usize>,
}

/// A line containing at least one unescaped pipe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TableRow {
    pub(crate) cells: Vec<TableCell>,
    /// The first non-blank character is a pipe.
    pub(crate) leading_pipe: bool,
    /// The last non-blank character is a pipe (not the same one as the
    /// leading pipe).
    pub(crate) trailing_pipe: bool,
}

impl TableRow {
    /// Both outer pipes are present, as strict table eligibility requires.
    #[must_use]
    pub(crate) fn has_outer_pipes(&self) -> bool {
        self.leading_pipe && self.trailing_pipe
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColumnAlignment {
    /// `---`
    Default,
    /// `:--`
    Left,
    /// `:-:`
    Center,
    /// `--:`
    Right,
}

/// A row whose every cell is a run of hyphens with optional alignment colons
/// and surrounding blanks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TableDelimiter {
    pub(crate) row: TableRow,
    pub(crate) alignments: Vec<ColumnAlignment>,
}

/// The cells of `line`, if it contains at least one unescaped pipe and is not
/// indented code (four spaces or a tab before the first character).
///
/// A pipe directly after a backslash is escaped and belongs to its cell, as
/// in cmark-gfm; code spans do not protect pipes. A trailing line ending is
/// ignored.
#[must_use]
pub(crate) fn table_row(line: &str) -> Option<TableRow> {
    let content = super::line_content(line);
    let bytes = content.as_bytes();
    let start = bytes
        .iter()
        .position(|byte| !matches!(byte, b' ' | b'\t'))?;
    if bytes.get(..start)?.contains(&b'\t') || start > 3 {
        return None;
    }
    let end = bytes
        .iter()
        .rposition(|byte| !matches!(byte, b' ' | b'\t'))?
        + 1;
    let pipes = unescaped_pipes(bytes, start..end);
    let (first, last) = (*pipes.first()?, *pipes.last()?);
    let leading_pipe = first == start;
    let trailing_pipe = last + 1 == end && !(leading_pipe && pipes.len() == 1);
    let mut bounds = Vec::with_capacity(pipes.len() + 2);
    if !leading_pipe {
        bounds.push(start);
    }
    bounds.extend(pipes.iter().copied());
    if !trailing_pipe {
        bounds.push(end);
    }
    Some(TableRow {
        cells: cells_between(content, &bounds, leading_pipe),
        leading_pipe,
        trailing_pipe,
    })
}

/// The delimiter row in `line`, if it is one: every cell, trimmed of spaces
/// and tabs, is `:?-+:?`.
#[must_use]
pub(crate) fn table_delimiter(line: &str) -> Option<TableDelimiter> {
    let row = table_row(line)?;
    let content = super::line_content(line);
    let alignments = row
        .cells
        .iter()
        .map(|cell| delimiter_alignment(content.get(cell.bytes.clone())?))
        .collect::<Option<Vec<_>>>()?;
    Some(TableDelimiter { row, alignments })
}

/// The cells of the paragraph line or row `line` (GFM): the parts between its
/// unescaped pipes, outer pipes aside. A line without a pipe is one cell; a lone pipe is none.
#[must_use]
pub(super) fn row_cells(line: &str) -> usize {
    let content = super::line_content(line).trim_matches([' ', '\t']);
    let bytes = content.as_bytes();
    let pipes = memchr::memchr_iter(b'|', bytes)
        .filter(|&index| index == 0 || bytes.get(index - 1) != Some(&b'\\'))
        .count();
    let leading = bytes.first() == Some(&b'|');
    let trailing = content.ends_with('|') && !content.ends_with("\\|");
    (pipes + 1).saturating_sub(usize::from(leading) + usize::from(trailing))
}

/// The cells of the delimiter row in `line`, if it is one, with or without
/// outer pipes, or any pipe.
#[must_use]
pub(super) fn delimiter_cells(line: &str) -> Option<usize> {
    let content = super::line_content(line);
    let possible = |byte: &u8| matches!(byte, b'|' | b'-' | b':' | b' ' | b'\t');
    if !content.as_bytes().iter().all(possible) {
        return None;
    }
    match table_delimiter(content) {
        Some(delimiter) => Some(delimiter.alignments.len()),
        None => delimiter_alignment(content).map(|_| 1),
    }
}

fn delimiter_alignment(cell: &str) -> Option<ColumnAlignment> {
    let cell = cell.trim_matches([' ', '\t']);
    let (left, cell) = cell
        .strip_prefix(':')
        .map_or((false, cell), |rest| (true, rest));
    let (right, cell) = cell
        .strip_suffix(':')
        .map_or((false, cell), |rest| (true, rest));
    if cell.is_empty() || !cell.bytes().all(|byte| byte == b'-') {
        return None;
    }
    Some(match (left, right) {
        (false, false) => ColumnAlignment::Default,
        (true, false) => ColumnAlignment::Left,
        (true, true) => ColumnAlignment::Center,
        (false, true) => ColumnAlignment::Right,
    })
}

fn unescaped_pipes(bytes: &[u8], range: Range<usize>) -> Vec<usize> {
    range
        .filter(|&index| {
            bytes.get(index) == Some(&b'|') && (index == 0 || bytes.get(index - 1) != Some(&b'\\'))
        })
        .collect()
}

/// Cells between consecutive `bounds`. A bound that is a pipe is excluded
/// from the cells on both sides; the first bound is a pipe only when the row
/// has a leading pipe, and the last only when it has a trailing pipe, which
/// the caller encodes by which bounds it pushed.
fn cells_between(content: &str, bounds: &[usize], leading_pipe: bool) -> Vec<TableCell> {
    let char_at = CharOffsets::new(content, bounds);
    bounds
        .windows(2)
        .enumerate()
        .map(|(index, pair)| {
            let (left, right) = (pair[0], pair[1]);
            let after_pipe = index > 0 || leading_pipe;
            let start = if after_pipe { left + 1 } else { left };
            TableCell {
                bytes: start..right,
                chars: char_at.of(start)..char_at.of(right),
            }
        })
        .collect()
}

/// Char offsets of selected byte offsets of one line, computed in one pass.
struct CharOffsets {
    pairs: Vec<(usize, usize)>,
}

impl CharOffsets {
    fn new(content: &str, bounds: &[usize]) -> Self {
        let mut wanted: Vec<usize> = bounds
            .iter()
            .flat_map(|&bound| [bound, bound + 1])
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        let mut pairs = Vec::with_capacity(wanted.len());
        let mut wanted = wanted.into_iter().peekable();
        let ends = content.char_indices().chain([(content.len(), ' ')]);
        for (chars, (byte, _)) in ends.enumerate() {
            while let Some(next) = wanted.next_if(|next| *next <= byte) {
                if next == byte {
                    pairs.push((byte, chars));
                }
            }
        }
        Self { pairs }
    }

    fn of(&self, byte: usize) -> usize {
        self.pairs
            .binary_search_by_key(&byte, |(offset, _)| *offset)
            .map_or(0, |index| self.pairs[index].1)
    }
}
