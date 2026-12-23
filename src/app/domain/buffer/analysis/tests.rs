use super::{
    BufferLength, EncodingSource, PieceTreeLite, TextArtifactSummary, TextFormatMetadata,
    display_line_count_from_piece_tree, try_analyze_piece_tree_text,
};
use crate::app::domain::PieceSource;

#[test]
fn display_line_count_from_piece_tree_uses_metrics_and_last_char() {
    let empty = PieceTreeLite::from_string(String::new());
    assert_eq!(display_line_count_from_piece_tree(&empty), 0);

    let no_trailing_newline = PieceTreeLite::from_string("one\ntwo".to_owned());
    assert_eq!(display_line_count_from_piece_tree(&no_trailing_newline), 2);

    let trailing_newline = PieceTreeLite::from_string("one\ntwo\n".to_owned());
    assert_eq!(display_line_count_from_piece_tree(&trailing_newline), 2);
}

/// Every encoding there is, by name, and a label that names none.
const ENCODINGS: [&str; 41] = [
    "UTF-8",
    "UTF-16LE",
    "UTF-16BE",
    "replacement",
    "IBM866",
    "ISO-8859-2",
    "ISO-8859-3",
    "ISO-8859-4",
    "ISO-8859-5",
    "ISO-8859-6",
    "ISO-8859-7",
    "ISO-8859-8",
    "ISO-8859-8-I",
    "ISO-8859-10",
    "ISO-8859-13",
    "ISO-8859-14",
    "ISO-8859-15",
    "ISO-8859-16",
    "KOI8-R",
    "KOI8-U",
    "macintosh",
    "windows-874",
    "windows-1250",
    "windows-1251",
    "windows-1252",
    "windows-1253",
    "windows-1254",
    "windows-1255",
    "windows-1256",
    "windows-1257",
    "windows-1258",
    "x-mac-cyrillic",
    "GBK",
    "gb18030",
    "Big5",
    "EUC-JP",
    "ISO-2022-JP",
    "Shift_JIS",
    "EUC-KR",
    "x-user-defined",
    "no such encoding",
];

#[test]
fn only_an_encoding_that_loses_no_character_represents_all_text() {
    // Some of every script, and the one character gb18030 has no place for.
    let mut characters: String = ('\0'..=char::MAX).step_by(101).collect();
    characters.push('\u{e5e5}');
    for name in ENCODINGS {
        let format = TextFormatMetadata::detected(
            "",
            name.to_owned(),
            false,
            EncodingSource::ExplicitUserChoice,
            false,
        );
        let survives = encoding_rs::Encoding::for_label(name.as_bytes())
            .is_some_and(|encoding| !encoding.encode(&characters).2);
        assert_eq!(format.represents_all_text(), survives, "{name}");
        assert_eq!(
            format.has_non_compliant_characters(&characters),
            !survives,
            "{name}"
        );
    }
}

#[test]
fn display_line_count_from_piece_tree_tracks_edited_buffers() {
    let mut tree = PieceTreeLite::from_string("one\nthree".to_owned());

    tree.insert_with_source(4, "two\n", PieceSource::Edit);
    tree.remove_char_range(0..4);

    assert_eq!(tree.extract_text(), "two\nthree");
    assert_eq!(display_line_count_from_piece_tree(&tree), 2);
}

#[test]
fn analyze_piece_tree_text_returns_metadata_and_cached_length() {
    let tree = PieceTreeLite::from_string("one\ntwo\n".to_owned());
    let mut format = TextFormatMetadata::utf8_for_new_file("");

    let analysis = try_analyze_piece_tree_text(&tree, &mut format).unwrap();

    assert_eq!(analysis.metadata.line_count, 3);
    assert_eq!(
        analysis.length,
        BufferLength {
            bytes: 8,
            chars: 8,
            lines: 2,
        }
    );
    assert_eq!(format.line_ending_counts.lf, 2);
}

#[test]
fn replacement_metadata_matches_materialized_unicode_and_boundary_edits() {
    use super::{buffer_text_metadata, metadata_after_replacements};
    use crate::app::domain::BufferState;
    for original in ["ab\r\n東京z", "α\rβ\nc", ""] {
        let buffer = BufferState::new("metadata".into(), original.into(), None);
        let len = original.chars().count();
        let mut cases = vec![
            vec![],
            vec![(0..len, "\nnew\r\n\u{200b}é".to_owned())],
            vec![(0..0, "\r".to_owned()), (0..0, "\n".to_owned())],
        ];
        if len >= 4 {
            cases.push(vec![
                (len - 1..len, "\x1b\u{0085}".into()),
                (1..3, "\n".into()),
            ]);
        }
        for edits in cases {
            let mut chars: Vec<_> = original.chars().collect();
            for (range, text) in &edits {
                chars.splice(range.clone(), text.chars());
            }
            let text: String = chars.into_iter().collect();
            let actual = metadata_after_replacements(
                buffer.document().piece_tree(),
                &edits,
                &mut buffer.format.clone(),
            )
            .unwrap();
            let expected = buffer_text_metadata(&text, &mut buffer.format.clone());
            assert_eq!(actual, expected, "{original:?} {edits:?}");
        }
        assert!(
            metadata_after_replacements(
                buffer.document().piece_tree(),
                &[(len + 1..len + 1, String::new())],
                &mut buffer.format.clone()
            )
            .is_err()
        );
    }
}

fn heuristic(text: &str, encoding: &str, decoding_warnings: bool) -> TextFormatMetadata {
    TextFormatMetadata::detected(
        text,
        encoding.to_owned(),
        false,
        EncodingSource::Heuristic,
        decoding_warnings,
    )
}

#[test]
fn encoding_label_names_known_windows_ansi_encoding() {
    assert_eq!(
        heuristic("plain", "windows-1252", false).encoding_label(),
        "Windows-1252 (ANSI)"
    );
}

#[test]
fn format_warning_text_combines_format_warnings() {
    let format = heuristic("a\r\nb\n", "UTF-8", true);

    assert_eq!(
        format.format_warning_text(),
        Some("Mixed line endings detected; Decoding substitutions present".to_owned())
    );
}

#[test]
fn status_text_lists_only_detected_control_kinds() {
    let mut summary = TextArtifactSummary::default();
    summary.mark_ansi_sequence();
    summary.mark_other_control();

    assert_eq!(
        summary.status_text(),
        Some("Control characters detected: ANSI, CTL".to_owned())
    );
}

#[test]
fn evidence_delta_preserves_uncertain_previous_evidence() {
    let mut summary = TextArtifactSummary {
        has_ansi_sequences: true,
        ansi_sequence_count: None,
        ..TextArtifactSummary::default()
    };

    summary.apply_non_line_ending_evidence_delta(
        &TextArtifactSummary::default(),
        &TextArtifactSummary::default(),
    );

    assert!(summary.has_ansi_sequences);
    assert!(summary.has_uncertain_non_line_ending_evidence());
}
