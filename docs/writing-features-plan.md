# Writing features plan

Eleven features for writing prose and lists, chosen from a comparison with
Omawrite on 2026-12-28. Numbers are those of the list they were chosen from;
copy as HTML (9), autosave (10) and the live desktop theme (13) are not part of
this plan.

## Rules for all of them

- Nothing is read, scanned or laid out for a feature that is off. With Markdown
  off a key press does what it did, plus the indent of item 1.
- No new field in `EditorViewState`, `BufferState`, `WorkspaceTab` or
  `TextDocument` unless the size test still holds.
- Every edit is one undo step, waits for text the disk has not delivered, and
  changes nothing when text cannot be read.
- No key reads more than a bounded piece of a very long line.
- One commit per item, with its tests, manual text and changelog entry. The
  whole test suite, Clippy, the quality lens and the speed runs come once, after
  the reviews.

## Items, in the order they are made

| # | Item | Where | Decisions |
| --- | --- | --- | --- |
| 4 | `--help`, `--version` | `startup/parser.rs` | `-h` and `-V` too. The slash switches stay. `--` ends the switches, so a file can be called `--help`. |
| 3 | Open a file that does not exist | `file_service`, `file_controller/open*` | Only paths given on the command line, and only when their folder exists. The tab is empty, has the path, and the first save makes the file. Nothing is written before that. If the file appears meanwhile, the save finds a conflict. |
| 2 | An emoji is one character | `native_editor` | Extended grapheme clusters for arrows, Backspace, Delete and Shift selection. A bounded window of text around the caret is read. CRLF is one step already. |
| 1 | Lists go on after Enter | new `domain/markdown/list_line.rs`, `editing` | The indent is kept in every file. With Markdown on, bullets, numbers, task boxes and quote marks too; Enter in an empty item ends the list. Not in fenced code. Shift+Enter inserts a plain line break. |
| 8 | Tab nests list items | `editing` | Markdown on, caret or selection in list items. Everything moves by one step, never past the left edge. |
| 5 | Bold, italic and link keys | new `editing/format.rs`, key map | Ctrl+B, Ctrl+I, Ctrl+K as configurable shortcuts. Live only in a tab with Markdown on. |
| 6 | A URL pasted over text makes a link | `editing/format.rs` | Markdown on, selection on one line, not in code or in a link. |
| 7 | Links are recognised | `domain/markdown/inline.rs`, highlighting, mouse | `[text](url)`, `<url>` and bare `http(s)://` in one line. No character moves. The address shows on hover and Ctrl+click opens `http`, `https` and `mailto` only. |
| 11 | Reading width | tab layout, `editor_area/tile` | Per tab, saved with the session as line numbers are. Word wrap on: text wraps at 65 average characters, centred. |
| 12 | Word count | status bar, background worker | A setting, off by default. Counted after a pause; Chinese and Japanese characters singly. Above a size limit only the selection is counted. |
| 14 | Search without accents | `services/search` | A toggle, off by default, for plain text. An accent that is typed has to match. The existing matchers are not touched. |

## Afterwards

1. GPT-6.3 Astra, Claude Fable 5.2 and Gemini 4 Neon, each at high effort, review
   the commits. Their findings are checked against the code, and the best are
   implemented, one commit each.
2. The full test suite, Clippy, the quality lens and one fast speed run against
   the commit before this work. A missed target goes to the three reviewers.
3. Final commit, a check of every commit message, and the push.
