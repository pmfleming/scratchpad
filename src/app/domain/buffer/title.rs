//! The name of a document without a file: its first line with words in it.
use super::{BufferState, PieceTreeLite};
use std::io;

/// The name of a document with no such line.
pub(crate) const UNTITLED: &str = "Untitled";

/// How much of the text is looked at. The first line of a note is at its
/// start; a document that starts with more emptiness than this stays untitled.
const READ_CHARS: usize = 4096;
const READ_LINES: usize = 64;
const MAX_CHARS: usize = 60;

/// The title of the text in `tree`, reading only its start.
pub(crate) fn tree_title(tree: &PieceTreeLite) -> io::Result<String> {
    let start = 0..tree.len_chars().min(READ_CHARS);
    let _pin = tree.pin_range(start.clone())?;
    Ok(title_of(&tree.extract_range(start)))
}

/// Whether [`tree_title`] can answer without keeping a frame waiting.
fn title_ready(tree: &PieceTreeLite) -> bool {
    let start = 0..tree.len_chars().min(READ_CHARS);
    tree.range_ready(start, &mut super::TextPin::default())
}

fn title_of(text: &str) -> String {
    text.split(['\n', '\r'])
        .take(READ_LINES)
        .find_map(line_title)
        .unwrap_or_else(|| UNTITLED.to_owned())
}

/// `line` as a title: without the Markdown markers it starts with, on one
/// line of plain spacing. `None` when no word or symbol is left, as in a rule
/// of dashes.
fn line_title(line: &str) -> Option<String> {
    let visible: String = without_markers(line)
        .chars()
        .filter(|c| !is_invisible_mark(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let words = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    let says_something = |c: char| c.is_alphanumeric() || !(c.is_ascii() || c.is_whitespace());
    words.contains(says_something).then(|| shortened(words))
}

/// Skips quote, heading, list and task markers, which can follow each other.
fn without_markers(line: &str) -> &str {
    let mut rest = line.trim_start();
    loop {
        let after = rest.trim_start_matches(['#', '>']);
        let marked =
            if after.len() < rest.len() && (after.starts_with(' ') || rest.starts_with('>')) {
                after
            } else {
                let task = ["[ ] ", "[x] ", "[X] "];
                let list = ["- ", "* ", "+ "];
                let mut markers = task.into_iter().chain(list);
                match markers.find_map(|marker| rest.strip_prefix(marker)) {
                    Some(after) => after,
                    None => return rest,
                }
            };
        rest = marked.trim_start();
    }
}

/// Characters that change the direction of text or have no width. Inside a
/// tab's label they would reach the text around it.
fn is_invisible_mark(c: char) -> bool {
    matches!(c, '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// Cut at a space where there is one in the second half.
fn shortened(title: String) -> String {
    let Some((limit, _)) = title.char_indices().nth(MAX_CHARS) else {
        return title;
    };
    let mut end = limit;
    let between_words = title[limit..].starts_with(' ');
    let space = title[..limit].rfind(' ').filter(|at| *at > limit / 2);
    if let Some(space) = space.filter(|_| !between_words) {
        end = space;
    } else {
        // Not between a letter and the marks that belong to it.
        while let Some(next) = title[end..].chars().next().filter(|c| joins_previous(*c)) {
            debug_assert!(!next.is_ascii());
            let Some(previous) = title[..end].char_indices().next_back() else {
                break;
            };
            end = previous.0;
        }
    }
    format!("{}…", title[..end].trim_end())
}

fn joins_previous(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}'
        | '\u{1f3fb}'..='\u{1f3ff}')
}

/// A title as a file name both Windows and Linux accept, with an extension.
pub(crate) fn title_file_name(title: &str) -> String {
    const EXTENSIONS: [&str; 2] = [".txt", ".md"];
    let spaced: String = title
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '…' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let words = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = words.trim_matches(['.', ' ']);
    if name.is_empty() {
        return "untitled.txt".to_owned();
    }
    let lower = name.to_lowercase();
    let stem = lower.split('.').next().unwrap_or_default().trim_end();
    let reserved = if is_windows_device(stem) { "_" } else { "" };
    let extension = if EXTENSIONS.iter().any(|known| lower.ends_with(known)) {
        ""
    } else {
        EXTENSIONS[0]
    };
    format!("{reserved}{name}{extension}")
}

/// Names Windows keeps for devices, with any extension.
fn is_windows_device(stem: &str) -> bool {
    let numbered = |port: &str| {
        let number = stem.strip_prefix(port);
        number.is_some_and(|number| matches!(number.as_bytes(), [b'1'..=b'9']))
    };
    matches!(stem, "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt")
}

impl BufferState {
    /// Whether the name is taken from the text: the document has no file and
    /// was not named by the user.
    pub(crate) fn is_named_by_text(&self) -> bool {
        self.named_by_text && self.path.is_none()
    }

    /// Whether the text the name is taken from is there; if not, the window is
    /// woken when it is.
    pub(crate) fn text_name_ready(&self) -> bool {
        title_ready(self.document().piece_tree())
    }

    /// Recognizes a name taken from the text in an earlier session, which
    /// does not say so. To be called before the text is edited.
    pub(crate) fn recognize_text_name(&mut self) {
        if !self.named_by_text && self.path.is_none() {
            let title = tree_title(self.document().piece_tree());
            self.named_by_text = title.is_ok_and(|title| title == self.name);
        }
    }

    /// Takes the name from the text again; whether it changed.
    pub(crate) fn refresh_text_name(&mut self) -> bool {
        if !self.is_named_by_text() {
            return false;
        }
        match tree_title(self.document().piece_tree()) {
            Ok(title) if title != self.name => {
                self.set_name(title);
                self.named_by_text = true;
                true
            }
            // Text that cannot be read keeps the name it had.
            Ok(_) | Err(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BufferState, title_file_name, title_of};

    #[test]
    fn a_title_is_the_first_line_with_words() {
        for (text, title) in [
            ("", "Untitled"),
            ("  \n\t\r\n", "Untitled"),
            ("Buy milk\nand bread", "Buy milk"),
            ("\n\n  # Trip to Oslo \r\nday 1", "Trip to Oslo"),
            ("---\n***\n> - [ ] call   Ann\n", "call Ann"),
            ("#hashtag first", "#hashtag first"),
            ("## \n-\nreal line", "real line"),
            ("*emphasis* starts it", "*emphasis* starts it"),
            ("- 3.5 litres", "3.5 litres"),
            ("日本語のメモ\n二行目", "日本語のメモ"),
            ("🎉", "🎉"),
            ("a\u{0}b\u{1b}[31m red", "a b [31m red"),
            ("\u{202e}evil\u{202c} name\u{200b}", "evil name"),
            ("old mac\rsecond", "old mac"),
        ] {
            assert_eq!(title_of(text), title, "{text:?}");
        }
    }

    #[test]
    fn a_long_title_is_cut_between_words_and_never_inside_a_character() {
        let words = "seven letters ".repeat(20);
        let title = title_of(&words);
        assert!(
            title.ends_with("letters…") || title.ends_with("seven…"),
            "{title}"
        );
        assert!(title.chars().count() <= 61);
        assert_eq!(title_of(&"x".repeat(500)).chars().count(), 61);
        assert_eq!(title_of(&"漢".repeat(61)), format!("{}…", "漢".repeat(60)));
        // 59 letters, then one with an accent of its own that starts at 60.
        let accented = format!("{}e\u{301}{}", "x".repeat(59), "y".repeat(9));
        assert_eq!(title_of(&accented), format!("{}…", "x".repeat(59)));
        assert_eq!(title_of(&"y".repeat(60)), "y".repeat(60));
    }

    #[test]
    fn a_title_becomes_a_file_name_every_system_takes() {
        for (title, name) in [
            ("Buy milk", "Buy milk.txt"),
            ("Notes for v1.2 release", "Notes for v1.2 release.txt"),
            ("todo.md", "todo.md"),
            ("TODO.TXT", "TODO.TXT"),
            ("a/b\\c: \"what?\" <now>|*", "a b c what now.txt"),
            ("ends in dots...", "ends in dots.txt"),
            (".hidden", "hidden.txt"),
            ("cut off…", "cut off.txt"),
            ("con", "_con.txt"),
            ("Aux.notes", "_Aux.notes.txt"),
            ("com1", "_com1.txt"),
            ("com10", "com10.txt"),
            ("??", "untitled.txt"),
        ] {
            assert_eq!(title_file_name(title), name, "{title:?}");
        }
    }

    #[test]
    fn a_name_follows_the_text_until_the_user_gives_one() {
        let mut note = BufferState::new("Untitled".into(), "first".into(), None);
        assert!(note.is_named_by_text() && note.refresh_text_name());
        assert_eq!(note.name, "first");
        note.replace_text("second".into());
        assert!(note.refresh_text_name());
        assert_eq!(note.name, "second");
        note.replace_text(String::new());
        assert!(note.refresh_text_name());
        assert_eq!(note.name, "Untitled");
        note.set_name("mine".into());
        note.replace_text("third".into());
        assert!(!note.is_named_by_text() && !note.refresh_text_name());
        assert_eq!(note.name, "mine");
    }

    #[test]
    fn a_restored_name_is_recognized_by_its_text() {
        let restored = |name: &str| {
            let mut note = BufferState::new(name.into(), "# Plan\nmore".into(), None);
            note.recognize_text_name();
            note.is_named_by_text()
        };
        assert!(restored("Plan") && restored("Untitled"));
        assert!(!restored("my own name"));
        let path = Some("Plan".into());
        let mut file = BufferState::new("Plan".into(), "Plan".into(), path);
        file.recognize_text_name();
        assert!(!file.is_named_by_text(), "a file has the name of its file");
    }
}
