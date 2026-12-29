use crate::app::services::search::{SearchOptions, SearchProgram, search_program};

fn options() -> SearchOptions {
    SearchOptions {
        ignore_accents: true,
        ..SearchOptions::default()
    }
}

fn found_with(text: &str, query: &str, options: SearchOptions) -> Vec<String> {
    let program = SearchProgram::compile(query, options).unwrap();
    let matches = search_program(text, &program).matches;
    let chars: Vec<char> = text.chars().collect();
    for range in &matches {
        assert!(range.len() <= program.max_match_chars(), "{query:?}");
    }
    matches
        .into_iter()
        .map(|range| chars[range].iter().collect())
        .collect()
}

fn found(text: &str, query: &str) -> Vec<String> {
    found_with(text, query, options())
}

#[test]
fn a_bare_letter_finds_it_with_any_accent_and_a_typed_accent_only_itself() {
    let cases: [(&str, &str, &[&str]); 24] = [
        ("Café cafe CAFÈ", "cafe", &["Café", "cafe", "CAFÈ"]),
        ("Café cafe CAFÈ", "café", &["Café"]),
        // An accent of its own belongs to the letter, in the text and the query.
        ("cafe\u{301}s café", "cafe", &["cafe\u{301}", "café"]),
        ("cafe\u{301}s café", "café", &["cafe\u{301}", "café"]),
        ("cafe\u{301}s café", "cafe\u{301}", &["cafe\u{301}", "café"]),
        // Two accents: both or none are typed, in either order.
        ("tiếng tiêng", "tieng", &["tiếng", "tiêng"]),
        ("tiếng tiêng", "tiêng", &["tiêng"]),
        ("a\u{302}\u{323} ậ", "ậ", &["a\u{302}\u{323}", "ậ"]),
        ("Łódź Malmø ǿ", "lodz", &["Łódź"]),
        ("Łódź Malmø ǿ", "o", &["ó", "ø", "ǿ"]),
        ("Łódź Malmø ǿ", "ø", &["ø"]),
        ("İi 5 \u{212A} éß ẞ", "i", &["İ", "i"]),
        ("İi 5 \u{212A} éß ẞ", "k", &["\u{212A}"]),
        ("İi 5 \u{212A} éß ẞ", "ß", &["ß", "ẞ"]),
        // Vowel signs that are often left out.
        ("שָׁלוֹם", "שלום", &["שָׁלוֹם"]),
        ("كِتَاب", "كتاب", &["كِتَاب"]),
        ("กี่", "กี", &["กี"]),
        ("か\u{3099} が", "か", &["か"]),
        // Not accents: the parts of a syllable, a voiced sound.
        ("각 が é", "가", &[]),
        ("ёлка Ελλάδα", "елка", &["ёлка"]),
        ("plain ascii", "ascïi", &[]),
        // A stroke through a symbol makes another one.
        ("a = b ≠ c =\u{338} d ≮ e", "=", &["="]),
        ("a = b ≠ c =\u{338} d ≮ e", "≠", &["≠", "=\u{338}"]),
        ("1 1\u{332} < ≮", "1", &["1", "1\u{332}"]),
    ];
    for (text, query, expected) in cases {
        assert_eq!(found(text, query), expected, "{query:?} in {text:?}");
    }
    assert!(found("é", "").is_empty());
}

#[test]
fn case_and_whole_words_count_as_they_do_with_accents() {
    let exact = SearchOptions {
        match_case: true,
        ..options()
    };
    assert_eq!(found_with("Été été ete", "ete", exact), ["été", "ete"]);
    assert_eq!(found_with("ééé", "ee", exact), ["éé"]);
    assert_eq!(found("ééé", "ee"), ["éé", "éé"]);

    let word = SearchOptions {
        whole_word: true,
        ..options()
    };
    let text = "été étés e\u{301}te x\u{301}ete ete_ (ete\u{301})";
    let expected = ["été", "e\u{301}te", "ete\u{301}"];
    assert_eq!(found_with(text, "ete", word), expected);
}

#[test]
fn a_letter_has_a_limited_number_of_accents() {
    let many = format!("e{}x é", "\u{301}".repeat(50));
    assert_eq!(found(&many, "e")[0].chars().count(), 1 + super::MAX_ACCENTS);
    assert!(found(&many, "ex").is_empty());
}

/// Without an accent anywhere the usual search answers, and must be the same.
#[test]
fn text_without_accents_is_searched_as_ever() {
    for text in ["aaa Aaa b", "aaa Aaa b 東京"] {
        for (match_case, whole_word) in [(false, false), (false, true), (true, false)] {
            let usual = SearchOptions {
                match_case,
                whole_word,
                ..SearchOptions::default()
            };
            let ignoring = SearchOptions {
                ignore_accents: true,
                ..usual
            };
            for query in ["a", "aa", "Aaa", "b", "none"] {
                let expected = found_with(text, query, usual);
                assert_eq!(found_with(text, query, ignoring), expected, "{query}");
            }
        }
    }
}
