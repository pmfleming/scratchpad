use super::{AnchorBias, AnchorOwner, AnchorOwnerKind, PieceSource, PieceTreeLite};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use std::io::Write;

#[test]
fn failed_scan_faults_document_and_refuses_edits_before_mutation() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all("aλ\r\n".repeat(128).as_bytes()).unwrap();
    let (mut tree, _) = PieceTreeLite::import_utf8_file(
        file.path(),
        0,
        &crate::app::services::chunk_store::ImportContext::default(),
    )
    .unwrap();
    let before = tree.metrics();
    let generation = tree.generation();
    tree.inject_read_failure_for_test();
    assert!(
        tree.try_spans_for_range(0..tree.len_chars())
            .next()
            .unwrap()
            .is_err()
    );
    assert!(tree.read_fault().is_some());
    assert_eq!(tree.insert_with_source(1, "refused", PieceSource::Edit), 0);
    tree.remove_char_range(0..1);
    assert_eq!(tree.metrics(), before);
    assert_eq!(tree.generation(), generation);
}

#[test]
fn add_offsets_stay_stable_across_deletion_and_divergent_clones() {
    let mut tree = PieceTreeLite::from_string("base".into());
    let span = tree.append_history_text("λ\r\n", PieceSource::Paste);
    let mut divergent = tree.clone();
    tree.insert_with_source(0, &"x".repeat(512 * 1024), PieceSource::Paste);
    divergent.insert_with_source(0, &"y".repeat(512 * 1024), PieceSource::Paste);
    tree.remove_char_range(0..tree.len_chars());
    assert_eq!(tree.text_for_span(span).as_ref(), "λ\r\n");
    assert_eq!(divergent.text_for_span(span).as_ref(), "λ\r\n");
}

#[test]
fn cloned_tree_keeps_add_tail_stable_when_current_tree_appends() {
    for length in [0, 1, 256 * 1024 - 1, 256 * 1024, 256 * 1024 + 1] {
        let first = "x".repeat(length);
        let mut tree = PieceTreeLite::from_string("base".to_owned());
        assert_eq!(tree.append_history_text("", PieceSource::Edit).byte_len, 0);
        tree.insert_with_source(4, &first, PieceSource::Edit);
        let snapshot = tree.clone();
        tree.insert_with_source(tree.len_chars(), " second", PieceSource::Edit);
        assert_eq!(snapshot.extract_text(), format!("base{first}"));
        assert_eq!(tree.extract_text(), format!("base{first} second"));
    }
}

#[test]
fn cloned_tree_line_cache_stays_revision_local_across_replacement() {
    let old_text = "aa\n".repeat(128);
    let new_text = format!("{}{}", "a\n".repeat(64), "aaa\n".repeat(64));
    assert_eq!(old_text.len(), new_text.len());

    let mut current = PieceTreeLite::from_string(String::new());
    current.insert_with_source(0, &old_text, PieceSource::Edit);
    assert_eq!(current.line_info(70).start_char, 210);
    let snapshot = current.clone();

    current.remove_char_range(0..current.len_chars());
    current.insert_with_source(0, &new_text, PieceSource::Edit);

    assert_eq!(snapshot.line_info(70).start_char, 210);
    assert_eq!(current.line_info(70).start_char, 152);
}

#[test]
fn character_cursor_walks_forward_and_reverse_across_utf8_pieces() {
    let mut tree = PieceTreeLite::from_string("a界c".to_owned());
    tree.insert_with_source(2, "β😀", PieceSource::Edit);
    let expected = tree.extract_text();

    let mut forward = tree.char_cursor(0);
    let mut walked = String::new();
    while let Some(ch) = forward.next_char() {
        walked.push(ch);
    }
    assert_eq!(walked, expected);

    let mut reverse = tree.char_cursor(tree.len_chars());
    let mut reversed = String::new();
    while let Some(ch) = reverse.previous_char() {
        reversed.push(ch);
    }
    assert_eq!(reversed, expected.chars().rev().collect::<String>());
}

#[test]
fn anchors_track_bias_deletion_ownership_and_release() {
    for (bias, after_insert) in [(AnchorBias::Left, 1), (AnchorBias::Right, 2)] {
        let mut tree = PieceTreeLite::from_string("abc".into());
        let owner = AnchorOwner::new(AnchorOwnerKind::Cursor, Some(42));
        let anchor = tree.create_anchor_with_owner(1, bias, owner);
        tree.insert_with_source(1, "X", PieceSource::Edit);
        assert_eq!(tree.extract_text(), "aXbc");
        assert_eq!(tree.anchor_position(anchor), Some(after_insert));
        tree.remove_char_range(1..3);
        assert_eq!(tree.extract_text(), "ac");
        assert_eq!(tree.anchor_position(anchor), Some(1));
        assert_eq!(tree.anchor_owner(anchor), Some(owner));
        assert_eq!(tree.anchor_bias(anchor), Some(bias));
        tree.release_anchor(anchor);
        assert_eq!(tree.anchor_position(anchor), None);
        assert_eq!(tree.anchor_bias(anchor), None);
    }
}

#[test]
fn original_text_keeps_its_allocation_and_snapshots_remain_immutable() {
    let text = "shared original α\n".repeat(4096);
    let original_ptr = text.as_ptr();
    let mut tree = PieceTreeLite::from_string(text);
    assert_eq!(
        tree.storage.owned_original_text().unwrap().as_ptr(),
        original_ptr
    );
    let snapshot = tree.clone_without_anchors();
    tree.insert_with_source(0, "edited ", PieceSource::Edit);
    assert!(tree.extract_text().starts_with("edited shared original"));
    assert!(snapshot.extract_text().starts_with("shared original"));
    assert!(tree.storage.shares_original_storage_with(&snapshot.storage));
}

#[test]
fn anchor_stripped_clone_shares_original_text_storage() {
    let mut tree = PieceTreeLite::from_string("needle\n".repeat(1024));
    let anchor = tree.create_anchor(3, AnchorBias::Right);

    let clone = tree.clone_without_anchors();

    assert!(tree.storage.shares_original_storage_with(&clone.storage));
    assert_eq!(tree.anchor_position(anchor), Some(3));
    assert_eq!(clone.anchor_position(anchor), None);
    assert_eq!(clone.extract_text(), tree.extract_text());
}

#[test]
fn file_backed_chunk_cache_is_bounded_without_invalidating_active_text() {
    const CHUNK_BYTES: usize = 256 * 1024;
    let mut file = tempfile::NamedTempFile::new().expect("create file-backed tree fixture");
    let chunk = vec![b'a'; CHUNK_BYTES];
    for _ in 0..40 {
        file.write_all(&chunk).expect("write fixture chunk");
    }
    file.flush().expect("flush fixture");

    let root = tempfile::tempdir().unwrap();
    let session = crate::app::services::session_store::SessionStore::new(root.path().to_owned());
    let store = session.chunk_store_handle().unwrap();
    let (tree, _) = PieceTreeLite::import_utf8_file(
        file.path(),
        0,
        &crate::app::services::chunk_store::ImportContext {
            store: Some(store.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    session.flush_text_chunks().unwrap();
    store.set_limits(0, 0);
    store.set_limits(16 * 1024 * 1024, 4 * 1024 * 1024);
    let pinned = tree.borrow_range(0..1).expect("borrow first chunk");
    for chunk_index in 1..40 {
        let offset = chunk_index * CHUNK_BYTES;
        assert_eq!(
            tree.borrow_range(offset..offset + 1)
                .expect("borrow cache probe")
                .as_ref(),
            "a"
        );
    }

    assert_eq!(pinned.as_ref(), "a");
    assert!(store.cached_bytes() <= 4 * 1024 * 1024);
    let (retained_bytes, limit_bytes) = tree.chunk_cache_bytes();
    assert_eq!(limit_bytes, 4 * 1024 * 1024);
    assert_eq!(retained_bytes, store.cached_bytes());
    // Originals now share the configured per-owner/aggregate cache budget.
}

#[test]
fn byte_spans_preserve_offsets_beyond_four_gibibytes() {
    let start = u32::MAX as usize + 17;
    let span = super::storage::add_byte_span(start, 42);

    assert_eq!(span.start_byte, start as u64);
    assert_eq!(span.byte_len, 42);
}

#[test]
fn lookups_and_spans_cross_leaves_nodes_and_sampled_unicode_lines() {
    for mut text in [
        format!("{}\n{}\ntail", "a".repeat(300_000), "β".repeat(150_000)),
        format!(
            "{}\n{}\n{}",
            "a".repeat(super::MAX_LEAF_BYTES * (super::MAX_LEAVES_PER_INTERNAL + 1)),
            "β😀\n".repeat(130),
            "z".repeat(300_000)
        ),
        // The second line starts in the sixth leaf of one node and ends in the
        // third leaf of the next, which is entered at its first.
        format!(
            "{}\n{}\ntail",
            "a".repeat(super::MAX_LEAF_BYTES * 6),
            "b".repeat(super::MAX_LEAF_BYTES * (super::MAX_LEAVES_PER_INTERNAL - 4))
        ),
    ] {
        let mut tree = PieceTreeLite::from_string(text.clone());
        assert_line_lookup_matches(&tree, &text);
        tree.insert_with_source(10, "\n界\n", PieceSource::Edit);
        insert_string_at_char(&mut text, 10, "\n界\n");
        assert_line_lookup_matches(&tree, &text);
        for range in [
            0..tree.len_chars(),
            10..12,
            260_000..300_010,
            4_300_000..4_300_010,
        ] {
            assert_spans_match(&tree, &text, range);
        }
    }
}

#[test]
fn lines_of_every_length_are_found_in_ascii_and_mixed_text() {
    // Short lines are walked and long ones are found by their breaks; the
    // lengths lie on both sides of where that changes, in one piece and across.
    let lengths = [0, 1, 7, 15, 16, 17, 0, 0, 40, 300, 1_500, 2];
    for (letter, ending) in [("a", "\n"), ("é", "\n"), ("a", "\r\n"), ("a界", "\n")] {
        for cycles in [1, 7] {
            for lengths in [&lengths[..], &lengths[..6], &lengths[8..11]] {
                let line = |&length: &usize| letter.repeat(length) + ending;
                let mut text = lengths.iter().map(line).collect::<String>().repeat(cycles);
                let mut tree = PieceTreeLite::from_string(text.clone());
                assert_line_lookup_matches(&tree, &text);
                for (at, inserted) in [(0, "\n"), (30, "long enough for a line\nβ"), (90, "x")] {
                    let at = at.min(tree.len_chars());
                    tree.insert_with_source(at, inserted, PieceSource::Edit);
                    insert_string_at_char(&mut text, at, inserted);
                }
                assert_line_lookup_matches(&tree, &text);
            }
        }
    }
}

fn assert_line_lookup_matches(tree: &PieceTreeLite, text: &str) {
    let mut start = 0;
    let mut last = (0, 0);
    for (index, line) in text.split('\n').enumerate() {
        let len = line.chars().count();
        assert_eq!(tree.line_lookup(index), (start, len), "line {index}");
        let info = tree.line_info(index);
        assert_eq!((info.start_char, info.char_len), (start, len));
        for offset in [start, start + len / 2, start + len] {
            assert_eq!(tree.line_index_at_offset(offset), index, "offset {offset}");
            assert_eq!(
                super::query::char_position(tree, offset).column_index,
                offset - start
            );
        }
        last = (start, len);
        start += len + 1;
    }
    assert_eq!(tree.line_lookup(usize::MAX), last);
}

#[test]
fn batched_previews_match_single_preview_on_edited_tree() {
    let mut tree =
        PieceTreeLite::from_string("alpha target\nbeta target beta\nfinal target".to_owned());
    tree.insert_with_source(6, "inserted ", PieceSource::Edit);
    tree.insert_with_source(31, "wide ", PieceSource::Edit);
    tree.remove_char_range(0..1);

    assert!(tree.borrow_range(0..tree.len_chars()).is_none());
    let ranges = match_char_ranges(&tree.extract_text(), "target");
    let expected = ranges
        .iter()
        .map(|range| super::preview::preview_for_match(&tree, range).unwrap())
        .collect::<Vec<_>>();

    assert_eq!(
        super::preview::previews_for_matches(&tree, &ranges, ranges.len()),
        expected
    );
}

#[test]
fn randomized_edits_match_string_model() {
    let mut rng = StdRng::seed_from_u64(0x5eed_2026);
    let mut tree = PieceTreeLite::from_string(String::new());
    let mut model = String::new();

    for _ in 0..200 {
        let model_len = model.chars().count();
        if model_len == 0 || rng.random_bool(0.65) {
            let index = rng.random_range(0..=model_len);
            let text = random_text(&mut rng);
            tree.insert_with_source(index, &text, PieceSource::Edit);
            insert_string_at_char(&mut model, index, &text);
        } else {
            let start = rng.random_range(0..model_len);
            let end = rng.random_range(start + 1..=model_len);
            tree.remove_char_range(start..end);
            remove_string_char_range(&mut model, start..end);
        }

        assert_eq!(tree.extract_text(), model);
        assert_eq!(tree.len_chars(), model.chars().count());
        assert_eq!(tree.len_bytes(), model.len());
        assert_line_lookup_matches(&tree, &model);
        let a = rng.random_range(0..=tree.len_chars() + 1);
        let b = rng.random_range(0..=tree.len_chars() + 1);
        assert_spans_match(&tree, &model, a..b);
        assert_spans_match(&tree, &model, a..a);
    }
}

/// The iterators that read text cut the pieces at the same places.
fn assert_iterators_agree(tree: &PieceTreeLite, range: &std::ops::Range<usize>) {
    let key = |span: super::PieceTreeSpan<'_>| {
        (
            span.char_start,
            span.char_len,
            span.byte_span,
            span.text.to_string(),
        )
    };
    let pinned: Vec<_> = tree.spans_for_range(range.clone()).map(key).collect();
    let read: Vec<_> = tree
        .try_spans_for_range(range.clone())
        .map(|span| key(span.unwrap()))
        .collect();
    let resident: Vec<_> = tree
        .resident_spans(range.clone())
        .map(|span| key(span.unwrap()))
        .collect();
    assert_eq!(read, pinned);
    assert_eq!(resident, pinned);
}

fn assert_spans_match(tree: &PieceTreeLite, text: &str, range: std::ops::Range<usize>) {
    let len = text.chars().count();
    let start = range.start.min(range.end).min(len);
    let end = range.start.max(range.end).min(len);
    let expected: String = text.chars().skip(start).take(end - start).collect();
    assert_eq!(tree.extract_range(range.clone()), expected);
    let mut actual = String::new();
    let mut offset = start;
    for limit in [0, 1, 2, expected.chars().count(), len + 1] {
        let (bounded, truncated) = tree.extract_range_bounded(range.clone(), limit);
        assert_eq!(bounded, expected.chars().take(limit).collect::<String>());
        assert_eq!(truncated, expected.chars().count() > limit);
    }
    assert_iterators_agree(tree, &range);
    let mut spans = tree.spans_for_range(range);
    for span in spans.by_ref() {
        assert_eq!(span.char_start, offset);
        assert_eq!(span.char_len, span.text.chars().count());
        assert_eq!(span.byte_span.byte_len, span.text.len() as u64);
        assert_eq!(
            tree.text_for_span(span.byte_span).as_ref(),
            span.text.as_ref()
        );
        actual.push_str(&span.text);
        offset += span.char_len;
    }
    assert!(spans.next().is_none());
    assert_eq!(offset, end);
    assert_eq!(actual, expected);
    assert_byte_spans_match(tree, text.as_bytes(), start..end);
}

/// Byte spans deliberately allow ranges within a UTF-8 code point.
fn assert_byte_spans_match(tree: &PieceTreeLite, bytes: &[u8], range: std::ops::Range<usize>) {
    let start = range.start.min(bytes.len());
    let end = range.end.min(bytes.len());
    let mut byte_spans = tree.byte_spans(start..end);
    let actual: Vec<_> = byte_spans
        .by_ref()
        .flat_map(|span| {
            let (text, range) = span.unwrap();
            text.as_bytes()[range].to_vec()
        })
        .collect();
    assert!(byte_spans.next().is_none());
    assert_eq!(actual, bytes[start..end]);
}

fn random_text(rng: &mut StdRng) -> String {
    const CHOICES: &[&str] = &["a", "β", "😀", "\n", "xy", " "];
    let count = rng.random_range(1..=4);
    (0..count)
        .map(|_| CHOICES[rng.random_range(0..CHOICES.len())])
        .collect()
}

fn insert_string_at_char(text: &mut String, char_offset: usize, inserted: &str) {
    let byte = byte_index_for_char(text, char_offset);
    text.insert_str(byte, inserted);
}

fn remove_string_char_range(text: &mut String, range: std::ops::Range<usize>) {
    let start = byte_index_for_char(text, range.start);
    let end = byte_index_for_char(text, range.end);
    text.replace_range(start..end, "");
}

fn byte_index_for_char(text: &str, char_offset: usize) -> usize {
    text.char_indices()
        .nth(char_offset)
        .map_or(text.len(), |(index, _)| index)
}

fn match_char_ranges(text: &str, needle: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut search_start = 0usize;
    while let Some(relative_start) = text[search_start..].find(needle) {
        let start_byte = search_start + relative_start;
        let start_char = text[..start_byte].chars().count();
        let char_len = needle.chars().count();
        ranges.push(start_char..start_char + char_len);
        search_start = start_byte + needle.len();
    }
    ranges
}

/// Over a chunk that cannot be read, a scan of resident text goes on after it
/// and a reading scan ends with one error. The spans around it are whole pieces
/// and parts of pieces, in place.
#[test]
fn a_missing_chunk_is_passed_over_or_ends_the_scan() {
    let text = "aλ\n".repeat(200_000);
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(text.as_bytes()).unwrap();
    let context = crate::app::services::chunk_store::ImportContext::default();
    let (mut tree, _) = PieceTreeLite::import_utf8_file(file.path(), 0, &context).unwrap();
    let range = 1..tree.len_chars() - 1;
    let whole: Vec<_> = tree
        .spans_for_range(range.clone())
        .map(|span| (span.char_start, span.char_len, span.text.to_string()))
        .collect();
    assert!(whole.len() >= 3);
    let middle = whole[..whole.len() / 2]
        .iter()
        .map(|(_, _, text)| text.len())
        .sum::<usize>();
    tree.lose_original_chunk_for_test(middle + 1);

    let resident: Vec<_> = tree.resident_spans(range.clone()).collect();
    assert_eq!(resident.len(), whole.len());
    let mut lost = 0;
    for (span, whole) in resident.iter().zip(&whole) {
        match span {
            Some(span) => assert_eq!(
                (span.char_start, span.char_len, span.text.as_ref()),
                (whole.0, whole.1, whole.2.as_str())
            ),
            None => lost += 1,
        }
    }
    assert!(lost > 0 && lost < whole.len());
    assert!(resident[0].is_some() && resident[whole.len() - 1].is_some());
    let readable = resident.iter().position(Option::is_none).unwrap();
    assert_eq!(tree.read_fault(), None);

    let mut read = tree.try_spans_for_range(range);
    assert!(read.by_ref().take(readable).all(|span| span.is_ok()));
    assert!(read.next().unwrap().is_err());
    assert!(read.next().is_none());
}

#[test]
fn partial_ascii_reference_capture_needs_no_body_read() {
    let tree = PieceTreeLite::from_string("ascii reference text".into());
    tree.inject_read_failure_for_test();
    let spans = tree.reference_spans(6..15).unwrap();
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].start_byte, 6);
    assert_eq!(spans[0].byte_len, 9);
    assert_eq!(spans[0].char_len, 9);
    assert!(tree.try_spans_for_range(6..15).next().unwrap().is_err());
}

#[test]
fn anchor_lookup_survives_merging_leaves_with_interleaved_ids() {
    let mut tree = PieceTreeLite::from_string("x".repeat(800_000));
    let offsets = [700_000, 1_000, 500_000, 200_000, 600_000, 300_000];
    let anchors: Vec<_> = offsets
        .iter()
        .map(|&offset| tree.create_anchor(offset, AnchorBias::Left))
        .collect();
    tree.remove_char_range(100_000..650_000);
    for (&id, offset) in anchors.iter().zip(offsets) {
        let expected = if offset <= 100_000 {
            offset
        } else if offset >= 650_000 {
            offset - 550_000
        } else {
            100_000
        };
        assert_eq!(tree.anchor_position(id), Some(expected));
    }
    tree.insert_with_source(50_000, "λ", PieceSource::Edit);
    for &id in &anchors {
        assert!(tree.anchor_position(id).is_some());
        tree.release_anchor(id);
        assert_eq!(tree.anchor_position(id), None);
    }
}

#[test]
fn batch_anchor_release_keeps_other_views_and_tolerates_duplicates() {
    let mut tree = PieceTreeLite::from_string("hello".repeat(100_000));
    let ids: Vec<_> = (0..40)
        .map(|i| tree.create_anchor(i * 10_000, AnchorBias::Left))
        .collect();
    let mut release: Vec<_> = ids.iter().step_by(2).copied().collect();
    release.push(ids[0]);
    tree.release_anchors(&release);
    for (i, id) in ids.into_iter().enumerate() {
        assert_eq!(tree.anchor_position(id), (i % 2 == 1).then_some(i * 10_000));
    }
}
