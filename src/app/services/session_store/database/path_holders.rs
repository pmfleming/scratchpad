//! Which stored documents hold which paths, for the length of one transaction.
//!
//! A path belongs to one document. A save that gives it to another one releases
//! every document stored under it, whether the stored path is spelled the same
//! or only leads to the same place now. A second hard link is neither: replacing
//! one name of a file leaves the other its old text, so that document keeps its
//! path. A missing path leads nowhere and is held by its own spelling only.
//!
//! The stored `path_key` cannot answer this: it says where the path led at the
//! last save, and a symbolic link can have been turned to another file since.
use super::{ContentInventory, Database, document_rows::DocumentRow, error};
use crate::app::{CanonicalPathKey, PathMatch, path_identity::encoding};
use std::collections::{HashMap, HashSet};
use std::io;

#[derive(Default)]
pub(super) struct PathHolders {
    /// The documents under each name: their stored path and where it leads.
    by_name: HashMap<String, HashSet<String>>,
    /// Both names of each document.
    names: HashMap<String, [String; 2]>,
}

impl PathHolders {
    fn hold(&mut self, id: &str, path: &str, place: &str) {
        for name in [path, place] {
            self.by_name
                .entry(name.to_owned())
                .or_default()
                .insert(id.to_owned());
        }
        self.names
            .insert(id.to_owned(), [path.to_owned(), place.to_owned()]);
    }
    fn release(&mut self, id: &str) {
        for name in self.names.remove(id).into_iter().flatten() {
            if let Some(holders) = self.by_name.get_mut(&name) {
                holders.remove(id);
            }
        }
    }
    /// The documents, other than `id`, whose path named this place, each with
    /// that path.
    fn others<'a>(&'a self, id: &str, place: &str) -> impl Iterator<Item = (&'a str, &'a str)> {
        let holders = self.by_name.get(place).into_iter().flatten();
        holders
            .filter(move |holder| *holder != id)
            .filter_map(|holder| Some((holder.as_str(), self.names.get(holder)?[0].as_str())))
    }
}

/// How many of the rows about to be written name each path or place.
pub(super) struct Claims<'a>(HashMap<&'a str, usize>);

impl<'a> Claims<'a> {
    pub(super) fn of(rows: &[&'a DocumentRow]) -> Self {
        let mut claims = HashMap::new();
        for (path, place) in rows.iter().filter_map(|row| row.path_and_place()) {
            *claims.entry(place).or_default() += 1;
            if path != place {
                *claims.entry(path).or_default() += 1;
            }
        }
        Self(claims)
    }
    /// Whether writing `row` releases no document and no other row about to be
    /// written releases it, so that it can be written in any order.
    pub(super) fn is_uncontested(&self, row: &DocumentRow, holders: &PathHolders) -> bool {
        row.path_and_place().is_none_or(|(path, place)| {
            [path, place]
                .iter()
                .all(|name| self.0.get(name) == Some(&1))
                && holders.others(&row.id, place).next().is_none()
        })
    }
}

/// Whether two stored paths name one place now. The map only offers candidates;
/// this looks at both paths again before a document loses its path.
fn same_location(path: &str, place: &str) -> io::Result<bool> {
    let [path, place] = [encoding::decode(path)?, encoding::decode(place)?];
    let place = CanonicalPathKey::from_path(&place);
    Ok(CanonicalPathKey::from_path(&path).compare(&place) == PathMatch::SameLocation)
}

impl Database {
    /// Every stored path that a save may release. `resolved` gives where the
    /// path of an open document led when this save captured it, so only the
    /// paths of the others are looked at.
    pub(super) async fn read_path_holders<'a>(
        &self,
        resolved: impl Fn(&str) -> Option<&'a DocumentRow>,
    ) -> io::Result<PathHolders> {
        let stored = self.query_collect(
            "SELECT id,path FROM documents WHERE path IS NOT NULL AND id NOT IN (SELECT id FROM quarantine)",
            (),
            |row| Ok((row.get::<String>(0).map_err(error)?, row.get::<String>(1).map_err(error)?)),
        ).await?;
        let mut holders = PathHolders::default();
        for (id, path) in stored {
            let known = resolved(&id)
                .and_then(DocumentRow::path_and_place)
                .filter(|(captured, _)| *captured == path);
            if let Some((_, place)) = known {
                holders.hold(&id, &path, place);
            } else {
                let key = CanonicalPathKey::from_path(&encoding::decode(&path)?);
                holders.hold(&id, &path, &encoding::encode(key.as_path()));
            }
        }
        Ok(holders)
    }

    /// Save As can replace a closed file. Its former document stays retained,
    /// but must no longer win path lookup or reconcile against the replacement.
    /// Returns the released documents that had no stored text and got an empty
    /// one.
    pub(super) async fn release_retained_path(
        &self,
        row: &DocumentRow,
        inventory: &ContentInventory,
        holders: &mut PathHolders,
    ) -> io::Result<Vec<String>> {
        let Some((_, place)) = row.path_and_place() else {
            return Ok(Vec::new());
        };
        let mut previous = Vec::new();
        for (id, path) in holders.others(&row.id, place) {
            if same_location(path, place)? {
                previous.push(id.to_owned());
            }
        }
        let mut without_text = Vec::new();
        for previous in previous {
            self.execute_cached("UPDATE documents SET path=NULL,path_key=NULL,name=name||' (recovered)',search_text=lower(name||' (recovered)'),is_dirty=1,disk_content_digest=NULL,observed_digest=NULL,observed_missing=0,disk_len=NULL,disk_modified_millis=NULL WHERE id=?", [previous.as_str()]).await?;
            holders.release(&previous);
            if !inventory.snapshots.contains(&previous) {
                without_text.push(previous);
            }
        }
        self.write_empty_contents(&without_text).await?;
        Ok(without_text)
    }

    /// Follows the path of a document whose row was written. A protected
    /// document is never released, so it holds nothing here.
    pub(super) fn follow_written_path(&self, row: &DocumentRow, holders: &mut PathHolders) {
        holders.release(&row.id);
        if let Some((path, place)) = row.path_and_place()
            && !self.quarantined.contains_key(&row.id)
        {
            holders.hold(&row.id, path, place);
        }
    }
}
