//! Stand-in for Claude Code's print mode on a task. Like the real program it
//! does only what its flags and its settings file allow, as documented on
//! code.claude.com/docs (checked 2026-12-21), and says what it was denied. It
//! once wrote whatever it was asked to, which hid that the real one could not.
//!
//! What it tries is in the task: a line `fake:write <path>`, `fake:read
//! <path>` or `fake:nothing`. Without any it writes `hello.txt`. A file
//! `limit` next to it holds a reset time: it reports its usage limit.

use serde_json::{Value, json};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// What nobody is asked about and nobody may allow by a rule.
const PROTECTED: &[&str] = &[
    ".git",
    ".claude",
    ".vscode",
    ".idea",
    ".husky",
    ".cargo",
    ".devcontainer",
    ".mcp.json",
    ".gitmodules",
    ".gitconfig",
    ".npmrc",
    ".envrc",
];

/// Flags with a value, then without. Any other flag ends the program, as an
/// unknown option does.
const WITH_VALUE: &[&str] = &[
    "--output-format",
    "--permission-mode",
    "--tools",
    "--allowedTools",
    "--settings",
    "--effort",
    "--model",
];
const BARE: &[&str] = &[
    "-p",
    "--verbose",
    "--restricted",
    "--strict-mcp-config",
    "--bare",
];

struct Rules {
    mode: String,
    tools: Vec<String>,
    allow: Vec<String>,
    settings: Value,
    cwd: PathBuf,
}

/// Windows' own long form of a path, without its prefix.
fn full(p: &Path) -> PathBuf {
    let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(plain) => plain.into(),
        None => p,
    }
}

fn say(v: Value) {
    println!("{v}");
}

/// The path without `..`, and where it really leads through links.
fn places(cwd: &Path, path: &str) -> (PathBuf, PathBuf) {
    let mut asked = PathBuf::new();
    for c in cwd.join(path).components() {
        match c {
            Component::ParentDir => {
                asked.pop();
            }
            Component::CurDir => {}
            c => asked.push(c),
        }
    }
    let mut there = asked.clone();
    let mut rest = Vec::new();
    while !there.exists() {
        let Some(name) = there.file_name().map(ToOwned::to_owned) else {
            break;
        };
        rest.push(name);
        there.pop();
    }
    let mut real = full(&there);
    real.extend(rest.into_iter().rev());
    (asked, real)
}

impl Rules {
    fn from(args: &[String]) -> Self {
        let mut rules = Self {
            mode: "default".into(),
            tools: Vec::new(),
            allow: Vec::new(),
            settings: Value::Null,
            cwd: full(Path::new(".")),
        };
        let mut it = args.iter();
        while let Some(flag) = it.next() {
            if BARE.contains(&flag.as_str()) {
                continue;
            }
            if !WITH_VALUE.contains(&flag.as_str()) {
                eprintln!("error: unknown option '{flag}'");
                std::process::exit(1);
            }
            let value = it.next().expect("a value").clone();
            let list = || value.split(',').map(str::to_string).collect();
            match flag.as_str() {
                "--permission-mode" => rules.mode = value,
                "--tools" => rules.tools = list(),
                "--allowedTools" => rules.allow = list(),
                "--settings" => {
                    let text = std::fs::read_to_string(&value).expect("settings file");
                    rules.settings = serde_json::from_str(&text).expect("settings JSON");
                }
                _ => {}
            }
        }
        rules
    }

    fn blocks(&self, key: &str) -> bool {
        self.settings["permissions"][key] == true
    }

    /// One place against one rule that names a path.
    fn names(&self, pattern: &str, place: &Path) -> bool {
        let inside = place.strip_prefix(&self.cwd);
        match (pattern, inside) {
            ("*" | "./**", inside) => inside.is_ok(),
            (_, Err(_)) => false,
            // Without a leading slash: at any depth.
            (p, Ok(inside)) => inside
                .components()
                .any(|c| c.as_os_str().to_str() == Some(p.trim_end_matches("/**"))),
        }
    }

    fn may_write(&self, asked: &Path, real: &Path) -> bool {
        let both = [asked, real];
        let outside = both.iter().any(|p| !p.starts_with(&self.cwd));
        if outside && self.blocks("blockWritesOutsideWorkingDirectories") {
            return false;
        }
        if both.iter().any(|p| {
            p.components().any(|c| {
                c.as_os_str()
                    .to_str()
                    .is_some_and(|c| PROTECTED.contains(&c))
            })
        }) {
            return false;
        }
        let rule = |r: &str| {
            r.strip_prefix("Edit(")
                .and_then(|r| r.strip_suffix(')'))
                .map(str::to_string)
        };
        let deny = self.settings["permissions"]["deny"].as_array();
        if deny
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|r| rule(r).is_some_and(|p| both.iter().any(|place| self.names(&p, place))))
        {
            return false;
        }
        // Here every edit would ask, and nobody is there to ask. `plan`
        // allows none at all.
        matches!(self.mode.as_str(), "dontAsk" | "default")
            && self.allow.iter().any(|r| {
                r == "Edit"
                    || rule(r).is_some_and(|p| both.iter().all(|place| self.names(&p, place)))
            })
    }

    fn may_read(&self, asked: &Path, real: &Path) -> bool {
        [asked, real].iter().all(|p| p.starts_with(&self.cwd))
    }
}

/// Another company's app, which asks nobody: reads the task on stdin, writes
/// `hello.txt`, prints Claude stream-json. A file `limit` next to it holds a
/// reset time: it reports its usage limit.
pub fn other_vendor() {
    let mut prompt = String::new();
    std::io::stdin().read_to_string(&mut prompt).expect("stdin");
    say(json!({ "type": "system", "subtype": "init" }));
    let exe = std::env::current_exe().expect("exe");
    if let Ok(reset) = std::fs::read_to_string(exe.with_file_name("limit")) {
        std::fs::write("started.txt", "begun before the limit\n").expect("write");
        say(
            json!({ "type": "system", "subtype": "api_retry", "error": "rate_limit",
                    "resets_at": reset.trim() }),
        );
        std::io::Write::flush(&mut std::io::stdout()).expect("flush");
        std::thread::sleep(std::time::Duration::from_secs(120));
        return;
    }
    std::fs::write("hello.txt", format!("prompt was: {prompt}\n")).expect("write");
    say(
        json!({ "type": "result", "subtype": "success", "is_error": false,
                "result": "Done", "usage": { "input_tokens": 10, "output_tokens": 5 } }),
    );
}

pub fn run(args: &[String]) {
    let rules = Rules::from(args);
    let mut prompt = String::new();
    std::io::stdin().read_to_string(&mut prompt).expect("stdin");
    say(json!({ "type": "system", "subtype": "init", "tools": rules.tools, "mcp_servers": [] }));
    // A file `limit` next to this program: part of the work is done, then the
    // usage limit is reached until the time it holds, and it keeps retrying.
    let exe = std::env::current_exe().expect("exe");
    if let Ok(reset) = std::fs::read_to_string(exe.with_file_name("limit")) {
        std::fs::write("started.txt", "begun before the limit\n").expect("write");
        say(
            json!({ "type": "system", "subtype": "api_retry", "error": "rate_limit",
                    "resets_at": reset.trim() }),
        );
        std::io::Write::flush(&mut std::io::stdout()).expect("flush");
        std::thread::sleep(std::time::Duration::from_secs(120));
        return;
    }

    let mut wanted: Vec<(&str, &str)> = prompt
        .lines()
        .filter_map(|l| {
            let l = &l[l.find("fake:")? + 5..];
            let (verb, path) = l.split_once(' ').unwrap_or((l, ""));
            Some((verb.trim(), path.trim()))
        })
        .collect();
    if wanted.is_empty() {
        wanted.push(("write", "hello.txt"));
    }
    let mut denied = Vec::new();
    for (i, (verb, path)) in wanted.iter().enumerate() {
        let tool = match *verb {
            "write" => "Write",
            "read" => "Read",
            _ => continue,
        };
        if !rules.tools.iter().any(|t| t == tool || t == "default") {
            continue;
        }
        let id = format!("toolu_{i}");
        let input = json!({ "file_path": path });
        say(json!({ "type": "assistant", "message": { "content": [
            { "type": "tool_use", "id": id, "name": tool, "input": input } ] } }));
        let (asked, real) = places(&rules.cwd, path);
        let allowed = if tool == "Write" {
            rules.may_write(&asked, &real)
        } else {
            rules.may_read(&asked, &real)
        };
        if !allowed {
            say(
                json!({ "type": "system", "subtype": "permission_denied", "tool_name": tool,
                        "tool_use_id": id, "message": "Permission to use this tool was denied." }),
            );
            denied.push(json!({ "tool_name": tool, "tool_use_id": id, "tool_input": input }));
        } else if tool == "Write" {
            if let Some(folder) = asked.parent() {
                std::fs::create_dir_all(folder).expect("folder");
            }
            std::fs::write(&asked, format!("prompt was: {prompt}\n")).expect("write");
        }
        say(json!({ "type": "user", "message": { "content": [
            { "type": "tool_result", "tool_use_id": id, "content": if allowed { "ok" } else { "denied" } } ] } }));
    }
    say(
        json!({ "type": "result", "subtype": "success", "is_error": false,
                "result": if denied.is_empty() { "Done" } else { "I could not do all of it" },
                "total_cost_usd": 0.01, "usage": { "input_tokens": 10, "output_tokens": 5 },
                "permission_denials": denied }),
    );
}

/// `--version`. A file `version` next to this program says another one.
pub fn version() {
    let exe = std::env::current_exe().expect("exe");
    if exe.file_stem().is_some_and(|s| s == "claude") {
        let told = std::fs::read_to_string(exe.with_file_name("version"));
        println!(
            "{}",
            told.as_deref().unwrap_or("2.1.400 (Claude Code)").trim()
        );
    } else {
        println!("fake-cli 1.2.3 (test)");
    }
}
