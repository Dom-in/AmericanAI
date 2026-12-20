//! PATH after an install. winget updates the machine and user PATH in the
//! registry for new processes; this process still has the PATH it started
//! with, so a just-installed tool would not be found by the verify probe.
//! Before verifying, PATH is re-read from the registry with the fixed
//! `reg.exe query` of the two documented Environment keys.

/// The registry keys that hold PATH, machine first (Windows' own order).
#[cfg(windows)]
const KEYS: [&str; 2] = [
    r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
    r"HKCU\Environment",
];

/// `Path    REG_EXPAND_SZ    C:\a;%USERPROFILE%\b` -> the value.
pub(crate) fn parse_reg_path(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let name = parts.next()?;
        let kind = parts.next()?;
        if !name.eq_ignore_ascii_case("path") || !kind.starts_with("REG_") {
            return None;
        }
        let at = line.find(kind)? + kind.len();
        Some(line[at..].trim().to_string())
    })
}

/// Expand `%NAME%` with `lookup`; unknown names stay as written.
pub(crate) fn expand(value: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match lookup(name) {
                    Some(v) => out.push_str(&v),
                    None => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Registry entries first, then the entries this process already had that
/// the registry does not list. No duplicates (case-insensitive, as Windows).
pub(crate) fn merge(registry: &[String], current: &str) -> String {
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<&str> = Vec::new();
    let all = registry
        .iter()
        .flat_map(|r| r.split(';'))
        .chain(current.split(';'));
    for entry in all {
        let e = entry.trim();
        if e.is_empty() {
            continue;
        }
        let key = e.trim_end_matches('\\').to_ascii_lowercase();
        if !seen.contains(&key) {
            seen.push(key);
            out.push(e);
        }
    }
    out.join(";")
}

/// Re-read PATH from the registry and use it for this process. Returns
/// whether PATH changed. Off Windows there is nothing to refresh.
pub(crate) async fn refresh_path() -> Result<bool, String> {
    #[cfg(windows)]
    {
        tokio::task::spawn_blocking(refresh_blocking)
            .await
            .map_err(|e| format!("the PATH refresh did not finish: {e}"))?
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}

#[cfg(windows)]
fn refresh_blocking() -> Result<bool, String> {
    let root = std::env::var_os("SystemRoot").ok_or("SystemRoot is not set")?;
    let reg = std::path::Path::new(&root).join("System32").join("reg.exe");
    let mut values = Vec::new();
    for key in KEYS {
        let out = std::process::Command::new(&reg)
            .args(["query", key, "/v", "Path"])
            .current_dir(std::env::temp_dir())
            .output()
            .map_err(|e| format!("reg.exe could not be run: {e}"))?;
        // A user without a PATH of their own has no HKCU value: not an error.
        if out.status.success()
            && let Some(v) = parse_reg_path(&String::from_utf8_lossy(&out.stdout))
        {
            values.push(expand(&v, &|n| std::env::var(n).ok()));
        }
    }
    if values.is_empty() {
        return Err("PATH could not be read from the registry".into());
    }
    let current = std::env::var("PATH").unwrap_or_default();
    let fresh = merge(&values, &current);
    if fresh == current {
        return Ok(false);
    }
    // SAFETY: on Windows `set_var` is always safe, also in multi-threaded
    // programs (the process environment block is guarded by the OS; see the
    // `std::env::set_var` documentation).
    unsafe { std::env::set_var("PATH", &fresh) };
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_path_value_of_reg_query() {
        let out = "\r\nHKEY_CURRENT_USER\\Environment\r\n    Path    REG_EXPAND_SZ    %USERPROFILE%\\.cargo\\bin;C:\\Tools\r\n\r\n";
        assert_eq!(
            parse_reg_path(out).as_deref(),
            Some("%USERPROFILE%\\.cargo\\bin;C:\\Tools")
        );
        assert_eq!(parse_reg_path("ERROR: not found"), None);
    }

    #[test]
    fn expands_known_variables_only() {
        let look = |n: &str| (n == "USERPROFILE").then(|| "C:\\Users\\a".to_string());
        assert_eq!(
            expand("%USERPROFILE%\\bin;%NOPE%;50%", &look),
            "C:\\Users\\a\\bin;%NOPE%;50%"
        );
    }

    #[test]
    fn merge_puts_registry_first_and_keeps_old_entries_once() {
        let reg = vec!["C:\\Windows;C:\\New\\".to_string()];
        assert_eq!(
            merge(&reg, "c:\\windows;C:\\Old;C:\\new"),
            "C:\\Windows;C:\\New\\;C:\\Old"
        );
    }
}
