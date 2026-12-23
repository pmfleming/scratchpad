//! Counts the times an open tab may have got another name, so that what is
//! worked out from the names of all tabs can be kept until then.
//!
//! A tab has the name of its first buffer. The count is raised when a buffer
//! is renamed, when its contents are replaced as a whole, and when another
//! buffer of the tab takes the first place. Tabs that are opened and closed
//! raise `TabManager::path_index_generation` instead. A new way to change a
//! name has to raise one of the two; debug builds check each kept answer.
//!
//! One count per thread: the tabs belong to the thread that draws them. What
//! other threads do to copies of a buffer changes nothing until it is
//! installed there, which is one of the changes above.
use std::cell::Cell;

thread_local! {
    static CHANGES: Cell<u64> = const { Cell::new(0) };
}

pub(crate) fn raise() {
    CHANGES.set(CHANGES.get() + 1);
}

pub(crate) fn count() -> u64 {
    CHANGES.get()
}
