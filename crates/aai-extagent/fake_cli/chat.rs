//! Stand-in for Claude Code's print mode, as a chat answer uses it. What it
//! does is chosen by `scenario:<name>` in the conversation on stdin.

use std::io::{Read, Write};
use std::time::Duration;

const RESULT: &str = r#"{"type":"result","subtype":"success","is_error":false,"result":"TEXT","total_cost_usd":0.02,"usage":{"input_tokens":7,"output_tokens":3,"cache_read_input_tokens":5}}"#;

fn json(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn say(line: &str) {
    println!("{line}");
    std::io::stdout().flush().expect("flush");
}

fn init(tools: &str) {
    say(&format!(
        r#"{{"type":"system","subtype":"init","tools":[{tools}],"mcp_servers":[],"plugins":[]}}"#
    ));
}

fn write(text: &str) {
    say(&format!(
        r#"{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"text_delta","text":"{}"}}}}}}"#,
        json(text)
    ));
}

/// Keeps going until it is killed.
fn hang() -> ! {
    loop {
        std::thread::sleep(Duration::from_secs(120));
    }
}

/// What it was started with, one fact per line.
fn facts(args: &[String], stdin: &str) -> String {
    let mut s = String::new();
    for a in args {
        s.push_str(&format!("arg:{a}\n"));
    }
    let after = |flag: &str| {
        let i = args.iter().position(|a| a == flag)?;
        std::fs::read_to_string(args.get(i + 1)?).ok()
    };
    for (name, flag) in [
        ("settings", "--settings"),
        ("instructions", "--system-prompt-file"),
    ] {
        s.push_str(&format!("{name}:{}\n", after(flag).unwrap_or_default()));
    }
    let cwd = std::env::current_dir().expect("cwd");
    let inside = std::fs::read_dir(&cwd).expect("list cwd").count();
    s.push_str(&format!("cwd:{}\nfiles:{inside}\n", cwd.display()));
    for (k, v) in std::env::vars_os() {
        s.push_str(&format!(
            "env:{}={}\n",
            k.to_string_lossy(),
            v.to_string_lossy()
        ));
    }
    s.push_str(&format!("stdin:{stdin}"));
    s
}

pub fn answer(args: &[String]) {
    let mut stdin = String::new();
    std::io::stdin().read_to_string(&mut stdin).expect("stdin");
    // The newest message decides; the name ends at a space or a quote.
    let scenario = stdin
        .rsplit_once("scenario:")
        .map(|(_, rest)| rest.split(['"', ' ']).next().unwrap_or(""))
        .unwrap_or("");
    let done = |text: &str| say(&RESULT.replace("TEXT", &json(text)));
    match scenario {
        "facts" => {
            init("");
            done(&facts(args, &stdin));
        }
        "tools" => {
            init(r#""Bash""#);
            write("should never be seen");
            hang();
        }
        "hook" => {
            say(r#"{"type":"system","subtype":"hook_started","hook_name":"SessionStart"}"#);
            hang();
        }
        "tool-call" => {
            init("");
            write("let me look");
            say(
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{}}]}}"#,
            );
            hang();
        }
        "limit" => {
            init("");
            say(
                r#"{"type":"system","subtype":"api_retry","error":"rate_limit","resets_at":"2099-01-01T15:00:00Z"}"#,
            );
            hang();
        }
        "signed-out" => {
            init("");
            say(r#"{"type":"assistant","error":"authentication_failed","message":{"content":[]}}"#);
            say(
                r#"{"type":"result","subtype":"success","is_error":true,"result":"Please run /login"}"#,
            );
            std::process::exit(1);
        }
        // Answers with the first file (by name) in `replies` beside the
        // program, and removes it: a test lines up several answers.
        "queued" => {
            let dir = std::env::current_exe()
                .expect("exe")
                .with_file_name("replies");
            let mut files: Vec<_> = std::fs::read_dir(&dir)
                .expect("replies folder")
                .map(|e| e.expect("entry").path())
                .collect();
            files.sort();
            let first = files.first().expect("a queued reply");
            let text = std::fs::read_to_string(first).expect("read reply");
            std::fs::remove_file(first).expect("remove reply");
            init("");
            write(&text);
            done(&text);
        }
        "old" => {
            eprintln!("error: unknown option '--restricted'");
            std::process::exit(1);
        }
        "crash" => {
            eprintln!("something broke");
            std::process::exit(3);
        }
        // Writes a little, starts a grandchild that keeps a file growing
        // (its path follows the name), and never ends by itself.
        "hang" => {
            let beat = stdin
                .rsplit_once("scenario:hang ")
                // Up to the closing quote, or an escape when the text was
                // JSON-quoted more than once (paths are given with '/').
                .map(|(_, rest)| rest.split(['"', '\\']).next().unwrap_or(""))
                .expect("heartbeat path");
            let me = std::env::current_exe().expect("exe");
            // Deliberately left running: the test checks it is killed too.
            #[allow(clippy::zombie_processes)]
            let _grandchild = std::process::Command::new(me)
                .args(["heartbeat", beat])
                .spawn()
                .expect("spawn grandchild");
            init("");
            write("partly");
            hang();
        }
        _ => {
            init("");
            write("Hel");
            write("lo");
            done("Hello");
        }
    }
}

/// `auth status --text`: signed out when a file `signed-out` is beside the
/// program.
pub fn auth_status() {
    let me = std::env::current_exe().expect("exe");
    if me.with_file_name("signed-out").exists() {
        println!("Not logged in");
        std::process::exit(1);
    }
    println!("Login method: Claude account");
}
