//! Where Save As opens for a document that has no file yet.

use super::model::WorkspaceSettings;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SaveFolderMode {
    /// The folder of the last Save As, else the save folder.
    #[default]
    LastUsed,
    /// Always the save folder.
    SaveFolder,
}

impl WorkspaceSettings {
    /// Folders a Save As dialog tries in order; the dialog thread falls back
    /// to the OS Documents folder (which `save_folder: None` stands for).
    /// A document that already has a file starts in that file's folder.
    #[must_use]
    pub(crate) fn save_dialog_folders(&self, document_folder: Option<&Path>) -> Vec<PathBuf> {
        let last_used = match self.save_folder_mode {
            SaveFolderMode::LastUsed => self.last_save_folder.as_deref(),
            SaveFolderMode::SaveFolder => None,
        };
        [document_folder, last_used, self.save_folder.as_deref()]
            .into_iter()
            .flatten()
            .map(Path::to_path_buf)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{SaveFolderMode, WorkspaceSettings};
    use crate::app::services::settings_store::{AppSettings, parse_toml_settings};
    use std::path::PathBuf;

    #[test]
    fn save_folders_are_omitted_until_set_and_round_trip() {
        let encoded = toml::to_string(&AppSettings::default()).unwrap();
        assert!(encoded.contains("save_folder_mode = \"last_used\""));
        assert!(!encoded.contains("save_folder ="));
        assert!(!encoded.contains("last_save_folder"));

        let settings = parse_toml_settings(
            "[workspace]\nsave_folder_mode = \"save_folder\"\nsave_folder = \"/srv/notes\"\nlast_save_folder = \"/tmp/x\"",
        )
        .unwrap();
        let workspace = &settings.workspace;
        assert_eq!(workspace.save_folder_mode, SaveFolderMode::SaveFolder);
        assert_eq!(workspace.save_folder, Some(PathBuf::from("/srv/notes")));
        let again = parse_toml_settings(&toml::to_string(&settings).unwrap()).unwrap();
        assert_eq!(again.workspace, settings.workspace);
    }

    #[test]
    fn dialog_folders_follow_the_document_then_the_mode() {
        let own = PathBuf::from("/own");
        let last = PathBuf::from("/last");
        let fixed = PathBuf::from("/fixed");
        let mut workspace = WorkspaceSettings {
            last_save_folder: Some(last.clone()),
            save_folder: Some(fixed.clone()),
            ..WorkspaceSettings::default()
        };

        assert_eq!(workspace.save_folder_mode, SaveFolderMode::LastUsed);
        assert_eq!(
            workspace.save_dialog_folders(Some(&own)),
            vec![own, last.clone(), fixed.clone()]
        );
        assert_eq!(
            workspace.save_dialog_folders(None),
            vec![last, fixed.clone()]
        );

        workspace.save_folder_mode = SaveFolderMode::SaveFolder;
        assert_eq!(workspace.save_dialog_folders(None), vec![fixed]);
        workspace.save_folder = None;
        assert!(workspace.save_dialog_folders(None).is_empty());
    }
}
