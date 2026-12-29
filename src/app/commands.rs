use crate::app::app_state::{ScratchpadApp, SearchScope};
use crate::app::domain::{SplitAxis, SplitPath, TileDirection, ViewId};
use crate::app::services::search::SearchMode;

mod dialogs;
mod edit;
mod file;
mod search;
mod settings;
mod tab_transfer;
pub(crate) mod workspace;

#[cfg(test)]
pub(crate) use workspace::perform_close_view;
pub(crate) use workspace::{
    activate_pending_view_command, close_after_save, discard_on_close, finish_prompt,
    finish_prompt_after_save, finish_save_dialog, next_unsaved,
};

pub(crate) enum AppCommand {
    Workspace(WorkspaceCommand),
    Search(SearchCommand),
    File(FileCommand),
    Dialog(DialogCommand),
    Settings(SettingsCommand),
    Edit(EditCommand),
}

pub(crate) enum WorkspaceCommand {
    ActivateTab {
        index: usize,
    },
    ActivateView {
        view_id: ViewId,
    },
    CloseTab {
        index: usize,
    },
    CloseView {
        view_id: ViewId,
    },
    CombineTabIntoTab {
        source_index: usize,
        target_index: usize,
    },
    CombineTabsIntoTab {
        source_indices: Vec<usize>,
        target_index: usize,
    },
    PromoteViewToTab {
        view_id: ViewId,
    },
    PromoteTabFilesToTabs {
        index: usize,
    },
    NewTab,
    ReorderTab {
        from_index: usize,
        to_index: usize,
    },
    ReorderDisplayTab {
        from_index: usize,
        to_index: usize,
    },
    RequestCloseTab {
        index: usize,
    },
    ResizeSplit {
        path: SplitPath,
        ratio: f32,
    },
    ResizeActiveTile {
        direction: TileDirection,
    },
    MoveActiveTile {
        direction: TileDirection,
    },
    SplitActiveView {
        axis: SplitAxis,
        new_view_first: bool,
        ratio: f32,
    },
}

pub(crate) enum SearchCommand {
    Open,
    OpenAndReplace,
    Close,
    Toggle,
    SetSearchQuery {
        query: String,
    },
    SetSearchReplacement {
        replacement: String,
    },
    SetSearchReplaceOpen {
        open: bool,
    },
    SetSearchScope {
        scope: SearchScope,
    },
    SetSearchMode {
        mode: SearchMode,
    },
    SetSearchMatchCase {
        enabled: bool,
    },
    SetSearchWholeWord {
        enabled: bool,
    },
    SetSearchIgnoreAccents {
        enabled: bool,
    },
    ActivateSearchMatch {
        match_index: usize,
    },
    /// Shows the file whose name matched; see `search_state::name_hits`.
    ActivateSearchNameHit {
        hit_index: usize,
    },
    NextSearchMatch,
    PreviousSearchMatch,
    ReplaceCurrentMatch,
    ReplaceAllMatches,
}

pub(crate) enum FileCommand {
    OpenFile,
    OpenFileHere,
    OpenUserManual,
    ReopenBufferWithEncoding {
        tab_index: usize,
        encoding_name: String,
    },
    SaveFile,
    SaveAllFiles,
    SaveFileAs,
    SaveFileWithEncoding {
        tab_index: usize,
        encoding_name: String,
        /// `None` keeps the file's byte order mark where the encoding supports one.
        bom: Option<bool>,
    },
    SaveConflictOverwrite {
        tab_index: usize,
        view_id: ViewId,
    },
    ReloadBufferFromDisk {
        tab_index: usize,
        view_id: ViewId,
    },
    SaveConflictAsCopy {
        tab_index: usize,
        view_id: ViewId,
    },
    /// Saves a missing file somewhere new; the tab moves to the new path.
    SaveMissingAs {
        tab_index: usize,
        view_id: ViewId,
    },
}

pub(crate) enum DialogCommand {
    OpenTextHistory,
}

pub(crate) enum SettingsCommand {
    OpenSettings,
    CloseSettings,
}

pub(crate) enum EditCommand {
    UndoActiveBufferTextOperation,
    RedoActiveBufferTextOperation,
}

pub(crate) fn handle_command(app: &mut ScratchpadApp, command: AppCommand) -> bool {
    match command {
        AppCommand::Workspace(command) => workspace::handle_workspace_command(app, command),
        AppCommand::Search(command) => search::handle_search_command(app, command),
        AppCommand::File(command) => file::handle_file_command(app, command),
        AppCommand::Dialog(command) => dialogs::handle_dialog_command(app, command),
        AppCommand::Settings(command) => settings::handle_settings_command(app, command),
        AppCommand::Edit(command) => edit::handle_edit_command(app, command),
    }
}
