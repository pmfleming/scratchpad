use std::ffi::OsString;
use std::path::PathBuf;

#[cfg(target_os = "windows")]
const APP_DIR_WINDOWS: &str = "Scratchpad";
const APP_DIR_UNIX: &str = "scratchpad";

#[must_use]
pub fn runtime_settings_root() -> PathBuf {
    settings_root_from_env(|name| std::env::var_os(name))
}

#[must_use]
pub fn runtime_session_root() -> PathBuf {
    session_root_from_env(|name| std::env::var_os(name))
}

#[must_use]
pub fn legacy_temp_root() -> PathBuf {
    std::env::temp_dir().join(APP_DIR_UNIX)
}

fn settings_root_from_env(mut env: impl FnMut(&str) -> Option<OsString>) -> PathBuf {
    platform_settings_root(&mut env).unwrap_or_else(legacy_temp_root)
}

fn session_root_from_env(mut env: impl FnMut(&str) -> Option<OsString>) -> PathBuf {
    platform_session_root(&mut env).unwrap_or_else(legacy_temp_root)
}

#[cfg(target_os = "windows")]
fn platform_settings_root(env: &mut impl FnMut(&str) -> Option<OsString>) -> Option<PathBuf> {
    env_path(env, "APPDATA").map(|root| root.join(APP_DIR_WINDOWS))
}

#[cfg(target_os = "windows")]
fn platform_session_root(env: &mut impl FnMut(&str) -> Option<OsString>) -> Option<PathBuf> {
    env_path(env, "LOCALAPPDATA").map(|root| root.join(APP_DIR_WINDOWS))
}

#[cfg(target_os = "linux")]
fn platform_settings_root(env: &mut impl FnMut(&str) -> Option<OsString>) -> Option<PathBuf> {
    if let Some(root) = env_path(env, "XDG_CONFIG_HOME") {
        return Some(root.join(APP_DIR_UNIX));
    }

    env_path(env, "HOME").map(|home| home.join(".config").join(APP_DIR_UNIX))
}

#[cfg(target_os = "linux")]
fn platform_session_root(env: &mut impl FnMut(&str) -> Option<OsString>) -> Option<PathBuf> {
    if let Some(root) = env_path(env, "XDG_STATE_HOME") {
        return Some(root.join(APP_DIR_UNIX));
    }

    env_path(env, "HOME").map(|home| home.join(".local").join("state").join(APP_DIR_UNIX))
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn platform_settings_root(_env: &mut impl FnMut(&str) -> Option<OsString>) -> Option<PathBuf> {
    None
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn platform_session_root(_env: &mut impl FnMut(&str) -> Option<OsString>) -> Option<PathBuf> {
    None
}

/// The user's Documents folder when it exists. Reads the disk, so call it off
/// the UI thread.
#[must_use]
pub(crate) fn documents_folder() -> Option<PathBuf> {
    platform_documents_folder(&mut |name| std::env::var_os(name)).filter(|folder| folder.is_dir())
}

#[cfg(target_os = "windows")]
fn platform_documents_folder(env: &mut impl FnMut(&str) -> Option<OsString>) -> Option<PathBuf> {
    env_path(env, "USERPROFILE").map(|home| home.join("Documents"))
}

/// Follows `XDG_DOCUMENTS_DIR` in `user-dirs.dirs`, which desktops localise
/// (for example `~/Dokumente`), and falls back to `~/Documents`.
#[cfg(not(target_os = "windows"))]
fn platform_documents_folder(env: &mut impl FnMut(&str) -> Option<OsString>) -> Option<PathBuf> {
    let home = env_path(env, "HOME")?;
    let config = env_path(env, "XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
    std::fs::read_to_string(config.join("user-dirs.dirs"))
        .ok()
        .and_then(|dirs| xdg_documents_dir(&dirs, &home))
        .or_else(|| Some(home.join("Documents")))
}

#[cfg(not(target_os = "windows"))]
fn xdg_documents_dir(user_dirs: &str, home: &std::path::Path) -> Option<PathBuf> {
    let value = user_dirs
        .lines()
        .filter_map(|line| line.trim().strip_prefix("XDG_DOCUMENTS_DIR="))
        .next_back()?
        .trim()
        .trim_matches('"');
    let path = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    // A Documents entry equal to $HOME means the desktop disabled the folder.
    (path.is_absolute() && path != home).then_some(path)
}

fn env_path(env: &mut impl FnMut(&str) -> Option<OsString>, name: &str) -> Option<PathBuf> {
    env(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::{session_root_from_env, settings_root_from_env, xdg_documents_dir};
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    #[test]
    fn documents_folder_follows_user_dirs_and_rejects_home() {
        let home = Path::new("/home/me");
        let dirs =
            "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOCUMENTS_DIR=\"$HOME/Dokumente\"\n";
        assert_eq!(
            xdg_documents_dir(dirs, home),
            Some(PathBuf::from("/home/me/Dokumente"))
        );
        assert_eq!(
            xdg_documents_dir("XDG_DOCUMENTS_DIR=\"/srv/docs\"", home),
            Some(PathBuf::from("/srv/docs"))
        );
        assert_eq!(
            xdg_documents_dir("XDG_DOCUMENTS_DIR=\"$HOME/\"", home),
            None
        );
        assert_eq!(
            xdg_documents_dir("XDG_MUSIC_DIR=\"$HOME/Music\"", home),
            None
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_paths_follow_xdg_locations() {
        let env = HashMap::from([
            ("XDG_CONFIG_HOME", OsString::from("/config")),
            ("XDG_STATE_HOME", OsString::from("/state")),
        ]);

        assert_eq!(
            settings_root_from_env(|name| env.get(name).cloned()),
            PathBuf::from("/config/scratchpad")
        );
        assert_eq!(
            session_root_from_env(|name| env.get(name).cloned()),
            PathBuf::from("/state/scratchpad")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_paths_fallback_to_home_when_xdg_unset() {
        let env = HashMap::from([("HOME", OsString::from("/home/user"))]);

        assert_eq!(
            settings_root_from_env(|name| env.get(name).cloned()),
            PathBuf::from("/home/user/.config/scratchpad")
        );
        assert_eq!(
            session_root_from_env(|name| env.get(name).cloned()),
            PathBuf::from("/home/user/.local/state/scratchpad")
        );
    }
}
