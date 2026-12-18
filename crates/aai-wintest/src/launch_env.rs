//! The environment an application started by `app.launch` receives.
//!
//! The launched program may come from a repository the agent works on, so it
//! must not inherit the app's own environment: that environment can hold API
//! keys, tokens and cloud credentials. A child starts from a cleared
//! environment plus the small allow-list below; [`crate::LaunchSpec::env`] is
//! applied on top by the caller.

use std::ffi::{OsStr, OsString};

/// Variables copied from the parent as they are. None of them carries a
/// secret; they only locate the system, the user's folders and the CPU.
const ALLOWED: &[&str] = &[
    "SystemRoot",
    "windir",
    "SystemDrive",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "COMSPEC",
    "PATHEXT",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
];

/// Folders whose `PATH` entries are kept: the Windows directory and the
/// machine-wide program folders. Per-user tool folders are dropped.
const PATH_ROOTS: &[&str] = &["SystemRoot", "ProgramFiles", "ProgramFiles(x86)"];

/// The environment for a launched application, built from `parent` (the
/// app's own variables). Names are matched case-insensitively, as Windows does.
pub(crate) fn launch_env(
    parent: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    let parent: Vec<(OsString, OsString)> = parent.into_iter().collect();
    let lookup = |wanted: &str| {
        parent
            .iter()
            .find(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case(wanted))
    };
    let mut env: Vec<(OsString, OsString)> = ALLOWED
        .iter()
        .filter_map(|name| lookup(name))
        .cloned()
        .collect();

    let roots: Vec<String> = PATH_ROOTS
        .iter()
        .filter_map(|name| lookup(name))
        .map(|(_, v)| normalise(v))
        .filter(|root| !root.is_empty())
        .collect();
    if let Some((name, path)) = lookup("PATH") {
        let kept: Vec<&str> = path
            .to_str()
            .unwrap_or_default()
            .split(';')
            .filter(|entry| {
                let entry = normalise(OsStr::new(entry));
                roots
                    .iter()
                    .any(|root| entry == *root || entry.starts_with(&format!("{root}\\")))
            })
            .collect();
        if !kept.is_empty() {
            env.push((name.clone(), kept.join(";").into()));
        }
    }
    env
}

/// Lower-case, forward slashes turned into backslashes, no trailing slash,
/// no surrounding quotes.
fn normalise(path: &OsStr) -> String {
    path.to_string_lossy()
        .trim()
        .trim_matches('"')
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect()
    }

    fn get<'a>(env: &'a [(OsString, OsString)], name: &str) -> Option<&'a str> {
        env.iter()
            .find(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case(name))
            .and_then(|(_, v)| v.to_str())
    }

    #[test]
    fn secrets_and_unknown_variables_are_not_passed() {
        let env = launch_env(vars(&[
            ("ANTHROPIC_API_KEY", "sk-ant-secret"),
            ("GH_TOKEN", "ghp_secret"),
            ("AWS_SECRET_ACCESS_KEY", "aws"),
            ("RANDOM_SETTING", "x"),
            ("SystemRoot", "C:\\Windows"),
            ("TEMP", "C:\\Temp"),
        ]));
        assert_eq!(get(&env, "ANTHROPIC_API_KEY"), None);
        assert_eq!(get(&env, "GH_TOKEN"), None);
        assert_eq!(get(&env, "AWS_SECRET_ACCESS_KEY"), None);
        assert_eq!(get(&env, "RANDOM_SETTING"), None);
        assert_eq!(get(&env, "SystemRoot"), Some("C:\\Windows"));
        assert_eq!(get(&env, "TEMP"), Some("C:\\Temp"));
        assert_eq!(env.len(), 2);
    }

    #[test]
    fn allowed_names_match_case_insensitively_and_keep_their_spelling() {
        let env = launch_env(vars(&[
            ("SYSTEMROOT", "C:\\Windows"),
            ("windir", "C:\\Windows"),
        ]));
        assert_eq!(env.len(), 2);
        assert!(env.iter().any(|(k, _)| k == "SYSTEMROOT"));
    }

    #[test]
    fn path_keeps_only_system_and_program_folders() {
        let env = launch_env(vars(&[
            ("SystemRoot", "C:\\Windows"),
            ("ProgramFiles", "C:\\Program Files"),
            (
                "Path",
                "C:\\Windows\\system32;C:\\WINDOWS;C:\\Users\\me\\.cargo\\bin;\
                 \"C:\\Program Files\\Git\\cmd\";C:\\Windowsevil;D:\\tools;;",
            ),
        ]));
        assert_eq!(
            get(&env, "PATH"),
            Some("C:\\Windows\\system32;C:\\WINDOWS;\"C:\\Program Files\\Git\\cmd\"")
        );
    }

    #[test]
    fn path_is_omitted_when_nothing_system_remains() {
        let env = launch_env(vars(&[
            ("SystemRoot", "C:\\Windows"),
            ("PATH", "C:\\Users\\me\\bin;D:\\tools"),
        ]));
        assert_eq!(get(&env, "PATH"), None);
        // Without SystemRoot nothing counts as a system folder.
        let env = launch_env(vars(&[("PATH", "C:\\Windows\\system32")]));
        assert_eq!(get(&env, "PATH"), None);
    }
}
