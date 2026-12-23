use crate::app::platform::{PlatformProfile, resolved_profile};
use crate::app::services::settings_store::ShortcutSettings;
use eframe::egui::{self, Key, Modifiers};
use std::borrow::Cow;

/// Declares every action once: the variant, its persisted key, the default
/// bindings and, where they differ, the Hyprland ones. The enum, `ALL` and the
/// definitions come from the same rows in the same order, so an action cannot
/// exist without a definition and its discriminant is its row.
macro_rules! shortcut_actions {
    ($(
        $action:ident = $config_key:literal: [$(($modifiers:expr, $key:ident)),+]
            $(, hyprland [$(($hyprland_modifiers:expr, $hyprland_key:ident)),+])?;
    )+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub(crate) enum ShortcutAction {
            $($action,)+
        }

        impl ShortcutAction {
            pub(crate) const ALL: [Self; [$(stringify!($action)),+].len()] = [$(Self::$action),+];
        }

        static DEFINITIONS: [ShortcutDefinition; ShortcutAction::ALL.len()] = [$(
            ShortcutDefinition::new($config_key, &[$(KeyBinding::new($modifiers, Key::$key)),+])
                $(.hyprland(&[$(KeyBinding::new($hyprland_modifiers, Key::$hyprland_key)),+]))?,
        )+];
    };
}

shortcut_actions! {
    OpenUserManual = "open_user_manual": [(NONE, F1)];
    OpenSearch = "open_search": [(CTRL, F)];
    OpenReplace = "open_replace": [(CTRL_SHIFT, F)];
    OpenSettings = "open_settings": [(CTRL, Comma)];
    CloseSettings = "close_settings": [(NONE, Escape)];
    CloseSearch = "close_search": [(NONE, Escape)];
    RenameTab = "rename_tab": [(NONE, F2)];
    OpenTextHistory = "open_text_history": [(CTRL, H)];
    OpenEncodingDialog = "open_encoding_dialog": [(CTRL_SHIFT, E)];
    OpenStatusHistory = "open_status_history": [(CTRL_SHIFT, M)];
    CopyActivePath = "copy_active_path": [(CTRL_SHIFT, C)];
    RevealActivePath = "reveal_active_path": [(CTRL_SHIFT, R)];
    ToggleTabList = "toggle_tab_list": [(CTRL_ALT, B)];
    ToggleTabListAutoHide = "toggle_tab_list_auto_hide": [(CTRL_SHIFT, B)];
    ToggleReadingOrder = "toggle_reading_order": [(CTRL_ALT, R)];
    ToggleControlChars = "toggle_control_chars": [(CTRL_ALT, C)];
    TraverseRegionForward = "traverse_region_forward": [(NONE, F6)];
    TraverseRegionBackward = "traverse_region_backward": [(SHIFT, F6)];
    OpenFileHere = "open_file_here": [(CTRL_SHIFT, O)];
    NewTab = "new_tab": [(CTRL, N)];
    OpenFile = "open_file": [(CTRL, O)];
    SaveFileAs = "save_file_as": [(CTRL_SHIFT, S)];
    SaveFile = "save_file": [(CTRL, S)];
    IncreaseFontSize = "increase_font_size": [(CTRL, Equals), (CTRL, Plus)];
    DecreaseFontSize = "decrease_font_size": [(CTRL, Minus)];
    ResetZoom = "reset_zoom": [(CTRL, Num0)];
    ToggleLineNumbers = "toggle_line_numbers": [(CTRL, Num9)];
    CloseTab = "close_tab": [(CTRL, W)];
    PromoteTileToTab = "promote_tile_to_tab": [(CTRL, T)];
    PromoteTabFilesToTabs = "promote_tab_files_to_tabs": [(CTRL_SHIFT, T)];
    CloseTile = "close_tile": [(CTRL_SHIFT, W)];
    SplitTile = "split_tile": [(CTRL_ALT, Enter)], hyprland [(ALT, Enter)];
    SplitUp = "split_up": [(CTRL_SHIFT, ArrowUp)], hyprland [(CTRL_ALT, ArrowUp)];
    SplitDown = "split_down": [(CTRL_SHIFT, ArrowDown)], hyprland [(CTRL_ALT, ArrowDown)];
    SplitLeft = "split_left": [(CTRL_SHIFT, ArrowLeft)], hyprland [(CTRL_ALT, ArrowLeft)];
    SplitRight = "split_right": [(CTRL_SHIFT, ArrowRight)], hyprland [(CTRL_ALT, ArrowRight)];
    ResizeTileLeft = "resize_tile_left": [(CTRL_ALT, ArrowLeft)], hyprland [(ALT_SHIFT, ArrowLeft)];
    ResizeTileRight = "resize_tile_right": [(CTRL_ALT, ArrowRight)], hyprland [(ALT_SHIFT, ArrowRight)];
    ResizeTileUp = "resize_tile_up": [(CTRL_ALT, ArrowUp)], hyprland [(ALT_SHIFT, ArrowUp)];
    ResizeTileDown = "resize_tile_down": [(CTRL_ALT, ArrowDown)], hyprland [(ALT_SHIFT, ArrowDown)];
    // Generic tile movement must not consume Ctrl/Alt+Arrow word navigation.
    MoveTileLeft = "move_tile_left": [(CTRL_ALT_SHIFT, ArrowLeft)], hyprland [(ALT, ArrowLeft)];
    MoveTileRight = "move_tile_right": [(CTRL_ALT_SHIFT, ArrowRight)], hyprland [(ALT, ArrowRight)];
    MoveTileUp = "move_tile_up": [(CTRL_ALT_SHIFT, ArrowUp)], hyprland [(ALT, ArrowUp)];
    MoveTileDown = "move_tile_down": [(CTRL_ALT_SHIFT, ArrowDown)], hyprland [(ALT, ArrowDown)];
}

impl ShortcutAction {
    #[must_use]
    pub(crate) fn config_key(self) -> &'static str {
        self.definition().config_key
    }

    fn definition(self) -> &'static ShortcutDefinition {
        &DEFINITIONS[self as usize]
    }
}

struct ShortcutDefinition {
    config_key: &'static str,
    bindings: &'static [KeyBinding],
    hyprland: &'static [KeyBinding],
}

impl ShortcutDefinition {
    const fn new(config_key: &'static str, bindings: &'static [KeyBinding]) -> Self {
        Self {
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
