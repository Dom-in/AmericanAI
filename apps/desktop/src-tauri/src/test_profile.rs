//! The `test-profile` build: for trying the app on a computer where the real
//! one is installed, without reading or changing anything of it.
//!
//! The folder in `AMERICANAI_TEST_PROFILE` is required. Data, logs and the
//! browser profile of both windows live in it; secrets stay in memory; nothing
//! looks for updates, for programs such as Claude Code, or for Discord (those
//! parts are in the crates, behind the same feature).
//!
//! It is a cargo feature and not a setting, so a released program has no
//! switch that moves where secrets go. The module is also compiled for tests,
//! so that the rules below are checked without the feature.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[cfg(all(feature = "test-profile", not(debug_assertions)))]
compile_error!("test-profile is for debug builds only; a release must never contain it");

#[cfg(feature = "test-profile")]
const FOLDER_ENV: &str = "AMERICANAI_TEST_PROFILE";

/// The two folders of a test profile, both inside the one that was given.
#[derive(Debug, PartialEq, Eq)]
pub struct TestProfile {
    pub data: PathBuf,
    pub browser: PathBuf,
}

/// Why this program must not start, or where it may keep its files.
///
/// `real` are the folders of the installed app. A folder is refused when it is
/// one of them, inside one, or contains one, also by way of a link.
pub fn check(folder: Option<OsString>, real: &[PathBuf]) -> Result<TestProfile, String> {
    let folder = folder
        .filter(|f| !f.is_empty())
        .map(PathBuf::from)
        .ok_or("this is a test build: set AMERICANAI_TEST_PROFILE to an existing folder")?;
    if !folder.is_absolute() {
        return Err("the test profile must be a full path".into());
    }
    // A share, even \\localhost\C$, is another spelling of a local folder
    // that the checks below cannot compare.
    local_drive(&folder)?;
    if !folder.is_dir() {
        return Err("the test profile folder does not exist".into());
    }
    let real: Vec<PathBuf> = real.iter().map(|r| resolved(r)).collect::<Result<_, _>>()?;
    let refuse_real = |path: &Path| {
        let path = resolved(path)?;
        // Also after links: one may lead to a share or a mapped network drive.
        local_drive(&path)?;
        if real
            .iter()
            .any(|r| path.starts_with(r) || r.starts_with(&path))
        {
            return Err("the test profile overlaps a folder of the installed app".to_string());
        }
        Ok(())
    };
    refuse_real(&folder)?;
    let profile = TestProfile {
        data: folder.join("data"),
        browser: folder.join("browser"),
    };
    // They can exist already, as links to somewhere else.
    refuse_real(&profile.data)?;
    refuse_real(&profile.browser)?;
    Ok(profile)
}

/// On Windows, only a path that starts with a drive letter, like `D:\`.
fn local_drive(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let on_a_drive = matches!(
            path.components().next(),
            Some(Component::Prefix(p))
                if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        );
        if !on_a_drive {
            return Err("the test profile must be on a local drive, like D:\\test".into());
        }
    }
    let _ = path;
    Ok(())
}

/// The real place of `path`, in one spelling. What does not exist yet is added
/// to the nearest folder that does.
fn resolved(path: &Path) -> Result<PathBuf, String> {
    let mut missing = Vec::new();
    let mut at = path;
    loop {
        // A link whose target is gone exists, but cannot be resolved: refuse.
        if at.symlink_metadata().is_ok() {
            let found = at
                .canonicalize()
                .map_err(|e| format!("a folder could not be checked: {e}"))?;
            let whole = missing.iter().rev().fold(found, |p, name| p.join(name));
            let text = whole.to_string_lossy();
            return Ok(PathBuf::from(if cfg!(windows) {
                text.to_lowercase()
            } else {
                text.into_owned()
            }));
        }
        let (Some(parent), Some(name)) = (at.parent(), at.file_name()) else {
            return Err("a folder could not be checked: its drive is not there".into());
        };
        missing.push(name);
        at = parent;
    }
}

/// Where the installed app keeps its data, its browser profile and itself.
fn real_folders(
    identifier: &str,
    env: impl Fn(&str) -> Option<OsString>,
) -> Result<Vec<PathBuf>, String> {
    let base = |name: &str| {
        env(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| format!("{name} is not set, so the real folders are not known"))
    };
    let local = base("LOCALAPPDATA")?;
    let mut real = vec![
        base("APPDATA")?.join(identifier),
        local.join(identifier),
        // Where the installer puts the app; versions before 0.1.5 used the old name.
        local.join("RivoBot"),
        local.join("AmericanAI"), // rebrand:keep: install folder of 0.1.4 and older
    ];
    // Somebody may keep the real data elsewhere.
    real.extend(
        env(crate::DATA_DIR_ENV)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
    );
    Ok(real)
}

#[cfg(feature = "test-profile")]
mod active {
    use super::*;
    use std::sync::OnceLock;
    use tauri::{Manager, Runtime, WebviewWindowBuilder};

    static CURRENT: OnceLock<TestProfile> = OnceLock::new();

    /// First thing in the program: refuse, or remember the folders. Returns what
    /// the "one running app" name is made from, so it is never the real app's.
    pub fn start(identifier: &str) -> String {
        let checked = real_folders(identifier, |name| std::env::var_os(name))
            .and_then(|real| check(std::env::var_os(FOLDER_ENV), &real));
        match checked {
            Ok(profile) => {
                let name = format!("test-profile:{}", profile.data.display());
                CURRENT.get_or_init(|| profile);
                name
            }
            Err(reason) => {
                eprintln!("RivoBot did not start: {reason}.");
                std::process::exit(2);
            }
        }
    }

    pub fn current() -> &'static TestProfile {
        CURRENT.get().expect("test_profile::start runs first")
    }

    /// Last step before a window is built: its own browser profile and a title
    /// that cannot be mistaken for the real app.
    pub fn mark<'a, R: Runtime, M: Manager<R>>(
        window: WebviewWindowBuilder<'a, R, M>,
    ) -> WebviewWindowBuilder<'a, R, M> {
        window
            .title("RivoBot (test profile)")
            .data_directory(current().browser.clone())
    }
}
#[cfg(feature = "test-profile")]
pub use active::{current, mark, start};

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own, removed at the end.
    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("aai-test-profile-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn make(&self, name: &str) -> PathBuf {
            let dir = self.0.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn ask(folder: &Path, real: &[PathBuf]) -> Result<TestProfile, String> {
        check(Some(folder.as_os_str().to_owned()), real)
    }

    #[test]
    fn a_folder_is_required_and_must_exist() {
        let t = Temp::new("required");
        assert!(check(None, &[]).is_err());
        assert!(check(Some("".into()), &[]).is_err());
        assert!(check(Some("relative".into()), &[]).is_err());
        assert!(ask(&t.0.join("not-there"), &[]).is_err());
        std::fs::write(t.0.join("file"), "x").unwrap();
        assert!(ask(&t.0.join("file"), &[]).is_err());
    }

    #[test]
    fn everything_stays_inside_the_folder_given() {
        let t = Temp::new("inside");
        let folder = t.make("profile");
        let profile = ask(&folder, &[t.0.join("real")]).unwrap();
        assert_eq!(profile.data, folder.join("data"));
        assert_eq!(profile.browser, folder.join("browser"));
    }

    #[test]
    fn the_real_folders_are_refused_from_every_side() {
        let t = Temp::new("real");
        let real = t.make("Roaming/com.example");
        let inside = t.make("Roaming/com.example/sub");
        let list = [real.clone()];
        for folder in [
            &real,
            &inside,
            &t.0.join("Roaming"),
            &real.join("../com.example/sub"),
        ] {
            assert!(ask(folder, &list).is_err(), "{}", folder.display());
        }
        // A neighbour with a similar name is fine.
        assert!(ask(&t.make("Roaming/com.example.test"), &list).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn shares_are_refused_even_when_they_are_this_computer() {
        let t = Temp::new("shares");
        let drive = t.0.to_string_lossy().chars().next().unwrap();
        let rest = &t.0.to_string_lossy()[2..];
        for share in [
            format!(r"\\localhost\{drive}${rest}"),
            format!(r"\\127.0.0.1\{drive}${rest}"),
            format!(r"\\?\UNC\localhost\{drive}${rest}"),
            r"\\server\share\folder".to_string(),
        ] {
            let refused = ask(Path::new(&share), &[]).unwrap_err();
            assert!(refused.contains("local drive"), "{share}: {refused}");
        }
        // The same folder by its drive letter is fine.
        assert!(ask(&t.0, &[]).is_ok());
    }

    #[test]
    fn a_real_folder_that_does_not_exist_yet_is_refused_too() {
        let t = Temp::new("absent");
        assert!(ask(&t.0, &[t.0.join("later/com.example")]).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn spelling_and_links_do_not_get_around_the_rule() {
        let t = Temp::new("links");
        let real = t.make("com.example");
        let list = std::slice::from_ref(&real);
        let shouting = PathBuf::from(real.to_string_lossy().to_uppercase());
        assert!(ask(&shouting, list).is_err());
        let junction = |link: &Path| {
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(&real)
                .output()
                .unwrap();
            assert!(made.status.success());
        };
        let link = t.0.join("link");
        junction(&link);
        assert!(ask(&link, list).is_err());
        let folder = t.make("profile");
        junction(&folder.join("data"));
        assert!(ask(&folder, list).is_err());
        // Remove the links themselves, not what they point to.
        std::fs::remove_dir(&link).unwrap();
        std::fs::remove_dir(folder.join("data")).unwrap();
    }

    #[test]
    fn the_real_folders_must_be_known() {
        let full = |name: &str| Some(OsString::from(format!("/base/{name}")));
        let real = real_folders("com.example", full).unwrap();
        assert_eq!(real.len(), 5);
        assert_eq!(real[0], Path::new("/base/APPDATA").join("com.example"));
        assert_eq!(real[1], Path::new("/base/LOCALAPPDATA").join("com.example"));
        // The install folder under both names: RivoBot was called AmericanAI before 0.1.5.
        assert_eq!(real[2], Path::new("/base/LOCALAPPDATA").join("RivoBot"));
        assert_eq!(real[3], Path::new("/base/LOCALAPPDATA").join("AmericanAI")); // rebrand:keep
        for missing in ["APPDATA", "LOCALAPPDATA"] {
            assert!(real_folders("x", |n| full(n).filter(|_| n != missing)).is_err());
        }
    }

    /// Nothing that builds the program for people may name the feature.
    #[test]
    fn no_normal_build_turns_the_feature_on() {
        for (file, text) in [
            (
                "release.yml",
                include_str!("../../../../.github/workflows/release.yml"),
            ),
            (
                "release-build.ps1",
                include_str!("../../../../scripts/release-build.ps1"),
            ),
            ("package.json", include_str!("../../package.json")),
            ("tauri.conf.json", include_str!("../tauri.conf.json")),
        ] {
            for word in ["test-profile", "test_profile", "all-features"] {
                assert!(!text.contains(word), "{file} contains {word}");
            }
        }
        let manifest = include_str!("../Cargo.toml");
        assert!(
            !manifest
                .lines()
                .any(|l| l.trim_start().starts_with("default ="))
        );
        let naming = manifest
            .lines()
            .filter(|l| !l.trim_start().starts_with('#') && l.contains("test-profile"));
        assert_eq!(naming.count(), 1, "only the feature itself");
    }
}
