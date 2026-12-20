//! Test fixture: a tiny stand-in for a vendor coding-agent CLI. Behaviour is
//! chosen by the first argument. Only std, so it builds fast.

mod chat;

use std::io::{Read, Write};
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().map(String::as_str).unwrap_or("");
    match mode {
        "--version" => println!("fake-cli 1.2.3 (test)"),
        // Claude Code's print mode, as a chat answer uses it.
        "-p" => chat::answer(&args),
        "auth" => chat::auth_status(),
        // Reads the prompt file, edits a file in cwd, prints Claude stream-json.
        "claude" => {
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
