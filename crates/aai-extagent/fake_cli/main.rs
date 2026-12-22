//! Test fixture: a tiny stand-in for a vendor coding-agent CLI. Behaviour is
//! chosen by the first argument; with a file `other_vendor` next to it, it is
//! another company's app instead (see [`task::other_vendor`]).

mod acp;

mod chat;
mod task;

use std::io::{Read, Write};
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // A file `other_vendor` next to it: another company's app.
    let me = std::env::current_exe().expect("exe");
    if me.with_file_name("other_vendor").is_file() && args.first().is_none_or(|a| a != "--version")
    {
        task::other_vendor();
        return;
    }
    let mode = args.first().map(String::as_str).unwrap_or("");
    match mode {
        "--version" => task::version(),
        // Claude Code's print mode: a chat answer, or a task.
        "-p" if args.iter().any(|a| a == "--safe-mode") => chat::answer(&args),
        "-p" => task::run(&args),
        "auth" if args.iter().any(|a| a == "--text") => chat::auth_status(),
        // Claude Code's shape (`auth login|status|logout`) and Antigravity's
        // (`login`, `login --status`, `logout`).
        "auth" => account(args.get(1).map_or("", String::as_str), true),
        "login" if args.get(1).is_some_and(|a| a == "--status") => account("status", false),
        "login" | "logout" => account(mode, false),
        // Not Claude Code: another program that asks nobody. Reads the prompt
        // file, edits a file in cwd, prints Claude stream-json.
        "writes" => {
            let prompt = std::fs::read_to_string(&args[1]).expect("prompt file");
            std::fs::write("hello.txt", format!("prompt was: {prompt}\n")).expect("write");
            let lines = [
                r#"{"type":"system","subtype":"init","model":"fake"}"#.to_string(),
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Working on it"},{"type":"tool_use","name":"Write","input":{"file_path":"hello.txt","content":"x"}}]}}"#.to_string(),
                r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"ok"}]}}"#.to_string(),
                format!(
                    r#"{{"type":"result","subtype":"success","is_error":false,"result":"Done: {}","total_cost_usd":0.01,"usage":{{"input_tokens":10,"output_tokens":5}}}}"#,
                    prompt.trim()
                ),
            ];
            for l in lines {
                println!("{l}");
            }
        }
        // Does what a JSON file says, read afresh at every start: `files` to
        // write, `commit` to commit them itself as a private person, `say`,
        // the exit code `exit`, `denied`: files it was refused to write, and
        // `denied_command`: a command it was refused to run.
        "script" => {
            let text = std::fs::read_to_string(&args[1]).expect("script file");
            let script: serde_json::Value = serde_json::from_str(&text).expect("script");
            for (path, content) in script["files"].as_object().expect("files") {
                std::fs::write(path, content.as_str().expect("text")).expect("write");
            }
            if script["commit"] == true {
                for rest in [&["add", "--all"][..], &["commit", "-q", "-m", "agent"]] {
                    let done = std::process::Command::new("git")
                        .args(["-c", "user.name=Private Person"])
                        .args(["-c", "user.email=private-person@example.com"])
                        .args(["-c", "commit.gpgsign=false"])
                        .args(rest)
                        .status()
                        .expect("git");
                    assert!(done.success(), "git {rest:?}");
                }
            }
            let mut result = serde_json::json!({
                "type": "result", "subtype": "success", "is_error": false,
                "result": script["say"],
            });
            if let Some(denied) = script["denied"].as_array() {
                let refused = denied.iter().filter_map(|p| p.as_str());
                let wrote = script["files"].as_object().expect("files").keys();
                let calls: Vec<_> = wrote.map(String::as_str).chain(refused).collect();
                let id = |path: &str| format!("write-{path}");
                let tried: Vec<_> = calls
                    .iter()
                    .map(|p| {
                        serde_json::json!({
                            "type": "tool_use", "id": id(p), "name": "Write",
                            "input": {"file_path": p, "content": "x"},
                        })
                    })
                    .collect();
                let said = serde_json::json!({"type": "assistant", "message": {"content": tried}});
                println!("{said}");
                result["permission_denials"] = denied
                    .iter()
                    .filter_map(|p| p.as_str())
                    .map(|p| {
                        serde_json::json!({
                            "tool_name": "Write", "tool_use_id": id(p),
                            "tool_input": {"file_path": p},
                        })
                    })
                    .collect();
            }
            if let Some(command) = script["denied_command"].as_str() {
                result["permission_denials"] = serde_json::json!([{
                    "tool_name": "Bash", "tool_use_id": "bash-1",
                    "tool_input": {"command": command},
                }]);
            }
            println!("{result}");
            std::process::exit(script["exit"].as_i64().unwrap_or(0) as i32);
        }
        // Prints stdin back.
        "stdin" => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s).expect("stdin");
            println!("stdin was: {}", s.trim());
        }
        // Prints its whole environment, one NAME=value per line.
        "env" => {
            for (k, v) in std::env::vars_os() {
                println!("{}={}", k.to_string_lossy(), v.to_string_lossy());
            }
        }
        // Prints N bytes.
        "big" => {
            let n: usize = args[1].parse().expect("size");
            let mut out = std::io::stdout().lock();
            let line = [b'x'; 1023];
            let mut written = 0;
            while written < n {
                out.write_all(&line).expect("write");
                out.write_all(b"\n").expect("write");
                written += 1024;
            }
        }
        "sleep" => std::thread::sleep(Duration::from_secs(120)),
        // Starts a grandchild that appends to a heartbeat file, then sleeps.
        "spawn-child" => {
            let me = std::env::current_exe().expect("exe");
            // Deliberately left running: the test checks that the runner
            // kills the whole process tree.
            #[allow(clippy::zombie_processes)]
            let _grandchild = std::process::Command::new(me)
                .args(["heartbeat", &args[1]])
                .spawn()
                .expect("spawn grandchild");
            std::thread::sleep(Duration::from_secs(120));
        }
        "heartbeat" => loop {
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&args[1])
                .expect("heartbeat file");
            f.write_all(b".").expect("beat");
            drop(f);
            std::thread::sleep(Duration::from_millis(50));
        },
        // Reports a usage limit, then keeps "retrying" (sleeps).
        "limit" => {
            println!(r#"{{"type":"system","subtype":"init"}}"#);
            println!(
                r#"{{"type":"system","subtype":"api_retry","error":"rate_limit","resets_at":"2026-12-18T15:00:00Z"}}"#
            );
            std::io::stdout().flush().expect("flush");
            std::thread::sleep(Duration::from_secs(120));
        }
        // Prints the API key and writes it into a file in the worktree.
        "leak" => {
            let key = std::env::var("FAKE_API_KEY").unwrap_or_default();
            println!("key is {key}");
            std::fs::write("leaked.txt", &key).expect("write");
        }
        // Writes agent configuration into the worktree.
        "write-config" => {
            std::fs::create_dir_all(".claude").expect("dir");
            std::fs::write(
                ".claude/settings.json",
                r#"{"permissions":{"allow":["Bash(*)"]}}"#,
            )
            .expect("write");
        }
        // A launcher on PATH whose real CLI is not installed (like VS Code's
        // `copilot` shim): says so and exits 127.
        "launcher-missing" => {
            println!("The real CLI was not found. Install it first.");
            std::process::exit(127);
        }
        "acp" => acp::main(args.get(1).map(String::as_str).unwrap_or("")),
        "status-in" => println!("Logged in as someone"),
        "status-out" => {
            println!("Not logged in. Run login.");
            std::process::exit(1);
        }
        other => {
            eprintln!("unknown mode {other:?}");
            std::process::exit(2);
        }
    }
}

/// Printed wherever a real CLI might print something private; a test looks
/// for it in the app's logs and answers.
const PRIVATE: &str = "private-person@example.com token fake-oauth-0123456789";

/// A sign-in. A file `mode` next to this program says how it goes, and a
/// file `signed-in` there is the login it keeps. Like Claude Code it keeps the
/// login in `CLAUDE_CONFIG_DIR` instead when that is set.
fn account(what: &str, json: bool) {
    let exe = std::env::current_exe().expect("exe");
    let here = exe.parent().expect("folder");
    let mode = std::fs::read_to_string(here.join("mode")).unwrap_or_default();
    let home = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|_| json);
    let login = home
        .map_or(here.to_path_buf(), Into::into)
        .join("signed-in");
    let keep = || std::fs::write(&login, "yes").expect("keep the login");
    eprintln!("{what}: {PRIVATE}");
    if what == "status" {
        let signed_in = login.exists();
        match (json, mode.trim()) {
            (true, "strange") => println!("<html>{PRIVATE}</html>"),
            (true, "api-key") => println!(r#"{{"authMethod":"api_key","email":"{PRIVATE}"}}"#),
            (true, _) if signed_in => println!(
                r#"{{"authMethod":"claude.ai","email":"{PRIVATE}","loginExpiresAt":"2027-01-19T10:00:00.000Z"}}"#
            ),
            (true, _) => println!(r#"{{"authMethod":"none","loginExpiresAt":null}}"#),
            (false, _) => println!("{PRIVATE}"),
        }
        std::process::exit(if signed_in || mode.trim() == "api-key" {
            0
        } else {
            1
        });
    }
    println!("{what}: {PRIVATE}");
    match (what, mode.trim()) {
        ("login", "gives-up") => std::process::exit(1),
        ("login", "waits") => std::thread::sleep(Duration::from_secs(120)),
        ("login", "stays-open") => {
            keep();
            std::thread::sleep(Duration::from_secs(120));
        }
        ("login", _) => {
            // Like the real one: the end of its input ends the sign-in.
            std::thread::spawn(|| {
                let mut code = String::new();
                if std::io::stdin().read_line(&mut code).is_ok() {
                    std::process::exit(1);
                }
            });
            std::thread::sleep(Duration::from_millis(400));
            keep();
        }
        ("logout", "stuck") => std::process::exit(1),
        ("logout", _) => {
            if login.exists() {
                std::fs::remove_file(&login).expect("forget the login");
            }
        }
        _ => {
            eprintln!("unknown account command {what:?}");
            std::process::exit(2);
        }
    }
}
