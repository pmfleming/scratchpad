//! Whether the editor marks the lines that differ from the file on disk
//! (`[editor] show_unsaved_changes`), on unless switched off.

pub(crate) const fn default_show_unsaved_changes() -> bool {
    true
}

impl super::AppSettings {
    #[must_use]
    pub(crate) fn show_unsaved_changes(&self) -> bool {
        self.editor.show_unsaved_changes
    }
}

#[cfg(test)]
mod tests {
    use crate::app::services::settings_store::parse_toml_settings;

    #[test]
    fn settings_files_keep_the_choice_and_older_files_show_changes() {
        for (case, toml, expected) in [
            ("missing section", "", true),
            ("missing key", "[editor]\n", true),
            ("on", "[editor]\nshow_unsaved_changes = true\n", true),
            ("off", "[editor]\nshow_unsaved_changes = false\n", false),
        ] {
            let settings = parse_toml_settings(toml).unwrap();
            assert_eq!(settings.show_unsaved_changes(), expected, "{case}");
            let written = toml::to_string(&settings).unwrap();
            let again = parse_toml_settings(&written).unwrap();
            assert_eq!(again.show_unsaved_changes(), expected, "{case}: written");
        }
    }
}
