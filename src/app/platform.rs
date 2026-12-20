pub(crate) mod file_identity;

use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformProfile {
    #[default]
    Auto,
    Windows,
    LinuxGeneric,
    Hyprland,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlatformCapabilities {
    pub(crate) show_window_caption_buttons: bool,
    pub use_native_decorations: bool,
    pub(crate) allow_app_resize_grips: bool,
    pub(crate) allow_app_drag_regions: bool,
    pub(crate) global_shortcuts_managed_externally: bool,
}

#[must_use]
pub(crate) fn resolved_profile(configured: PlatformProfile) -> PlatformProfile {
    if configured != PlatformProfile::Auto {
        return configured;
    }

    detect_profile_from_current_env()
}

#[must_use]
pub fn capabilities(configured: PlatformProfile) -> PlatformCapabilities {
    capabilities_for_resolved_profile(resolved_profile(configured))
}

#[must_use]
pub(crate) fn capabilities_for_resolved_profile(profile: PlatformProfile) -> PlatformCapabilities {
    match profile {
        PlatformProfile::Windows => PlatformCapabilities {
            show_window_caption_buttons: true,
            use_native_decorations: false,
            allow_app_resize_grips: true,
            allow_app_drag_regions: true,
            global_shortcuts_managed_externally: false,
        },
        PlatformProfile::LinuxGeneric => PlatformCapabilities {
            show_window_caption_buttons: true,
            use_native_decorations: true,
            allow_app_resize_grips: true,
            allow_app_drag_regions: true,
            global_shortcuts_managed_externally: false,
        },
        PlatformProfile::Hyprland => PlatformCapabilities {
            show_window_caption_buttons: false,
            use_native_decorations: false,
            allow_app_resize_grips: false,
            allow_app_drag_regions: false,
            global_shortcuts_managed_externally: true,
        },
        PlatformProfile::Auto => {
            capabilities_for_resolved_profile(detect_profile_from_current_env())
        }
    }
}

/// The environment is read once per process: the shortcut table, the tab strip and the
/// window chrome ask for the profile many times a frame.
fn detect_profile_from_current_env() -> PlatformProfile {
    static DETECTED: OnceLock<PlatformProfile> = OnceLock::new();
    *DETECTED.get_or_init(|| detect_profile_from_env(|name| std::env::var_os(name)))
}

fn detect_profile_from_env(mut env: impl FnMut(&str) -> Option<OsString>) -> PlatformProfile {
    if let Some(profile) = env("SCRATCHPAD_PLATFORM_PROFILE")
        .and_then(|value| value.into_string().ok())
        .and_then(|value| parse_profile_override(&value))
    {
        return profile;
    }

    native_default_profile(&mut env)
}

fn parse_profile_override(value: &str) -> Option<PlatformProfile> {
    match normalize_profile_name(value).as_str() {
        "windows" => Some(PlatformProfile::Windows),
        "linux" | "linuxgeneric" | "genericlinux" => Some(PlatformProfile::LinuxGeneric),
        "hyprland" => Some(PlatformProfile::Hyprland),
        _ => None,
    }
}

fn normalize_profile_name(value: &str) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '_' && *ch != '-')
        .collect::<String>()
        .to_ascii_lowercase()
}

#[cfg(target_os = "windows")]
fn native_default_profile(_env: &mut impl FnMut(&str) -> Option<OsString>) -> PlatformProfile {
    PlatformProfile::Windows
}

#[cfg(target_os = "linux")]
fn native_default_profile(env: &mut impl FnMut(&str) -> Option<OsString>) -> PlatformProfile {
    if is_hyprland_env(env) {
        PlatformProfile::Hyprland
    } else {
        PlatformProfile::LinuxGeneric
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn native_default_profile(_env: &mut impl FnMut(&str) -> Option<OsString>) -> PlatformProfile {
    PlatformProfile::LinuxGeneric
}

#[cfg(target_os = "linux")]
fn is_hyprland_env(env: &mut impl FnMut(&str) -> Option<OsString>) -> bool {
    env("HYPRLAND_INSTANCE_SIGNATURE").is_some()
        || env("XDG_CURRENT_DESKTOP")
            .and_then(|value| value.into_string().ok())
            .is_some_and(|value| {
                value
                    .split(':')
                    .any(|part| part.eq_ignore_ascii_case("hyprland"))
            })
}

#[cfg(test)]
mod tests {
    use super::{
        PlatformProfile, capabilities_for_resolved_profile, detect_profile_from_current_env,
        detect_profile_from_env,
    };
    use std::collections::HashMap;
    use std::ffi::OsString;

    #[test]
    fn windows_profile_keeps_caption_buttons() {
        let capabilities = capabilities_for_resolved_profile(PlatformProfile::Windows);

        assert!(capabilities.show_window_caption_buttons);
        assert!(!capabilities.use_native_decorations);
    }

    #[test]
    fn hyprland_profile_hides_window_manager_buttons() {
        let capabilities = capabilities_for_resolved_profile(PlatformProfile::Hyprland);

        assert!(!capabilities.show_window_caption_buttons);
        assert!(!capabilities.use_native_decorations);
        assert!(capabilities.global_shortcuts_managed_externally);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn auto_profile_detects_hyprland_from_env() {
        let env = HashMap::from([(
            "HYPRLAND_INSTANCE_SIGNATURE",
            OsString::from("instance-signature"),
        )]);

        let profile = detect_profile_from_env(|name| env.get(name).cloned());

        assert_eq!(profile, PlatformProfile::Hyprland);
    }

    #[test]
    fn env_override_can_select_hyprland_profile() {
        let env = HashMap::from([("SCRATCHPAD_PLATFORM_PROFILE", OsString::from("hyprland"))]);

        let profile = detect_profile_from_env(|name| env.get(name).cloned());

        assert_eq!(profile, PlatformProfile::Hyprland);
    }

    #[test]
    fn the_profile_read_once_is_the_one_the_environment_gives() {
        let from_env = detect_profile_from_env(|name| std::env::var_os(name));

        for call in 0..3 {
            assert_eq!(detect_profile_from_current_env(), from_env, "call {call}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn auto_profile_detects_generic_linux_without_hyprland_env() {
        let env = HashMap::<&str, OsString>::new();

        let profile = detect_profile_from_env(|name| env.get(name).cloned());

        assert_eq!(profile, PlatformProfile::LinuxGeneric);
    }
}
