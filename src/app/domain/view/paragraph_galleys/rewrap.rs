//! Wrapping a line at another width without shaping its text again.
//!
//! What a line costs to lay out is finding its glyphs, which do not depend on
//! the width it wraps at. When a table's columns change width (the window or
//! a column is resized), hundreds of cells wrap anew in every frame. So the
//! glyphs of a line are kept as laid out on one row, and that row is cut
//! where egui would cut it (`line_break` in epaint's `text_layout.rs`, egui
//! 0.38; `rewrap_tests.rs` compares the galleys). Whatever that takes more
//! than cutting for is left to egui.
use eframe::egui::{
    Align, Color32, Galley, Pos2, Rect, Stroke,
    emath::GuiRounding as _,
    epaint::{
        Mesh, Vertex,
        text::{Glyph, PlacedRow, Row, RowVisuals},
    },
    text::{LayoutJob, LayoutSection},
    vec2,
};
use std::ops::Range;
use std::sync::Arc;

/// Vertices and indices of a glyph that shows anything.
const VERTICES: usize = 4;
const INDICES: usize = 6;

/// Whether cutting one row up can lay `job`, of one line, out: it wraps, and
/// nothing is drawn but glyphs.
pub(super) fn can_cut(job: &LayoutJob) -> bool {
    let glyphs_only = |section: &LayoutSection| {
        let format = &section.format;
        format.background == Color32::TRANSPARENT
            && format.background_stroke.is_empty()
            && format.underline == Stroke::NONE
            && format.strikethrough == Stroke::NONE
            && section.wrap_indent == 0.0
    };
    job.wrap.max_width.is_finite()
        && job.wrap.max_rows == usize::MAX
        && !job.wrap.break_anywhere
        && (job.halign, job.justify) == (Align::LEFT, false)
        && job.first_row_min_height == 0.0
        && job.round_output_to_gui
        && job.sections.iter().all(glyphs_only)
}

/// The galley egui lays `job` out as, made from `unwrapped`, the same job laid
/// out with no wrapping. `None` when it is more than its row cut up: it fits
/// the width, or its glyphs differ in height.
pub(super) fn rewrap(unwrapped: &Galley, job: LayoutJob) -> Option<Galley> {
    let [whole] = unwrapped.rows.as_slice() else {
        return None;
    };
    let glyphs = &whole.glyphs;
    let first = glyphs.first()?;
    let pixel = 1.0 / unwrapped.pixels_per_point;
    let width = job.wrap.max_width.round();
    let one_height = |glyph: &Glyph| glyph.line_height == first.line_height;
    if whole.size.x <= width + 0.5 + pixel || first.pos.x != 0.0 || !glyphs.iter().all(one_height) {
        return None;
    }
    let mut cut = Cut::new(unwrapped, whole, first.line_height);
    let mut start = 0;
    for index in 0..glyphs.len() {
        // egui adds the half too.
        if glyphs[index].max_x() - glyphs[start].pos.x > width + 0.5
            && let Some(last) = last_kept(glyphs, start..index)
        {
            cut.push(start..last + 1);
            start = last + 1;
        }
    }
    cut.push(start..glyphs.len());
    Some(cut.finish(job, width))
}

/// The last glyph of a row of the glyphs `row` when the one after them does
/// not fit; `None` when they are none.
fn last_kept(glyphs: &[Glyph], row: Range<usize>) -> Option<usize> {
    let any = row.clone().next_back()?;
    let (mut dash, mut punctuation) = (None, None);
    for index in row.rev() {
        let next = glyphs.get(index + 1).map(|glyph| glyph.chr);
        match Break::between(glyphs[index].chr, next) {
            Some(Break::Word) => return Some(index),
            Some(Break::Dash) => dash = dash.or(Some(index)),
            Some(Break::Punctuation) => punctuation = punctuation.or(Some(index)),
            None => {}
        }
    }
    dash.or(punctuation).or(Some(any))
}

/// How good a place to end a row a glyph is, best first.
enum Break {
    Word,
    Dash,
    Punctuation,
}

impl Break {
    #[inline]
    fn between(chr: char, next: Option<char>) -> Option<Self> {
        if is_breaking_space(chr) || is_cjk(chr) && next.is_none_or(starts_a_row_after_cjk) {
            Some(Self::Word)
        } else if chr == '-' {
            Some(Self::Dash)
        } else if chr.is_ascii_punctuation() {
            Some(Self::Punctuation)
        } else {
            next.is_some_and(is_cjk).then_some(Self::Word)
        }
    }
}

/// Whether a row may end after `chr`, with `next` on the next one, without a
/// word cut in two.
pub(crate) fn word_ends(chr: char, next: Option<char>) -> bool {
    matches!(Break::between(chr, next), Some(Break::Word | Break::Dash))
}

fn is_breaking_space(chr: char) -> bool {
    chr.is_whitespace() && !matches!(chr, '\u{00A0}' | '\u{2007}' | '\u{202F}')
}

fn is_cjk(chr: char) -> bool {
    matches!(chr,
        '\u{4E00}'..='\u{9FFF}'
        | '\u{3400}'..='\u{4DBF}'
        | '\u{2B740}'..='\u{2B81F}'
        | '\u{3040}'..='\u{30FF}')
}

fn starts_a_row_after_cjk(chr: char) -> bool {
    !concat!(
        ")]｝〕〉》」』】〙〗〟'\"｠»",
        "ヽヾーァィゥェォッャュョヮヵヶぁぃぅぇぉっゃゅょゎゕゖㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿ々〻",
        "‐゠–〜?!‼⁇⁈⁉・、:;,。.！％），．：；？］”’…",
    )
    .contains(chr)
}

/// A row cut into rows.
struct Cut<'a> {
    unwrapped: &'a Galley,
    whole: &'a PlacedRow,
    /// A row with nothing in it.
    blank: Row,
    row_height: f32,
    rows: Vec<PlacedRow>,
    rect: Rect,
    mesh_bounds: Rect,
    vertices: usize,
}

impl<'a> Cut<'a> {
    fn new(unwrapped: &'a Galley, whole: &'a PlacedRow, line_height: f32) -> Self {
        let mut blank = Row::clone(&whole.row);
        blank.glyphs = Vec::new();
        blank.visuals = RowVisuals::default();
        Self {
            unwrapped,
            whole,
            blank,
            row_height: line_height.round_to_pixels(unwrapped.pixels_per_point),
            rows: Vec::new(),
            rect: Rect::ZERO,
            mesh_bounds: Rect::NOTHING,
            vertices: 0,
        }
    }

    /// Adds a row of `glyphs`, which are not none.
    fn push(&mut self, glyphs: Range<usize>) {
        let whole = &self.whole.glyphs;
        let first_vertex =
            |index: usize| (whole.get(index)).map(|glyph: &Glyph| glyph.first_vertex as usize);
        let mesh = &self.whole.visuals.mesh;
        let start = first_vertex(glyphs.start).unwrap_or_default();
        let end = first_vertex(glyphs.end).unwrap_or(mesh.vertices.len());
        let left = whole[glyphs.start].pos.x;
        let mut row = self.blank.clone();
        row.glyphs = whole[glyphs].to_vec();
        for glyph in &mut row.glyphs {
            glyph.pos.x -= left;
            glyph.first_vertex -= start as u32;
        }
        let width = row.glyphs.last().map_or(0.0, Glyph::max_x);
        row.visuals = visuals(mesh, start..end, left);
        let pixels_per_point = self.unwrapped.pixels_per_point;
        let top = (self.rows.len() as f32 * self.row_height).round_to_pixels(pixels_per_point);
        let pos = Pos2::new(0.0, top);
        self.rect |= Rect::from_min_size(pos, vec2(width, self.row_height));
        self.mesh_bounds |= row.visuals.mesh_bounds.translate(pos.to_vec2());
        self.vertices += end - start;
        row.size = vec2(width, self.row_height).round_ui();
        self.rows.push(PlacedRow {
            pos,
            row: Arc::new(row),
            ends_with_newline: false,
        });
    }

    /// The galley of the rows, laid out from `job`, which wraps at `width`.
    fn finish(self, mut job: LayoutJob, width: f32) -> Galley {
        job.wrap.max_width = width;
        let mut rect = self.rect.round_ui();
        if self.rect.width() <= width + 1.0 {
            rect.max.x = rect.max.x.min(rect.min.x + width).floor_ui();
        }
        let mut galley = self.unwrapped.clone();
        galley.job = Arc::new(job);
        galley.rows = self.rows;
        galley.rect = rect;
        galley.mesh_bounds = self.mesh_bounds;
        galley.num_vertices = self.vertices;
        galley.num_indices = self.vertices / VERTICES * INDICES;
        galley
    }
}

/// The part of `mesh`, of glyphs only, with the vertices `range`, moved left
/// by `left`.
fn visuals(mesh: &Mesh, range: Range<usize>, left: f32) -> RowVisuals {
    let quads = range.start / VERTICES * INDICES..range.end / VERTICES * INDICES;
    let vertices = mesh.vertices[range.clone()].iter().map(|vertex| Vertex {
        pos: vertex.pos - vec2(left, 0.0),
        ..*vertex
    });
    let indices = mesh.indices[quads].iter();
    let mesh = Mesh {
        indices: indices.map(|index| index - range.start as u32).collect(),
        vertices: vertices.collect(),
        texture_id: mesh.texture_id,
    };
    RowVisuals {
        mesh_bounds: mesh.calc_bounds(),
        glyph_index_start: 0,
        glyph_vertex_range: 0..mesh.vertices.len(),
        mesh,
    }
}

#[cfg(test)]
#[path = "rewrap_tests.rs"]
mod tests;
