//! The line ranges a table locator has fully examined.
use std::ops::Range;

/// Sorted, disjoint, non-touching line ranges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct LineCoverage {
    ranges: Vec<Range<usize>>,
}

impl LineCoverage {
    /// The parts of `lines` not covered, in order.
    pub(super) fn gaps(&self, lines: Range<usize>) -> Vec<Range<usize>> {
        let mut gaps = Vec::new();
        let mut cursor = lines.start;
        let first = self
            .ranges
            .partition_point(|range| range.end <= lines.start);
        for range in self.ranges.iter().skip(first) {
            if range.start >= lines.end {
                break;
            }
            if range.start > cursor {
                gaps.push(cursor..range.start);
            }
            cursor = cursor.max(range.end);
        }
        if cursor < lines.end {
            gaps.push(cursor..lines.end);
        }
        gaps
    }

    pub(super) fn insert(&mut self, lines: Range<usize>) {
        if lines.is_empty() {
            return;
        }
        let first = self.ranges.partition_point(|range| range.end < lines.start);
        let last = self
            .ranges
            .partition_point(|range| range.start <= lines.end);
        let start = self
            .ranges
            .get(first)
            .filter(|_| first < last)
            .map_or(lines.start, |range| range.start.min(lines.start));
        let end = last
            .checked_sub(1)
            .filter(|&index| index >= first)
            .and_then(|index| self.ranges.get(index))
            .map_or(lines.end, |range| range.end.max(lines.end));
        self.ranges.splice(first..last, std::iter::once(start..end));
    }

    pub(super) fn remove(&mut self, lines: Range<usize>) {
        if lines.is_empty() {
            return;
        }
        let mut kept = Vec::with_capacity(self.ranges.len() + 1);
        for range in self.ranges.drain(..) {
            if range.end <= lines.start || range.start >= lines.end {
                kept.push(range);
                continue;
            }
            if range.start < lines.start {
                kept.push(range.start..lines.start);
            }
            if range.end > lines.end {
                kept.push(lines.end..range.end);
            }
        }
        self.ranges = kept;
    }

    /// Moves every range from line `from` on by `delta` lines. No range may
    /// straddle `from`.
    pub(super) fn shift_from(&mut self, from: usize, delta: isize) {
        for range in &mut self.ranges {
            if range.start >= from {
                *range = range.start.saturating_add_signed(delta)
                    ..range.end.saturating_add_signed(delta);
            }
        }
    }

    /// Follows an edit of the covered lines `edited` that leaves them covered,
    /// as many and `delta` more.
    pub(super) fn resize(&mut self, edited: &Range<usize>, delta: isize) {
        self.remove(edited.clone());
        self.shift_from(edited.end, delta);
        self.insert(edited.start..edited.end.saturating_add_signed(delta));
    }

    pub(super) fn clear(&mut self) {
        self.ranges.clear();
    }

    pub(super) fn charged_bytes(&self) -> usize {
        self.ranges.capacity() * std::mem::size_of::<Range<usize>>()
    }

    #[cfg(test)]
    pub(super) fn ranges(&self) -> &[Range<usize>] {
        &self.ranges
    }
}

#[cfg(test)]
mod tests {
    use super::LineCoverage;

    #[test]
    fn insert_merges_touching_and_overlapping_ranges() {
        let mut coverage = LineCoverage::default();
        coverage.insert(10..20);
        coverage.insert(30..40);
        assert_eq!(coverage.gaps(0..50), [0..10, 20..30, 40..50]);
        coverage.insert(20..25);
        assert_eq!(coverage.ranges(), [10..25, 30..40]);
        coverage.insert(5..35);
        assert_eq!(coverage.ranges(), std::slice::from_ref(&(5..40)));
        coverage.insert(0..0);
        assert_eq!(coverage.ranges(), std::slice::from_ref(&(5..40)));
    }

    #[test]
    fn remove_splits_and_shift_moves_later_ranges() {
        let mut coverage = LineCoverage::default();
        coverage.insert(0..100);
        coverage.remove(40..60);
        assert_eq!(coverage.ranges(), [0..40, 60..100]);
        coverage.shift_from(60, -5);
        assert_eq!(coverage.ranges(), [0..40, 55..95]);
        coverage.shift_from(55, 10);
        assert_eq!(coverage.ranges(), [0..40, 65..105]);
        assert_eq!(coverage.gaps(30..70), std::slice::from_ref(&(40..65)));
        coverage.remove(0..usize::MAX);
        assert!(coverage.ranges().is_empty());
    }
}
