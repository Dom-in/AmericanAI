//! Destructive git commands, after git's own global options and `-c alias.*`.

use super::*;

/// A long option as git accepts it: the full name or an unambiguous prefix
/// of at least `min` characters, optionally `=value`.
fn long(arg: &str, full: &str, min: usize) -> bool {
    let name = arg.split('=').next().unwrap_or(arg);
    name.len() >= min && full.starts_with(name)
}

/// A cluster of short options (`-fdx`) made only of `allowed` letters and
/// containing one of `wanted`.
fn cluster(arg: &str, allowed: &str, wanted: &str) -> bool {
    arg.len() >= 2
        && arg.starts_with('-')
        && !arg.starts_with("--")
        && arg[1..].chars().all(|c| allowed.contains(c))
        && arg[1..].chars().any(|c| wanted.contains(c))
}

pub(super) fn rules(
    c: &Command,
    args: &[Word],
    all: &[&str],
    depth: usize,
    aliases: &mut Aliases,
    out: &mut Vec<DestructiveFinding>,
) {
    // Global options before the subcommand, and aliases set with `-c`.
    let mut git_aliases: HashMap<String, String> = HashMap::new();
    let mut i = 0;
    while let Some(a) = args.get(i) {
        let t = a.text.as_str();
        if t == "-c" {
            if let Some((key, value)) = args.get(i + 1).and_then(|v| v.text.split_once('='))
                && let Some(alias) = key.to_lowercase().strip_prefix("alias.")
            {
                git_aliases.insert(alias.to_string(), value.to_string());
            }
            i += 2;
        } else if t == "-C"
            || ([
                "--git-dir",
                "--work-tree",
                "--namespace",
                "--exec-path",
                "--config-env",
            ]
            .contains(&t))
        {
            i += 2;
        } else if t.starts_with('-') {
            i += 1;
        } else {
            break;
        }
    }
    let Some(sub) = args.get(i) else {
        return;
    };
    let sub_name = sub.text.to_lowercase();
    if sub.dynamic {
        out.push(finding(DestructiveKind::Unreadable, all, vec![]));
        return;
    }
    // `-c alias.x=` first, as git does, then the repository config. A
    // config alias is used once per scan, so one that names itself ends.
    // git ignores an alias that shadows one of its own commands, so the
    // literal subcommand is still checked below: an alias only adds findings.
    let value = git_aliases
        .get(&sub_name)
        .cloned()
        .or_else(|| aliases.1.remove(&sub_name));
    if let Some(value) = value {
        let rest_words = joined(&args[i + 1..]);
        match value.strip_prefix('!') {
            // A shell alias runs its text in a shell.
            Some(shell) => scan_script(&format!("{shell} {rest_words}"), depth + 1, aliases, out),
            None => scan_script(
                &format!("git {value} {rest_words}"),
                depth + 1,
                aliases,
                out,
            ),
        }
    }
    let sub_args: Vec<String> = args[i + 1..].iter().map(|a| a.text.clone()).collect();
    let lower: Vec<String> = sub_args.iter().map(|a| a.to_lowercase()).collect();
    let positionals: Vec<String> = sub_args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .cloned()
        .collect();
    let whole = |kind| DestructiveFinding {
        whole_tree: true,
        ..finding(kind, all, vec![])
    };
    let everything = |p: &[String]| {
        p.iter()
            .any(|a| matches!(a.as_str(), "." | ":/" | "*" | ":/*"))
    };
    match sub_name.as_str() {
        "reset" if lower.iter().any(|a| long(a, "--hard", 3)) => {
            out.push(whole(DestructiveKind::DiscardChanges));
        }
        "clean" => {
            let force = lower
                .iter()
                .zip(&sub_args)
                .any(|(a, raw)| long(a, "--force", 3) || cluster(raw, "fdxXqie", "f"));
            let dry = lower
                .iter()
                .zip(&sub_args)
                .any(|(a, raw)| long(a, "--dry-run", 4) || cluster(raw, "fdxXqien", "n"));
            if force && !dry {
                out.push(whole(DestructiveKind::CleanUntracked));
            }
        }
        "push" => {
            let flagged = lower.iter().zip(&sub_args).any(|(a, raw)| {
                long(a, "--force", 4)
                    || long(a, "--force-with-lease", 4)
                    || long(a, "--force-if-includes", 4)
                    || long(a, "--mirror", 4)
                    || long(a, "--delete", 4)
                    || long(a, "--prune", 5)
                    || cluster(raw, "fdnqvu46", "fd")
            });
            // Refspecs come after the remote: `+main` forces, `:main` deletes.
            let refspec = positionals
                .iter()
                .skip(1)
                .any(|r| r.starts_with('+') || r.starts_with(':'));
            if flagged || refspec {
                out.push(finding(DestructiveKind::ForcePush, all, vec![]));
            }
        }
        "checkout" | "switch" => {
            let force = lower.iter().zip(&sub_args).any(|(a, raw)| {
                long(a, "--force", 4) || long(a, "--discard-changes", 4) || raw == "-f"
            });
            let after_dashes: Vec<String> = sub_args
                .iter()
                .skip_while(|a| *a != "--")
                .skip(1)
                .cloned()
                .collect();
            if force || everything(&positionals) {
                out.push(whole(DestructiveKind::DiscardChanges));
            } else if sub_name == "checkout" && !after_dashes.is_empty() {
                out.push(finding(DestructiveKind::DiscardChanges, all, after_dashes));
            }
        }
        "restore" => {
            let staged_only = lower.iter().any(|a| long(a, "--staged", 4) || a == "-s")
                && !lower.iter().any(|a| long(a, "--worktree", 3) || a == "-w");
            if !staged_only && !positionals.is_empty() {
                if everything(&positionals) {
                    out.push(whole(DestructiveKind::DiscardChanges));
                } else {
                    out.push(finding(DestructiveKind::DiscardChanges, all, positionals));
                }
            }
        }
        "stash"
            if positionals
                .first()
                .is_some_and(|p| p == "clear" || p == "drop") =>
        {
            out.push(finding(DestructiveKind::DiscardChanges, all, vec![]));
        }
        "rm" => {
            let recursive = sub_args.iter().any(|a| cluster(a, "rfnq", "r"));
            if recursive {
                out.push(finding(DestructiveKind::RecursiveDelete, all, positionals));
            } else if positionals.iter().any(|p| p.contains(['*', '?'])) || c.piped {
                out.push(finding(DestructiveKind::ManyFiles, all, positionals));
            }
        }
        _ => {}
    }
}
