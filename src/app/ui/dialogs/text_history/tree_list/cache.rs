use super::{
    Arc, BufferState, Edge, HashMap, HashSet, HistoryToken, Prepared, Row, TreeRows, ViewRows, egui,
};
use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap};

pub(super) fn key(buffer: &BufferState) -> egui::Id {
    egui::Id::unique(("history.tree.rows", buffer.id))
}

pub(super) fn tree(ctx: &egui::Context, buffer: &BufferState) -> Arc<TreeRows> {
    let structure = buffer.document().history_structure_key();
    let key = key(buffer);
    if let Some(tree) = ctx.data(|d| d.get_temp::<Arc<TreeRows>>(key))
        && tree.structure == structure
    {
        return tree;
    }
    let tree = Arc::new(build(buffer));
    ctx.data_mut(|d| d.insert_temp(key, tree.clone()));
    tree
}

fn build(buffer: &BufferState) -> TreeRows {
    let entries = buffer.document().history_entries();
    let mut children: HashMap<u64, Vec<u64>> = HashMap::new();
    for entry in entries.iter() {
        children.entry(entry.parent_id).or_default().push(entry.id);
    }
    let (mut rows, positions) = preorder(&children, entries.len() + 1);
    let lanes = assign_lanes(&mut rows, &positions, &children);
    TreeRows {
        structure: buffer.document().history_structure_key(),
        rows,
        positions,
        max_lane: lanes - 1,
        forks: Arc::new(
            children
                .into_iter()
                .filter_map(|(id, children)| (children.len() > 1).then_some(id))
                .collect(),
        ),
    }
}

/// Rows in depth-first order from the root, each knowing the last row of its subtree.
fn preorder(children: &HashMap<u64, Vec<u64>>, capacity: usize) -> (Vec<Row>, HashMap<u64, usize>) {
    let mut rows: Vec<Row> = Vec::with_capacity(capacity);
    let mut positions: HashMap<u64, usize> = HashMap::new();
    let mut pending = vec![(0, 0, false)];
    // Iterative enter/leave traversal also handles very deep linear histories.
    while let Some((id, parent, leaving)) = pending.pop() {
        if leaving {
            let index = positions[&id];
            rows[index].end = rows.len() - 1;
            continue;
        }
        positions.insert(id, rows.len());
        rows.push(Row {
            id,
            parent,
            lane: 0,
            fork: id != 0 && children.get(&parent).is_some_and(|c| c.len() > 1),
            end: 0,
        });
        pending.push((id, parent, true));
        if let Some(next) = children.get(&id) {
            pending.extend(next.iter().rev().map(|&child| (child, id, false)));
        }
    }
    (rows, positions)
}

/// A first child continues its parent's lane; later children take the lowest lane free
/// for their whole subtree. Returns how many lanes are used.
fn assign_lanes(
    rows: &mut [Row],
    positions: &HashMap<u64, usize>,
    children: &HashMap<u64, Vec<u64>>,
) -> usize {
    let mut occupied = BinaryHeap::new();
    let mut free = BTreeSet::new();
    let mut lanes = 1;
    for index in 0..rows.len() {
        // Lanes whose subtree ended above this row are free again.
        while let Some(&Reverse((end, lane))) = occupied.peek()
            && end < index
        {
            occupied.pop();
            free.insert(lane);
        }
        let parent_lane = rows[index].lane;
        for (n, child) in children
            .get(&rows[index].id)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let child = &mut rows[positions[child]];
            child.lane = if n == 0 {
                parent_lane
            } else {
                let lane = free.pop_first().unwrap_or_else(|| {
                    lanes += 1;
                    lanes - 1
                });
                occupied.push(Reverse((child.end, lane)));
                lane
            };
        }
    }
    lanes
}

pub(super) fn prepare(ctx: &egui::Context, buffer: &BufferState) -> Prepared {
    let key = key(buffer);
    let document = buffer.document();
    let token = document.history_token();
    let changed = ctx.data(|d| d.get_temp::<HistoryToken>(key.with("token"))) != Some(token);
    let tree = tree(ctx, buffer);
    let mut collapsed = ctx
        .data(|d| d.get_temp::<HashSet<u64>>(key.with("collapsed")))
        .unwrap_or_default();
    // After navigation, a collapsed branch that Now has entered opens again.
    collapsed.retain(|id| {
        tree.positions.contains_key(id) && !(changed && document.is_history_node_applied(*id))
    });
    ctx.data_mut(|d| {
        d.insert_temp(key.with("collapsed"), collapsed.clone());
        d.insert_temp(key.with("token"), token);
    });
    let previous = ctx.data(|d| d.get_temp::<Arc<ViewRows>>(key.with("view")));
    let reusable =
        |view: &Arc<ViewRows>| Arc::ptr_eq(&view.tree, &tree) && view.collapsed == collapsed;
    let view = if let Some(view) = previous.filter(reusable) {
        view
    } else {
        let view = Arc::new(view_rows(tree, collapsed));
        ctx.data_mut(|d| d.insert_temp(key.with("view"), view.clone()));
        view
    };
    Prepared { view, changed }
}

/// The rows outside collapsed branches, newest first, and the edges between them.
fn view_rows(tree: Arc<TreeRows>, collapsed: HashSet<u64>) -> ViewRows {
    let mut indices = Vec::new();
    let mut i = 0;
    while i < tree.rows.len() {
        indices.push(i);
        let skip = collapsed.contains(&tree.rows[i].id);
        i = if skip { tree.rows[i].end + 1 } else { i + 1 };
    }
    indices.reverse();
    let positions: HashMap<_, _> = indices
        .iter()
        .enumerate()
        .map(|(i, &row)| (tree.rows[row].id, i))
        .collect();
    let edges = indices
        .iter()
        .enumerate()
        .filter(|&(_, &i)| tree.rows[i].id != 0)
        .filter_map(|(a, &i)| {
            let row = &tree.rows[i];
            Some(Edge {
                id: row.id,
                a,
                b: *positions.get(&row.parent)?,
                lane: row.lane,
                parent_lane: tree.rows[tree.positions[&row.parent]].lane,
            })
        })
        .collect::<Vec<_>>()
        .into();
    ViewRows {
        collapsed,
        tree,
        indices,
        positions,
        edges,
    }
}
