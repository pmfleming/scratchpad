//! Whether the status bar shows how many words there are
//! (`[editor] show_word_count`), off unless switched on.

impl super::AppSettings {
    #[must_use]
    pub(crate) fn show_word_count(&self) -> bool {
        self.editor.show_word_count
    }
}

#[cfg(test)]
mod tests {
    use crate::app::services::settings_store::parse_toml_settings;

    #[test]
    fn settings_files_keep_the_choice_and_older_files_show_no_count() {
        for (toml, expected) in [
            ("", false),
            ("[editor]\n", false),
            ("[editor]\nshow_word_count = true\n", true),
            ("[editor]\nshow_word_count = false\n", false),
        ] {
            let settings = parse_toml_settings(toml).unwrap();
            assert_eq!(settings.show_word_count(), expected, "{toml:?}");
            let written = toml::to_string(&settings).unwrap();
            let again = parse_toml_settings(&written).unwrap();
            assert_eq!(again.show_word_count(), expected, "{toml:?}: written");
        }
    }
}
