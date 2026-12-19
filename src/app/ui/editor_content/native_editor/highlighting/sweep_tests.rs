use super::super::CharByteMap;
use super::{
    HIGHLIGHT_PRIORITY, HighlightKind, SLOTS, SegmentStyle, TextHighlightRange, segment_style,
    visit_highlight_segments,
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
