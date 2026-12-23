//! Statements run, counted for tests only: a save that asks once per document
//! looks the same as one that asks once, until there are ten thousand of them.
//! Not compiled into any timed build.
use std::{cell::RefCell, collections::HashMap};

/// The runs of each SQL text on this thread.
#[derive(Debug, Default)]
pub(super) struct Statements(HashMap<String, usize>);

impl Statements {
    pub(super) fn total(&self) -> usize {
        self.0.values().sum()
    }
    /// Runs of the statements that begin with `prefix`.
    pub(super) fn starting(&self, prefix: &str) -> usize {
        self.0
            .iter()
            .filter(|(sql, _)| sql.starts_with(prefix))
            .map(|(_, runs)| runs)
            .sum()
    }
}

thread_local! {
    static RUN: RefCell<Statements> = RefCell::default();
}

pub(super) fn note(sql: &str) {
    RUN.with_borrow_mut(|run| *run.0.entry(sql.to_owned()).or_default() += 1);
}

/// The statements run on this thread since the last call.
pub(super) fn take() -> Statements {
    RUN.take()
}
