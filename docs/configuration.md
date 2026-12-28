# Scratchpad Configuration

Scratchpad can be configured from its Settings page or through
`settings.toml`. In-app controls are the recommended interface; direct TOML is
useful for managed installations, shortcut overrides, and settings that need to
be reproduced across machines.

## File locations

| Platform | Settings file | Session state, recovery data, and `error.log` |
| --- | --- | --- |
| Windows | `%APPDATA%\Scratchpad\settings.toml` | `%LOCALAPPDATA%\Scratchpad` |
| Linux | `$XDG_CONFIG_HOME/scratchpad/settings.toml`, falling back to `~/.config/scratchpad/settings.toml` | `$XDG_STATE_HOME/scratchpad`, falling back to `~/.local/state/scratchpad` |

If the platform root cannot be resolved, Scratchpad falls back to the system
temporary directory under `scratchpad`. Older settings and session data from
that temporary location are migrated when possible.

Open the active settings file from **Settings → Advanced → Settings file**. A
settings-file tab behaves like an ordinary text buffer. Scratchpad validates and
applies it when you leave or close that buffer. Invalid TOML leaves the current
settings in place and reports the parse error.

Scratchpad owns this file and rewrites it when settings are persisted. Formatting,
comments, unknown keys, and unknown top-level sections are not preserved. Keep
explanatory or generated source configuration elsewhere and generate
`settings.toml` from it when comments must be retained.

## TOML structure

Only seven top-level tables are used:

```toml
[editor]
[search]
[workspace]
[ui]
[history]
[platform]
[shortcuts]
```

Missing tables and keys use application defaults. A complete copyable example
is in [`settings.toml`](settings.toml).

### Editor

```toml
[editor]
appearance_source = "app"       # app, system
font_size = 14.0
word_wrap = true
show_unsaved_changes = true      # strip marking lines that differ from the file on disk
show_word_count = false          # words of the document and the selection in the status bar
editor_gutter = 0               # line-number gutter width; 0 uses no fixed gutter
editor_tab_width = 4            # 1..16
indentation_style = "tab_character" # spaces, tab_character
tab_display = "hidden"         # hidden, character, tablines
editor_font = "standard"        # standard, flex, mono, serif
font_source = "scratchpad"      # scratchpad, os
os_font_family = ""             # empty selects the OS default editor font
theme_mode = "auto"             # auto, light, dark, custom
editor_text_color = "#ffffff"
editor_background_color = "#15181d"
editor_text_highlight_color = "#fff36d"
editor_text_highlight_text_color = "#0b0f3d"
editor_heading_color = "#689ae8"     # Markdown headings; Light preset #4376cd, Dark #689ae8
```

With `appearance_source = "system"`, Scratchpad resolves the editor and Settings-page font,
font size, theme, and palette from the desktop and uses conservative fallbacks
when a value is unavailable. With `appearance_source = "app"`, the remaining
editor values are authoritative. Changing any appearance control in Settings
while following the system copies the desktop's font, size and colors into the
Scratchpad values first, so only the changed value differs; this replaces the
previously saved Scratchpad values.

`theme_mode = "auto"` shows the stock light or dark palette and follows the
desktop's color scheme as it changes; `"light"` and `"dark"` fix one of them.
`"custom"` uses `editor_text_color`, `editor_background_color`,
`editor_text_highlight_color` and `editor_heading_color`, and picks the window's
light or dark theme from the background. `editor_heading_color` is the colour of
Markdown headings in tabs with Markdown on (tab context menu > Markdown); the
Light preset uses `#4376cd` and the Dark preset `#689ae8`, `"auto"` and the
system appearance pick by how light the background is, and a settings file
without the key gets `#689ae8`. Markdown on or off is a per-tab choice saved
with the session, not a setting. The color keys apply only with `"custom"`; a
file that pairs a preset with other text, background or highlight colors loads
as `"custom"`. The older value `"system"` reads
as `"auto"`. Colors use six-digit `#RRGGBB` notation.
The Settings page and its menus use the resolved font, base size, text and background
colors too. Headings and descriptions scale with the base size; controls wrap or
stack to fit larger fonts.

`font_source = "scratchpad"` selects one of the bundled font presets.
`font_source = "os"` uses `os_font_family`, or the desktop's default editor
font when the family is empty.

### Workspace

```toml
[workspace]
tab_list_position = "top"       # top, bottom, left, right
tab_order_mode = "custom"       # custom, file_name, file_size, file_age, recent_edit
tab_order_direction = "ascending" # ascending, descending
file_open_disposition = "new_tab" # new_tab, current_tab
new_tab_placement = "end"       # start, end, before_selection, after_selection
new_tab_button = "end"          # start, end, hidden
startup_session_behavior = "continue_previous_session" # or start_fresh_session
tab_list_width = 184.0
auto_hide_tab_list = false
tab_list_auto_hide_delay_seconds = 3.0
recent_files_enabled = true
save_folder_mode = "last_used"   # last_used, save_folder
# save_folder = "/home/me/Notes" # omit for the OS Documents folder
```

`new_tab_placement` also decides where the Settings tab appears when it is
opened; once open, it stays where it is until closed.

`new_tab_button` places the tab list's New Tab button before the tabs
(`start`: left of a top or bottom list, above a left or right one), after them
(`end`, the default) or nowhere (`hidden`, which gives its space to the tabs).
New Tab stays on `Ctrl + N` and in the tab list's context menu.

Scratchpad also writes `recently_closed_files` in this table. It is runtime
history rather than a setting normally managed by hand. Entries contain `path`
and `closed_at_unix_seconds`; older path-only entries are still accepted and
appear after timestamped entries in Recently Closed.

`save_folder_mode` picks where Save As opens for a document that has no file
yet: `last_used` opens in the folder of the last Save As (and in `save_folder`
until there is one); `save_folder` always opens in `save_folder`. Without
`save_folder`, both use the OS Documents folder (`XDG_DOCUMENTS_DIR` on Linux,
`%USERPROFILE%\Documents` on Windows). A document that already has a file opens
Save As in that file's folder. Scratchpad writes `last_save_folder` here after
each Save As; like `recently_closed_files` it is history, not a setting.

### Search

```toml
[search]
default_scope = "last_used"  # last_used, file, tab, all_tabs; selected text uses Selection
preserve_case = false
recent_searches = 20         # 0 disables and clears recent queries
result_limit = 100000        # minimum 50000; or "unlimited"
review_files_above = 1       # review when exceeded; or "unlimited"
review_matches_above = 100   # either threshold can trigger review
include_file_names = false   # Tab and All tabs also match file names; always on
                             # when default_scope is tab or all_tabs
```

With `include_file_names` on, or `default_scope` set to `tab` or `all_tabs`, a
search in the Tab or All tabs scope also matches the query (with its regex,
case and whole-word options) against each open file's name, or an untitled
buffer's shown name; the folder is not searched. A file whose name matches is
listed by name before the text matches, even when its text has none. Name
matches are not counted as matches, are skipped by next and previous match,
and are never replaced.

### UI state

```toml
[ui]
status_bar_visible = true
settings_tab_open = true
settings_tab_index = 1

[ui.window_state]
maximized = false
```

`settings_tab_open`, `settings_tab_index`, and `window_state` are maintained by
the application. They are documented so generated configurations do not mistake
them for unsupported values.

### Undo and text-history budgets

Memory budget values are bytes:

```toml
[history]
per_file_byte_budget = 67108864
aggregate_byte_budget = 536870912
derived_from_memory = true
```

**Reset to auto** recalculates limits from available memory. These limits evict
cached text chunks; they do not delete edits or closed documents. The in-app
controls display MiB. History has no age limit, entry limit, or disk budget.

### History and recovery

Opening a retained path always restores its document and branches. The former
`reopen_archives` and `open_changed_disk_files` options and `[history.recovery]`
section have been removed. External changes never create a separate document.
Clean documents load changed disk text as a reversible external edit. Dirty open
or restored documents keep their local text and path and report a disk conflict.
A retained closed document loads changed disk text on explicit reopening, with
its preceding unsaved state still reachable. Missing dirty startup files recover
as untitled documents with the same identity.

**Settings > History & Recovery** provides memory limits and measured storage
usage. Durable history, activity and branches remain until **Forget history**
for that file, or an explicit **Start new session**. See
[retention details](SESSION-RETENTION.md) and [navigation](HISTORY-NAVIGATION.md).

### Platform profile

```toml
[platform]
profile = "auto" # auto, windows, linux_generic, hyprland
```

`auto` selects Windows on Windows, detects Hyprland from the Linux desktop
environment, and otherwise selects generic Linux. Profiles control window
chrome, resize and drag behavior, shortcut defaults, and whether global window
management belongs to the compositor. They do not change document behavior or
file formats.

Set `SCRATCHPAD_PLATFORM_PROFILE` to `windows`, `linux`, `linux_generic`, or
`hyprland` to override automatic detection for a launch. An explicit non-`auto`
TOML profile takes precedence over normal desktop detection; the environment
override participates in resolving the automatic profile.

## Shortcut overrides

`[shortcuts]` changes app-level actions only. Editor text movement and search
field editing retain their built-in behavior.

```toml
[shortcuts]
open_file = "ctrl+o"
save_file = "ctrl+s"
increase_font_size = "ctrl+equals, ctrl+plus"
reset_zoom = "ctrl+0"
toggle_line_numbers = "ctrl+9"
toggle_reading_width = "ctrl+alt+w"
format_bold = "ctrl+b"
format_italic = "ctrl+i"
insert_link = "ctrl+k"
split_tile = "ctrl+alt+enter"
```

The existing `increase_font_size` and `decrease_font_size` keys now control zoom
for the active pane, not the global font-size preference. `reset_zoom` returns
that pane to 100%. At 100%, editor text, Settings labels and tab labels use the
same configured font size; tabs have no separate size cap. Tab text uses the
application theme foreground to match the tab surfaces. Settings previews show
this unzoomed appearance, including the configured text, background and highlight
colours. Headings and descriptions retain their relative sizes.
The default line-number shortcut is now `ctrl+9`.

Names and modifiers are case-insensitive. Supported modifiers are `ctrl`,
`shift`, `alt`, and `command`/`super`/`win`. Separate multiple bindings with
commas. Invalid overrides produce a warning and fall back to the active
platform profile's default.

The complete action-key list is in the user manual under
[Customizing app shortcuts](user-manual.md#customizing-app-shortcuts). Tooltips
show the resolved binding and are the best reference after profile selection
and user overrides have been combined.

Hyprland's defaults use `Alt` as the focused-app equivalent of the compositor's
`Super` leader. See [NixOS/Hyprland Configuration Notes](hyprland-nixos-configuration.md)
for the complete mapping.

## Runtime environment

| Variable | Purpose |
| --- | --- |
| `SCRATCHPAD_PLATFORM_PROFILE` | Override automatic platform-profile detection for the launch. |
| `SCRATCHPAD_RENDERER=wgpu` | Explicitly select WGPU, the default renderer. Unset, empty, or unrecognized values also select WGPU. The local scheduler patch prevents the former Wayland busy-polling problem. |
| `SCRATCHPAD_RENDERER=glow` | On Linux, select the fallback Glow (OpenGL) renderer. Renderer names are case-insensitive. |
| `SCRATCHPAD_TRACE_WINDOW=1` | Write timestamped lifecycle, viewport-state, and eframe repaint diagnostics to stderr; disabled by default. See [visibility investigation](startup-visibility-investigation.md). |
| `SCRATCHPAD_SYSTEM_APPEARANCE_FILE` | Read a system-appearance bridge TOML from an explicit path. |
| `EGUI_INSPECTION=1` | With the `inspection` Cargo feature, expose egui inspection support. |
| `CARGO_TARGET_MAX_GIB` | Manual cleanup command's Cargo cache budget in GiB (default 4; 0 disables). Shutdown cleanup uses the host's module configuration. See [cache policy](BUILD-CACHE.md); not an app setting. |
| `SCRATCHPAD_TARGET_MAX_GIB` | Legacy fallback for `CARGO_TARGET_MAX_GIB`. |

On Linux the optional system-appearance bridge is also read from
`$XDG_CONFIG_HOME/scratchpad/system-appearance.toml`,
`~/.config/scratchpad/system-appearance.toml`, or
`/etc/scratchpad/system-appearance.toml`:

```toml
[font]
family = "JetBrains Mono"
size = 14.0

[palette]
color_scheme = "dark"
text = "#f2f2f2"
background = "#15181d"
accent = "#6ea8fe"
highlight = "#fff36d"
highlight_text = "#0b0f3d"
```

This bridge is optional; normal Windows and Linux desktop detection remains the
default.

## Home Manager

The flake exports `homeManagerModules.default`:

```nix
programs.scratchpad = {
  enable = true;
  profile = "auto";

  settings = {
    editor = {
      appearance_source = "system";
      word_wrap = true;
    };
    workspace.tab_list_position = "left";
  };

  shortcuts = {
    open_file = "ctrl+o";
    save_file = "ctrl+s";
  };
};
```

`programs.scratchpad.settings` maps to TOML tables. The module always writes
`platform.profile` from `programs.scratchpad.profile` and writes `[shortcuts]`
from `programs.scratchpad.shortcuts`, so use the dedicated options for those two
tables.

For Hyprland:

```nix
programs.scratchpad = {
  enable = true;
  profile = "hyprland";
  hyprland = {
    autoStart = true;
    workspace = "5";
    enableBinds = true;
  };
};
```

The Hyprland profile selects the wrapped package by default. Generated global
bindings and window rules remain opt-in through the `hyprland` options.
