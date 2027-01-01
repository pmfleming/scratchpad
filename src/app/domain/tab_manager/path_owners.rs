//! Which open tab owns a file, whatever name of the file is asked for.
use super::{TabManager, WorkspaceTab};
use crate::app::domain::{BufferId, ViewId};
use crate::app::path_identity::{ObservedPath, alias_index::AliasIndex};
use crate::app::{FilePath, PathMatch};

/// The buffer that has a file open, its tab and the first view of it there.
pub(crate) type PathOwner = (BufferId, usize, ViewId);

/// Who else has a file open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileHolder {
    Nobody,
    Open(PathOwner),
    /// A file of the same name is open and may be this one, because one of
    /// them cannot be looked at. One under another name is not counted: every
    /// save on a drive that cannot tell its files apart would be in doubt.
    MaybeOpen,
}

/// The files open in tabs, each looked at once for the lookups of one sweep:
/// one batch of paths to open, or the results applied before the event loop
/// gets a turn. Not kept longer; see `AliasIndex`. The one exception is a
/// restore that streams in, which looks at every file again at its end.
///
/// It starts empty and looks at the open files when a path first needs it: a
/// path spelled as it was opened, or with no file, is answered without.
#[derive(Default)]
pub(crate) struct OpenFileAliases {
    index: AliasIndex<BufferId>,
    /// The `open_files_generation` whose files the index holds.
    reflects: Option<u64>,
}

/// The files of a tab about to be installed, unless they were not worth
/// looking at because the index has to be made again anyway.
pub(crate) struct ArrivingFiles(Option<Vec<(ObservedPath, BufferId)>>);

impl OpenFileAliases {
    /// Looks at every open file, unless that was done and none was opened,
    /// closed or renamed since.
    pub(super) fn follow(&mut self, tabs: &TabManager) -> &mut AliasIndex<BufferId> {
        if self.reflects != Some(tabs.open_files_generation) {
            *self = Self::default();
            for (key, (buffer, ..)) in &tabs.path_tab_index {
                self.index.insert(ObservedPath::again(key), *buffer);
            }
            self.reflects = Some(tabs.open_files_generation);
        }
        &mut self.index
    }

    /// Goes on with an index that followed the tabs until one was installed
    /// and its files added here. If the tabs hold other files than that
    /// explains, every open file is looked at again when next needed.
    pub(super) fn adopt(&mut self, tabs: &TabManager) {
        self.reflects =
            (self.index.len() == tabs.path_tab_index.len()).then_some(tabs.open_files_generation);
    }

    /// Looks at the files `tab` brings, to add them with `installed` once it
    /// is in the strip. Those in `known` are not looked at again.
    #[must_use]
    pub(crate) fn arriving(
        &self,
        tabs: &TabManager,
        tab: &WorkspaceTab,
        known: &[ObservedPath],
    ) -> ArrivingFiles {
        let current = self.reflects == Some(tabs.open_files_generation);
        ArrivingFiles(current.then(|| {
            tab.buffers()
                .filter_map(|buffer| {
                    let key = buffer.path_key.as_ref()?;
                    let known = known.iter().find(|path| path.path() == key);
                    let path = known.map_or_else(|| ObservedPath::again(key), ObservedPath::clone);
                    Some((path, buffer.id))
                })
                .collect()
        }))
    }

    /// Adds the files of the tab just installed, so that the next path of the
    /// sweep need not look at every open file again.
    pub(crate) fn installed(&mut self, tabs: &TabManager, files: ArrivingFiles) {
        let ArrivingFiles(Some(files)) = files else {
            return;
        };
        for (path, buffer) in files {
            self.index.insert(path, buffer);
        }
        self.adopt(tabs);
    }
}

impl TabManager {
    /// The owner of one path, looked for on its own.
    pub(super) fn lone_path_owner(&self, key: &FilePath) -> Option<PathOwner> {
        self.exact_path_owner(key).or_else(|| {
            let mut aliases = OpenFileAliases::default();
            self.alias_owner(&mut aliases, &ObservedPath::again(key))
        })
    }

    /// The owner of `path`, for a sweep that asks for many.
    #[must_use]
    pub(crate) fn path_owner_among(
        &self,
        aliases: &mut OpenFileAliases,
        path: &ObservedPath,
    ) -> Option<PathOwner> {
        self.exact_path_owner(path.path())
            .or_else(|| self.alias_owner(aliases, path))
    }

    fn exact_path_owner(&self, key: &FilePath) -> Option<PathOwner> {
        let owner = *self.path_tab_index.get(key)?;
        self.confirms_path_owner(owner, key).then_some(owner)
    }

    fn alias_owner(&self, aliases: &mut OpenFileAliases, path: &ObservedPath) -> Option<PathOwner> {
        if path.is_missing() {
            return None;
        }
        aliases.follow(self);
        aliases.index.candidates(path).find_map(|(key, buffer)| {
            let owner = *self.path_tab_index.get(key)?;
            (owner.0 == *buffer && self.confirms_path_owner(owner, path.path())).then_some(owner)
        })
    }

    /// Whether a document, other than `own` if given, has the file at `path` open.
    #[must_use]
    pub(crate) fn other_holder(&self, path: &FilePath, own: Option<BufferId>) -> FileHolder {
        if let Some(owner) = self.exact_path_owner(path) {
            return if Some(owner.0) == own {
                FileHolder::Nobody
            } else {
                FileHolder::Open(owner)
            };
        }
        let observed = ObservedPath::again(path);
        if observed.is_missing() {
            return FileHolder::Nobody;
        }
        let mut aliases = OpenFileAliases::default();
        let mut holder = FileHolder::Nobody;
        for (other, buffer) in aliases.follow(self).candidates(&observed) {
            if Some(*buffer) == own {
                continue;
            }
            match (other.compare(path), self.path_tab_index.get(other)) {
                (PathMatch::SameLocation | PathMatch::SameFile, Some(owner)) => {
                    return FileHolder::Open(*owner);
                }
                (PathMatch::Unknown, _) if is_named_alike(other, path) => {
                    holder = FileHolder::MaybeOpen;
                }
                _ => {}
            }
        }
        holder
    }

    /// Whether the buffer indexed as `owner` has the file of `key` open now.
    fn confirms_path_owner(&self, (buffer, tab, _): PathOwner, key: &FilePath) -> bool {
        self.tabs
            .get(tab)
            .and_then(|tab| tab.buffer_by_id(buffer))
            .and_then(|buffer| buffer.path_key.as_ref())
            .is_some_and(|stored| stored.is_same_file(key))
    }
}

fn is_named_alike(left: &FilePath, right: &FilePath) -> bool {
    let name = |path: &FilePath| {
        let name = path.as_path().file_name()?;
        Some(name.to_string_lossy().to_lowercase())
    };
    name(left) == name(right)
}
