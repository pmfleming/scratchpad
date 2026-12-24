//! All-tabs searches over targets that are not alike, which the uniform
//! search workloads cannot show: how long the first result waits, and how
//! many workers stay busy, depend on which target holds the work.
use super::workflows::measure_installed_search;
use super::{KB, MB, fixtures};
use crate::ScratchpadApp;
use crate::app::app_state::SearchScope;
use crate::app::domain::{BufferState, WorkspaceTab};
use serde_json::Value;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchShape {
    /// The first of 16 targets is 256 MiB, the others 16 KiB; every target
    /// holds one match, at its end.
    OneHugeTarget,
    /// 10,000 targets of 4 KiB; the first 1,250 (an eighth, the first
    /// worker's share) hold no match and every other one a single match.
    LateFirstMatch,
    /// 64 targets of 4 MiB, each long enough to be searched by several
    /// threads, with one match at its end: every worker has enough to do.
    MediumTargets,
}

/// A shape's name and targets: how many, their sizes, and which hold a match.
#[derive(Clone, Copy)]
struct Targets {
    id: &'static str,
    count: usize,
    first_bytes: usize,
    bytes: usize,
    without_match: usize,
}

impl SearchShape {
    pub const ALL: [Self; 3] = [
        Self::OneHugeTarget,
        Self::LateFirstMatch,
        Self::MediumTargets,
    ];

    #[must_use]
    pub fn id(self) -> &'static str {
        self.targets().id
    }

    fn targets(self) -> Targets {
        match self {
            Self::OneHugeTarget => Targets {
                id: "search_one_huge_target",
                count: 16,
                first_bytes: 256 * MB,
                bytes: 16 * KB,
                without_match: 0,
            },
            Self::LateFirstMatch => Targets {
                id: "search_late_first_match",
                count: 10_000,
                first_bytes: 4 * KB,
                bytes: 4 * KB,
                without_match: 1_250,
            },
            Self::MediumTargets => Targets {
                id: "search_medium_targets",
                count: 64,
                first_bytes: 4 * MB,
                bytes: 4 * MB,
                without_match: 0,
            },
        }
    }
}

/// Searches every tab of `shape` once through the production search; the
/// report has the fields of `search_workflow_sample`.
#[must_use]
pub fn search_shape_sample(shape: SearchShape) -> Value {
    sample(shape.targets())
}

fn sample(targets: Targets) -> Value {
    super::support::with_isolated_app("search-shape", |app| {
        let setup = Instant::now();
        install(app, targets);
        measure_installed_search(app, setup, targets.count - targets.without_match)
    })
}

fn install(app: &mut ScratchpadApp, targets: Targets) {
    let tabs = (0..targets.count)
        .map(|index| {
            let bytes = if index == 0 {
                targets.first_bytes
            } else {
                targets.bytes
            };
            let mut text = fixtures::text(bytes, 0x1b70_44d9 ^ index as u64);
            text.push_str(if index < targets.without_match {
                "\nnothing\n"
            } else {
                "\nneedle\n"
            });
            let name = format!("target-{index}.txt");
            WorkspaceTab::new(BufferState::new(name, text, None))
        })
        .collect();
    app.tab_manager.set_tabs(tabs, 0);
    app.open_search();
    app.set_search_scope(SearchScope::AllOpenTabs);
}

#[cfg(test)]
mod tests {
    use super::{KB, SearchShape, Targets, sample};

    #[test]
    fn uneven_targets_report_every_match() {
        // The sample reads the capacity counters around its first render.
        let _metrics = crate::app::capacity_metrics::metrics_test_guard();
        for shape in SearchShape::ALL {
            let scaled = Targets {
                id: shape.id(),
                count: 16,
                first_bytes: shape.targets().first_bytes.min(256 * KB),
                bytes: KB,
                without_match: shape.targets().without_match.min(2),
            };
            let report = sample(scaled);
            assert_eq!(
                report["match_count"],
                16 - scaled.without_match,
                "{shape:?}"
            );
            assert!(report["first_result"].as_u64() <= report["completion"].as_u64());
        }
    }
}
