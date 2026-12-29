use crate::app::domain::ViewId;
use std::collections::{HashMap, HashSet};

mod movement;
mod split;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PaneBranch {
    First,
    Second,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TileDirection {
    Left,
    Right,
    Up,
    Down,
}

pub(crate) type SplitPath = Vec<PaneBranch>;

#[derive(Clone, PartialEq)]
pub enum PaneNode {
    Leaf {
        view_id: ViewId,
    },
    Split {
        axis: SplitAxis,
        ratio: f32,
        first: Box<PaneNode>,
        second: Box<PaneNode>,
    },
}

impl PaneNode {
    #[must_use]
    pub fn leaf(view_id: ViewId) -> Self {
        Self::Leaf { view_id }
    }

    #[must_use]
    pub(crate) fn leaf_count(&self) -> usize {
        match self {
            Self::Leaf { .. } => 1,
            Self::Split { first, second, .. } => first.leaf_count() + second.leaf_count(),
        }
    }

    /// Gives each view the id that `new_ids` has for it.
    pub(crate) fn rename_views(&mut self, new_ids: &HashMap<ViewId, ViewId>) {
        match self {
            Self::Leaf { view_id } => *view_id = new_ids.get(view_id).copied().unwrap_or(*view_id),
            Self::Split { first, second, .. } => {
                first.rename_views(new_ids);
                second.rename_views(new_ids);
            }
        }
    }

    pub(crate) fn remove_view(&mut self, target: ViewId) -> bool {
        if let Some(replacement) = self.replacement_after_removing_leaf(target) {
            *self = replacement;
            return true;
        }

        match self {
            Self::Leaf { .. } => false,
            Self::Split { first, second, .. } => {
                first.remove_view(target) || second.remove_view(target)
            }
        }
    }

    pub(crate) fn retain_views(&mut self, valid_view_ids: &HashSet<ViewId>) -> bool {
        match self {
            Self::Leaf { view_id } => valid_view_ids.contains(view_id),
            Self::Split { first, second, .. } => {
                let first_valid = first.retain_views(valid_view_ids);
                let second_valid = second.retain_views(valid_view_ids);

                match (first_valid, second_valid) {
                    (true, true) => true,
                    (true, false) => {
                        *self = (**first).clone();
                        true
                    }
                    (false, true) => {
                        *self = (**second).clone();
                        true
                    }
                    (false, false) => false,
                }
            }
        }
    }

    pub(crate) fn collect_view_ids(&self, output: &mut HashSet<ViewId>) {
        match self {
            Self::Leaf { view_id } => {
                output.insert(*view_id);
            }
            Self::Split { first, second, .. } => {
                first.collect_view_ids(output);
                second.collect_view_ids(output);
            }
        }
    }

    pub(crate) fn collect_view_ids_in_order(&self, output: &mut Vec<ViewId>) {
        match self {
            Self::Leaf { view_id } => output.push(*view_id),
            Self::Split { first, second, .. } => {
                first.collect_view_ids_in_order(output);
                second.collect_view_ids_in_order(output);
            }
        }
    }

    #[must_use]
    pub fn contains_view(&self, target: ViewId) -> bool {
        match self {
            Self::Leaf { view_id } => *view_id == target,
            Self::Split { first, second, .. } => {
                first.contains_view(target) || second.contains_view(target)
            }
        }
    }

    #[must_use]
    pub(crate) fn first_view_id(&self) -> ViewId {
        match self {
            Self::Leaf { view_id } => *view_id,
            Self::Split { first, .. } => first.first_view_id(),
        }
    }

    #[must_use]
    pub(crate) fn shallowest_leaf(&self) -> (ViewId, usize) {
        self.shallowest_leaf_at_depth(0)
    }

    fn shallowest_leaf_at_depth(&self, depth: usize) -> (ViewId, usize) {
        match self {
            Self::Leaf { view_id } => (*view_id, depth),
            Self::Split { first, second, .. } => {
                let first_leaf = first.shallowest_leaf_at_depth(depth + 1);
                let second_leaf = second.shallowest_leaf_at_depth(depth + 1);
                if first_leaf.1 <= second_leaf.1 {
                    first_leaf
                } else {
                    second_leaf
                }
            }
        }
    }

    fn leaf_view_id(&self) -> Option<ViewId> {
        match self {
            Self::Leaf { view_id } => Some(*view_id),
            Self::Split { .. } => None,
        }
    }

    fn replacement_after_removing_leaf(&self, target: ViewId) -> Option<Self> {
        match self {
            Self::Split { first, second, .. } if first.leaf_view_id() == Some(target) => {
                Some((**second).clone())
            }
            Self::Split { first, second, .. } if second.leaf_view_id() == Some(target) => {
                Some((**first).clone())
            }
            _ => None,
        }
    }
}
