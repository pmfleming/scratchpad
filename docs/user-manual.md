# Scratchpad User Manual

Scratchpad is a local-first plain-text workspace for Windows and Linux. It is
designed for notes, logs, reports, copied terminal output, encoded files, and
temporary text work rather than coding projects.

The app restores sessions, warns about risky file-format choices, and lets one
workspace tab hold either a single document or a tiled set of file views. It
does not require an account, cloud service, plugin runtime, or project index.

## Start Here

Use these commands first. These are the generic desktop defaults; active
tooltips reflect the selected platform profile and user overrides:

- `Ctrl + N`: create a new untitled tab.
- `Ctrl + O`: open files using the current opening preference.
- `Ctrl + Shift + O`: open files into the active workspace.
- `Ctrl + S`: save the active file.
- `Ctrl + Shift + S`: save the active file as another path.
- `Ctrl + F`: search.
- `Ctrl + Shift + F`: search with replace focused.
- `Ctrl + ,`: open Settings.
- `F1`: open this manual.

The toolbar also exposes common actions such as new tab, open, save, and search.
When the tab list is on the left or right, the toolbar becomes vertical.

## How Scratchpad Is Organized

### Tabs

A top-level tab is a workspace. A workspace may contain one editor tile or many
tiles. Tabs can be reordered, selected as a group, renamed, closed, or combined
with other workspace tabs.

The Settings surface can also appear as a tab slot. It behaves like an app page,
not a normal text file, although the TOML settings file can be opened from
Settings when you want to edit it directly.

### Tiles, Views, and Buffers

A tile is one editor view inside a workspace. A buffer is the underlying
document. Several tiles can point at the same buffer, which is useful when you
want two views of one long file.

Most commands act on the active tile. Click inside a tile, choose a search
result, or press `F6` / `Shift + F6` to move focus between tiles.

### Open Here

Open Here adds files to the active workspace instead of opening each file as a
separate tab. Use it when several documents belong together.

Open Here is available from `Ctrl + Shift + O`, the tab context menu, recent
file actions when opening into the current tab, and startup switches such as
`/here` and `/addto`.

## Opening and Startup

Inside the app:

- `Ctrl + O`: open one or more files.
- `Ctrl + Shift + O`: open one or more files into the active workspace.
- Tab context menu > Open File: open through the tab menu.
- Tab context menu > Open File Here: add files to that workspace.
- Recent files submenu: reopen recently closed files when recent files are
  enabled.

If a file is already open, Scratchpad activates the existing document instead of
creating an accidental duplicate. When Open Here targets an already-open file,
Scratchpad moves or combines the existing tab into the target workspace.

Command-line form (`scratchpad.exe` on Windows):

```text
scratchpad [switches] [files...]
```

Supported switches:

- `/clean`: start with a fresh untitled tab and skip session restore.
- `/here`: add incoming files to the active workspace.
- `/addto`: alias for `/addto:active`.
- `/addto:active`: add incoming files to the active workspace.
- `/addto:index:N`: add incoming files to the Nth restored tab, using a 1-based
  index.
- `/files:"a","b"`: pass a comma-delimited quoted file list in one argument.
- `/help`, `/?`, `--help` or `-h`: print help text.
- `/version`, `--version` or `-V`: print the app version.
- `--`: take every argument after it as a file, for names that start with a dash.

Examples:

```text
scratchpad "notes/a.txt" "notes/b.txt"
scratchpad /clean "notes/a.txt"
scratchpad /here "notes/a.txt"
scratchpad /addto:active /files:"notes/a.txt","notes/b.txt"
```

A name that has no file yet opens as an empty document of that name when its
folder exists. The status bar says that the file is new, and the first save
creates it. If a file of that name appears in the meantime, saving asks before
anything is overwritten.

`/clean` cannot be combined with `/addto:index:N` because there is no restored
tab index to target.

## Editing Text

Normal typing, selection, clipboard, IME input, and mouse editing work as
expected. Keyboard-only caret movement is briefly eased between nearby
positions; edits, pointer movement, scrolling, focus changes, large jumps, and
IME composition place the caret immediately.

Core editing commands:

- `Ctrl + X` / `Ctrl + C` / `Ctrl + V`: cut / copy / paste.
- `Ctrl + A`: select all text in the active editor.
- `Ctrl + Z`: undo the last text operation.
- `Ctrl + Y`: redo the last undone text operation.
- `Alt + Backspace`: classic undo shortcut.
- `Backspace`: delete backward or delete the selection.
- `Delete`: delete forward or delete the selection.
  Both keys, and the arrows, take an emoji, a flag or a letter with its
  accents as one character. In scripts whose letters are typed in parts, such
  as Hebrew, Arabic, Hindi and Thai, `Backspace` takes back one part at a time.
- `Ctrl + Backspace`: delete the previous word.
- `Ctrl + Delete` / `Alt + Delete`: delete the next word.
- `Enter`: start a line with the indentation of the current one. In a Markdown
  tab it also goes on with a list or quote (see *Markdown*).
- `Shift + Enter`: start a line without either.
- `Tab`: indent using the configured spaces or tab-character style.
- `Shift + Tab`: outdent the current line when possible.
- `Ctrl + Insert`: copy the current selection.
- `Shift + Insert`: paste.

Caret movement:

- Arrow keys: move by character or line.
- `Ctrl + Left` / `Ctrl + Right`: move by word.
- `Alt + Left` / `Alt + Right`: move by word under the generic profile; the
  Hyprland defaults use these keys to move tiles.
- `Home`: move to the current line start.
- `End`: move to the current line content end.
- `Ctrl + Home`: move to the start of the document.
- `Ctrl + End`: move to the end of the document.
- `Page Up` / `Page Down`: move by a page.
- Add `Shift` to movement keys to extend the selection.

When the caret moves out of view, the editor scrolls just far enough to bring
it back inside the pane, past the line numbers when they are shown. With word
wrap off, moving to the start of a line scrolls back to the left edge, line
numbers included.

Mouse behavior:

- Click: place the caret.
- `Shift + Click`: extend the current selection.
- Drag: select text.
- Double-click: select a word.
- Triple-click: select a visual line.
- Right-click: open the editor context menu.
- Mouse wheel and scrollbars: scroll the active editor.

## Saving and File Safety

Save commands:

- `Ctrl + S`: save the active file.
- `Ctrl + Shift + S`: save the active file as another path.
- Tab context menu > Save: save that tab's active file.
- Tab context menu > Save All: save every open file.
- Encoding dialog > Save: save using the selected encoding.

Untitled files open Save As. If a new file name has no extension, Scratchpad
suggests `.txt`.

Save As opens in Settings > Workspace > Saving files: **Last used folder** (the
folder of your last Save As) or **Save folder** (always the same folder; Choose…
to change it, Reset to go back to Documents). Files that already exist open Save
As in their own folder. Scratchpad keeps working while the save dialog is open;
the save happens when you choose a path.

Save As does not replace a file that another tab has open: it shows that tab.
When a tab has a file of the same name open and Scratchpad cannot tell whether it
is the same file, for example because its folder cannot be read, Save As stops and
says so. Close that tab or choose another name.

Before saving, Scratchpad refreshes the file's disk state. If the file changed
outside Scratchpad, the save-conflict dialog lets you overwrite, reload from
disk, save a copy, or cancel. If the file is missing, you can recreate it or
discard the missing-file tab.

On Linux, ordinary files are replaced atomically while retaining their Unix
permissions and extended attributes. Saving through a symbolic link updates its
target without replacing the link. A file with multiple hard links is updated
in place so every linked name keeps the same content and inode. Scratchpad makes
a private, hidden recovery copy beside the file before such an in-place save and
removes it after the new content is safely synchronized. If the save fails, the
recovery copy remains and its path is included in the error message.

### Changed lines

With Settings > Editors > **Show unsaved changes** on (the default), a thin
strip at the left edge of the editor marks every line that differs from the
file on disk as the tab last saved, opened or reloaded it:

- **Green**: unsaved changes.
- **Orange**: the file changed on disk while the tab had no unsaved changes,
  and Scratchpad reloaded it; the strip shows the lines the reload changed
  until you edit, save or switch tabs, as the tab's orange mark does.
- **Red**: the file changed on disk while the tab has unsaved changes; the
  strip shows what saving would overwrite. The changed-on-disk dialog still
  decides what happens.

Where lines were deleted, a small wedge points into the text at that place,
including at the end of the file. The strip stays at the edge when the text
is scrolled sideways, shows with line numbers off, and moves no text. Both
panes of a split show the same marks. Wrapped lines are marked on every row.
When the caret is on a marked line, the editor's accessible description says
so.

While you type, the marks follow your edits and may mark a little more than
changed (for example a line you changed and then changed back). After an
undo, redo or history jump, a bulk replace, a save that finished while you
kept typing, or a change on disk, Scratchpad compares the tab with the file on
disk in the background and the marks become exact. Undoing back to the saved
text clears them. Files larger than 32 MiB are not compared: their marks stay
as the edits made them. A file that was never saved shows no marks until its
first save. Marks are not kept with the session: after a restart a tab with
unsaved changes is compared with its file when it is first shown.

When closing dirty work, Scratchpad asks whether to Save changes, Close without saving, or Cancel. Closing without saving retains
the text and branches; an unchanged disk file reopens with that unsaved text.
Bulk close commands skip tabs with unsaved changes and report how many were
skipped. Close Saved closes only clean tabs.

## Encoding, Newlines, and Artifacts

Scratchpad is built for plain text that may not be clean UTF-8.

It detects byte order marks first, then falls back to heuristic encoding
detection. The active file's encoding, BOM state, and line-ending style are
shown in the status bar. Non-default or risky states are highlighted.

Scratchpad tracks:

- UTF-8 and common legacy encodings.
- UTF-16 little-endian and big-endian files.
- BOM state where supported.
- CRLF, LF, CR, and mixed line endings.
- Characters that cannot be represented by the selected save encoding.
- Control characters and terminal-style artifacts such as ANSI escapes,
  carriage-return output, and overprint patterns.

Open encoding actions from:

- `Ctrl + Shift + E`
- the status-bar encoding label
- tab context menu > Encoding

The Encoding dialog offers:

- Reopen: reload the file from disk using the selected encoding. This requires a
  saved path and no unsaved edits.
- Save: write the active file using the selected encoding. Untitled files open
  Save As.

A file with bytes that its encoding cannot read is not saved over itself with
the ordinary Save, because those bytes would be lost. Reopen it with its real
encoding, or use Save in the Encoding dialog to keep the text as it is shown.

Choosing the wrong encoding can permanently change characters on disk, so the
warning in that dialog is intentional.

Display controls:

- `Ctrl + Alt + C`: toggle control-character display for the active buffer.
- `Ctrl + Alt + R`: toggle left-to-right / right-to-left reading order.
- Editor context menu > Unicode: access reading order, control characters, and
  inserted control marks.

## Markdown View

Markdown display is off for every file, `.md` files included. Switch it on for
one tab with tab context menu > Markdown; the row shows On or Off and acts on the
tab's active file, like Encoding. It changes how the text is drawn, not the
file, so it never marks the file as modified. The choice is kept with the
session, through Save a Copy, reopening a closed tab and reloading from disk.

A tab whose active file has Markdown on shows its name in the Headings colour,
in the tab list and in the overflow list, made darker or lighter where needed
so it stays readable on the tab's background; its tooltip and its accessible
description say "Markdown view on". The coloured marks for unsaved changes,
automatic edits and disk or storage problems stay before the name as before.

With Markdown on, ATX headings (one to six `#` at the start of a line, after
at most three spaces, then a space or the end of the line) are drawn in the
Headings colour (Settings > Editor Appearance > Colors), and so are headings in
a list item or block quote (`- # Title`, `> ## Title`), from their first `#`.
Lines inside fenced code blocks (` ``` ` or `~~~`) are never coloured. Outside
fenced code blocks the text, wrapping and caret positions are exactly the same
as with Markdown off; selection and search highlights draw over the Markdown
colours.

### Emphasis and code spans

With Markdown on, `*italic*` and `_italic_` are drawn slanted, `**strong**` and
`__strong__` in a stronger colour (the same stroke weight: there is no bold
face), and `***both***` both; they nest, as in `**strong with *italic* inside**`.
A code span, `` `code` ``, keeps the editor font and is drawn in the code colour
on a faint rounded chip. The `*`, `_` and backtick characters stay visible and
editable, dimmed. None of this moves a character. The colours follow the editor
colours (strong text takes the Headings colour's opposite hue), keep at least
4.5:1 contrast on the background (the dimmed characters 3:1), and selection and
search highlights draw over them; the slant stays under a selection. In a
heading, strong text keeps the Headings colour.

The rules are CommonMark's, made stricter so that a line can be styled on its
own:

- Emphasis and code spans open and close on one line, and in a table, in one
  cell. Text that would need the line before or after stays plain.
- A run of `*` or `_` opens or closes emphasis by what is around it: `2 * 3 * 4`
  and `snake_case_word` are not emphasis, nor is `** spaced **`. A backslash
  makes the next punctuation character plain: `\*not emphasis\*`.
- Nothing inside a code span is emphasis. A code span ends at the next run of
  exactly as many backticks; a run longer than 32 backticks is plain.
- Unmatched or ambiguous runs stay as they are.
- Links by reference (`[text][name]`) and HTML are not recognised; their
  characters can take part in emphasis like any other text.
- At most 32 runs may wait to be closed on a line (the rest of that line stays
  plain), and at most 128 emphasis spans, code spans and links are styled on one line.
  Text made of little else can reach a second limit, 4,096 in the lines laid
  out at once.

Nothing on a fenced line is emphasis or a heading. Lines in list items and block
quotes are styled like the others; lines of indented code (four spaces past the
text they follow) and of HTML blocks are not.

### Links

The text of a link is coloured and underlined, and the rest of it dimmed:
`[text](address)`, `![text](address)`, `<https://address>`, and an address that
stands in the text by itself (`https://`, `http://` or `mailto:`). The full stop
or bracket after such an address is not taken for a part of it.

Rest the pointer on a link to see where it leads. Ctrl+click opens a web page
in the browser and a mail address in the mail program, and leaves the caret
where it is; other addresses, such as those of files, are only shown.

### Lists and quotes while typing

Enter in a list item starts the next one: the bullet is repeated, a number is
counted up (the numbers below it stay as they are), and a task starts with an
empty box. A quote goes on with its `>`. Enter in an item that is still empty
moves it one level out instead; at the left edge, and in an empty quote line, it
takes the marker away, which ends the list. With text right of the caret, Enter
splits the item in two. Shift+Enter starts a plain line.

Tab in an item, wherever the caret is, moves it one level in, under the item
above it; Shift+Tab moves it back out, never past the left edge. Select several
items to move them together: the ones nested in them come along, code blocks and
indented text included. The step is the indentation from Settings, adjusted
where Markdown would otherwise not take the item for a nested one. With no item
above it to go under, Tab leaves an item where it is.

Inside a fenced code block Enter only keeps the indentation, and in a table it
goes to the cell below.

### Bold, italic and links while typing

- `Ctrl + B` and `Ctrl + I` put bold (`**`) or italic (`*`) markers around the
  selection, and take them away if it has them. Several selected lines are
  marked one by one, without their list, quote or heading markers. Bold,
  italic, code or a link that is only partly selected is taken in whole.
- Without a selection they act on the word the caret is in. Elsewhere they put
  a pair of markers around the caret; type the text, and press the key again to
  go on after the closing marker.
- `Ctrl + K` makes a link of the selection or the word, with the caret between
  the parentheses for its address. Over a selected address the caret goes where
  the text of the link belongs. In a link it selects the address. It does
  nothing inside a code span, where bold and italic act on the whole span.
- Paste an address (`https://`, `http://` or `mailto:`) over selected text to
  make a link of the text. Over text in code, another address or several lines
  it is pasted as it is.

Each is one undo step. The keys work with Markdown on, in table cells too, and
not in fenced code; change them in Settings (see *Customizing app shortcuts*).

### Fenced code blocks

With Markdown on, the lines of a fenced code block, from the opening ` ``` ` or
`~~~` line to the closing one, in a list item or a block quote too, are drawn in
the bundled monospace font (the Mono font) at the editor's size, whatever the
editor font, in the code colour, on a faint band across the whole width of the
editor, empty lines included. The fence lines themselves are dimmed. Tabs in
code follow the editor's tab width. Every line keeps the editor's line height,
so line numbers and scrolling are as with Markdown off; inside a code block,
text wraps and the caret moves by the monospace font's character widths. A
block that is never closed runs to the end of the file. Until the background
pass has reached a block, its lines are shown as plain text.

Scratchpad finds the fenced blocks with one background pass over the file when
Markdown is switched on, in small steps, so even a very large file stays
responsive. Until that pass has reached a line, the line is shown as plain text.
Switching Markdown off, or closing the tab, stops the pass.

Scratchpad does not guess where a fenced block ends. It follows lists, block
quotes and HTML blocks as CommonMark reads them, so a fence inside a list item,
a quote or an HTML block is placed where it belongs and the text after them is
shown as Markdown again. Lines in an HTML block are shown as plain text. Where a
line could be read two ways (a line of `=` that may or may not underline the
paragraph above it, lists nested more than four deep), the lines after it are
plain until one ends every list and quote (a line at the left edge after a blank
line, a heading, a fence); a fence that could belong to either reading, or a
line holding a lone carriage return (CR without LF), leaves the rest of the file
plain.

### Tables

With Markdown on, a pipe table is drawn as a grid: its columns line up, the
pipes are replaced by grid lines, the delimiter row is hidden, and the header
row takes the Headings colour. Every row of a grid is one line of text high: the
hidden delimiter row takes no room, and its line number is not shown (the other
lines keep their own numbers, so the last one is still the line count). The
text below a grid sits one line higher than in the source. Scrolling keeps the
line you scroll to at the top of the view: while the top of the view passes a
grid's hidden row, the text holds still for that one line of scrolling.
Scrolled to the very end of a file, a blank line is left under the last line for
each grid on the last screen.
The file is not changed; the text is shown as written, including any padding
spaces. A selection or search match over a hidden pipe shows the pipe.

The delimiter row stays hidden while the table is a grid; to see or edit it,
turn Markdown view off. A selection across it selects, copies and deletes its
characters without showing them, and a search match in it is shown by the rule
under the header, drawn in the match's colour. The caret never rests in it: the
arrow and page keys pass over it, and a caret put there another way (Go to line,
undo, find) goes to the same place in the header row.

Only a strict table becomes a grid:

- it ends at a blank line, at the end of the file or where a heading, list,
  quote or other block starts: text right below a table is one of its rows, as
  on GitHub, and leaves it plain. Text right above a table is fine (up to 100
  lines without a blank one);
- a header row, then a delimiter row (`---`, `:--`, `:-:` or `--:` in each cell);
- every row starts and ends with a pipe, with nothing before or after, and has
  the same number of cells;
- outside fenced code, HTML blocks, lists and quotes, once the background pass has reached it;
- at most 50,000 rows, 100 columns, 200,000 cells and 8 MiB of text, no row
  longer than 8 KiB.

Anything else is shown as plain text and edited as plain text: a grid hides its
pipes, so it is only drawn when Scratchpad can also prove the rules below keep
every row's cells; a ragged table, one over a limit or inside fenced code is
left as you wrote it. **Make this a table** (below) turns such lines into a grid
where that is possible.

When several tables come into view at once (a jump into a part of the file with
many tables, or a change of display scale), each frame draws only as many new
grids as fit in it, the table nearest the caret, or the middle of the view,
first. The others are shown as their text for a frame or two, one line per row
and the delimiter row already hidden (not wrapped, so no line moves when they
turn into grids), and become grids on their own. A key pressed in a table while it is shown as text edits the text, as
in any table shown as text.

A grid keeps its natural width. With word wrap on, a grid wider than the pane
widens the editor while it is on screen (or within a couple of dozen lines of
it): the horizontal scroll bar appears and the editor scrolls sideways, while
ordinary text keeps wrapping at the pane's width, so paragraphs never reflow.
The caret is scrolled into view when it moves into a cell off screen. While the
editor is scrolled sideways it keeps its width, even after the table has
scrolled out of view, so the view does not jump; it returns to the pane's width
once you scroll back to the left edge, or when the caret moves to text left of
the view that fits in the pane (Home at the start of a line, or in a first cell).
With word wrap off, the editor scrolls sideways as it does for any long line.

In right-to-left reading order a grid is right-aligned with the text around it,
as one block: its columns keep their order, the first column on the left, and
the keys move between cells as they do left to right. With word wrap on, a table
wider than the pane stays plain text in right-to-left order, since the text
around it would line up with the table's right edge, off the pane. A cell that
starts with a right-to-left letter (Hebrew, Arabic) currently keeps its table as
plain text: the text renderer lays such a run out with more glyphs than letters,
so the columns cannot be lined up.

A click anywhere in a cell, including the empty space after its text, puts the
caret in that cell; right-click and middle-click do the same before the menu or
paste acts. A click just above the rule under the header goes to the header
row, one on or below it to the first body row. A double click selects a word
without crossing a pipe.

Inside a grid, the keyboard works cell by cell:

| Keys | In a grid |
| --- | --- |
| Typing, IME, paste | Edits the cell. A typed pipe is written with a backslash before it; pasted line breaks become spaces. |
| Left, Right | Move through the cell, padding spaces included; at its edge, into the next or previous cell (across rows, skipping the delimiter row), and out of the table at its first or last cell, to the end of the line above or the start of the line below. |
| Ctrl + Left, Ctrl + Right | Move by word, stopping at the cell's edges. |
| Home, End | The start or end of the cell's text (without its padding). |
| Up, Down | The same column in the row above or below; past the header or the last row, out of the table to the line above or below it. |
| Tab, Shift + Tab | The next or previous cell, its text selected. Tab in the last cell adds a row. Tab with Alt, Ctrl or Cmd does nothing in a cell. |
| Enter | The end of the text of the cell below; on the last row, adds a row. |
| Backspace, Delete, Ctrl + Backspace, Ctrl + Delete | Delete within the cell, never past its edges. An escaped pipe (a backslash and a pipe) is deleted whole. |

A new row has the table's number of cells, each holding two spaces, and the
line ending of the row above it; adding it is one undo step. When the table is
already at a limit, Tab and Enter move the caret to the line below the table
instead.

An edit that would still change a row's cells, such as a backslash typed just
before a pipe, or text between the backslash and the pipe of an escaped pipe, is
not made. Ctrl + Home, Ctrl + End, Page Up and Page Down move as in plain text.

Shift with the arrow keys, Home or End, and dragging across cells, select as in
plain text, and what such a selection does (typing over it, Delete, Cut) is plain
text editing too. Whole rows, or the whole table, can also be deleted this way:
select whole lines, for example from the blank line below the table with Shift +
Up, and press Delete. A row left with a different number of cells turns the table
back into plain text.

Right-click a cell for editor context menu > Table, which works on the table
under the caret:

| Command | What it does |
| --- | --- |
| Insert row above, Insert row below | Adds an empty row (two spaces in each cell) above or below the caret's row, with that row's line ending. Below the header row, the new row goes under the delimiter row. |
| Insert column left, Insert column right | Adds an empty cell to every row, beside the caret's column; the delimiter row gets `---`, spaced like the cell next to it. |
| Delete row | Deletes the caret's row. |
| Delete column | Deletes the caret's column from every row. |

Each command is one undo step, and the caret goes into the new row's or column's
cell, or after a deletion into the cell beside the deleted one. The header row,
the delimiter row and a table's only column cannot be deleted, a row cannot be
inserted above the header row, and a command that would take the table over a
limit is shown disabled. Deleting the last
body row leaves the header and delimiter rows, which are still a table.

On lines with a pipe that are not a grid, editor context menu > Table > Make this
a table turns them into one. It takes the selected lines if the selection spans
more than one, otherwise the lines with a pipe around the caret, and adds what is
missing: a blank line above and below, the outer pipes, empty cells in short
rows, and the delimiter row under the header. The header is the line above the
delimiter row, or the first line if there is none. No text is removed (only
blanks at the ends of rows and blank lines between selected rows), and it is one
undo step. It is shown disabled where the lines cannot become a grid: in fenced
code, HTML, indented in a list or a quote, or over a limit. On lines without a
pipe, and with Markdown off, the menu has no Table row.

If you do not want a table drawn as one, right-click it for editor context menu >
Table > Make this plain text. It puts a backslash before the first pipe of the
delimiter row (`\|---|---|`), so other Markdown programs show it as text too.
Make this a table takes the backslash away again. Both are one undo step.

While a very large table is on screen (more than 5,000 rows, 32 columns, 20,000
cells or 1 MiB of text), the status bar says **Large table**. It is a grid like
any other, but showing it for the first time, scrolling through many columns and
commands that change every row may take a moment. Hover the label for its size.

## Search and Replace

Open search with:

- `Ctrl + F`
- toolbar Search
- editor context menu > Find

Open search with replace focused using:

- `Ctrl + Shift + F`
- editor context menu > Replace

Search supports:

- selection-only scope
- active-file scope
- current-workspace scope
- all-open-tabs scope
- closed-documents scope
- plain-text search
- regex search
- case-sensitive matching
- whole-word matching
- matching without regard to accents

When search opens with text selected, Scratchpad starts in selection scope.
Otherwise it starts in active-file scope.

Search field commands:

- Find field `Enter`: next match.
- Find field `Shift + Enter`: previous match.
- Replace field `Enter`: replace current match.
- `F3` / `Shift + F3`: next / previous match.
- `Ctrl + Enter`: replace current match.
- `Alt + Enter`: replace all matches in the current scope.
- `Alt + 1` / `2` / `3` / `4` / `5`: selection / active file / current workspace / all open tabs / closed documents.
- `Alt + R`: toggle regex mode.
- `Alt + C`: toggle case-sensitive matching.
- `Alt + W`: toggle whole-word matching.
- `Alt + A`: toggle ignoring accents.
- `Esc`: close search when search is focused.

With accents ignored (the **é** button in the find field), a letter typed
without an accent finds it with any: `cafe` finds "café" and `lodz` finds
"Łódź". An accent that you type must be there, so `café` does not find "cafe".
A symbol with a stroke is another symbol: `=` does not find "≠".
The vowel points of Hebrew and Arabic are left out in the same way. It is off by
default and has no effect on a regex.

Search results are one flat list, one row per match: the line around the match,
with the file's name under it and the line number on the right. Click a row, or
press Enter on it, to go to that match in the editor. In the list, Up and Down
step to the previous or next match and show it in its file, Home and End go to
the first and last, and Up on the first row returns to the find field. While a
replacement is being reviewed, Space (Shift + Space for the whole file) or a
click on a row's dot leaves that match out of Replace all.

With Settings > Search > Search file names on (always on, and locked, while
the Default scope is Tab or All tabs), the current-workspace and
all-open-tabs scopes also match the query against each open file's name (an
untitled buffer's shown name counts; folders do not). Files whose name matches
are listed first, with the matched part of the name highlighted, even when
their text has no match. Clicking such a row, or Enter on it, shows that file
without moving its caret; the arrow keys move over these rows like any other.
The status line counts them apart ("4 matches in 2 files · 2 file names"). A
name match is never a match: next and previous match skip it, and Replace and
Replace All never change a file name.

Replace is enabled only while results are current. If a buffer changes and
results become stale, refresh search before replacing. Replace All across
multiple files uses a confirmation step so broad edits are harder to trigger by
accident.

The **Closed** scope searches the documents you have closed, as they were when
you closed them, including notes that were never saved. It starts when typing
pauses and needs at least two characters. The latest closed document comes
first. Up and Down only move through the rows; Enter or a click opens the
document and selects the match. For a file that changed on disk since, the match
is looked for in its present text. Text that exists only in older edits is not
found; use History for that. Replace is not available in this scope.

Search covers files open in Scratchpad and, in the Closed scope, documents it
keeps from before. It does not search unopened folders.

## Tabs and Workspaces

Activate and select tabs:

- Click a tab to activate it.
- `Shift + Click`: select a range of tab slots.
- `Ctrl + Click`: toggle a tab slot in the selection.
- Click a tab in overflow to activate it; press `Esc` to close the overflow.
- Right-click a tab, the overflow button, or empty tab-list space for tab
  commands.

New tab:

- `Ctrl + N`, the tab list's New Tab button, or New tab in the tab context
  menu (also on empty tab-list space).
- Settings > Workspace > New tab button puts the button before the tabs, after
  them, or hides it. Its choices are named for the tab list's side: Left and
  Right for a top or bottom list, Top and Bottom for a left or right one.
- Settings > Workspace > Place new files chooses where the tab of a new or
  opened file goes.
  **Start** and **End** put it at either end of the list. **Before** and
  **After** put it next to the active tab or selected range. The arrow
  points to the new tab and the bar marks the active one. When space is
  tight or the font is large, the choices appear as text only.

Names of untitled documents:

- A document without a file is named after its first line with words, without the
  Markdown markers it starts with and cut at 60 characters. An empty one is
  Untitled.
- The name follows the text when typing pauses for half a second, and when you go
  to another tab. Renaming the tab or saving the document ends that.
- Save As suggests the name as a file name, without the characters that Windows or
  Linux do not allow.

Rename:

- `F2`: rename the active workspace tab.
- Double-click a workspace tab to rename it.
- Tab context menu > Rename also starts rename.
- `Enter`: commit the new name.
- `Esc`: cancel the rename.

Renaming a saved single-file tab also renames the file on disk. Scratchpad
normalizes the entered name as a file name, not a path. If no extension is
supplied, `.txt` is added. The Settings tab cannot be renamed from the tab
strip.

Reorder and combine:

- Drag a tab to reorder it.
- Select multiple tabs and drag one selected tab to move the group.
- Drag a tab onto the center of another workspace tab to combine them.
- Drag a selected group onto a workspace tab to combine the group.
- Use the overflow list when there are more tabs than fit in the visible strip.

Promote:

- `Ctrl + T`: promote the active tile into its own tab.
- `Ctrl + Shift + T`: promote every file in the active workspace into separate
  tabs.
- Tile header > Promote Tile: promote that tile.
- Editor context menu > Promote Tile: promote that tile.
- Tab promote button: promote files from a multi-file workspace.

Close:

- `Ctrl + W`: close the active tab, or close Settings when Settings is open.
- `Ctrl + Shift + W`: close the active tile when the workspace has more than
  one tile.
- Tab close button: close that tab.
- Tile close button: close that tile.
- Editor context menu > Close: close the pane, or the file when it is in the
  tab's only pane. With several panes the icon tells whether the file closes
  too: the pane is struck through when its file stays open in another pane, and
  crossed out when the file closes with it. The tooltip names the file.
- Window close button: persist settings and session, then close Scratchpad. If the
  settings cannot be saved, the window stays open and says so; closing it again
  closes it without them.

Tab context menu groups:

- File actions: New Tab, Open File, Open File Here, recent files, Rename, Save,
  Save All.
- Tab list actions: hide or pin the tab list, place tabs Top/Bottom/Left/Right,
  and choose tab ordering.
- Location actions: Encoding, Markdown, Copy Path, Reveal In Explorer on Windows or Open Containing Folder on Linux.
- Close actions: Close, Close Others, Close Right or Close Down, Close Saved,
  Close All.

Useful tab/list shortcuts:

- `Ctrl + Shift + C`: copy the active file path.
- `Ctrl + Shift + R`: reveal the active file in Explorer on Windows or open its containing folder on Linux.
- `Ctrl + Alt + B`: show or hide the tab list.
- `Ctrl + Shift + B`: toggle auto-hide for the tab list.

## Tiles and Splits

Tiles let one workspace show several views at once.

Navigate:

- Click inside a tile to activate it.
- Right-click an inactive tile to activate it and open its context menu.
- `F6`: move to the next tile.
- `Shift + F6`: move to the previous tile.

Generic desktop profile keyboard controls (Windows and non-Hyprland Linux):

- `Ctrl + Alt + Enter`: split using the current default axis.
- `Ctrl + Shift + Arrow`: split and place the new view in that direction.
- `Ctrl + Alt + Arrow`: resize the active tile in that direction.
- `Ctrl + Alt + Shift + Arrow`: move the active tile in that direction.

Hyprland profile keyboard controls:

- `Alt + Enter`: split using the current default axis.
- `Ctrl + Alt + Arrow`: split and place the new view in that direction.
- `Alt + Shift + Arrow`: resize the active tile in that direction.
- `Alt + Arrow`: move the active tile in that direction.

The Hyprland bindings mirror compositor bindings with in-app `Alt` standing in
for compositor `Super`. `Ctrl + Arrow` remains available for editor word
navigation. User shortcut overrides replace these defaults.

Mouse controls:

- Tile split control: click for the default split, or drag in a direction to
  preview and create that split.
- Editor context menu > Split: split right by default.
- Editor context menu > Split submenu: choose Left, Right, Up, or Down.
- Drag the divider between tiles to resize them.
- Vertical dividers resize left/right space.
- Horizontal dividers resize top/bottom space.

## Editor Context Menu

Right-click the editor for:

- Undo
- Redo
- Delete
- History
- Unicode
- Reading width, or Full width
- Find
- Replace
- Split, with a button for each direction
- Promote to tab
- Close
- Cut
- Copy
- Paste
- Select All

The Unicode submenu includes reading-order controls, the control-character
toggle, and common invisible control marks such as LRM, RLM, ZWJ, ZWNJ,
directional formatting marks, record separator, and unit separator.

## Status Bar

The status bar summarizes the active file and current editor state:

- file path or `Untitled`
- line count
- cursor line and column
- selection character count
- word count, if Settings > Editors > **Show word count** is on
- encoding and BOM state
- line-ending style
- whether the text is saved, and **New file** for a document whose file does not
  exist yet
- disk freshness warnings
- encoding compliance warnings
- **Large table** while a Markdown table that may be slow to work in is on screen
- status and error messages

Interactions:

- Double-click the path to copy it.
- Double-click the line count to toggle line numbers.
- Click the encoding label to open encoding actions.
- Click the control-character indicator to toggle control-character display.
- Click the history icon to open text history.
- Click the gear icon to open Settings.

Use `Ctrl + Shift + M` to open the status-message history dialog. Use Settings
to show or hide the status bar.

The word count is off by default. It is brought up to date shortly after you
stop typing, and with text selected it also says how many of the words are in
the selection. A word is what stands between spaces and has a letter or a digit
in it, so Markdown marks do not count; Chinese and Japanese characters count
one by one. Of a document larger than 16 MB only the selection is counted.

## Text History

Open text history from:

- `Ctrl + H`
- editor context menu > History
- status-bar history icon

**This file** shows a document's edit tree and its own **Now** position. Click an
edit to select the text after it. Undo moves to its parent, redo follows the
selected branch, and editing after undo preserves the old branch. The scrubber
shows the selected branch, including the empty root. Hovering never edits.

**Timeline** shows grouped edits, Created, Opened, Closed, disk conflicts and
missing files across open and retained closed documents. It uses recording order
with local dates/times and marks closed documents. Search filenames and paths,
including files opened without edits. Only edit rows select text. Lifecycle and
observation rows are static information and skipped by keyboard navigation.

Up/Down, Home/End and Enter navigate loaded Timeline edits. Scroll for older pages;
**Latest** returns to newest activity. **This file** on an edit opens branch
inspection. Selecting a closed edit opens that document alone and then seeks to
its state. Historical selection never saves the source file. Escape dismisses
History and keeps the selected text; typing returns focus without losing the
first character.

**Forget history** in This file requires confirmation for the named file, removes
its branches and activity, and starts a baseline from current text. History has
no automatic expiry. See [the navigation contract](HISTORY-NAVIGATION.md).

## Settings

Open Settings with:

- `Ctrl + ,`
- the status-bar gear
- the Settings tab slot when it is visible

Close Settings with:

- `Esc`
- `Ctrl + W`
- the Settings tab close button

The search field at the top, marked by a magnifying glass, highlights the
settings whose names match what you type. Settings are grouped into expandable
cards:

- Editor Appearance: app or system appearance, font, size, theme, colors,
  gutter, preview, and word wrap. Every row shows the value in use. Changing
  one while following the system starts a Scratchpad appearance from what is
  on screen, so only that value changes. Colors offers Auto (follows the
  desktop's light or dark scheme), Light, Dark, and Custom; editing a swatch
  switches to Custom. The swatches are Text, Background, Search highlight and
  Headings (the colour of Markdown headings, see Markdown View).
- Editing: Show unsaved changes (the strip described in Saving and File
  Safety), Show word count (see Status Bar), indentation style and width, and
  tab-character display.
- Opening: file-open behavior, startup/session behavior, and recent files.
- Tab Position: tab-list placement, new-tab placement, auto-hide behavior, and
  status-bar visibility.
- History & Recovery: text-cache memory limits and measured disk usage.
- Advanced: the settings file and reset to defaults.

Use a tab's **History…** action to inspect its branches in the normal editor.
All branches and each file's Now survive closing and restart.
**Recently Closed** is one newest-first list of retained tabs and disk-only paths.
Click a row to reopen it. A file icon means the file exists on disk, a crossed file
means it is missing, and a warning icon means it is inaccessible. An independent
dot marks unsaved content. Hover for full paths, closing time and recovery details.
A tab containing split editor panes reopens as one tab with its retained layout.
Missing files remain recoverable when a retained copy exists; otherwise the row is
disabled. There are no separate pin or archived-text controls.
The [retention guide](SESSION-RETENTION.md) documents durable storage and the
explicit incompatible-session reset with a temporary backup.

Settings are stored in `settings.toml`:

- Windows: `%APPDATA%\Scratchpad\settings.toml`
- Linux: `$XDG_CONFIG_HOME/scratchpad/settings.toml`, or
  `~/.config/scratchpad/settings.toml`

Opening it from Settings creates a normal editable text tab. Scratchpad
validates and applies changes when you leave or close that tab; invalid TOML
leaves the current settings active and reports an error. The app rewrites its
settings file during normal persistence, so comments and unknown keys are not
preserved. See the [configuration guide](configuration.md) for every section,
platform paths, runtime variables, and Home Manager options.

## Session Restore

Scratchpad can restore your previous session, including open tabs, tiled
workspace layout, font size, word wrap, and persisted unsaved state.

Startup behavior is controlled in Settings > Opening. Choose whether Scratchpad
continues the previous session or starts fresh.

A new release can change the session format; the release notes say so. The
sessions of earlier formats are never converted: open tabs, layouts and text
that was never saved to a file do not come back. Save unsaved tabs to files
before upgrading. Upgrading deletes no files, and saved files and settings are
not affected.

Coming from 0.4.2 or earlier, Scratchpad starts with an empty session and shows
no warning; the old session's files stay in the session folder, unread. From 0.5
on, the first start with a session of another format shows the
incompatible-session warning, and **Start new session** moves that session to a
temporary backup.

Clean restored files load changed disk text as one reversible **External changes
loaded** edit. Dirty restored files keep local text, their path, identity and Now,
show **Disk conflict**, and record one observation per disk version. Saving offers
Overwrite, Reload, Save As Copy or Cancel. Save As Copy creates a separate document;
ordinary Save As retains identity. Missing dirty startup files recover as untitled.
Explicitly reopened closed files load changed disk text with the preceding local
state reachable; unchanged disk text restores the retained unsaved state. No source
file is overwritten automatically.

Changes while open are read and hashed in the background after a metadata change.
Identical contents (including touch) add no row. Missing files record once and are
reconciled on return. Changes with identical size and modified time are not detected.

## Window and View Controls

Window controls:

- Minimize: minimize Scratchpad.
- Maximize/Restore: toggle maximized state.
- Close: persist settings and session, then close.
- Drag empty title/tab-strip space to move the window.
- Double-click empty title/tab-strip space to maximize or restore.
- Drag window edges or corners to resize when not maximized.

When tabs are left or right, hover near the top edge to reveal the top drag
button. Drag it to move the window or double-click it to maximize or restore.

View controls:

- `Ctrl + +` / `Ctrl + =`: zoom in on the active pane.
- `Ctrl + -`: zoom out on the active pane.
- `Ctrl + 0`: reset that pane to 100% of the configured editor font size.
- `Ctrl + Mouse Wheel` / `Shift + Mouse Wheel`: zoom the pane under the pointer.
- `Ctrl + 9`: toggle line numbers for the active workspace tab.
- `Ctrl + Alt + W`: show the active workspace tab at reading width, or as wide
  as its panes again.

Reading width makes the text a column of about 65 characters in the middle of
its pane, however wide the window is. It is also in the editor context menu
(Reading width, Full width), is remembered for each tab with the session, and
follows the zoom, so that a line holds the same text at any size. It needs word
wrap (Settings), and a Markdown table shown at its full width may still be wider.
A click beside the column puts the caret in the line next to it.

Zoom is independent per pane, including views of the same file. The status bar
shows the active pane's percentage without controls or a popup. The editor's
right-click menu provides one zoom row with minus, plus and reset buttons; it stays
open for repeated adjustments. New splits inherit their source pane's zoom; new
tabs start at 100%. Sessions and closed-tab recovery preserve each pane's zoom.
The range is 25–400%, with keyboard/button steps of 10 percentage points.

## Shortcut Reference

The bindings below are defaults for the generic desktop profile used on
Windows and non-Hyprland Linux. The Hyprland tile bindings are listed separately
below. Every app-action tooltip is
built from the currently resolved OS profile and the user's `[shortcuts]`
overrides, so the tooltip is authoritative when a binding has been changed.
Editor and search-field bindings are fixed.

App shortcuts:

- `F1`: open this manual.
- `F2`: rename the active workspace tab.
- `F6`: move to the next tile.
- `Shift + F6`: move to the previous tile.
- `Esc`: close Settings or search when focused/open.
- `Ctrl + N`: new tab.
- `Ctrl + O`: open file.
- `Ctrl + Shift + O`: open file here.
- `Ctrl + S`: save.
- `Ctrl + Shift + S`: save as.
- `Ctrl + W`: close active tab or Settings.
- `Ctrl + ,`: open Settings.

Search, history, and diagnostics:

- `Ctrl + F`: find.
- `Ctrl + Shift + F`: replace.
- `Ctrl + H`: text history.
- `Ctrl + Shift + M`: status-message history.

Tabs, files, and paths:

- `Ctrl + T`: promote active tile.
- `Ctrl + Shift + T`: promote all files in the workspace.
- `Ctrl + Shift + W`: close active tile.
- `Ctrl + Shift + E`: encoding dialog.
- `Ctrl + Shift + C`: copy active file path.
- `Ctrl + Shift + R`: reveal active file in Explorer on Windows or open its containing folder on Linux.
- `Ctrl + Alt + B`: show or hide the tab list.
- `Ctrl + Shift + B`: toggle tab-list auto-hide.

Display and layout (generic desktop profile):

- `Ctrl + Alt + Enter`: split on the current default axis.
- `Ctrl + Shift + Arrow`: split the active tile in that direction.
- `Ctrl + Alt + Arrow`: resize the active tile in that direction.
- `Ctrl + Alt + Shift + Arrow`: move the active tile in that direction.
- `Ctrl + Alt + C`: toggle control-character display.
- `Ctrl + Alt + R`: toggle reading order.
- `Ctrl + +` / `Ctrl + =`: zoom in on the active pane.
- `Ctrl + -`: zoom out on the active pane.
- `Ctrl + 0`: reset active-pane zoom.
- `Ctrl + 9`: toggle line numbers.
- `Ctrl + Alt + W`: toggle reading width.
- `Ctrl + B` / `Ctrl + I`: bold / italic, with Markdown on.
- `Ctrl + K`: make a link, with Markdown on.

Hyprland tile bindings:

- `Alt + Enter`: split on the current default axis.
- `Ctrl + Alt + Arrow`: split in that direction.
- `Alt + Shift + Arrow`: resize in that direction.
- `Alt + Arrow`: move the active tile in that direction.

Editor shortcuts:

- `Ctrl + X` / `Ctrl + C` / `Ctrl + V`: cut / copy / paste.
- `Ctrl + A`: select all.
- `Ctrl + Z`: undo.
- `Ctrl + Y`: redo.
- `Alt + Backspace`: undo.
- `Ctrl + Backspace`: delete previous word.
- `Ctrl + Delete` / `Alt + Delete`: delete next word.
- `Ctrl + Insert`: copy.
- `Shift + Insert`: paste.
- `Shift + Tab`: outdent.

Search field shortcuts:

- `Enter`: next match or replace current, depending on focused field.
- `Shift + Enter`: previous match from the find field.
- `F3` / `Shift + F3`: next / previous match.
- `Ctrl + Enter`: replace current.
- `Alt + Enter`: replace all.
- `Alt + 1` / `2` / `3` / `4` / `5`: select search scope.
- `Alt + R` / `C` / `W` / `A`: toggle regex / match case / whole word / ignore
  accents.
- `Ctrl + Z` / `Ctrl + Y`: undo / redo in the active document when a search
  text field does not own focus.

Text-history dialog shortcuts:

- `Up` / `Down`, `Home` / `End`, `Enter`: select edits in the current History view.
- `Escape`: dismiss History while retaining the selected state.
- Typing: return focus to the editor, preserving the first character.

### Customizing app shortcuts

Add overrides to the `[shortcuts]` table in `settings.toml`. Names match the app
actions listed below; omitted names keep their OS-profile default:

```toml
[shortcuts]
open_user_manual = "f1"
open_search = "ctrl+f"
open_replace = "ctrl+shift+f"
open_settings = "ctrl+comma"
close_settings = "escape"
close_search = "escape"
rename_tab = "f2"
open_text_history = "ctrl+h"
open_encoding_dialog = "ctrl+shift+e"
open_status_history = "ctrl+shift+m"
copy_active_path = "ctrl+shift+c"
reveal_active_path = "ctrl+shift+r"
toggle_tab_list = "ctrl+alt+b"
toggle_tab_list_auto_hide = "ctrl+shift+b"
toggle_reading_order = "ctrl+alt+r"
toggle_control_chars = "ctrl+alt+c"
traverse_region_forward = "f6"
traverse_region_backward = "shift+f6"
open_file_here = "ctrl+shift+o"
new_tab = "ctrl+n"
open_file = "ctrl+o"
save_file_as = "ctrl+shift+s"
save_file = "ctrl+s"
increase_font_size = "ctrl+equals, ctrl+plus"
decrease_font_size = "ctrl+minus"
reset_zoom = "ctrl+0"
toggle_line_numbers = "ctrl+9"
toggle_reading_width = "ctrl+alt+w"
format_bold = "ctrl+b"
format_italic = "ctrl+i"
insert_link = "ctrl+k"
close_tab = "ctrl+w"
promote_tile_to_tab = "ctrl+t"
promote_tab_files_to_tabs = "ctrl+shift+t"
close_tile = "ctrl+shift+w"
split_tile = "ctrl+alt+enter"
split_left = "ctrl+shift+left"
split_right = "ctrl+shift+right"
split_up = "ctrl+shift+up"
split_down = "ctrl+shift+down"
resize_tile_left = "ctrl+alt+left"
resize_tile_right = "ctrl+alt+right"
resize_tile_up = "ctrl+alt+up"
resize_tile_down = "ctrl+alt+down"
move_tile_left = "ctrl+alt+shift+left"
move_tile_right = "ctrl+alt+shift+right"
move_tile_up = "ctrl+alt+shift+up"
move_tile_down = "ctrl+alt+shift+down"
```

The example values above are generic desktop defaults. On Hyprland, use the
profile defaults listed earlier or provide explicit overrides. Shortcut
strings are case-insensitive. Supported modifiers are `ctrl`, `shift`, `alt`,
and `command`/`super`/`win`; multiple bindings are comma-separated. Invalid
overrides are reported and fall back to the profile default.

## Current Limits

- Search covers open files and closed documents, not unopened folders.
- Scratchpad supports Windows and Linux; other desktop targets are not packaged
  or tested.
- Shortcut overrides apply to app actions, not every editor or dialog-local
  binding.
- Scratchpad intentionally stays focused on plain text rather than
  language-aware coding workflows.

## Related Documentation

- [Configuration guide](configuration.md)
- [Example settings file](settings.toml)

## About This Manual

This manual is a normal Markdown file named `user-manual.md`. Press `F1` to open
it in Scratchpad. It is not protected or read-only, so you can edit it, save it,
move it into a tiled workspace, or copy it elsewhere like any other text file.
