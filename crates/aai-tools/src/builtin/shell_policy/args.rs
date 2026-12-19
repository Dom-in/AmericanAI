//! Argument and program-name helpers shared by the classifier.

/// `cargo`, `Cargo.EXE`, `python3.cmd` -> lowercase name without extension.
/// Explicit paths (`C:\x\python.exe`, `./cargo`) are not normalised: they are
/// never routine.
pub fn normalise_program(program: &str) -> Option<String> {
    if program.is_empty() || program.contains(['/', '\\', ':']) {
        return None;
    }
    let lower = program.to_lowercase();
    let lower = lower.trim_end_matches(['.', ' ']);
    let stem = [".exe", ".cmd", ".bat", ".com", ".ps1"]
        .iter()
        .find_map(|ext| lower.strip_suffix(ext))
        .unwrap_or(lower);
    Some(stem.to_string())
}

/// Broad match used for flags that escalate a call: case-insensitive,
/// `--flag=value`, and for short flags (`-c`) the joined form (`-cprint(1)`).
pub(super) fn flag_hits(arg: &str, flag: &str) -> bool {
    let arg = arg.to_lowercase();
    let flag = flag.to_lowercase();
    if arg == flag {
        return true;
    }
    if let Some(rest) = arg.strip_prefix(&flag)
        && rest.starts_with('=')
    {
        return true;
    }
    let is_short = flag.len() == 2 && flag.starts_with('-') && !flag.starts_with("--");
    is_short && arg.starts_with(&flag) && !arg.starts_with("--")
}

/// Narrow match used for allow-lists: exactly the flag, or `flag=value`.
pub(super) fn flag_is(arg: &str, flag: &str) -> bool {
    let arg = arg.to_lowercase();
    let flag = flag.to_lowercase();
    arg == flag
        || arg
            .strip_prefix(&flag)
            .is_some_and(|rest| rest.starts_with('='))
}

/// Whether an argument names a location outside the workspace: an absolute
/// or drive path, a UNC path, a home-relative path or a `..` segment, either
/// on its own, as a `--flag=value` value, or joined to a short flag (`-oC:\x`).
pub fn points_outside(arg: &str) -> bool {
    let mut candidates = vec![arg];
    if let Some((_, value)) = arg.split_once('=') {
        candidates.push(value);
    }
    if arg.starts_with('-')
        && !arg.starts_with("--")
        && let Some(rest) = arg.get(2..)
    {
        candidates.push(rest);
    }
    candidates.into_iter().any(|c| {
        let b = c.as_bytes();
        c.starts_with(['/', '\\', '~'])
            || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
            // Windows ignores trailing spaces, so `.. ` is a parent reference too.
            || c.split(['/', '\\']).any(|seg| seg.trim_end_matches(' ') == "..")
    })
}

/// A rustup `+toolchain` selector that names a toolchain rather than a path.
pub(super) fn plain_toolchain_name(arg: &str) -> bool {
    let Some(name) = arg.strip_prefix('+') else {
        return false;
    };
    let starts_ok = ["stable", "beta", "nightly"]
        .iter()
        .any(|c| name.starts_with(c))
        || name.starts_with(|c: char| c.is_ascii_digit());
    starts_ok
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
}

pub(super) fn is_python(name: &str) -> bool {
    matches!(name, "python" | "python3" | "py" | "pythonw")
        || name
            .strip_prefix("python3.")
            .is_some_and(|v| v.chars().all(|c| c.is_ascii_digit()))
}

/// Inline code (`-c`, also combined as `-Ic` / joined as `-cprint(1)`) or a
/// pip module (`-m pip`, `-mpip`, `-Im pip`) anywhere in the interpreter
/// options of a Python call.
pub(super) fn python_elevation(args: &[String]) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" || !arg.starts_with('-') || arg == "-" {
            return None; // the script (or stdin) - the options are over
        }
        if arg.starts_with("--") {
            i += 1;
            continue;
        }
        let letters: Vec<char> = arg.chars().skip(1).collect();
        for (pos, letter) in letters.iter().enumerate() {
            match letter {
                'c' => return Some(format!("inline Python code `{arg}`")),
                'm' => {
                    let joined: String = letters[pos + 1..].iter().collect();
                    let module = if joined.is_empty() {
                        args.get(i + 1).cloned().unwrap_or_default()
                    } else {
                        joined
                    };
                    let root = module.to_lowercase();
                    let root = root.split('.').next().unwrap_or_default();
                    if matches!(root, "pip" | "pip3" | "ensurepip" | "pipx" | "uv") {
                        return Some(format!("`-m {module}` installs packages"));
                    }
                    return None; // `-m module`: the module and its arguments follow
                }
                // These take a value: joined, or the next argument.
                'W' | 'X' => {
                    if pos + 1 == letters.len() {
                        i += 1;
                    }
                    break;
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}
