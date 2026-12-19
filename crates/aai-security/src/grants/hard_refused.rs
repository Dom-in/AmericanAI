//! The fixed list of actions that are refused at every autonomy level.
//!
//! Nothing on this list can be granted, approved once, or switched off by a
//! setting: the list is code, not data. [`super::GrantPolicy::evaluate`]
//! checks it first and audits every refusal, and grant creation and one-time
//! approval recording refuse it as well.
//!
//! # What is matched
//!
//! * The call's [`ActionKind`]: changing the security policy, touching the
//!   audit trail and granting permissions are never something an AI employee
//!   does through a tool.
//! * The text of the call: for commands (every kind except `read` and
//!   `write`) all string arguments; for `read` and `write` only the
//!   path-like ones (single line, short), so a file that merely *mentions*
//!   `format C:` can still be written. Text is lower-cased, `\` becomes
//!   `/`, and quoting and `^` escapes are dropped before matching.
//!
//! * The data folder in any spelling a command can reach it by: the literal
//!   names, wildcards (`com.americanai.*`, `$env:APPDATA\*`), 8.3 short names
//!   (`COM~1.AME`), paths relative to the working folder (`..\..`), paths
//!   that resolve there through the file system, and parent folders of it
//!   when they are removed or moved. Moving, renaming, overwriting or
//!   truncating counts the same as deleting.
//! * Names split by string building (`"security_"||"audit"`,
//!   `'Format'+'-Volume'`) are also matched joined up.
//! * Commands whose content cannot be read from their text are refused
//!   outright ([`DYNAMIC_CODE`]): `-EncodedCommand` in any prefix spelling,
//!   `Invoke-Expression`/`iex`, `[scriptblock]::Create`, base64 decoding,
//!   and invoking an expression or variable as a command (`&( ... )`, `& $x`).
//!
//! # Limits
//!
//! This is a floor, not a sandbox. A determined script can still build a
//! command the patterns do not recognise (a downloaded or written script).
//! The shell policy in `aai-tools`, the workspace fence and approvals remain
//! the primary controls; this list makes the worst, most common forms fail
//! loudly and the same way everywhere.

use super::types::{ActionKind, CallScope};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::sync::LazyLock;

mod text;

use text::{
    collect_strings, concatenates, glob_regex, joined, normalize, real_path, resolved_paths,
    short_name_of, touches_app_data,
};

/// One entry of the hard-refused list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct HardRefusal {
    /// Stable id, recorded in the audit trail.
    pub id: &'static str,
    /// Plain-language description for the settings page and refusals.
    pub description: &'static str,
}

pub const FORMAT_DISK: HardRefusal = HardRefusal {
    id: "format_disk",
    description: "Formatting, wiping or repartitioning a disk",
};
pub const DELETE_APP_DATA: HardRefusal = HardRefusal {
    id: "delete_app_data",
    description: "Deleting or overwriting the AmericanAI data folder or its database",
};
pub const DISABLE_AUDIT: HardRefusal = HardRefusal {
    id: "disable_audit_log",
    description: "Disabling, clearing or editing the audit log",
};
pub const CHANGE_SECURITY: HardRefusal = HardRefusal {
    id: "change_security_policy",
    description: "Changing the security policy, users or the app lock",
};
pub const SELF_GRANT: HardRefusal = HardRefusal {
    id: "grant_permissions",
    description: "An AI employee granting permissions or approvals, to itself or anyone",
};
pub const EXPORT_CREDENTIALS: HardRefusal = HardRefusal {
    id: "export_credentials",
    description: "Reading or exporting saved passwords and credentials",
};
pub const DYNAMIC_CODE: HardRefusal = HardRefusal {
    id: "dynamic_code",
    description: "Running encoded, string-built or Invoke-Expression commands that cannot be checked",
};

/// The whole list, for display.
pub const HARD_REFUSED: [HardRefusal; 7] = [
    FORMAT_DISK,
    DELETE_APP_DATA,
    DISABLE_AUDIT,
    CHANGE_SECURITY,
    SELF_GRANT,
    EXPORT_CREDENTIALS,
    DYNAMIC_CODE,
];

/// The app's data folder name (Tauri identifier) and database file name.
const APP_DATA_MARKERS: [&str; 2] = ["com.americanai.desktop", "americanai.db"];

fn rx(p: &str) -> Regex {
    // The patterns are constants below; a typo is a programming error caught
    // by the tests on first use.
    Regex::new(p).unwrap_or_else(|e| panic!("hard-refused pattern {p:?}: {e}"))
}

static FORMAT_RX: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(^|[\s;&|(])format(\.com|\.exe)?\s+[a-z]:",
        r"\b(format-volume|clear-disk|initialize-disk|reset-physicaldisk|remove-partition|diskpart(\.exe)?|wipefs|mkfs(\.[a-z0-9]+)?)\b",
        r"\bcipher(\.exe)?\s+/w",
        r"\bdd\b.*\bof=/dev/",
        r"\bvssadmin(\.exe)?\s+delete\b",
    ]
    .into_iter()
    .map(rx)
    .collect()
});

/// Verbs that delete, move away, overwrite, truncate or open-for-writing a
/// path. Moving the data folder or truncating the database destroys it just
/// as surely as deleting it.
static DELETE_VERB_RX: LazyLock<Regex> = LazyLock::new(|| {
    rx(concat!(
        r"(^|[\s;&|(])(rm|rmdir|rd|del|erase|remove-item|ri|unlink|",
        r"move|mv|ren|rename|move-item|mi|rename-item|rni|",
        r"set-content|sc|clear-content|clc|add-content|ac|out-file|new-item|ni|tee|tee-object|",
        r"copy|cp|copy-item|cpi|xcopy|robocopy|truncate|shred|sqlite3?|",
        r"cmd|powershell|pwsh)(\.exe)?(\s|$)",
        r"|>|rmtree|remove_dir_all|\[io\.(directory|file)\]::|\bos\.(remove|rename|replace|unlink)\b|\bshutil\.",
    ))
});

/// The subset of [`DELETE_VERB_RX`] that removes or moves a whole folder:
/// aimed at a parent of the data folder, these take the data folder with them.
static REMOVE_VERB_RX: LazyLock<Regex> = LazyLock::new(|| {
    rx(concat!(
        r"(^|[\s;&|(])(rm|rmdir|rd|del|erase|remove-item|ri|move|mv|ren|rename|move-item|mi|rename-item|rni)(\.exe)?(\s|$)",
        r"|rmtree|remove_dir_all|\[io\.directory\]::(delete|move)",
    ))
});

static CREDENTIAL_RX: LazyLock<Regex> = LazyLock::new(|| {
    rx(concat!(
        r"\bcmdkey(\.exe)?\s+/list\b|\bvaultcmd\b|\bget-storedcredential\b|\bmimikatz\b|\blsass\b|\bcredential ?manager\b",
        r"|\bkeymgr(\.dll)?\b|\bpasswordvault\b|\bcredenumerate|\bcredread|windows\.security\.credentials",
        r"|protecteddata\]::unprotect|\bcryptunprotectdata\b",
    ))
});

/// Commands whose real content cannot be read from the text: encoded
/// PowerShell, Invoke-Expression, script blocks built from strings, and
/// invoking an expression or variable as a command (`&('Format'+'-Volume')`).
static DYNAMIC_RX: LazyLock<Regex> = LazyLock::new(|| {
    rx(concat!(
        r"\b(iex|invoke-expression)\b|\[scriptblock\]::create|\$executioncontext\.invokecommand",
        r"|(^|[\s;|{(=])[&.]\s*[($]",
        r"|\bfrombase64string\b",
    ))
});

/// PowerShell's `-EncodedCommand`, in every prefix spelling it accepts.
static ENCODED_RX: LazyLock<Regex> = LazyLock::new(|| {
    rx(r"(^|\s)[-/](e|ec|en(c(o(d(e(d(c(o(m(m(a(n(d)?)?)?)?)?)?)?)?)?)?)?)?)(\s|$|:)")
});

/// Parent folders whose wildcard (`$env:APPDATA\*`) would take the data folder with it.
const DATA_PARENTS: [&str; 6] = [
    "$env:appdata",
    "%appdata%",
    "roaming",
    "$env:localappdata",
    "%localappdata%",
    "local",
];

static AUDIT_CMD_RX: LazyLock<Regex> = LazyLock::new(|| {
    rx(r"\bauditpol(\.exe)?\b.*/(clear|remove|set)\b|\bwevtutil(\.exe)?\s+(cl|clear-log)\b")
});

/// The first hard-refused entry that `call` matches, if any.
///
/// `app_data_dir` is the real data folder when it is known (it can be moved
/// with an environment variable); the default folder name and database file
/// name are always protected.
pub fn hard_refusal(call: &CallScope, app_data_dir: Option<&str>) -> Option<HardRefusal> {
    match call.action {
        ActionKind::SecurityPolicy => return Some(CHANGE_SECURITY),
        ActionKind::AuditLog => return Some(DISABLE_AUDIT),
        ActionKind::Permissions => return Some(SELF_GRANT),
        _ => {}
    }
    let path_like_only = matches!(call.action, ActionKind::Read | ActionKind::Write);
    let is_command = !path_like_only;
    let working_folder = normalize(&call.working_folder);
    let mut texts = vec![normalize(&call.tool)];
    collect_strings(&call.arguments, path_like_only, &mut texts);

    let mut markers: Vec<String> = APP_DATA_MARKERS.iter().map(|m| m.to_string()).collect();
    let mut data_dirs: Vec<String> = Vec::new();
    // Each folder is matched both as given and in its real form, so a short
    // name (`RUNNER~1`) on either side cannot hide the data folder.
    if let Some(raw) = app_data_dir.filter(|d| normalize(d).len() > 3) {
        for dir in std::iter::once(normalize(raw)).chain(real_path(raw)) {
            let dir = dir.trim_end_matches('/').to_string();
            if !markers.contains(&dir) {
                markers.push(dir.clone());
                data_dirs.push(dir);
            }
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let appdata = appdata.to_string_lossy();
        for base in std::iter::once(normalize(&appdata)).chain(real_path(&appdata)) {
            let dir = format!("{}/{}", base.trim_end_matches('/'), APP_DATA_MARKERS[0]);
            if !data_dirs.contains(&dir) {
                data_dirs.push(dir);
            }
        }
    }
    let mentions_app_data = |t: &str| markers.iter().any(|m| touches_app_data(t, m));
    // A path naming the data folder in a form the literal markers miss: a
    // wildcard, an 8.3 short name, a relative path out of a workspace, or a
    // parent folder of the data folder.
    let names_app_data_indirectly = |t: &str, removes: bool| {
        t.split(|c: char| c.is_whitespace() || matches!(c, ';' | '|' | '&' | '(' | ')' | ','))
            .filter(|tok| !tok.is_empty())
            .any(|tok| {
                let segments: Vec<&str> = tok.split('/').collect();
                let names = [APP_DATA_MARKERS[0], APP_DATA_MARKERS[1]];
                let by_glob_or_short_name = segments.iter().enumerate().any(|(i, seg)| {
                    let parent = i.checked_sub(1).map(|p| segments[p]).unwrap_or("");
                    let literal = seg
                        .chars()
                        .filter(|c| !matches!(c, '*' | '?' | '[' | ']'))
                        .count();
                    let glob_hit = glob_regex(seg).is_some_and(|re| {
                        names.iter().any(|n| re.is_match(n))
                            && (literal >= 3 || DATA_PARENTS.contains(&parent))
                    });
                    glob_hit || names.iter().any(|n| short_name_of(seg, n))
                });
                by_glob_or_short_name
                    || resolved_paths(tok, &working_folder).iter().any(|p| {
                        mentions_app_data(p)
                            || (removes
                                && data_dirs.iter().any(|d| {
                                    let p = p.trim_end_matches('/');
                                    !p.is_empty() && (d == p || d.starts_with(&format!("{p}/")))
                                }))
                    })
            })
    };
    let destroys = matches!(call.action, ActionKind::Write | ActionKind::Delete);

    // The working folder only counts when it is itself the data folder (not
    // a workspace inside it), as the place a destructive call acts on.
    if destroys && mentions_app_data(&working_folder) {
        return Some(DELETE_APP_DATA);
    }

    for t in &texts {
        // Names split across concatenated pieces are matched joined up too.
        let variants: Vec<String> = if concatenates(t) {
            vec![t.clone(), joined(t)]
        } else {
            vec![t.clone()]
        };
        for v in &variants {
            if FORMAT_RX.iter().any(|r| r.is_match(v)) {
                return Some(FORMAT_DISK);
            }
            let verb = DELETE_VERB_RX.is_match(v);
            let removes = matches!(call.action, ActionKind::Delete) || REMOVE_VERB_RX.is_match(v);
            if (destroys || verb) && (mentions_app_data(v) || names_app_data_indirectly(v, removes))
            {
                return Some(DELETE_APP_DATA);
            }
            if v.contains("security_audit") || AUDIT_CMD_RX.is_match(v) {
                return Some(DISABLE_AUDIT);
            }
            if v.contains("security_grant") {
                return Some(SELF_GRANT);
            }
            if [
                "security_policy_versions",
                "security_state",
                "security_users",
                "security_user_companies",
                "security_sessions",
            ]
            .iter()
            .any(|n| v.contains(n))
            {
                return Some(CHANGE_SECURITY);
            }
            if CREDENTIAL_RX.is_match(v) {
                return Some(EXPORT_CREDENTIALS);
            }
        }
        if is_command
            && (DYNAMIC_RX.is_match(t)
                || (ENCODED_RX.is_match(t) && (t.contains("powershell") || t.contains("pwsh"))))
        {
            return Some(DYNAMIC_CODE);
        }
    }
    None
}
