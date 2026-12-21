//! Source test: every Tauri command asks who is signed in.
//!
//! A command passes when its body (or a helper of this crate it calls with
//! the state) does one of [`MARKERS`] and keeps the answer ([`kept`]). The
//! few that must work with nobody signed in are in [`ALLOWED`], each with
//! its reason. The test also fails
//! when an allowed command starts asking, so the list stays short and true.

/// What counts as asking for the signed-in person. Each either refuses with
/// no session or authorises the session's actor.
const MARKERS: &[&str] = &[
    ".owner.current()",
    ".reading(",
    ".changing(",
    ".app_action(",
    ".signed_in()",
];

/// Commands that work with nobody signed in, by name, with the reason.
const ALLOWED: &[(&str, &str)] = &[
    // Signing in itself: these are what the lock screen calls.
    (
        "session_state",
        "the lock screen asks whether to show itself",
    ),
    ("session_unlock", "signs in"),
    ("session_recover", "signs in with a recovery code"),
    ("session_lock", "locking must always work"),
    (
        "session_reauthenticate",
        "checks the passphrase of the session it renews",
    ),
    ("lock_enable", "checks the passphrase it is given"),
    ("lock_disable", "checks the passphrase it is given"),
    // Stopping must always work, and the stop's state must always show.
    (
        "emergency_stop_get",
        "the stop button shows on every screen",
    ),
    (
        "chat_cancel",
        "stops a reply in progress; stopping must always work",
    ),
    (
        "ownerlink_pause",
        "pauses phone approvals; stopping must always work",
    ),
    (
        "discord_bot_pause",
        "pauses the Discord bot; stopping must always work",
    ),
    // Start-up and the window, before anyone can sign in.
    ("startup_ready", "the window reports it has drawn"),
    ("safe_mode_active", "the start screen asks before sign-in"),
    (
        "safe_mode_leave",
        "chosen on the safe-mode screen, before sign-in",
    ),
    (
        "lifecycle_status",
        "the tray and close dialog, also while locked",
    ),
    (
        "lifecycle_texts_set",
        "tray menu wording in the UI language",
    ),
    (
        "notify_focus",
        "the screen now open, for toasts; reads nothing",
    ),
    (
        "system_info",
        "version and data-folder sizes for the About box and error reports",
    ),
    (
        "update_status",
        "the update banner, also on the lock screen",
    ),
    (
        "update_check",
        "asks the update server; installing needs settings.change",
    ),
    (
        "update_download",
        "downloads only; installing needs settings.change",
    ),
    // Fixed catalogues built into the app; no stored data.
    ("provider_catalog", "the provider list built into the app"),
    (
        "company_templates",
        "the company templates built into the app",
    ),
    (
        "company_template",
        "one company template built into the app",
    ),
];

/// Whole files allowed, with the reason.
const ALLOWED_FILES: &[(&str, &str)] = &[(
    "src/recovery/commands.rs",
    "the recovery window runs when the app could not start: no database, no session",
)];

const HOW_TO_FIX: &str = "\
Every command must ask who is signed in before it reads or changes anything.
In the command body, use one of:
  - state.reading(Readable::...)         one company's thing by id (company, employee, task, run, repository...)
  - state.changing(Change::...)          a change to a task, project or run
  - let actor = state.owner.current().await?.actor();
        then pass &actor to an AppCore method that authorises it, or to a `_for` list
        that leaves out other companies' items (see aai-app company_scope.rs, scoped_reads.rs)
  - state.app_action(Action::...)        app-wide settings, accounts, backups, the audit trail
  - state.signed_in()                    reads that show no company's content (model catalogue, app status)
A helper of this crate that does one of these counts when the command calls it.
The answer must be used: `let _ = ...`, a check without `?`, or `state.owner.current()`
without `.actor()` (which proves only that someone is signed in) do not count.
Only if the command must work with nobody signed in (the lock screen, stopping, start-up, a
built-in catalogue): add it to ALLOWED in apps/desktop/src-tauri/src/commands/sign_in_check.rs
with the reason.";

/// One function in the source.
struct Func {
    file: String,
    name: String,
    body: String,
    command: bool,
}

/// The source without `//` comments, so a marker in a comment does not count.
fn without_comments(src: &str) -> String {
    src.lines()
        .map(|l| match l.find("//") {
            Some(i) if !l[..i].contains('"') => &l[..i],
            _ => l,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn ident_at(s: &str) -> &str {
    let end = s
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(s.len());
    &s[..end]
}

/// Every `fn` with a body in `src`, and whether `#[tauri::command]` marks it.
fn functions(file: &str, src: &str) -> Vec<Func> {
    let src = without_comments(src);
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(off) = src[at..].find("fn ") {
        let start = at + off;
        at = start + 3;
        if start > 0 && !matches!(bytes[start - 1], b' ' | b'\n' | b'\t') {
            continue;
        }
        let name = ident_at(&src[at..]).to_string();
        if name.is_empty() {
            continue;
        }
        let (Some(open), semi) = (src[at..].find('{'), src[at..].find(';')) else {
            continue;
        };
        if semi.is_some_and(|s| s < open) {
            continue; // a declaration without a body
        }
        let open = at + open;
        let mut depth = 0usize;
        let mut close = open;
        for (i, b) in bytes[open..].iter().enumerate() {
            match b {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        close = open + i;
                        break;
                    }
                }
                _ => {}
            }
        }
        let head = &src[..start];
        let attr = head.rfind("#[tauri::command]");
        let item_end = head.rfind(['}', ';']);
        let command = match (attr, item_end) {
            (Some(a), Some(e)) => a > e,
            (Some(_), None) => true,
            _ => false,
        };
        out.push(Func {
            file: file.to_string(),
            name,
            body: src[open..=close].to_string(),
            command,
        });
    }
    out
}

/// The statement around byte `at` of `body`: from the end of the previous
/// statement or block edge to the next `;`.
fn statement(body: &str, at: usize) -> &str {
    let start = body[..at].rfind([';', '{', '}']).map_or(0, |i| i + 1);
    let end = body[at..].find(';').map_or(body.len(), |i| at + i);
    body[start..end].trim()
}

/// Whether `body` asks with `marker` and keeps the answer. The answer is
/// thrown away by `let _ = ...`, by `.owner.current()` without taking the
/// actor (that only proves someone is signed in, not what they may do),
/// and by a check whose error is not passed on with `?`.
fn kept(body: &str, marker: &str) -> bool {
    body.match_indices(marker).any(|(at, _)| {
        let s = statement(body, at);
        let named = s
            .strip_prefix("let ")
            .map(|rest| ident_at(rest.trim_start_matches("mut ")))
            .filter(|n| !n.is_empty() && !n.starts_with('_'));
        if s.starts_with("let _") {
            return false;
        }
        if marker == ".owner.current()" {
            return s.contains(".actor()")
                || named.is_some_and(|n| body.contains(&format!("{n}.actor()")));
        }
        let after = &s[s.find(marker.trim_start_matches('.')).unwrap_or(0)..];
        after.contains('?') || named.is_some() || s.starts_with("Ok(") || s.starts_with("match")
    })
}

fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read the source folder") {
        let path = entry.expect("a source folder entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn every_command_asks_who_is_signed_in() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    let mut funcs = Vec::new();
    for path in &files {
        let rel = path
            .strip_prefix(root)
            .expect("a file under the crate")
            .to_string_lossy()
            .replace('\\', "/");
        if rel.ends_with("commands/sign_in_check.rs") {
            continue;
        }
        let src = std::fs::read_to_string(path).expect("read a source file");
        funcs.extend(functions(&rel, &src));
    }
    assert!(
        funcs.iter().filter(|f| f.command).count() > 100,
        "the scan found too few commands; the source layout changed and this test must follow"
    );

    // Functions that ask, directly or through helpers that ask.
    let mut asks: std::collections::HashSet<String> = funcs
        .iter()
        .filter(|f| MARKERS.iter().any(|m| kept(&f.body, m)))
        .map(|f| f.name.clone())
        .collect();
    loop {
        let more: Vec<String> = funcs
            .iter()
            .filter(|f| !asks.contains(&f.name))
            .filter(|f| {
                asks.iter().any(|h| {
                    funcs.iter().any(|g| &g.name == h && !g.command)
                        && f.body.contains(&format!("{h}(&state"))
                })
            })
            .map(|f| f.name.clone())
            .collect();
        if more.is_empty() {
            break;
        }
        asks.extend(more);
    }

    let allowed_file = |f: &Func| ALLOWED_FILES.iter().any(|(p, _)| *p == f.file);
    let commands: Vec<&Func> = funcs
        .iter()
        .filter(|f| f.command && !allowed_file(f))
        .collect();
    let mut missing: Vec<String> = commands
        .iter()
        .filter(|f| !asks.contains(&f.name))
        .filter(|f| !ALLOWED.iter().any(|(n, _)| *n == f.name))
        .map(|f| format!("  {}: {}", f.file, f.name))
        .collect();
    missing.sort();
    assert!(
        missing.is_empty(),
        "These Tauri commands take no signed-in person:\n{}\n\n{HOW_TO_FIX}",
        missing.join("\n")
    );

    let mut stale: Vec<String> = Vec::new();
    for (name, _) in ALLOWED {
        match commands.iter().find(|f| f.name == *name) {
            None => stale.push(format!("  {name}: no such command any more")),
            Some(f) if asks.contains(&f.name) => {
                stale.push(format!("  {name}: now asks for the signed-in person"))
            }
            Some(_) => {}
        }
    }
    assert!(
        stale.is_empty(),
        "Remove these from ALLOWED in apps/desktop/src-tauri/src/commands/sign_in_check.rs:\n{}",
        stale.join("\n")
    );
}
