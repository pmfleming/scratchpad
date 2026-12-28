use crate::app::platform::{PlatformProfile, resolved_profile};
use crate::app::services::settings_store::ShortcutSettings;
use eframe::egui::{self, Key, Modifiers};
use std::borrow::Cow;

/// Declared in the order of [`DEFINITIONS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(test, derive(serde::Deserialize))]
pub(crate) enum ShortcutAction {
    OpenUserManual,
    OpenSearch,
    OpenReplace,
    OpenSettings,
    CloseSettings,
    CloseSearch,
    RenameTab,
    OpenTextHistory,
    OpenEncodingDialog,
    OpenStatusHistory,
    CopyActivePath,
    RevealActivePath,
    ToggleTabList,
    ToggleTabListAutoHide,
    ToggleReadingOrder,
    ToggleControlChars,
    TraverseRegionForward,
    TraverseRegionBackward,
    OpenFileHere,
    NewTab,
    OpenFile,
    SaveFileAs,
    SaveFile,
    IncreaseFontSize,
    DecreaseFontSize,
    ResetZoom,
    ToggleLineNumbers,
    ToggleReadingWidth,
    FormatBold,
    FormatItalic,
    InsertLink,
    CloseTab,
    PromoteTileToTab,
    PromoteTabFilesToTabs,
    CloseTile,
    SplitTile,
    SplitUp,
    SplitDown,
    SplitLeft,
    SplitRight,
    ResizeTileLeft,
    ResizeTileRight,
    ResizeTileUp,
    ResizeTileDown,
    MoveTileLeft,
    MoveTileRight,
    MoveTileUp,
    MoveTileDown,
}

impl ShortcutAction {
    /// Every action with a definition. Building it checks that each definition
    /// stands at its action's index, which is what `definition` relies on.
    pub(crate) const ALL: [Self; DEFINITIONS.len()] = {
        let mut all = [Self::OpenUserManual; DEFINITIONS.len()];
        let mut index = 0;
        while index < all.len() {
            all[index] = DEFINITIONS[index].action;
            assert!(all[index] as usize == index, "a definition is out of order");
            index += 1;
        }
        all
    };

    /// Whether the editor with the focus takes the key itself, in turn with
    /// the text typed around it.
    #[must_use]
    pub(crate) fn acts_in_editor(self) -> bool {
        matches!(
            self,
            Self::FormatBold | Self::FormatItalic | Self::InsertLink
        )
    }

    #[must_use]
    pub(crate) fn config_key(self) -> &'static str {
        self.definition().config_key
    }

    fn definition(self) -> &'static ShortcutDefinition {
        &DEFINITIONS[self as usize]
    }
}

struct ShortcutDefinition {
    action: ShortcutAction,
    config_key: &'static str,
    bindings: &'static [KeyBinding],
    hyprland: &'static [KeyBinding],
}

impl ShortcutDefinition {
    const fn new(
        action: ShortcutAction,
        config_key: &'static str,
        bindings: &'static [KeyBinding],
    ) -> Self {
        Self {
            action,
            config_key,
            bindings,
            hyprland: bindings,
        }
    }

    const fn hyprland(mut self, bindings: &'static [KeyBinding]) -> Self {
        self.hyprland = bindings;
        self
    }
}

/// Each action with its persisted key, its default bindings and, where they
/// differ, the Hyprland ones.
const DEFINITIONS: &[ShortcutDefinition] = &[
    ShortcutDefinition::new(
        ShortcutAction::OpenUserManual,
        "open_user_manual",
        &[KeyBinding::new(NONE, Key::F1)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::OpenSearch,
        "open_search",
        &[KeyBinding::new(CTRL, Key::F)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::OpenReplace,
        "open_replace",
        &[KeyBinding::new(CTRL_SHIFT, Key::F)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::OpenSettings,
        "open_settings",
        &[KeyBinding::new(CTRL, Key::Comma)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::CloseSettings,
        "close_settings",
        &[KeyBinding::new(NONE, Key::Escape)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::CloseSearch,
        "close_search",
        &[KeyBinding::new(NONE, Key::Escape)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::RenameTab,
        "rename_tab",
        &[KeyBinding::new(NONE, Key::F2)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::OpenTextHistory,
        "open_text_history",
        &[KeyBinding::new(CTRL, Key::H)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::OpenEncodingDialog,
        "open_encoding_dialog",
        &[KeyBinding::new(CTRL_SHIFT, Key::E)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::OpenStatusHistory,
        "open_status_history",
        &[KeyBinding::new(CTRL_SHIFT, Key::M)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::CopyActivePath,
        "copy_active_path",
        &[KeyBinding::new(CTRL_SHIFT, Key::C)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::RevealActivePath,
        "reveal_active_path",
        &[KeyBinding::new(CTRL_SHIFT, Key::R)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::ToggleTabList,
        "toggle_tab_list",
        &[KeyBinding::new(CTRL_ALT, Key::B)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::ToggleTabListAutoHide,
        "toggle_tab_list_auto_hide",
        &[KeyBinding::new(CTRL_SHIFT, Key::B)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::ToggleReadingOrder,
        "toggle_reading_order",
        &[KeyBinding::new(CTRL_ALT, Key::R)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::ToggleControlChars,
        "toggle_control_chars",
        &[KeyBinding::new(CTRL_ALT, Key::C)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::TraverseRegionForward,
        "traverse_region_forward",
        &[KeyBinding::new(NONE, Key::F6)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::TraverseRegionBackward,
        "traverse_region_backward",
        &[KeyBinding::new(SHIFT, Key::F6)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::OpenFileHere,
        "open_file_here",
        &[KeyBinding::new(CTRL_SHIFT, Key::O)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::NewTab,
        "new_tab",
        &[KeyBinding::new(CTRL, Key::N)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::OpenFile,
        "open_file",
        &[KeyBinding::new(CTRL, Key::O)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::SaveFileAs,
        "save_file_as",
        &[KeyBinding::new(CTRL_SHIFT, Key::S)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::SaveFile,
        "save_file",
        &[KeyBinding::new(CTRL, Key::S)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::IncreaseFontSize,
        "increase_font_size",
        &[
            KeyBinding::new(CTRL, Key::Equals),
            KeyBinding::new(CTRL, Key::Plus),
        ],
    ),
    ShortcutDefinition::new(
        ShortcutAction::DecreaseFontSize,
        "decrease_font_size",
        &[KeyBinding::new(CTRL, Key::Minus)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::ResetZoom,
        "reset_zoom",
        &[KeyBinding::new(CTRL, Key::Num0)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::ToggleLineNumbers,
        "toggle_line_numbers",
        &[KeyBinding::new(CTRL, Key::Num9)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::ToggleReadingWidth,
        "toggle_reading_width",
        &[KeyBinding::new(CTRL_ALT, Key::W)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::FormatBold,
        "format_bold",
        &[KeyBinding::new(CTRL, Key::B)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::FormatItalic,
        "format_italic",
        &[KeyBinding::new(CTRL, Key::I)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::InsertLink,
        "insert_link",
        &[KeyBinding::new(CTRL, Key::K)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::CloseTab,
        "close_tab",
        &[KeyBinding::new(CTRL, Key::W)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::PromoteTileToTab,
        "promote_tile_to_tab",
        &[KeyBinding::new(CTRL, Key::T)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::PromoteTabFilesToTabs,
        "promote_tab_files_to_tabs",
        &[KeyBinding::new(CTRL_SHIFT, Key::T)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::CloseTile,
        "close_tile",
        &[KeyBinding::new(CTRL_SHIFT, Key::W)],
    ),
    ShortcutDefinition::new(
        ShortcutAction::SplitTile,
        "split_tile",
        &[KeyBinding::new(CTRL_ALT, Key::Enter)],
    )
    .hyprland(&[KeyBinding::new(ALT, Key::Enter)]),
    ShortcutDefinition::new(
        ShortcutAction::SplitUp,
        "split_up",
        &[KeyBinding::new(CTRL_SHIFT, Key::ArrowUp)],
    )
    .hyprland(&[KeyBinding::new(CTRL_ALT, Key::ArrowUp)]),
    ShortcutDefinition::new(
        ShortcutAction::SplitDown,
        "split_down",
        &[KeyBinding::new(CTRL_SHIFT, Key::ArrowDown)],
    )
    .hyprland(&[KeyBinding::new(CTRL_ALT, Key::ArrowDown)]),
    ShortcutDefinition::new(
        ShortcutAction::SplitLeft,
        "split_left",
        &[KeyBinding::new(CTRL_SHIFT, Key::ArrowLeft)],
    )
    .hyprland(&[KeyBinding::new(CTRL_ALT, Key::ArrowLeft)]),
    ShortcutDefinition::new(
        ShortcutAction::SplitRight,
        "split_right",
        &[KeyBinding::new(CTRL_SHIFT, Key::ArrowRight)],
    )
    .hyprland(&[KeyBinding::new(CTRL_ALT, Key::ArrowRight)]),
    ShortcutDefinition::new(
        ShortcutAction::ResizeTileLeft,
        "resize_tile_left",
        &[KeyBinding::new(CTRL_ALT, Key::ArrowLeft)],
    )
    .hyprland(&[KeyBinding::new(ALT_SHIFT, Key::ArrowLeft)]),
    ShortcutDefinition::new(
        ShortcutAction::ResizeTileRight,
        "resize_tile_right",
        &[KeyBinding::new(CTRL_ALT, Key::ArrowRight)],
    )
    .hyprland(&[KeyBinding::new(ALT_SHIFT, Key::ArrowRight)]),
    ShortcutDefinition::new(
        ShortcutAction::ResizeTileUp,
        "resize_tile_up",
        &[KeyBinding::new(CTRL_ALT, Key::ArrowUp)],
    )
    .hyprland(&[KeyBinding::new(ALT_SHIFT, Key::ArrowUp)]),
    ShortcutDefinition::new(
        ShortcutAction::ResizeTileDown,
        "resize_tile_down",
        &[KeyBinding::new(CTRL_ALT, Key::ArrowDown)],
    )
    .hyprland(&[KeyBinding::new(ALT_SHIFT, Key::ArrowDown)]),
    // Generic tile movement must not consume Ctrl/Alt+Arrow word navigation.
    ShortcutDefinition::new(
        ShortcutAction::MoveTileLeft,
        "move_tile_left",
        &[KeyBinding::new(CTRL_ALT_SHIFT, Key::ArrowLeft)],
    )
    .hyprland(&[KeyBinding::new(ALT, Key::ArrowLeft)]),
    ShortcutDefinition::new(
        ShortcutAction::MoveTileRight,
        "move_tile_right",
        &[KeyBinding::new(CTRL_ALT_SHIFT, Key::ArrowRight)],
    )
    .hyprland(&[KeyBinding::new(ALT, Key::ArrowRight)]),
    ShortcutDefinition::new(
        ShortcutAction::MoveTileUp,
        "move_tile_up",
        &[KeyBinding::new(CTRL_ALT_SHIFT, Key::ArrowUp)],
    )
    .hyprland(&[KeyBinding::new(ALT, Key::ArrowUp)]),
    ShortcutDefinition::new(
        ShortcutAction::MoveTileDown,
        "move_tile_down",
        &[KeyBinding::new(CTRL_ALT_SHIFT, Key::ArrowDown)],
    )
    .hyprland(&[KeyBinding::new(ALT, Key::ArrowDown)]),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InvalidShortcutOverride {
    pub(crate) action_key: &'static str,
    pub(crate) raw: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct KeyBinding {
    pub(crate) modifiers: Modifiers,
    pub(crate) key: Key,
}

impl KeyBinding {
    #[must_use]
    pub(crate) const fn new(modifiers: Modifiers, key: Key) -> Self {
        Self { modifiers, key }
    }
}

const NONE: Modifiers = Modifiers::NONE;
const CTRL: Modifiers = Modifiers::CTRL;
const SHIFT: Modifiers = Modifiers::SHIFT;
const ALT: Modifiers = Modifiers::ALT;
const CTRL_SHIFT: Modifiers = Modifiers {
    ctrl: true,
    shift: true,
    ..Modifiers::NONE
};
const CTRL_ALT: Modifiers = Modifiers {
    ctrl: true,
    alt: true,
    ..Modifiers::NONE
};
const ALT_SHIFT: Modifiers = Modifiers {
    alt: true,
    shift: true,
    ..Modifiers::NONE
};
const CTRL_ALT_SHIFT: Modifiers = Modifiers {
    ctrl: true,
    alt: true,
    shift: true,
    ..Modifiers::NONE
};

#[must_use]
pub(crate) fn default_bindings(
    profile: PlatformProfile,
    action: ShortcutAction,
) -> &'static [KeyBinding] {
    let definition = action.definition();
    if resolved_profile(profile) == PlatformProfile::Hyprland {
        definition.hyprland
    } else {
        definition.bindings
    }
}

#[must_use]
pub(crate) fn consume_shortcut(
    ctx: &egui::Context,
    profile: PlatformProfile,
    shortcuts: &ShortcutSettings,
    action: ShortcutAction,
) -> bool {
    resolved_bindings(profile, shortcuts, action)
        .iter()
        .any(|binding| consume_binding(ctx, *binding))
}

fn consume_binding(ctx: &egui::Context, binding: KeyBinding) -> bool {
    let pressed = ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(event, egui::Event::Key { key, pressed: true, modifiers, .. }
            if *key == binding.key && key_event_matches_binding(*modifiers, binding))
        })
    });
    pressed && ctx.input_mut(|input| input.consume_key(binding.modifiers, binding.key))
}

/// Match exact modifiers, except plus/equals where producing the character can
/// require Shift. This keeps Ctrl+Shift+F distinct from Ctrl+F.
#[must_use]
pub(crate) fn key_event_matches_binding(pressed: Modifiers, binding: KeyBinding) -> bool {
    if matches!(binding.key, Key::Plus | Key::Equals) {
        pressed.matches_logically(binding.modifiers)
    } else {
        pressed.matches_exact(binding.modifiers)
    }
}

#[must_use]
pub(crate) fn configured_bindings(
    shortcuts: &ShortcutSettings,
    action: ShortcutAction,
) -> Option<Vec<KeyBinding>> {
    shortcuts
        .binding(action.config_key())
        .and_then(parse_binding_list)
}

/// Resolve overrides without copying the static default bindings.
pub(crate) fn resolved_bindings(
    profile: PlatformProfile,
    shortcuts: &ShortcutSettings,
    action: ShortcutAction,
) -> Cow<'static, [KeyBinding]> {
    configured_bindings(shortcuts, action).map_or_else(
        || Cow::Borrowed(default_bindings(profile, action)),
        Cow::Owned,
    )
}

#[must_use]
pub(crate) fn invalid_shortcut_overrides(
    shortcuts: &ShortcutSettings,
) -> Vec<InvalidShortcutOverride> {
    ShortcutAction::ALL
        .iter()
        .filter_map(|action| {
            let action_key = action.config_key();
            let raw = shortcuts.binding(action_key)?;
            parse_binding_list(raw)
                .is_none()
                .then(|| InvalidShortcutOverride {
                    action_key,
                    raw: raw.to_owned(),
                })
        })
        .collect()
}

fn parse_binding_list(raw: &str) -> Option<Vec<KeyBinding>> {
    // str::split always yields at least one item; an empty item fails parsing.
    raw.split(',').map(parse_key_binding).collect()
}

fn parse_key_binding(raw: &str) -> Option<KeyBinding> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut modifiers = Modifiers::NONE;
    let mut key = None;
    for part in trimmed.split('+') {
        let token = normalized_token(part);
        match token.as_str() {
            "ctrl" | "control" => modifiers.ctrl = true,
            "shift" => modifiers.shift = true,
            "alt" | "option" => modifiers.alt = true,
            "cmd" | "command" | "super" | "win" => modifiers.command = true,
            _ => {
                if key.is_some() {
                    return None;
                }
                key = parse_key_token(&token);
                key?;
            }
        }
    }
    key.map(|key| KeyBinding { modifiers, key })
}

fn normalized_token(token: &str) -> String {
    let token = token.trim();
    if token == "-" {
        return token.to_owned();
    }
    token
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '_' && *ch != '-')
        .collect::<String>()
        .to_ascii_lowercase()
}

fn parse_key_token(token: &str) -> Option<Key> {
    if let Some(digit) = token.strip_prefix("num")
        && digit.len() == 1
        && digit.as_bytes()[0].is_ascii_digit()
    {
        return Key::from_name(digit);
    }
    let canonical = match token {
        "up" | "arrowup" => "ArrowUp",
        "down" | "arrowdown" => "ArrowDown",
        "left" | "arrowleft" => "ArrowLeft",
        "right" | "arrowright" => "ArrowRight",
        "esc" => "Escape",
        "return" => "Enter",
        "del" => "Delete",
        "equal" => "Equals",
        "dash" => "Minus",
        _ => token,
    };
    Key::from_name(canonical).or_else(|| {
        Key::ALL
            .iter()
            .copied()
            .find(|key| key.name().eq_ignore_ascii_case(canonical))
    })
}

#[cfg(test)]
mod tests;
