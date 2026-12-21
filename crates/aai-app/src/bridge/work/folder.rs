//! Which folders the owner may open to work for another computer.

use aai_core::{CoreError, CoreResult};
use aai_tools::Workspace;
use std::path::{Path, PathBuf};

/// The folder in its real form, or why it cannot be used. `app_data` is
/// where this app keeps its own files.
pub(super) fn checked(folder: &str, app_data: &Path) -> CoreResult<PathBuf> {
    let path = Path::new(folder.trim());
    if !path.is_absolute() || !path.is_dir() {
        return Err(CoreError::Invalid(format!(
            "{folder:?} is not a folder on this computer"
        )));
    }
    // Links are resolved first, so a harmless name cannot stand for another place.
    let real = Workspace::new(path)?.root().to_path_buf();
    if too_much(&real, app_data) {
        return Err(CoreError::Invalid(format!(
            "{} holds more than this work should see; choose a folder made for it",
            real.display()
        )));
    }
    Ok(real)
}

fn too_much(folder: &Path, app_data: &Path) -> bool {
    let in_git = folder.components().any(|c| c.as_os_str() == ".git");
    if folder.parent().is_none() || in_git {
        return true; // a whole drive, or the inside of a repository
    }
    let real = |p: &Path| Workspace::new(p).map(|w| w.root().to_path_buf()).ok();
    let from_env = |name: &str| std::env::var_os(name).map(PathBuf::from);
    // Neither these, nor anything in them, nor anything that holds them.
    let system = [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ];
    let private = system
        .into_iter()
        .filter_map(from_env)
        .chain([app_data.to_path_buf()])
        .filter_map(|p| real(&p))
        .any(|p| within(folder, &p) || within(&p, folder));
    // The home folder and the settings of other programs in it: folders
    // inside the home folder are what people have, so only what holds these.
    let home = ["USERPROFILE", "HOME"]
        .into_iter()
        .filter_map(from_env)
        .filter_map(|p| real(&p))
        .any(|home| {
            let hidden = folder.strip_prefix(&home).ok().and_then(|rest| {
                let first = rest.components().next()?;
                Some(first.as_os_str().to_string_lossy().starts_with('.'))
            });
            within(&home, folder) || hidden == Some(true)
        });
    let settings = ["APPDATA", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(from_env)
        .filter_map(|p| real(&p))
        .any(|p| within(&p, folder) || (within(folder, &p) && !in_temp(folder)));
    private || home || settings
}

/// Whether `path` is `folder` or in it, whatever the case of the letters.
fn within(path: &Path, folder: &Path) -> bool {
    let plain = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    path.starts_with(folder) || (cfg!(windows) && plain(path).starts_with(plain(folder)))
}

/// The temporary folder lies among the settings of other programs.
fn in_temp(folder: &Path) -> bool {
    Workspace::new(std::env::temp_dir())
        .is_ok_and(|t| folder != t.root() && within(folder, t.root()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_folder_made_for_it_is_taken() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let mine = dir.path().join("mine");
        std::fs::create_dir_all(data.join("workspaces")).unwrap();
        std::fs::create_dir(&mine).unwrap();
        let check = |p: &Path| checked(&p.to_string_lossy(), &data);
        assert!(check(&mine).is_ok());
        // The app's own files, what is in them and what holds them.
        assert!(check(&data).is_err());
        assert!(check(&data.join("workspaces")).is_err());
        assert!(check(dir.path()).is_err());
        assert!(check(&dir.path().join("missing")).is_err());
        assert!(checked("notes", &data).is_err());
        let drive = mine.ancestors().last().unwrap();
        assert!(check(drive).is_err());
        for name in ["USERPROFILE", "HOME", "SystemRoot", "APPDATA"] {
            if let Some(p) = std::env::var_os(name).map(PathBuf::from)
                && p.is_dir()
            {
                assert!(check(&p).is_err(), "{name}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_stands_for_where_it_leads() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir(&data).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&data, &link).unwrap();
        assert!(checked(&link.to_string_lossy(), &data).is_err());
    }
}
