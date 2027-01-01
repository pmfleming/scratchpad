//! Where folders are, looked up on a thread of their own: a share that does
//! not answer holds up neither the window nor the reading of files.
use super::repaint::{RepaintSignal, WakeSender};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

/// Asks for the places of folders, one list at a time.
pub(crate) struct FolderPlaces {
    asked: Sender<Vec<PathBuf>>,
    told: WakeSender<Vec<PathBuf>>,
    found: Receiver<Vec<PathBuf>>,
}

impl FolderPlaces {
    pub(crate) fn new(signal: RepaintSignal) -> Self {
        let (asked, questions) = mpsc::channel::<Vec<PathBuf>>();
        let (told, found) = mpsc::channel();
        let told = WakeSender::new(told, signal);
        let answers = told.clone();
        // If it does not start, `ask` finds nobody listening.
        let _ = std::thread::Builder::new()
            .name("scratchpad-folders".to_owned())
            .spawn(move || {
                for folders in questions {
                    let places = folders.iter().map(|folder| place_of(folder)).collect();
                    if answers.send(places).is_err() {
                        return;
                    }
                }
            });
        Self { asked, told, found }
    }

    /// Looks up `folders`; [`Self::take`] has the answer some time later.
    pub(crate) fn ask(&self, folders: Vec<PathBuf>) {
        if let Err(mpsc::SendError(folders)) = self.asked.send(folders) {
            // Without the thread the folders are taken to be where they say.
            let _ = self.told.send(folders);
        }
    }

    /// The places of the folders asked for, in their order, once known.
    pub(crate) fn take(&self) -> Option<Vec<PathBuf>> {
        self.found.try_recv().ok()
    }

    #[cfg(test)]
    pub(crate) fn wait(&self) -> Vec<PathBuf> {
        self.found.recv().unwrap()
    }
}

/// The path of `folder` without links, or as it is if that cannot be told.
fn place_of(folder: &Path) -> PathBuf {
    std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::{FolderPlaces, PathBuf, RepaintSignal, mpsc};

    #[test]
    fn folders_are_told_in_the_order_they_were_asked_for() {
        let root = tempfile::tempdir().unwrap();
        let place = std::fs::canonicalize(root.path()).unwrap();
        let missing = root.path().join("missing");
        let places = FolderPlaces::new(RepaintSignal::default());
        places.ask(vec![missing.clone(), root.path().join(".")]);
        assert_eq!(places.wait(), [missing, place]);
        assert!(places.take().is_none());
    }

    #[test]
    fn folders_are_told_as_they_are_when_the_thread_is_gone() {
        let mut places = FolderPlaces::new(RepaintSignal::default());
        places.asked = mpsc::channel().0;
        places.ask(vec![PathBuf::from("./a")]);
        assert_eq!(places.take(), Some(vec![PathBuf::from("./a")]));
    }
}
