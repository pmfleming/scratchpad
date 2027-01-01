# Changelog

All notable user-visible changes to Scratchpad will be documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## 0.5.0 - 2027-01-01

### Added

- Search can ignore accents: with the é button in the find field, or `Alt + A`, `cafe` also finds "café" and `lodz` finds "Łódź". The vowel points of Hebrew and Arabic are left out in the same way. An accent that you type must still be there. Off by default, and it does not apply to a regex.
- Word count in the status bar, for the document and the selection. It is off by default: Settings > Editors > Show word count, or `show_word_count` under `[editor]`. Chinese and Japanese characters count one by one, and of a document larger than 16 MB only the selection is counted.
- Reading width: Ctrl+Alt+W, or Reading width in the editor context menu, shows a tab's text as a column of about 65 characters in the middle of its pane. It is off by default, needs word wrap, and is remembered for each tab.
- Links in a Markdown tab are coloured and underlined, and their addresses are dimmed: `[text](address)`, `<address>` and plain `https://` addresses. Rest the pointer on one to see where it leads; Ctrl+click opens web and mail addresses. Ctrl+K in a link selects its address.
- Pasting a web or mail address over selected text in a Markdown tab makes a link of the text. The address is pasted as it is over text in code, over another address, and over several lines.
- Formatting keys for Markdown tabs: Ctrl+B makes the selection or the word at the caret bold and Ctrl+I italic, and the same key takes the markers away again. At the end of bold text the key puts the caret past the closing marker. Ctrl+K makes a link of the selection or word, with the caret where the address goes. They work in table cells, do nothing in fenced code, and can be changed under `[shortcuts]` as `format_bold`, `format_italic` and `insert_link`.
- Tab in a Markdown list item, wherever the caret is in it, puts the item under the one above it, and Shift+Tab takes it back out. A selection of items moves as a whole and keeps its nesting. The step is the indentation set in Settings, made wider or narrower where Markdown would not take the item for a nested one. An item with none above it to go under stays where it is.
- Enter starts the next line with the indentation of the current one, in every document; Shift+Enter makes a plain line break. In a Markdown tab Enter also goes on with a list or quote: it repeats the bullet or quote mark, counts a numbered item up and starts a task with an empty box. Enter in an empty item moves it one level out, and ends the list at the left edge. Fenced code only keeps its indentation.
- The caret, Backspace and Delete treat an emoji, a flag, or a letter with separate accents as one character, however many parts it is stored as, in table cells too. In scripts whose letters are typed in parts, such as Hebrew, Arabic, Hindi and Thai, Backspace takes back one part at a time. A click never puts the caret inside one. A Windows line ending is also stepped over and deleted whole.
- A file named on the command line that does not exist yet opens as an empty document of that name, and the first save creates it. Until then nothing is written; the status bar says that the file is new. The folder has to exist. The document keeps its path when Scratchpad is closed and started again before the first save.
- `--help`, `-h`, `--version` and `-V` work on the command line beside `/help` and `/version`; they were taken for file names. An unknown argument that starts with a dash is now reported, unless a file has that name, and `--` makes files of all arguments after it.
- Search has a fifth scope, **Closed** (Alt+5): it searches the last text of the documents that are no longer open, notes that were never saved included, the latest closed first. A row shows the line, the document and when it was closed; Enter or a click opens the document with the match selected. Matches appear while the search goes on. At most 50 are listed for a document and 2,000 in all, and Replace is not offered. A file that changed on disk since is opened at the match it has now.
- An untitled document takes its first line with words as its name, in the tab list, the overflow list, search, History and as the file name Save As suggests. Markdown markers at the start of the line are left out, and long lines are cut at 60 characters. The name follows the text when typing pauses, and stops following once the tab is renamed or the document is saved. Untitled documents of earlier sessions get their names too.
- Settings > Editors > Show unsaved changes (`[editor] show_unsaved_changes`, on by default): a strip 3 points wide at the left edge of the editor marks the lines that differ from the file on disk, green for unsaved changes, orange for the lines an automatic reload changed (until the next edit, save or tab switch) and red for unsaved changes when the file also changed on disk; a small wedge marks where lines were deleted. The colours are the tab marks' colours, kept at 3:1 on the editor background. The strip takes no width, stays put when the text scrolls sideways and shows with line numbers off. Marks follow each edit and are made exact by a comparison with the file on disk in the background after undo, redo, bulk replaces, saves that raced an edit and changes on disk (files up to 32 MiB). Never-saved files show none; nothing is added to the session.
- A tab whose active file has Markdown view on shows its name in the Headings colour (stepped toward the text colour where needed to keep 4.5:1 contrast on the tab's backgrounds), in the tab list and the overflow list; its tooltip and accessible description say "Markdown view on". The marks for unsaved, auto-edited and problem tabs are unchanged.
- Settings > Search > Search file names (`[search] include_file_names`, off by default; always on, and locked in Settings, while the default scope is Tab or All tabs): searches in the Tab and All tabs scopes also match each open file's name with the query's options. Matching files are listed first by name, highlighted, even without a text match, and the status line counts them apart. Name matches are not counted or stepped to as matches and are never replaced.
- Settings > Workspace > New tab button shows the tab list's New Tab button before the tabs, after them (default) or not at all (`new_tab_button = "start" | "end" | "hidden"`). The choices are drawn like the tab position choices and named for the list's side: Left, Right and Hidden for a top or bottom list, Top, Bottom and Hidden for a left or right one. A hidden button gives its space to the tabs; New Tab stays on Ctrl+N and in the tab context menu.
- Settings > Workspace > Saving files chooses where Save As opens for new documents: **Last used folder** (default) or a fixed **Save folder**, which starts as the OS Documents folder and can be chosen or reset (`save_folder_mode`, `save_folder`). Documents that already have a file open Save As in their own folder.
- A Markdown switch in the tab's right-click menu, next to Encoding, turns Markdown display on or off for the tab's active file. It is off for every file, `.md` files included, and is remembered per tab with the session, through Save a copy, reopening a closed tab and reloading from disk. Switching it changes the session, not the file. With Markdown on, ATX headings (`#` to `######`) are drawn in a new fourth colour, **Headings**, in Settings > Editor Appearance > Colors (`editor_heading_color`; Light preset `#4376cd`, Dark preset `#689ae8`). Headings inside fenced code blocks are not coloured; fenced blocks are found by one background pass over the file in small steps, and lines it has not reached yet stay plain, as do lines in HTML blocks, and the rest of the file after a fence that cannot be placed or after a lone carriage return. Colour changes no wrapping or caret position, and selection and search highlights draw over it. With Markdown off the editor does exactly the work it did before.
- With Markdown on, a pipe table is drawn as a grid: its columns line up, the pipes and the delimiter row give way to grid lines, and the header row takes the Headings colour. The text in the file is unchanged and shown as written. What a table is follows GitHub: a header row and a delimiter row, with or without text right above, down to a blank line or the next heading, list, quote or other block. Only a strict one becomes a grid: every row starting and ending with a pipe and having the same number of cells, outside fenced code, HTML, lists and quotes, and at most 50,000 rows, 100 columns, 200,000 cells, 8 MiB in all and 8 KiB in a row. While a table of more than 5,000 rows, 32 columns, 20,000 cells or 1 MiB is on screen, the status bar says **Large table**: working in it may be slow. Anything else stays plain text. A grid that is not wrapped (wrapping is described below) keeps its natural width: with word wrap on, one wider than the pane widens the editor while it is in view, the horizontal scroll bar appears and the editor scrolls sideways, while ordinary text keeps wrapping at the pane's width; the caret is scrolled into view in cells off screen, and while scrolled sideways the editor keeps its width (no jump) until the view is back at the left edge. Clicking anywhere in a cell, including the empty space after its text, puts the caret in that cell (right-click and middle-click too, before the menu or paste acts; the hidden delimiter row cannot be clicked: just above the rule under the header is the header row, below it the first body row), a double click selects a word without crossing a pipe, and the caret at the end of a cell sits against its text. Inside a grid the keyboard works cell by cell: typing, IME and paste edit the cell (a typed pipe is written `\|`, pasted line breaks become spaces); Left and Right step into the neighbouring cell at a cell's edge; Home and End go to the start and end of the cell's text; Up and Down keep the column; Tab and Shift+Tab select the next or previous cell; Enter goes to the cell below; Backspace and Delete never cross a cell's edge and delete an escaped pipe whole. Tab in the last cell and Enter on the last row add an empty row (one undo step; at a table limit the caret moves below the table instead). An edit that would change a row's cells, such as a backslash typed before a pipe, is not made. Shift with the arrow keys and dragging still select as plain text, which is another way to delete rows or the whole table. When several tables come into view at once, each frame draws only as many new grids as fit in it, nearest the caret first; the others show as their text for a frame or two, one line per row and the delimiter row hidden so no line moves, and then become grids on their own.
- Right-clicking a cell of a Markdown grid adds **Table** to the editor's context menu: Insert row above, Insert row below, Insert column left, Insert column right, Delete row and Delete column. Each is one undo step and keeps the table a grid: a new row has the table's cells and the line ending of the rows around it, a new column adds a cell to every row (`---` in the delimiter row), and the caret goes into the new or neighbouring cell. Deleting the header row, the delimiter row or the only column, inserting above the header row, and anything that would take the table over a limit are shown disabled. On lines with pipes that are not a grid, **Table** holds **Make this a table** instead: it takes the selected lines, or the lines with pipes around the caret, and adds what a grid needs (a blank line above and below, outer pipes, missing cells, the delimiter row) in one undo step. It never removes text, and is shown disabled where the lines cannot become a grid. In a grid, **Make this plain text** does the opposite: a backslash before the first pipe of the delimiter row makes it text here and in other Markdown programs. On other lines, and with Markdown off, the menu is unchanged.
- Markdown grids can be wrapped, and their columns resized. With Settings > Editors > **Word wrap** on, a table wider than the pane wraps by itself: the columns share the pane's width, long cells take several rows, and the table needs no sideways scrolling. Only a table with too many columns to stay readable that way (less than about four letters' width for a column) keeps its natural width. **Wrap table to view** and **Stop wrapping table**, under **Table** in the editor's context menu, choose for one table whatever Word wrap says. Dragging the line at a column's edge sets its width, down to one character, wrapped or not: text that no longer fits goes on in more rows and is never cut off. A double click on the line, or **Reset column width** and **Reset all column widths** in the menu, make the width automatic again, and Escape while dragging puts it back. None of this changes the file, its unsaved mark or the undo history. The choice belongs to the table, is the same in every pane of the file, follows the table when lines are added or removed above it, and holds at every size of the window: widths set by hand are shares of the pane's width. Zooming leaves a wrapped table as wide in the window as it was, with every column's share of it; its text takes more or fewer rows. The text at the top of the view stays there while zooming, with or without tables. A table that is not wrapped grows and shrinks with its text. It is saved with the session, not in the file, and is used again when the file is reopened, after a restart too. When the file was changed in the meantime, each table is looked for again by its column names and the lines around it, and widths go with their columns; a table that changed too much to be recognised is shown as a new one. A wrapped row is still one line of the file, with one line number beside its first row on screen. In a wrapped cell Up and Down move by the rows on screen. A wrapped line taller than the pane scrolls smoothly. Under right-to-left reading order, a table too wide to be a grid becomes one when it is wrapped.
- With Markdown on, emphasis and code are styled too. `*italic*` and `_italic_` are drawn slanted, `**strong**` and `__strong__` in a strong colour (the Headings colour's opposite hue, kept at 4.5:1; there is no bold face), and both together are both. A code span keeps the editor font in a code colour on a faint rounded chip. Their `*`, `_` and backtick characters stay visible and editable, dimmed (3:1). None of these moves a character, so wrapping and caret positions are as with Markdown off; selection and search highlights draw over them, and the slant stays. The rules are CommonMark's, made stricter: each span opens and closes on one line (in a table, in one cell), `snake_case` and `2 * 3 * 4` stay plain, a backslash makes a marker plain, nothing inside a code span or a fenced block is emphasis, and links and HTML are not recognised. Fenced code blocks (`` ``` `` or `~~~`, fence lines included) are drawn in the bundled monospace font at the editor's size, whatever the editor font, on a faint band across the editor's width, the fence lines dimmed; rows keep the editor's line height, and inside a block text wraps and the caret moves by the monospace widths.
- Search settings includes default scope, preserve case, recent searches, result limits, and file/match review thresholds with Unlimited options.
- The encoding panel opens top-right in History's style: a Reopen │ Save switch, the file's current encoding and how it was chosen, a flat list of encodings with a CURRENT tag, and one action button. It explains why Reopen is unavailable for unsaved or modified files, warns only when a non-Unicode save could stop, works from the keyboard (↑ ↓, Home/End, Enter, Esc), and adds a "with BOM" option for UTF-8 and UTF-16 saves.
- File prompts use the panel style with no explanatory text: Unsaved changes offers Cancel, Don't save, and Save (Save… for untitled files); Changed on disk shows the first changed lines, with a Compare switch for both versions side by side; Missing on disk adds Save as… and Cancel. Enter takes the highlighted action and Esc cancels.
- Tab and editor context menus are flat, show shortcuts inline, and show the tab's encoding. The tab list has a Pinned │ Auto-hide switch, and the editor menu splits a pane in one click. The tab overflow list filters as you type and works with ↑ ↓, Enter, and Esc. The zoom and undo/redo scrubbers show their keys, 0 resets zoom, and colour pickers accept hex values.
- Status opens top-right in History's style: All │ Errors │ Warnings │ Info filters with counts beside the title, flat rows on the rail showing each message's time, area, and severity, with repeated messages folded into one row, and the selected message in full (including its detail) in the footer, with Copy. Messages that arrived since Status was last opened are marked NEW, and the status bar icon turns red only for errors you have not seen. ↑ ↓, Home/End, Ctrl+C, and Esc work from the keyboard, and Clear empties the list. Session reset and document recovery stay above the list.
- Search/replace opens in a History-style window: scope choices beside the title, flat fields with in-field toggles, a one-line status, and matches as a single list on History's rail with the hit highlighted. Replace mode previews each change and the rail dot includes or excludes it (Shift+click for the whole file). ↓ in Find enters the results, where ↑ ↓, Home/End, Enter, and Space work like History; recent searches use Alt+↑ ↓. Replace-all review replaces the footer, and operations appear as grouped History timeline entries with Undo all.

- Document recovery in Status and History settings offers verified text or marked partial previews, separate editable copies, safe exports, and comparison with the disk file while preserving protected originals.
- Ctrl+/Ctrl− and the status bar zoom percentage open a live zoom scrubber for the active pane, with drag, step, reset, and keyboard controls matching the undo/redo scrubber.
- Timeline records explicit document creation, successful opens, and completed final-view closes as informational rows. Restoring a session adds no synthetic lifecycle events, and closing a never-edited blank untitled document removes its activity.
- File edit trees with an empty starting point, explicit Now, preserved branches, and recently edited file discovery, including closed files.

### Changed

- Save As over an existing file stops when a tab has a file of the same name open and Scratchpad cannot tell whether it is the same file, for example because its folder cannot be read. It says so and writes nothing; before, it saved without a word. Save copy does the same, and then opens no tab for the copy. Nor can two tabs be saved to the same new file while the first save is still running.
- Text that a slow disk has not delivered yet no longer stops the window. The editor stays empty, at its place, until the text is there; the rest of the window goes on, the status bar shows the wait, and what is typed meanwhile is applied in order afterwards. The names of untitled documents and the line numbers in the status bar wait in the same way. Undo, copying and the menu commands still wait for the text they need.
- A slow disk or network folder no longer stops the window when a tab is chosen, a file is saved with Ctrl+S or files change on disk. The check of the file goes on in the background, a save waits for it, and the status bar names the file when it takes longer than a quarter of a second.
- Closing the window waits for files that are still being saved, and the status bar says how many. Closing it again closes at once, as before: the text is kept in the session, and the file may stay as it was. When one of the saves fails or meets a file that changed on disk, the window stays open and says so.
- With two panes of one file, typing in one no longer moves the text in the other. A scrolled pane used to jump to the start of the file at every keystroke, for one frame or for good.
- Closing says what goes. With several panes, a pane's close button and the editor menu's Close show one of two panes struck through when the file stays open in another pane, and crossed out when the file closes with the pane; the plain X closes a file. The tooltip names the file. With one pane the menu's Close closes the file, where it was unavailable. A shortcut no longer cuts off the label of its menu row.
- The four split directions in the editor menu are buttons, like the zoom ones above them.
- Settings > Workspace > Place new tabs is called **Place new files**. Its pictures show an arrow at the new file's tab and a bar at the active one, and those of New tab button a large plus beside the tabs.
- Opening many files at once no longer freezes the window: 2,048 files open in 0.1 s instead of 39 s, and 10,000 in about 0.6 s, where they did not finish in five minutes.
- Starting with a large saved session no longer blocks the window: 200 open files took 47 s of it and 1,000 did not finish in two minutes; 1,000 now take 0.03 s and 10,000 take 0.7 s, with the tabs still loading their text in the background. Tabs come back in their saved order with the saved focus also when a file was opened by hand while the session was being restored.
- The first save of a session with many open files no longer compares each path with every other one: 1,000 files are saved in 0.1 s instead of 6.6, and 10,000 in one to two seconds instead of eleven minutes.
- Opening files is no longer slowed down by the closed documents the session keeps: with 10,000 of them, opening 200 new files took 21 s and takes 0.05 s. The tabs of a large restored session load their text about twice as fast.
- Jumping far in a document (Ctrl+Home, Ctrl+End, Page Down, a search result) shows the text it lands on at once, without an empty frame in between, and jumping up no longer lays out everything on the way: 0.4 ms instead of 79 in a 64 MiB file.
- The window no longer slows down while search results are listed for a heavily edited document: a frame took 9.5 ms and takes 0.3.
- With very many tabs open, every frame is about twice as fast: 0.2 ms instead of 0.4 to 0.5 at 10,000 tabs, because the names that several tabs share are worked out only when a tab or a name changes.
- Closing many tabs at once (Close others, right, saved or all) is one step instead of one per tab: 1,000 tabs took 25 s and take less than 0.1, and 10,000 take about 0.4 s, where 1,500 were closed after 15 minutes. The tabs leave together once they are stored. If they cannot be stored they all stay open, and that is said once. A session that is still loading its tabs finishes that afterwards.
- Pasting a very large text is faster, most of all into a document with Windows line endings: 128 MiB take 0.2 s instead of 0.29 there and need 130 MiB less memory, and about 0.1 s elsewhere.
- Undo and redo no longer read a whole large file each time: at 64 MiB a frame took 13 ms and takes 0.5. In a file of 256 KiB or more that is undone to its saved text, the mark for unsaved changes goes a moment later than before.
- The session is saved with less work in the window: in a heavily edited document each save took about 0.6 ms of a frame and the next keystroke 0.7; they take about 0.01 and 0.15.
- A file that is one very long line no longer slows every frame down: at 64 MiB a frame took 3.5 ms and takes 0.1. A line whose text cannot be read no longer ends the program from the status bar.
- Typing in a UTF-8 or UTF-16 document no longer reads all of it in the background to look for characters the encoding cannot hold: these encodings can hold every character. An unreadable document is no longer read again every frame for that.
- Searching a large file is about two to seven times faster when its text is not all ASCII: 1 GiB takes 0.11 s instead of 0.86 s the first time and 0.29 s after that.
- Searching all tabs shows its first matches about twice as fast when many files are open, because all threads start with the files that are listed first. One very large file among small ones is searched by several threads.
- Searching without match case, the default, no longer slows down when a text holds accented letters or another script: for 256 MiB it takes about 0.02 s instead of 5.5, and in 4,096 closed documents 0.7 s instead of 13. A search for a word that is not ASCII is 4 to 20 times faster.
- Settings > Workspace > Place new tabs now shows four previews labelled Start, End, Before and After. Each shows the new tab as a solid block and the active tab as an outline on the current side of the window.
- **Sessions do not carry over from 0.4.2.** 0.5 keeps its session in a new format and starts with an empty one, without a warning: open tabs, layouts and text that was never saved to a file do not come back. No file is deleted. Your saved files and settings are untouched, and the old session's files stay in the session folder, unread. Save unsaved tabs to files before upgrading. Later versions do not convert the sessions of earlier ones either.
- The fields whose text is something to look for show a magnifying glass at their start, before the hint and the typed text: the Settings search, the search window's Find field, the tab overflow list's Filter, and History's "Find files by name or path" field.
- Buttons use flat, square styling across toolbars, window and tile controls, settings, and dialogs, with hover and keyboard-focus feedback.
- Opening Settings (Ctrl+,) places its tab according to Place new tabs; an already open Settings tab stays where it is.

- Window, tab, tile and floating-panel close controls share one flat button, with a red background and white X on hover, sized for each location.

- The tab overflow panel and its rows expand to the window's right edge, giving tab names more space.

- Internal quality refactor with no intended change to behaviour, appearance, settings or file formats. Complex storage, recovery, buffer and panel code is split into smaller steps, duplicated panel chrome is shared, unused code is removed, and tests are consolidated while covering more of the editor. Restoring stored text reads each chunk once, piece-table navigation no longer panics on an out-of-range position, and resource probe reports drop counters that were always zero.

- Replacement prepares every target before committing any file, and reports success only after completion. Regex captures keep their surrounding context, selection scope stays locked through navigation and edits, and replacements verify document identity as well as revision. Searches beyond the result limit keep a bounded preview list and offer a complete replacement review.

- File matching preserves native filenames and Windows case, verifies hard-link aliases, and rechecks changed symlinks before redirecting opens, Save As, or renames. Existing session aliases retain independent edits as recovered copies. Sessions and recent-file settings round-trip non-UTF-8 filenames; missing paths retain explicit resolution failures and use conservative exact-path matching.
- Recovery automatically repairs stale byte counts only after verifying stored text and replaying its history. Repairs retain an audit of the original metadata, including existing quarantine records, and identify the repaired file.
- Session saves update total text length independently of unchanged piece blocks, preventing false recovery quarantines after edits in later blocks.
- Tab labels use the configured font size without a separate cap and match the editor at 100% zoom and Settings labels. Tab rows grow to fit, and tab text follows the configured text colour.

- Settings follows the selected System or Scratchpad font, size, text and background palette, including menus and color pickers. Headings scale with the base size and controls wrap or stack in narrow layouts.
- Appearance rows always show the value in use. Changing one while using the System appearance keeps the desktop's other values instead of jumping to older Scratchpad ones, and the Font menu offers "System font". Colors offers Auto, Light, Dark and Custom: Auto follows the desktop's light/dark scheme as it changes, presets reset all three swatches, and Custom is saved, including a highlight-only change. Custom colors also set the window's light or dark theme. `theme_mode = "system"` reads as `"auto"`.

- Timeline uses the same blue rail as This file, without date headings. Connected up/down controls jump to the newest and oldest events without changing the document.

- Timeline now shows an event rail and the active file’s Now position, with scroll-only controls for Now and the latest event. Rows show filenames, with full paths on hover, and share This file’s time-label rules.

- Timeline edit actions now share the scrubber and This file icons, colors, compact text previews and whitespace badges, including retained closed-file edits.

- Large undo, redo, indentation and clipboard operations prepare in the background. Tab and final-view closes wait for an acknowledged session commit without blocking input; a newer edit keeps the work open. Live text no longer uses temporary spill files.

- Session storage failures show a persistent warning and affected-file dots. Small edits keep working; a configurable RAM limit controls large operations while saving is unavailable. Reset preserves live text and undo through a private backup, and recovery export includes retained and closed documents.

- Large UTF-8 files stream into session chunks with bounded pending memory. Their text stays stable if the source changes, and unchanged disk observations write no text.

- Session recovery stores text and undo as shared chunk references. Restoring a document loads its text on demand, and disk changes are checked in the background after restore.
- Large pastes and replacements prepare in the background while the editor stays responsive. Sealed inserted text uses the session chunk store with bounded caching and background reads.
- Session saves keep unaffected layouts untouched when closing or moving tabs. Cursor changes update only the affected view.
- Text backing read failures now stop edits and show a read-only error in the editor. Storage-health checks no longer wait behind a session save. Startup appearance comes only from settings; deleting the settings file restores its defaults.
- Closing dirty work now offers **Close without saving** and retains its text in history. Save As Copy creates a separate document; ordinary Save As preserves identity. Timeline preserves older pages during saves and close/reopen handover, searches Unicode names consistently, and exposes static activity dates, paths and times to assistive technology.

- Read and hash external file changes in the background. Dirty files keep their text and record one conflict observation per disk version; metadata-only touches produce no activity. Missing files record once and returning files are reconciled. Save waits for pending disk checks before offering conflict choices.
- Replaced History's All files view with a paged, newest-first Timeline of retained edits. Selecting a closed file's edit opens that document and navigates its retained tree without saving historical text to disk. This file and the scrubber keep their per-document branch navigation.
- Reopening a changed file now loads disk text into its retained edit tree, keeping earlier unsaved work reachable. Startup keeps dirty files at their paths with a disk-conflict flag and preserves clean files' history when loading external changes. Removed the two recovery-policy toggles; retained history is always used when reopening a path.
- Session documents now retain their text and edit trees independently of open tabs and closed split layouts. Closing a file's final split view commits its retained state before removing the view. The new storage format requires the existing explicit fresh-session reset for older sessions.
- Made History's Forget actions file-specific with a named confirmation, and fixed picker dismissal, caret preservation when selecting files, and selection of files reopened from split tabs.
- Refined History labels, dates, operation icons, folder paths, selection indicators and contrast; kept visible rows stationary during navigation and sized confirmations without resizing the window.
- Redesigned History with newest-first branch lanes, a searchable file picker, local edit times, readable whitespace labels, and a scroll-to-Now control. The branch tree remains available in This file; Timeline provides the cross-document activity view.
- Redesigned the scrubber as a square, stable-width card with a wider live track, branch markers, step/start/end controls, and Open in History. Escape and resumed editing still dismiss it; history navigation and undo/redo behaviour are unchanged.
- Undo, redo, History clicks, and the selected-branch scrubber share the same persisted position. Hover leaves text unchanged.
- Removed saved-version snapshots and automatic history expiry. Forget history is explicit and per file.
- Incompatible session versions now show a warning with a **Start new session** action. The old database moves to temporary backup storage before a fresh session is created and saving resumes; files and settings are preserved.
- Status messages and error details wrap and remain visible without a Detail dropdown.

- Removed the History list's inner focus border so the list stays visually integrated with the main panel.

- Shade every History row between the starting document state and the current live position, with distinct endpoint markers.

- Highlight specific matching settings once a search has at least two meaningful characters and matches fewer than half the settings; support setting labels and aliases, including hidden tab-delay controls.

- Aligned Settings with the shared UI font, background, text, border, and accent colours in both themes.

- Added a font-size slider beside the preset dropdown, adjustable from 8 to 72 pt.

- Replaced settings' Expand all and Collapse all text buttons with right-aligned icons and tooltips.

- Kept `Ctrl+F` for Find, moved Replace to `Ctrl+Shift+F`, and assigned `Ctrl+H` to History.

- Removed the scrubber's close button; Escape and resumed editing dismiss it.

- Made the scrubber appear on undo/redo and remain available for keyboard or pointer navigation until editing resumes or Escape dismisses it; removed its status-bar button and dedicated shortcut.

- Deferred search refresh until a scrubber drag ends or is cancelled, and avoided reactivating the same editor on every step while keeping session dirtiness current.
- Replayed history entries directly in their owning file instead of rebuilding the workspace history twice per scrubber step.

- Bounded history previews and shared cached entries across panel, scrubber, and keyboard rendering instead of cloning full edit text.

- Made History resizable with square corners and the workspace background; Linux and Hyprland dismiss it with Escape or an outside click instead of a close button.
- Kept the History panel width stable with large change counts and switched the editor immediately when choosing a file in History.
- Made the history scrubber update the file and highlight the current change while dragging, retaining guards against edits or file switches during a drag.
- Reduced session-worker history caches to per-row fingerprints and reused unchanged chunk hashes through bounded byte-range edit tracking.
- Made warm session saves insert only new buffer IDs and collect only affected recovery blobs, with conservative rescans after restart, rollback, or detected damage. Positional tab-row rewrites and full capture/preparation costs remain.
- Added Linux lint and runtime-test coverage, including the native file watcher.
- Updated to upstream `eframe`/`egui` 0.37.0 and removed the local Wayland presentation fork, retaining WGPU by default and the Linux Glow fallback.
- Updated to upstream `eframe`/`egui` 0.38.1 (from 0.37.0), with no change to settings, sessions or file formats. Single-line text fields centre their text vertically, scroll bars fade in their hover highlight, and text rendering takes egui's shaping and rasteriser fixes (CJK baseline, no line break at narrow and figure spaces).
- Enabled native system-font fallback for missing scripts and color emoji while preserving bundled editor and icon fonts.
- Added accessible names and roles for custom controls, settings, search fields and dialogs.
- Added settled PRIMARY-selection publishing and middle-click paste targeting in the custom editor on X11/Wayland; known trackpad/momentum input no longer receives extra wheel acceleration.

### Fixed

- A file changed by another program is noticed within about a second while nothing else happens in the window; it could take up to a minute. On Linux, a folder that was deleted and made again has its files checked at once.
- A network folder that does not answer no longer stops the window every few seconds while one of its files is open, and does not hold up the news of other folders.
- On Windows, a file changed by another program is noticed again when its folder was missing for a while or was deleted, moved or replaced. Such a folder is now watched as soon as it is there, and a folder that cannot be watched is recorded in the diagnostics.
- A file changed by another program is noticed within about a second even while something else in its folder is written all the time, such as a log. Before, the check was put off for as long as that went on.
- Selecting a restored tab whose text is not loaded yet no longer holds up the window while a save is running or the disk is slow. The tab is shown at once with "Loading text…", and what is typed meanwhile goes into the text when it is there.
- Opening a file that is already open in another pane of the tab moves to that pane. When it was to the right of or below the pane in use, the caret went back at once.
- When the previous session cannot be restored, the status bar keeps saying that the session is not being saved, with **Start new session** beside it. After a cause that passed, such as a full disk, only a message appeared, and the new session it asked for could not be started.
- On Windows, a program that connects to the running window and sends nothing no longer keeps files from opening in it: like on Linux, it has half a second.
- Another user of the same Linux computer can no longer keep Scratchpad from starting, or from opening files in the running window, by taking the name of its launch connection first. Each window now listens under a new random name, kept in `instance.endpoint` in the state directory. Close a window of an earlier version before you start this one.
- Ctrl+I over a selection that starts or ends inside bold text, and Ctrl+B in italic text, take that text in whole. Their markers crossed before, so neither showed as it should.
- With accents ignored, a search for `=`, `<` or another symbol no longer finds the ones with a stroke through them, such as `≠` and `≮`.
- The window can be closed when `settings.toml` cannot be written: the first try says so, and closing again closes without saving the settings. It could not be closed at all before.
- A file named on the command line that is not on disk yet can be renamed before its first save; it reported an error.
- F1 opens the user manual in the Linux archive and the Nix package, which did not contain it.
- On Linux, a running Scratchpad takes files to open only from programs of the same user, and hands its own only to such a window. Every other user of the machine could send it some before.
- Search and Replace All in all tabs include tabs that had not been loaded yet; Replace All waits until they are
- Text typed right after closing a tab is no longer lost when the next tab had not been loaded yet; that tab is loaded first
- Text typed while the last session is still being restored stays in a tab of its own
- Close tab in the prompt about a missing file closes the tab when the file is alone in it
- Save in the prompt of a closing tab closes it only once the file is written; if that fails, the tab stays open with its text
- Closing a tab with several documents asks about each one with unsaved changes, not only the active one
- Shift+Tab marks the file as changed, so that its edit is saved and is not lost to a reload or by closing the tab
- Tab on a list item that has nothing to go under no longer marks the file as changed
- Replace All works on repeated text such as rows of dashes or spaces without match case, and the matches it counts no longer overlap
- A large file that fails to load no longer closes the documents that were put beside it in its tab
- Save copy of a document whose stored text is damaged reports it instead of closing Scratchpad
- A file with bytes that its encoding could not read is no longer saved over itself without those bytes; Scratchpad says so, and saves only with an encoding chosen for it
- A file that another program changes while its save is waiting, or before its tab is renamed, is no longer overwritten without asking
- Save As and Save copy no longer write only the first part of a large file that is still loading
- While a private file is saved on Linux, other users of the computer can no longer read the temporary copy of it in the same folder.
- Tab and Shift+Tab on a list item leave the tabs in its code blocks alone. They became spaces, which breaks a Makefile, for one.
- Undoing a formatting key (Ctrl+B, Ctrl+I, Ctrl+K) takes back only the formatting, not the words typed just before it.
- The first save of a document works on network and other drives that can neither rename without replacing nor give a file a second name.
- Renaming a tab never replaces another file. When a file in the folder has the new name already, nothing is renamed and the status bar says so. A file that is still being saved is renamed only after that; the save was lost.
- A document keeps the encoding chosen for it when its file is checked, reloaded or opened again. The encoding was guessed anew from the start of the file, so accented letters further down could turn into `�`, and be saved that way. A file that another program has since written with a byte order mark is read in that encoding.
- Save All, and any other save of a tab that had not been loaded since the start, writes the document's text. The file was emptied, and the text was left only in the session. When the text cannot be read, the file is left as it is and the status bar says so.
- A view scrolls to three blank rows below the last line and no farther; text that fits its pane does not scroll. In a file with long wrapped lines, or after much of its text was deleted, it could scroll on past the end until half of the pane or more was empty. Ctrl+End in such a file shows the last line, where it could stop well above it.
- With the scrollbar held still in a file with long wrapped lines, the text no longer flickers between two places a few rows apart.
- A slow disk no longer makes a document unavailable. Text that took longer than a quarter of a second to read (five seconds for a search) counted as unreadable until the document was opened again. Now it is waited for, and the status bar says "Waiting for the disk…" and afterwards how long that took. Only text that is really damaged makes a document read-only.
- Text that cannot be read no longer ends the program when search lists a match in it, when a match is replaced or when it is selected. The result row says "Text unavailable" and nothing is replaced.
- A document of an earlier session whose undo history cannot be read is marked as unreadable, as one of this session is, and its text and its new edits share one limit for the text kept in memory.
- A document is no longer made read-only because text near the visible part could not be read ahead. Only text that is needed and cannot be read does that now.
- Searching closed documents no longer fills memory. Each search kept the text of every document it read, up to an eighth of the free memory, and never used it again.
- Many files at once are all checked, read again and saved. When more than about nine open files changed on disk together, when many tabs of a restored session were combined into one, or when Save all had that many files to save, the rest failed with "Background file loader unavailable" or a like message, kept showing their old text or stayed unsaved.
- Undoing an edit while the file is being saved no longer marks the tab as saved when the file on disk has the edit and the tab has not.
- `error.log` no longer grows without limit. Past 4 MiB it is cut to its last 1 MiB, which also shrinks a log that is too long already, and a message that keeps coming back is written the first, 10th, 100th, 1,000th time and so on.
- A full disk no longer ends session saving until the next start. Saving needs no room in the system's temporary folder any more, and a disk that is full, over its quota or read-only is tried again every five seconds, so saving goes on by itself once there is room. Damaged session data still stops saving, to protect it, and then Scratchpad no longer tries again.
- In the search window, the Alt shortcuts (Alt+1 to 5, Alt+R, C, W and P) no longer also type their letter or digit into the field.
- The tab order by last edit is spelled "Edited" in the tab menu, not "Editted".
- A search that meets a file it cannot read ends with an error that names the file and the reason, shows no results and does not offer Replace All. Before, it could go on searching for ever, stop search from working until a restart, or finish with only some of the matches.
- Combining tabs, or splitting a tab into its files, while a restored session was still loading its other tabs could mix up the tabs that were not loaded yet: the session could no longer be saved, or a saved one came back without a document. A tab that takes part is now loaded first; if it cannot be, the tabs stay as they are and the reason is reported.
- With Markdown on, lists, block quotes and HTML blocks are followed as CommonMark reads them. Lines in list items and block quotes are styled like other text (emphasis, code spans, headings from their `#`), and fenced code in a list item or quote is drawn as code. The rest of a file no longer turns plain after a list item whose text starts with `**`, `*`, a digit or `-` followed by indented code, a numbered item not numbered 1, a tab after a list marker, `* * *`, one-line HTML such as `<!DOCTYPE html>`, an HTML comment or `<pre>` block over several lines, or text starting with `<` that is no HTML; a heading right after a list item is a heading. An HTML block right after a list item is no longer styled as Markdown. Indented code is no longer styled. Where a line could be read two ways (a line of `=` that may underline the paragraph above), the lines after it stay plain until one ends every list and quote.
- With Markdown on, at most 128 emphasis and code spans are styled per line, so every line of dense text is styled whatever the scroll position; before, 512 were styled for all the lines shown at once.
- With Markdown on, whether a pipe table is drawn as a grid no longer depends on how much of the file was in view when it was first shown: the blank line around a grid may hold at most 62 spaces and tabs.
- With Markdown on, the background pass that finds fenced code no longer stops for good when the text it failed to read, or had no memory for, was edited before it reported; deleting fence lines from a file whose pass stopped on its memory budget tries the pass again.
- In Settings > Workspace, the selected choice of the Tabs and New tab button rows has its caption and drawing in the colour the other selected choices use on the accent fill (dark on the default yellow), instead of pale ones that could hardly be read.
- With Markdown on, switching a tab to right-to-left reading order no longer turns its grid tables back into plain text. A grid is right-aligned with the text around it, its columns in source order; with word wrap on, a table wider than the pane stays plain text in right-to-left order.
- A setting highlighted by the Settings search is now highlighted across the full width of the search field, instead of the narrower inside of its card. Nothing in the row moves.
- Every row of a Markdown grid is now one line of text high: the hidden delimiter row takes no room, instead of leaving the header and the first body row taller than the others, and its line number is not shown (the other lines keep their numbers). The text below a grid sits one line higher than in the source; the line scrolled to stays at the top of the view. The delimiter row stays hidden under a selection or search match (a match there is shown by the rule under the header, in the match's colour), and the caret passes over it. The grid's vertical lines now meet the top and bottom borders exactly at every display scale.
- The window no longer stops responding ("Application Not Responding") while the Save As dialog is open. The dialog now runs off the UI thread, as Open already did; Save, Save with encoding, Save a copy, the close prompts and Save All continue once a path is chosen, and a prompt dismissed meanwhile is left alone.
- After undo or redo, the editor's line count (line numbers, the scroll bar's extent, how far the view can scroll) no longer drifts. Undoing an edit that added lines counted them again instead of removing them, and Undo, Redo or Insert from the editor menu could count an edit twice, so a file could show more lines than it has; the same edits could also miscount the file's line endings. The count now always matches the text.

- An edit that replaces text (typing over a selection, paste, Cut, Backspace, Tab on several lines, Replace) is now made whole or not at all. If the file's stored text became unreadable at that moment, the old text could be deleted without the new text being inserted, with no undo step for it, while the edit was reported as made. With Markdown on, this could also happen when only text elsewhere in the file was unreadable.

- With word wrap off, moving the caret past the right edge of the pane (End, typing at the end of a long line, find next) now scrolls it into view. Before, it stopped about one line-number gutter's width past the edge with line numbers shown, and typing at the end of the longest line left the new text just out of view. With word wrap on and padding set, a sideways trackpad swipe no longer makes the text reflow for a frame.

- Typing in a very large file no longer queues a whole-file encoding check for every keystroke. Each file has at most one check running; a newer edit stops the older check early, and the status bar shows the result for the latest text once typing pauses. On a 1 GiB file, background work that used to take about 12 seconds to clear after typing now finishes with one check.

- Restore Windows builds by isolating native file-identity calls behind a safe helper crate while preserving the application's unsafe-code prohibition.

- Preserve the Windows application icon when the checkout path contains resource-script escape sequences. Windows profiling checks now recognize equivalent file paths and account for native line endings.

- Keep Settings dropdown menus sized to their controls instead of stretching across the window.

- Keep the editor visible when History or the scrubber navigates to an off-screen edit without returning keyboard focus to the editor.

- Preserve each view's caret and selection when reopening a closed file or restoring a session.

- Preserve replayability after recovery for replacements that delete multiple piece-tree spans. Their fingerprints now follow persisted payload boundaries.
- Reject stale history interactions after edits or document replacement, and prevent stationary hover from overriding later navigation.
- Use one ordered activity stream for scrubber visibility, including undo boundaries and IME input.

- Refresh cached History rows when a document is replaced or restored, even if its history revision counter is unchanged, so clicks use the current undo/redo position.

- Focus the History list when it opens so arrow keys navigate immediately, without first hovering a row or switching files.

- Kept history replay in the target file’s active split view, matching the History file picker.

- Refreshed cached History filenames immediately after rename or Save As.

- Let search, tab renaming, settings, and popups handle Escape before dismissing an unfocused History panel.
- Kept reload and preview revision guards stable across view-only anchor updates while rejecting independently replaced documents.
- Rejected stale reload and encoding-reopen results after intervening edits, document replacement, path changes or newer disk baselines, preserving current text.
- Cleared stale disk/settings-file metadata consistently when recovering untitled archive copies, and exposed accessible names for recently closed file buttons.
- Protected saved sessions from placeholder/partial-workspace saves during startup restore and from fallback saves after restore failure, including shutdown and drop.
- Allowed shutdown when session writes are permanently blocked, while keeping retryable save failures open without per-frame last-tab exit retries.
- Kept piece-tree line indexes revision-local so snapshots cannot corrupt line lookup after history compaction.
- Serialized session persistence and committed manifests before stale-snapshot cleanup to prevent overlapping or interrupted saves from producing inconsistent restore state.
- Rejected overlapping saves for the same buffer instead of silently writing an untracked second Save As target.
- Made Linux directory watches recover after a watched directory is recreated and report native watcher failures through diagnostics.
- Made the CPU-only frame benchmark consume egui texture deltas so all-target debug tests complete cleanly.

## 0.4.2 - 2026-08-13

### Added

- Added a per-user single-instance broker that forwards files and workspace targets to the running Scratchpad window.
- Added smooth keyboard caret transitions that snap during edits, pointer input, scrolling, focus changes, large jumps, and IME composition.
- Added an MIT license and a detailed configuration guide with a tested example settings file.
- Added file-backed piece-tree storage and staged hydration for large files and workspaces.

### Changed

- Updated `eframe`/`egui` and the local Phosphor integration to 0.36.1.
- Reframed Scratchpad as a local-first Windows and Linux text workspace and refreshed the README, user manual, Linux packaging, and Home Manager documentation.
- Pinned and documented the supported Rust toolchain.
- Strengthened contributor, security, dependency-audit, Cargo feature-matrix, and per-rule reliability checks.
- Replaced recoverable application invariants with non-panicking save, search, restore, and UTF-8 handling.
- Updated vulnerable transitive dependencies used by Wayland XML generation and benchmark support.

### Fixed

- Improved bounded memory behavior and responsiveness when opening and navigating large files.
- Corrected rustdoc link markup in the editor scrolling documentation.
- Documented the safety invariant for the resource-probe global allocator implementation.
