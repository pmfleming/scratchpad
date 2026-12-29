# History storage

Scratchpad retains every edit branch and closed-file history until the user
explicitly forgets it. History has no age limit or disk budget. Settings reports
actual database, journal, settings, and history payload usage; storage grows as
changes accumulate.

The local Turso database is `session.db` in Scratchpad's state directory. On Linux
this is normally `$XDG_STATE_HOME/scratchpad`, or `~/.local/state/scratchpad`.
The `documents` table owns metadata, identity and the last observed disk version;
workspace layouts reference documents without owning their lifetime. `activity`
stores lifecycle and disk observations without text-state targets. `history` stores the
edits; `document_history` stores Now, selected tip, and edit recency. Current and historical text
share immutable, verified chunks. Everything is local; there is no remote Turso URL.

Memory limits evict loaded immutable text chunks, not edits. Sealed text lives in
the same database during editing and after restart; there is no temporary text
backing. Mutable tails remain in RAM and are committed as bounded segments.
A failed store keeps accepted text in RAM and warns in the status bar. History
settings control a separate failure-only RAM limit: typing continues above it,
while additional bulk pastes and file imports are refused atomically. Read faults
make the affected document read-only and show a red circle on its tab.

Forget history removes unreachable undo references. Bounded collection reuses
pages once neither durable roots nor live process handles need a chunk. It does
not promise immediate database-file shrinkage. Cache budgets exclude tree
metadata, mutable tails and pending uncommitted bodies.

Sessions of other formats, older or newer, are never migrated. This is schema 14 (recovery
export version 11). The `session.json` and `buffer-*.tmp` files of 0.4.2 and earlier are not
read: Scratchpad starts with an empty session beside them, without a warning, and does not
delete them. A `session.db` of another schema is reported as incompatible. Save or export
unsaved tabs before upgrading: **Start new session** moves the old session, including its
unsaved text, to the backup and does not bring those tabs back. The `tables` column of `documents` (how Markdown tables are
shown: wrapped or not, and column widths) came later within schema 14 and is added to a
session without it when the session is opened. A failed
restore opens Status with the error and a **Start new session** action. Nothing is saved to
the session until then, and the status bar says so. When the cause has gone, such as a full
disk, restart Scratchpad instead to have the old session back. The warning
explains that the old database will move to a temporary backup, which may be
deleted during temporary-file cleanup. The backup includes database sidecars and
is left in temporary storage after app exit. Its location is shown in Status.

Replacement retains the ownership lock, closes database handles, and copies the
complete file set before removing the originals. Saving resumes after a fresh
session containing the current workspace is committed at the original location.
An unsuccessful reset leaves saving paused and can be retried. Saved files and
settings remain unchanged; no reset happens without selecting the action.

Closing the final view commits its retained state and Closed event together in
the background before removing the view. Newer edits keep that view open. A closed split layout may be consumed when one document reopens;
its other documents and histories remain retained. Automatic restore and shutdown
do not manufacture lifecycle events. Blank, never-edited untitled documents and
cancelled loading previews leave no retained rows.

Forget history removes the named document's edit tree and activity, establishes a
new baseline, and invalidates pending queries/selections. Ordinary Save As and
rename preserve identity; Save As Copy creates a new document. No historical
selection implicitly writes to a source file.

External changes are observed when discovered. Clean open/restored files receive
one reversible external replacement. Dirty files keep local text and Now and record
one conflict per observed disk version; restarting an unresolved conflict does not
record it again. Explicitly reopening a closed file loads changed disk text as one
external edit, regardless of intermediate changes while closed. A closed file
that is gone from disk reopens as an untitled document with the same identity. One
that is there but cannot be read is not reopened: the error is shown, and its text
and history stay retained for a later try. An open file that is missing at startup
keeps its path and is marked as missing. Saved files are changed only by explicit
Save; Overwrite follows the conflict warning.
