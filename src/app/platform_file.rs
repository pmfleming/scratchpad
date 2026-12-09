use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenFileDialogKind {
    OpenFile,
    OpenFileHere,
}

impl OpenFileDialogKind {
    #[must_use]
    fn title(self) -> &'static str {
        match self {
            Self::OpenFile => "Open Files - Scratchpad",
            Self::OpenFileHere => "Open Files Here - Scratchpad",
        }
    }

    pub(crate) fn action_name(self) -> &'static str {
        match self {
            Self::OpenFile => "Open file dialog",
            Self::OpenFileHere => "Open Here dialog",
        }
    }
}

#[must_use]
pub(crate) fn pick_open_files(kind: OpenFileDialogKind) -> Option<Vec<PathBuf>> {
    imp::pick_open_files(kind)
}

pub(crate) fn spawn_pick_open_files(
    kind: OpenFileDialogKind,
) -> std::io::Result<Receiver<Option<Vec<PathBuf>>>> {
    spawn_dialog("scratchpad-open-file-dialog", move || pick_open_files(kind))
}

/// Asks for a save path, starting in the first existing folder of
/// `start_folders`, else the OS Documents folder. Blocks until the dialog
/// closes, so never call it on the UI thread; see [`spawn_pick_save_as_path`].
#[must_use]
pub(crate) fn pick_save_as_path(
    default_file_name: &str,
    start_folders: &[PathBuf],
) -> Option<PathBuf> {
    let mut dialog = text_file_dialog("Save File - Scratchpad").set_file_name(default_file_name);
    if let Some(folder) = first_existing_folder(start_folders) {
        dialog = dialog.set_directory(folder);
    }
    dialog.save_file()
}

/// Runs [`pick_save_as_path`] on its own thread. A native dialog run on the UI
/// thread stops the event loop, and desktops then report the window as not
/// responding while the dialog is open.
pub(crate) fn spawn_pick_save_as_path(
    default_file_name: String,
    start_folders: Vec<PathBuf>,
) -> std::io::Result<Receiver<Option<PathBuf>>> {
    spawn_dialog("scratchpad-save-file-dialog", move || {
        pick_save_as_path(&default_file_name, &start_folders)
    })
}

/// Asks for a folder on its own thread, starting like [`pick_save_as_path`].
pub(crate) fn spawn_pick_folder(
    title: &'static str,
    start_folders: Vec<PathBuf>,
) -> std::io::Result<Receiver<Option<PathBuf>>> {
    spawn_dialog("scratchpad-folder-dialog", move || {
        let mut dialog = rfd::FileDialog::new().set_title(title);
        if let Some(folder) = first_existing_folder(&start_folders) {
            dialog = dialog.set_directory(folder);
        }
        dialog.pick_folder()
    })
}

fn spawn_dialog<T: Send + 'static>(
    name: &str,
    pick: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<Receiver<T>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _ = tx.send(pick());
        })?;
    Ok(rx)
}

const DIALOG_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// Takes a dialog's state out of `slot` once its thread has answered; `None`
/// (and a repaint soon) while it is still open. Costs nothing with no dialog.
pub(crate) fn take_closed_dialog<S, T>(
    slot: &mut Option<S>,
    rx: impl FnOnce(&S) -> &Receiver<Option<T>>,
    ctx: &eframe::egui::Context,
) -> Option<(S, Option<T>)> {
    let answer = match rx(slot.as_ref()?).try_recv() {
        Ok(answer) => answer,
        Err(TryRecvError::Disconnected) => None,
        Err(TryRecvError::Empty) => {
            ctx.request_repaint_after(DIALOG_POLL_INTERVAL);
            return None;
        }
    };
    slot.take().map(|state| (state, answer))
}

/// The first of `candidates` that is a folder, else the OS Documents folder.
/// Touches the disk, so it runs on the dialog thread.
fn first_existing_folder(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates
        .iter()
        .find(|folder| folder.is_dir())
        .cloned()
        .or_else(crate::app::app_paths::documents_folder)
}

pub(crate) fn reveal_file(path: &Path) -> std::io::Result<()> {
    imp::reveal_file(path)
}

#[must_use]
pub(crate) fn reveal_file_label() -> &'static str {
    imp::REVEAL_FILE_LABEL
}

#[must_use]
pub(crate) fn reveal_file_error_message() -> &'static str {
    imp::REVEAL_FILE_ERROR_MESSAGE
}

fn text_file_dialog(title: &str) -> rfd::FileDialog {
    rfd::FileDialog::new()
        .set_title(title)
        .add_filter(
            "Text and source files",
            &[
                "txt", "md", "markdown", "log", "rs", "toml", "json", "yaml", "yml",
            ],
        )
        .add_filter("All files", &["*"])
}

#[cfg(target_os = "windows")]
mod imp {
    use super::{OpenFileDialogKind, text_file_dialog};
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    pub(super) const REVEAL_FILE_LABEL: &str = "Reveal in Explorer";
    pub(super) const REVEAL_FILE_ERROR_MESSAGE: &str = "Could not reveal this file in Explorer.";

    pub(super) fn pick_open_files(kind: OpenFileDialogKind) -> Option<Vec<PathBuf>> {
        text_file_dialog(kind.title()).pick_files()
    }

    pub(super) fn reveal_file(path: &Path) -> std::io::Result<()> {
        let mut select_arg = OsString::from("/select,");
        select_arg.push(path);
        Command::new("explorer.exe")
            .arg(select_arg)
            .spawn()
            .map(|_| ())
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{OpenFileDialogKind, text_file_dialog};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    pub(super) const REVEAL_FILE_LABEL: &str = "Open folder";
    pub(super) const REVEAL_FILE_ERROR_MESSAGE: &str = "Could not open the containing folder.";

    pub(super) fn pick_open_files(kind: OpenFileDialogKind) -> Option<Vec<PathBuf>> {
        // Keep the Linux path explicit. rfd uses the XDG desktop portal backend
        // on Linux in this build, which is the right boundary for Hyprland and
        // other Wayland compositors.
        text_file_dialog(kind.title()).pick_files()
    }

    pub(super) fn reveal_file(path: &Path) -> std::io::Result<()> {
        let target = path.parent().unwrap_or(path);
        Command::new("xdg-open").arg(target).spawn().map(|_| ())
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
mod imp {
    use super::{OpenFileDialogKind, text_file_dialog};
    use std::path::{Path, PathBuf};

    pub(super) const REVEAL_FILE_LABEL: &str = "Open folder";
    pub(super) const REVEAL_FILE_ERROR_MESSAGE: &str = "Could not open the containing folder.";

    pub(super) fn pick_open_files(kind: OpenFileDialogKind) -> Option<Vec<PathBuf>> {
        text_file_dialog(kind.title()).pick_files()
    }

    pub(super) fn reveal_file(_path: &Path) -> std::io::Result<()> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "opening containing folders is unsupported on this platform",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{OpenFileDialogKind, reveal_file_label};

    #[test]
    fn open_dialog_kinds_have_distinct_titles() {
        assert_eq!(
            OpenFileDialogKind::OpenFile.title(),
            "Open Files - Scratchpad"
        );
        assert_eq!(
            OpenFileDialogKind::OpenFileHere.title(),
            "Open Files Here - Scratchpad"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_reveal_label_is_file_manager_neutral() {
        assert_eq!(reveal_file_label(), "Open folder");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_reveal_label_names_explorer() {
        assert_eq!(reveal_file_label(), "Reveal in Explorer");
    }
}
