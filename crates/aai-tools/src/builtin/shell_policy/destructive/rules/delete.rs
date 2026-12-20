//! `rm`, `Remove-Item` and the `cmd` deletion commands.

use super::*;

/// `rm`, `Remove-Item` and the `cmd` deletion commands.
pub(super) fn delete(
    name: &str,
    c: &Command,
    args: &[Word],
    lower: &[String],
    all: &[&str],
    out: &mut Vec<DestructiveFinding>,
) {
    // POSIX short-option clusters of rm (`-rf`, `-Rfv`); PowerShell's
    // `-Recurse` in any prefix; `cmd`'s `/s` (also joined: `/s/q`).
    let posix_recursive = |a: &str| {
        a.len() >= 2
            && a.starts_with('-')
            && !a.starts_with("--")
            && a[1..].chars().all(|ch| "firdv".contains(ch))
            && a[1..].contains('r')
    };
    let recursive = lower.iter().any(|a| {
        posix_recursive(a)
            || a == "--recursive"
            || (a.len() >= 2 && "-recurse".starts_with(a.split(':').next().unwrap_or(a)))
            || a.split('/').any(|part| part == "s") && a.starts_with('/')
    });
    let mut targets = Vec::new();
    let mut i = 0;
    let mut filtered = false;
    while i < args.len() {
        let a = lower[i].as_str();
        if matches!(
            a,
            "-filter" | "-include" | "-exclude" | "-credential" | "-stream"
        ) {
            filtered |= a != "-credential" && a != "-stream";
            i += 2;
            continue;
        }
        let switch = a.starts_with('/')
            && (2..=3).contains(&a.len())
            && a[1..].chars().all(|ch| ch.is_ascii_alphabetic());
        if !(a.starts_with('-') || switch) {
            targets.push(args[i].text.trim_end_matches(',').to_string());
        }
        i += 1;
    }
    let wildcard = targets.iter().any(|t| t.contains(['*', '?']));
    let kind = if recursive {
        DestructiveKind::RecursiveDelete
    } else if wildcard || filtered || (c.piped && targets.is_empty()) {
        DestructiveKind::ManyFiles
    } else {
        return;
    };
    // `rmdir` / `rd` without recursion only removes empty folders.
    if kind == DestructiveKind::ManyFiles && matches!(name, "rmdir" | "rd") && !wildcard {
        return;
    }
    out.push(finding(kind, all, targets));
}
