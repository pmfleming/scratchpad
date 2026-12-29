use std::path::{Path, PathBuf};

pub(crate) const USER_MANUAL_FILE_NAME: &str = "user-manual.md";

pub(crate) fn resolve_user_manual_path() -> PathBuf {
    manual_path_candidates()
        .into_iter()
        .find(|path| path.is_file())
        .unwrap_or_else(default_install_path)
}

fn manual_path_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Ok(exe_path) = std::env::current_exe()
        && let Some(exe_dir) = exe_path.parent()
    {
        push_candidate(&mut candidates, exe_dir.join(USER_MANUAL_FILE_NAME));
        if let Some(manual) = shared_manual_path(exe_dir) {
            push_candidate(&mut candidates, manual);
        }
    }

    if let Ok(current_dir) = std::env::current_dir() {
        push_candidate(&mut candidates, current_dir.join(USER_MANUAL_FILE_NAME));
        push_candidate(
            &mut candidates,
            current_dir.join("docs").join(USER_MANUAL_FILE_NAME),
        );
    }

    candidates
}

/// Where the Linux archive and the Nix package put the manual: in `share` beside
/// the program's `bin` directory.
fn shared_manual_path(exe_dir: &Path) -> Option<PathBuf> {
    let prefix = exe_dir.parent()?;
    Some(
        prefix
            .join("share/doc/scratchpad")
            .join(USER_MANUAL_FILE_NAME),
    )
}

fn default_install_path() -> PathBuf {
    if let Ok(exe_path) = std::env::current_exe()
        && let Some(exe_dir) = exe_path.parent()
    {
        return exe_dir.join(USER_MANUAL_FILE_NAME);
    }

    PathBuf::from(USER_MANUAL_FILE_NAME)
}

fn push_candidate(candidates: &mut Vec<PathBuf>, candidate: PathBuf) {
    if !candidates.iter().any(|existing| existing == &candidate) {
        candidates.push(candidate);
    }
}

#[cfg(test)]
mod tests {
    use super::shared_manual_path;
    use std::path::Path;

    /// The archive script and the Nix package have to install to the place that is looked in.
    #[test]
    fn linux_packages_install_the_manual_where_it_is_looked_for() {
        let place = "share/doc/scratchpad/user-manual.md";
        assert_eq!(
            shared_manual_path(Path::new("/opt/scratchpad/bin")).as_deref(),
            Some(Path::new("/opt/scratchpad").join(place).as_path())
        );
        for package in ["scripts/package-linux-release.sh", "flake.nix"] {
            let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(package);
            // The Nix build does not contain its own packaging files.
            if let Ok(text) = std::fs::read_to_string(file) {
                assert!(text.contains(place), "{package} does not install {place}");
            }
        }
    }
}
