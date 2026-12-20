//! The strip marking changed lines: one rectangle per block of marked rows
//! at the left edge of the editor's clip, every row of a wrapped line, none
//! for a grid's hidden line, a wedge where lines were deleted, at every
//! scale, and no change to the layout.
use super::support::{Ed, Frame, SCALES, for_each_shape, metrics_guard};
use crate::app::app_state::save_deltas::{LineChanges, SaveDeltaJobs};
use crate::app::domain::buffer::LineRun;
use eframe::egui;

/// The strip of a frame: its rectangles and the tips of its wedges, with
/// the clip rect it was painted in.
#[derive(Debug, Default)]
struct Painted {
    rects: Vec<egui::Rect>,
    wedges: Vec<egui::Pos2>,
    clip: Option<egui::Rect>,
}

fn strip(output: &egui::FullOutput, color: egui::Color32) -> Painted {
    let mut painted = Painted::default();
    for_each_shape(output, |shape, clip| {
        let egui::Shape::Mesh(mesh) = shape else {
            return;
        };
        if mesh.vertices.is_empty() || mesh.vertices.iter().any(|v| v.color != color) {
            return;
        }
        painted.clip = Some(clip);
        let (indices, vertices) = (&mesh.indices, &mesh.vertices);
        let mut at = 0;
        while at < indices.len() {
            let first = indices[at];
            if indices.get(at + 3..at + 6) == Some(&[first + 2, first + 1, first + 3][..]) {
                let corners = vertices[first as usize..first as usize + 4]
                    .iter()
                    .map(|v| v.pos);
                painted
                    .rects
                    .push(egui::Rect::from_points(&corners.collect::<Vec<_>>()));
                at += 6;
            } else {
                painted.wedges.push(vertices[indices[at + 1] as usize].pos);
                at += 3;
            }
        }
    });
    painted
}

/// An editor on `text` whose lines `runs` differ from the disk file.
fn editor(text: &str, runs: &[(usize, usize)], markdown: bool, scale: f32) -> Ed {
    let mut ed = Ed::new(text, markdown);
    ed.ctx.set_pixels_per_point(scale);
    ed.buffer.document_mut().start_save_delta(true);
    let runs = runs
        .iter()
        .map(|&(start, len)| LineRun { start, len })
        .collect();
    ed.buffer.document_mut().set_save_delta_runs(runs);
    ed.line_changes = Some(SaveDeltaJobs::default());
    ed
}

fn color(ed: &Ed) -> egui::Color32 {
    ed.line_changes
        .as_ref()
        .unwrap()
        .color(LineChanges::Unsaved)
}

/// A settled frame of an editor on `text` whose lines `runs` differ, and its
/// strip.
fn settled(text: &str, runs: &[(usize, usize)], markdown: bool, scale: f32) -> (Frame, Painted) {
    let mut ed = editor(text, runs, markdown, scale);
    let frame = ed.settle();
    let painted = strip(&frame.output, color(&ed));
    (frame, painted)
}

const LONG: &str = "a line long enough to wrap at the width of the view, twice over, so that it takes three rows of the editor and then some more";

#[test]
fn each_row_of_a_marked_line_is_marked_at_the_clip_edge_at_every_scale() {
    let _metrics = metrics_guard();
    let text = format!("short\n{LONG} {LONG} {LONG}\nafter\nend");
    for scale in SCALES {
        let (frame, painted) = settled(&text, &[(1, 1), (4, 0)], false, scale);
        let rows = &frame.galley.rows;
        assert!(rows.len() >= 6, "scale {scale}: the long line wraps");
        let clip = painted.clip.expect("a strip");
        assert_eq!(painted.rects.len(), 1, "scale {scale}: one block");
        let rect = painted.rects[0];
        let px = |points: f32| points * scale;
        assert!(
            (px(rect.left()) - px(clip.left()).round()).abs() < 0.01,
            "scale {scale}: at the clip edge"
        );
        assert!(
            (px(rect.width()) - px(3.0).round()).abs() < 0.01,
            "scale {scale}: 3 points wide, whole pixels"
        );
        let last_wrapped = rows.len() - 3;
        let top = frame.origin.y + rows[1].rect().min.y;
        let bottom = frame.origin.y + rows[last_wrapped].rect().max.y;
        assert!(
            (rect.top() - top).abs() < 1.0 / scale,
            "scale {scale}: {rect:?} from {top}"
        );
        assert!(
            (rect.bottom() - bottom).abs() < 1.0 / scale,
            "scale {scale}: {rect:?} to {bottom}"
        );
        let end = frame.origin.y + rows.last().unwrap().rect().max.y;
        assert_eq!(
            painted.wedges.len(),
            1,
            "scale {scale}: the deletion at the end"
        );
        assert!(
            (painted.wedges[0].y - end).abs() < 0.01,
            "scale {scale}: below the last line"
        );
    }
}

#[test]
fn a_grids_hidden_line_neither_marks_nor_breaks_the_block() {
    let _metrics = metrics_guard();
    let text = "Intro\n\n| Name | Qty |\n|------|-----:|\n| apple pie | 3 |\n\nAfter";
    let (frame, painted) = settled(text, &[(2, 3)], true, 1.0);
    assert_eq!(painted.rects.len(), 1, "{painted:?}");
    let rows: Vec<egui::Rect> = frame.galley.rows.iter().map(|row| row.rect()).collect();
    assert_eq!(rows[3].height(), 0.0, "the delimiter line is hidden");
    let height = painted.rects[0].height();
    let expected = rows[2].height() + rows[4].height();
    assert!((height - expected).abs() < 0.01, "two rows high: {height}");
}

#[test]
fn a_deletion_above_the_first_line_is_a_wedge_and_no_runs_show_nothing() {
    let _metrics = metrics_guard();
    let (frame, painted) = settled("x", &[(0, 0)], false, 1.0);
    assert_eq!(
        (painted.rects.len(), painted.wedges.len()),
        (0, 1),
        "a wedge"
    );
    let top = frame.origin.y + frame.galley.rows[0].rect().min.y;
    assert!(
        (painted.wedges[0].y - top).abs() < 0.01,
        "above the first line"
    );
    let (_, painted) = settled("a\nb", &[], false, 1.0);
    assert!(painted.clip.is_none(), "no strip");
}

#[test]
fn the_strip_changes_no_layout() {
    let _metrics = metrics_guard();
    let text = format!("one\n{LONG}\n| a | b |\n| --- | --- |\n| c | d |");
    let glyphs = |galley: &egui::Galley| -> Vec<(egui::Rect, Vec<(char, egui::Pos2)>)> {
        let row = |row: &egui::epaint::text::PlacedRow| {
            let glyphs = row
                .glyphs
                .iter()
                .map(|g| (g.chr, row.pos + g.pos.to_vec2()));
            (row.rect(), glyphs.collect())
        };
        galley.rows.iter().map(row).collect()
    };
    for markdown in [false, true] {
        let mut on = editor(&text, &[(0, 2), (4, 0)], markdown, 1.0);
        let mut off = editor(&text, &[(0, 2), (4, 0)], markdown, 1.0);
        off.line_changes = None;
        let (on, off) = (on.settle(), off.settle());
        assert_eq!(
            glyphs(&on.galley),
            glyphs(&off.galley),
            "markdown {markdown}"
        );
        assert_eq!(on.origin, off.origin, "markdown {markdown}");
    }
}

#[test]
fn the_editors_description_says_when_the_carets_line_is_changed() {
    let _metrics = metrics_guard();
    let description = |ed: &mut Ed, caret: usize| -> Option<String> {
        ed.caret_at(caret);
        let frame = ed.settle();
        let update = frame.output.platform_output.accesskit_update?;
        update
            .nodes
            .iter()
            .find_map(|(_, node)| node.description().map(str::to_owned))
    };
    let mut ed = editor("one\ntwo\nthree", &[(1, 1)], false, 1.0);
    ed.ctx.enable_accesskit();
    assert_eq!(description(&mut ed, 0), None, "an unchanged line");
    assert_eq!(
        description(&mut ed, 5).as_deref(),
        Some(LineChanges::Unsaved.caret_line_description()),
        "a changed line"
    );
}
