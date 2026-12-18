//! Local scrolling primitives for the editor.
//!
//! Concepts adapted from egui's `ScrollArea`
//! (<https://github.com/emilk/egui/blob/master/crates/egui/src/containers/scroll_area.rs>,
//! MIT/Apache-2.0). This is a focused editor-specific subset, not a general
//! container: it owns persistent scroll state, viewport callback rendering,
//! content-size based clamping, scrollbar visibility, and explicit input source
//! gating. Higher-level concepts (display rows, scroll anchors, cursor reveal,
//! intents) live in Phase 2's `ScrollManager`.

mod acceleration;
mod anchor;
mod area;
mod display;
mod intent;
mod manager;
mod metrics;
mod scrollbar;
mod source;
mod state;
mod target;

pub(crate) use anchor::ScrollAnchor;
pub(crate) use area::{ScrollArea, ScrollAreaOutput};
pub(crate) use display::{DisplayRow, DisplaySnapshot};
pub(crate) use intent::{Axis, ScrollIntent};
pub(crate) use manager::{
    ScrollManager, display_aware_anchor_to_row, naive_anchor_to_row, naive_row_to_anchor,
};
pub(crate) use metrics::{ContentExtent, ViewportMetrics};
pub(crate) use source::ScrollSource;
pub(crate) use state::ScrollState;
pub(crate) use target::{ScrollAlign, ScrollbarPolicy};
