use super::super::CharByteMap;
use super::{
    HIGHLIGHT_PRIORITY, HighlightKind, KINDS, SLOTS, SegmentStyle, TextHighlightRange,
    segment_style, visit_highlight_segments,
};

/// The style of the char at `offset`, worked out range by range.
fn style_at(highlights: &[TextHighlightRange], offset: usize) -> SegmentStyle {
    let mut active = [0_i32; SLOTS];
    for highlight in highlights.iter().filter(|h| h.range.contains(&offset)) {
        active[highlight.slot] += 1;
    }
    segment_style(&active)
}

#[test]
fn sweep_matches_priority_for_overlapping_unsorted_ranges() {
    for seed in 0..32 {
        let mut ranges = Vec::new();
        for i in 0..50 {
            let start = (i * 17 + seed * 13) % 80;
            ranges.push(TextHighlightRange {
                range: start..(start + 1 + (i * 7 % 20)).min(100),
                slot: (i + seed) % SLOTS,
            });
        }
        let mut covered = 0;
        visit_highlight_segments(&ranges, 100, |segment, style| {
            assert_eq!(segment.start, covered, "seed {seed}");
            for offset in segment.clone() {
                assert_eq!(style, style_at(&ranges, offset), "seed {seed} at {offset}");
            }
            covered = segment.end;
        });
        assert_eq!(covered, 100, "seed {seed}");
    }
}

#[test]
fn the_first_kind_in_priority_order_colours_a_segment() {
    for (case, kinds, expected) in [
        ("none", &[][..], None),
        (
            "heading",
            &[HighlightKind::Heading],
            Some(HighlightKind::Heading),
        ),
        (
            "selection over heading",
            &[HighlightKind::Heading, HighlightKind::Selection],
            Some(HighlightKind::Selection),
        ),
        (
            "passive under active",
            &[HighlightKind::SearchPassive, HighlightKind::SearchActive],
            Some(HighlightKind::SearchActive),
        ),
    ] {
        let mut active = [0_i32; SLOTS];
        for kind in kinds {
            active[*kind as usize] = 1;
        }
        assert_eq!(segment_style(&active).kind, expected, "{case}");
    }
    assert_eq!(HIGHLIGHT_PRIORITY[0], HighlightKind::Selection);
}

#[test]
fn sweep_preserves_unicode_byte_boundaries_and_ignores_empty_ranges() {
    let text = "é東京🦀x";
    let map = CharByteMap::build(text);
    let ranges = vec![
        TextHighlightRange {
            range: 1..3,
            slot: HighlightKind::SearchPassive as usize,
        },
        TextHighlightRange {
            range: 2..4,
            slot: HighlightKind::SearchActive as usize,
        },
        TextHighlightRange {
            range: 2..2,
            slot: HighlightKind::Selection as usize,
        },
    ];
    let mut reconstructed = String::new();
    visit_highlight_segments(&ranges, map.char_len(), |range, _| {
        reconstructed.push_str(&text[map.byte_offset(range.start)..map.byte_offset(range.end)]);
    });
    assert_eq!(reconstructed, text);
}

#[test]
fn ranges_in_order_give_the_segments_of_the_same_ranges_out_of_order() {
    let span = |range: std::ops::Range<usize>, slot: usize| TextHighlightRange { range, slot };
    let (heading, marker) = (
        HighlightKind::Heading as usize,
        HighlightKind::Marker as usize,
    );
    let selection = HighlightKind::Selection as usize;
    let (italic, code_line, fence_line) = (KINDS, KINDS + 2, KINDS + 3);
    for (case, ranges) in [
        (
            "a fenced block",
            vec![
                span(0..3, fence_line),
                span(4..9, code_line),
                span(10..13, fence_line),
            ],
        ),
        (
            "a heading with emphasis",
            vec![
                span(0..9, heading),
                span(2..3, marker),
                span(3..6, italic),
                span(6..7, marker),
            ],
        ),
        (
            "a selection across a fence line",
            vec![
                span(2..6, selection),
                span(0..3, fence_line),
                span(4..9, code_line),
            ],
        ),
    ] {
        let segments = |ranges: &[TextHighlightRange]| {
            let mut segments = Vec::new();
            visit_highlight_segments(ranges, 14, |range, style| segments.push((range, style)));
            segments
        };
        let mut reversed = ranges.clone();
        reversed.reverse();
        assert_eq!(segments(&ranges), segments(&reversed), "{case}");
        assert_eq!(
            segments(&ranges).last().map(|(range, _)| range.end),
            Some(14),
            "{case}"
        );
    }
}
