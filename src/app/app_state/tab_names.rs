//! The names that more than one tab has. The tab list shows such a tab with
//! its folder, so every frame needs them, and counting them looks at every
//! tab.
use crate::app::domain::buffer::name_changes;
use crate::app::domain::{TabManager, WorkspaceTab};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Each name that several tabs have, and how many.
pub(crate) type DuplicateNameCounts = HashMap<String, usize>;

/// The duplicated names of the open tabs, counted again only when tabs came
/// or went or a name changed.
#[derive(Default)]
pub(crate) struct DuplicateTabNames(RefCell<Option<(NamesKey, Rc<DuplicateNameCounts>)>>);

/// The tabs that are open, and the names they have.
#[derive(Clone, Copy, PartialEq, Eq)]
struct NamesKey {
    tabs: u64,
    names: u64,
}

impl DuplicateTabNames {
    /// Shared, so the caller can go on to change the app while it reads them.
    #[must_use]
    pub(crate) fn of(&self, tabs: &TabManager) -> Rc<DuplicateNameCounts> {
        let key = NamesKey {
            tabs: tabs.path_index_generation,
            names: name_changes::count(),
        };
        let mut kept = self.0.borrow_mut();
        if let Some((kept_key, counts)) = &*kept
            && *kept_key == key
        {
            debug_assert_eq!(
                **counts,
                duplicate_name_counts(&tabs.tabs),
                "a tab was opened, closed or renamed without `name_changes` or the index knowing"
            );
            return Rc::clone(counts);
        }
        let counts = Rc::new(duplicate_name_counts(&tabs.tabs));
        *kept = Some((key, Rc::clone(&counts)));
        counts
    }
}

/// Counted on borrowed names: only the duplicated ones are copied.
fn duplicate_name_counts(tabs: &[WorkspaceTab]) -> DuplicateNameCounts {
    let mut counts = HashMap::<&str, usize>::with_capacity(tabs.len());
    for tab in tabs {
        *counts.entry(&tab.buffers.buffer.name).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .filter(|&(_, count)| count > 1)
        .map(|(name, count)| (name.to_owned(), count))
        .collect()
}

#[cfg(test)]
mod tests;
