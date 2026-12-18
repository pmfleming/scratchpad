use super::{Arc, BufferState, Edge, Prepared, egui};
use crate::app::{domain::TextDocument, theme};
use std::ops::Range;

#[derive(Clone)]
struct Slice {
    source: Arc<[Edge]>,
    range: Range<usize>,
    edges: Arc<[Edge]>,
}

pub(super) fn paint(
    ui: &egui::Ui,
    buffer: &BufferState,
    prepared: &Prepared,
    index: usize,
    range: Range<usize>,
    rect: egui::Rect,
) -> f32 {
    let view = &prepared.view;
    let edges = visible_edges(ui.ctx(), buffer, &view.edges, range);
    let step = (96.0 / view.tree.max_lane.max(1) as f32).min(12.0);
    let x = |lane| rect.left() + 11.0 + lane as f32 * step;
    let document = buffer.document();
    for edge in edges.iter().filter(|e| e.a <= index && e.b >= index) {
        let stroke = egui::Stroke::new(1.5, color(ui, document, edge.id));
        ui.painter()
            .line_segment(segment(edge, index, rect, x), stroke);
    }
    let row = &view.tree.rows[view.indices[index]];
    paint_dot(
        ui,
        document,
        egui::pos2(x(row.lane), rect.center().y),
        row.id,
    );
    x(view.tree.max_lane) - rect.left() + 9.0
}

/// An edge starts at its child's dot and bends into its parent's lane at the parent.
fn segment(
    edge: &Edge,
    index: usize,
    rect: egui::Rect,
    x: impl Fn(usize) -> f32,
) -> [egui::Pos2; 2] {
    let top = if index == edge.a {
        rect.center().y
    } else {
        rect.top()
    };
    let (bottom, bottom_lane) = if index == edge.b {
        (rect.center().y, edge.parent_lane)
    } else {
        (rect.bottom(), edge.lane)
    };
    [
        egui::pos2(x(edge.lane), top),
        egui::pos2(x(bottom_lane), bottom),
    ]
}

fn color(ui: &egui::Ui, document: &TextDocument, id: u64) -> egui::Color32 {
    if document.is_history_node_applied(id) {
        theme::tab_selected_accent(ui)
    } else if document.is_on_history_route(id) {
        theme::text_muted(ui)
    } else {
        theme::border(ui)
    }
}

fn paint_dot(ui: &egui::Ui, document: &TextDocument, center: egui::Pos2, id: u64) {
    let painter = ui.painter();
    if id == document.history_now() {
        let halo = theme::tab_selected_accent(ui).gamma_multiply(0.28);
        painter.circle_filled(center, 7.0, halo);
        painter.circle_filled(center, 4.0, color(ui, document, id));
    } else {
        let fill = if document.is_history_node_applied(id) {
            color(ui, document, id)
        } else {
            ui.visuals().panel_fill
        };
        painter.circle(
            center,
            3.0,
            fill,
            egui::Stroke::new(1.5, color(ui, document, id)),
        );
    }
}

/// The edges crossing the visible rows, cached until the rows or the graph change.
fn visible_edges(
    ctx: &egui::Context,
    buffer: &BufferState,
    all: &Arc<[Edge]>,
    range: Range<usize>,
) -> Arc<[Edge]> {
    let key = egui::Id::unique(("history.graph.viewport", buffer.id));
    if let Some(slice) = ctx
        .data(|d| d.get_temp::<Slice>(key))
        .filter(|s| Arc::ptr_eq(&s.source, all) && s.range == range)
    {
        return slice.edges;
    }
    let edges: Arc<[Edge]> = all
        .iter()
        .filter(|e| e.a < range.end && e.b >= range.start)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    let slice = Slice {
        source: all.clone(),
        range,
        edges: edges.clone(),
    };
    ctx.data_mut(|d| d.insert_temp(key, slice));
    edges
}
