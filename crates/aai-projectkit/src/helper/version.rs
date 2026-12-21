//! Reading versions and telling how a helper app was installed.

use super::InstalledVia;
use crate::prereq::{at_least, version_in};
use std::path::Path;

/// The version in `--version` output, written the way winget writes it.
/// Git for Windows says `2.56.1.windows.2` where winget says `2.56.1.2`, and
/// `2.56.1.windows.1` where winget says `2.56.1`.
pub(super) fn installed_version(text: &str) -> Option<String> {
    let base = version_in(text)?;
    let build: Option<String> = text
        .split_once(&format!("{base}.windows."))
        .map(|(_, rest)| rest.chars().take_while(char::is_ascii_digit).collect())
        .filter(|n: &String| !n.is_empty() && n != "1");
    Some(match build {
        Some(n) => format!("{base}.{n}"),
        None => base,
    })
}

/// The newest version in `dotnet --list-sdks` that starts with `line`.
/// `None`: there is no such SDK.
pub(super) fn sdk_version(text: &str, line: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|v| v.starts_with(line) && v.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .reduce(|best, v| if at_least(best, v) { best } else { v })
        .map(str::to_string)
}

/// The newest version in `winget show --versions`: the first line under the
/// dashes. winget translates the words around it, so they are not read.
pub(super) fn published_version(output: &str) -> Option<String> {
    let mut lines = output
        .lines()
        .map(str::trim)
        .skip_while(|l| l.len() < 3 || !l.chars().all(|c| c == '-'));
    lines.next()?;
    let v = lines.find(|l| !l.is_empty())?;
    let plain = v.len() <= 40
        && v.starts_with(|c: char| c.is_ascii_digit())
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
    plain.then(|| v.to_string())
}

/// How the program at `path` got there, from where it is.
pub(super) fn installed_via(app_id: &str, path: &Path) -> InstalledVia {
    let p = path.to_string_lossy().to_lowercase().replace('\\', "/");
    if p.contains("/microsoft/winget/") {
        InstalledVia::Winget
    } else if p.contains("/npm/") || p.contains("/node_modules/") {
        InstalledVia::Npm
    } else if app_id == "claude-code" && p.contains("/.local/bin/") {
        InstalledVia::Publisher
    } else if app_id == "git" && p.contains("/appdata/local/programs/git/") {
        InstalledVia::User
    } else if app_id == "rust" && p.ends_with("cargo/bin/rustup.exe") {
        // rustup is per user wherever CARGO_HOME points.
        InstalledVia::User
    } else if app_id == "pwsh" && p.contains("/appdata/local/microsoft/windowsapps/") {
        InstalledVia::User
    } else if p.contains("/program files") {
        InstalledVia::AllUsers
    } else {
        InstalledVia::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_written_as_winget_writes_them() {
        for (text, want) in [
            ("git version 2.56.1.windows.2", "2.56.1.2"),
            ("git version 2.56.1.windows.1", "2.56.1"),
            ("2.1.351 (Claude Code)", "2.1.351"),
            ("codex-cli 0.179.0", "0.179.0"),
        ] {
            assert_eq!(installed_version(text).as_deref(), Some(want), "{text}");
        }
        assert_eq!(installed_version("not a version"), None);
    }

    /// The first text is winget v1.30.320 on 2026-12-20. The second has its
    /// words replaced, as a translated winget does.
    #[test]
    fn the_newest_published_version_is_under_the_dashes() {
        let en = "Found Git [Git.Git]\r\nVersion\r\n--------\r\n2.56.1.2\r\n2.56.1\r\n";
        let pl = "Znaleziono Git [Git.Git]\r\nWersja\r\n--------\r\n2.56.1.2\r\n";
        assert_eq!(published_version(en).as_deref(), Some("2.56.1.2"));
        assert_eq!(published_version(pl).as_deref(), Some("2.56.1.2"));
        for bad in [
            "",
            "No package found matching input criteria.",
            "Version\n-------\n",
            "Version\n-------\nnot a version",
        ] {
            assert_eq!(published_version(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_newest_sdk_of_the_line_counts() {
        let text = "6.0.428 [C:\\d\\sdk]\n8.0.99 [C:\\d\\sdk]\n8.0.428 [C:\\d\\sdk]\n10.0.100 [C:\\d\\sdk]\n";
        assert_eq!(sdk_version(text, "8.").as_deref(), Some("8.0.428"));
        assert_eq!(sdk_version("10.0.100 [x]", "8."), None);
        assert_eq!(sdk_version("", "8."), None);
    }

    #[test]
    fn the_folder_tells_how_it_was_installed() {
        use InstalledVia::*;
        for (app, path, want) in [
            (
                "claude-code",
                r"C:\Users\a\AppData\Local\Microsoft\WinGet\Links\claude.exe",
                Winget,
            ),
            (
                "claude-code",
                r"C:\Users\a\.local\bin\claude.exe",
                Publisher,
            ),
            ("codex", r"C:\Users\a\AppData\Roaming\npm\codex.cmd", Npm),
            ("git", r"C:\Program Files\Git\cmd\git.exe", AllUsers),
            (
                "git",
                r"C:\Users\a\AppData\Local\Programs\Git\cmd\git.exe",
                User,
            ),
            ("codex", r"D:\tools\codex.exe", Other),
            ("rust", r"D:\Rust\cargo\bin\rustup.exe", User),
            ("rust", r"C:\Users\a\.cargo\bin\rustup.exe", User),
            ("rust", r"C:\Users\a\scoop\shims\rustup.exe", Other),
            ("node", r"C:\Program Files\nodejs\node.exe", AllUsers),
            (
                "pwsh",
                r"C:\Users\a\AppData\Local\Microsoft\WindowsApps\pwsh.exe",
                User,
            ),
        ] {
            assert_eq!(installed_via(app, Path::new(path)), want, "{path}");
        }
    }
}
