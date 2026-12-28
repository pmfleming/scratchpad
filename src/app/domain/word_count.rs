//! Counting words in text that comes in parts.

/// Counts the words of a text fed to it in order. A word is what stands
/// between spaces (or the bars of a table) and has a letter or a digit in it;
/// each Chinese or Japanese character, which has no spaces around it, is one.
#[derive(Debug, Default)]
pub(crate) struct WordCounter {
    words: usize,
    in_word: bool,
}

impl WordCounter {
    pub(crate) fn feed(&mut self, text: &str) {
        for ch in text.chars() {
            if ch.is_whitespace() || ch == '|' {
                self.in_word = false;
            } else if !ch.is_ascii() && stands_alone(ch) {
                self.words += 1;
                self.in_word = false;
            } else if !self.in_word && ch.is_alphanumeric() {
                self.words += 1;
                self.in_word = true;
            }
        }
    }

    pub(crate) fn words(&self) -> usize {
        self.words
    }
}

/// Chinese characters and Japanese kana. Korean is written with spaces.
fn stands_alone(ch: char) -> bool {
    matches!(ch,
        '\u{3400}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}'
        | '\u{20000}'..='\u{3ffff}'
        | '\u{3005}'..='\u{3007}'
        | '\u{3041}'..='\u{3096}'
        | '\u{309d}'..='\u{309f}'
        | '\u{30a1}'..='\u{30fa}'
        | '\u{30fd}'..='\u{30ff}'
        | '\u{31f0}'..='\u{31ff}'
        | '\u{ff66}'..='\u{ff6f}'
        | '\u{ff71}'..='\u{ff9d}')
}

#[cfg(test)]
mod tests {
    use super::WordCounter;

    #[test]
    fn words_are_what_stands_between_spaces() {
        for (text, words) in [
            ("", 0),
            ("  \n\t ", 0),
            ("one two-three don't 42", 4),
            ("# Title\n\n- item — and *more*", 4),
            ("| a | b |\n|---|---|\n|c|d|", 4),
            ("你好世界", 4),
            ("你好,世界。 中文 iPad AI", 8),
            ("ひらがなカタカナ", 8),
            ("中文iPad中文", 5),
            ("안녕하세요 세계", 2),
            ("naïve café e\u{301}te", 3),
            ("٣ عربي", 2),
        ] {
            let mut whole = WordCounter::default();
            whole.feed(text);
            assert_eq!(whole.words(), words, "{text:?}");
            let mut parts = WordCounter::default();
            for ch in text.chars() {
                parts.feed(ch.encode_utf8(&mut [0; 4]));
            }
            assert_eq!(parts.words(), words, "{text:?} in parts");
        }
    }
}
