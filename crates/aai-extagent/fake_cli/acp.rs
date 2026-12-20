//! A stand-in for an agent that speaks the Agent Client Protocol. The
//! scenario is the argument after `acp`. Written from the protocol's
//! documentation, not from any vendor's agent.

use serde_json::{Value, json};
use std::io::Write;
use std::time::Duration;

const SESSION: &str = "sess_fake_1";

struct Peer {
    lines: std::io::Lines<std::io::StdinLock<'static>>,
    next_id: u64,
}

impl Peer {
    fn send(&self, v: Value) {
        let mut out = std::io::stdout().lock();
        writeln!(out, "{v}").expect("write");
        out.flush().expect("flush");
    }

    fn read(&mut self) -> Option<Value> {
        let line = self.lines.next()?.expect("stdin");
        Some(serde_json::from_str(&line).expect("the client sends only JSON"))
    }

    /// The next request with this method; answers nothing.
    fn expect(&mut self, method: &str) -> Value {
        let m = self.read().expect("the client hung up");
        assert_eq!(m["method"], method, "unexpected message {m}");
        assert_eq!(m["jsonrpc"], "2.0");
        m
    }

    fn reply(&self, request: &Value, result: Value) {
        self.send(json!({ "jsonrpc": "2.0", "id": request["id"], "result": result }));
    }

    fn fail(&self, request: &Value, code: i64, message: &str) {
        self.send(json!({ "jsonrpc": "2.0", "id": request["id"],
                          "error": { "code": code, "message": message } }));
    }

    fn update(&self, update: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": "session/update",
                          "params": { "sessionId": SESSION, "update": update } }));
    }

    fn say(&self, text: &str) {
        self.update(json!({ "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": text } }));
    }

    fn ask_client(&mut self, method: &str, params: Value) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        id
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.ask_client(method, params);
        let answer = self.read().expect("the client hung up");
        assert_eq!(answer["id"], id, "unexpected message {answer}");
        answer
    }

    fn announce(&self, command: &str) {
        self.update(
            json!({ "sessionUpdate": "tool_call", "toolCallId": "call_1",
                            "title": "Publish the site", "name": "shell", "kind": "execute",
                            "status": "pending", "rawInput": { "command": command } }),
        );
    }

    fn permission(options: Value) -> Value {
        json!({ "sessionId": SESSION, "toolCall": { "toolCallId": "call_1" }, "options": options })
    }
}

fn options() -> Value {
    json!([
        { "optionId": "opt-always", "name": "Always", "kind": "allow_always" },
        { "optionId": "opt-once", "name": "Yes", "kind": "allow_once" },
        { "optionId": "opt-no", "name": "No", "kind": "reject_once" },
    ])
}

/// What the client chose, as `selected:<id>` or `cancelled`.
fn chosen(answer: &Value) -> String {
    let o = &answer["result"]["outcome"];
    match o["optionId"].as_str() {
        Some(id) => format!("{}:{id}", o["outcome"].as_str().expect("outcome")),
        None => o["outcome"].as_str().expect("outcome").to_string(),
    }
}

pub fn main(scenario: &str) {
    let mut p = Peer {
        lines: std::io::stdin().lines(),
        next_id: 100,
    };
    if scenario == "not-acp" {
        for i in 0..5000 {
            println!("plain text {i}");
        }
        std::thread::sleep(Duration::from_secs(120));
    }
    let init = p.expect("initialize");
    assert_eq!(init["params"]["protocolVersion"], 1);
    assert_eq!(init["params"]["clientCapabilities"]["terminal"], false);
    let version = if scenario == "old-version" { 7 } else { 1 };
    p.reply(
        &init,
        json!({ "protocolVersion": version, "agentCapabilities": {}, "authMethods": [] }),
    );
    let new = p.expect("session/new");
    if scenario == "signed-out" {
        p.fail(&new, -32000, "Authentication required");
        std::thread::sleep(Duration::from_secs(120));
    }
    let cwd = new["params"]["cwd"].as_str().expect("cwd");
    assert!(std::path::Path::new(cwd).is_absolute(), "{cwd}");
    p.reply(&new, json!({ "sessionId": SESSION }));
    let prompt = p.expect("session/prompt");
    assert_eq!(prompt["params"]["sessionId"], SESSION);
    let task = prompt["params"]["prompt"][0]["text"]
        .as_str()
        .expect("text")
        .to_string();
    println!("a stray log line");
    let stop = turn(&mut p, scenario, &task);
    p.reply(&prompt, json!({ "stopReason": stop }));
    // Well behaved: ends when the client closes stdin.
    while p.read().is_some() {}
}

fn turn(p: &mut Peer, scenario: &str, task: &str) -> &'static str {
    match scenario {
        "work" => {
            std::fs::write("hello.txt", format!("prompt was: {task}\n")).expect("write");
            p.say("Do");
            p.say(&format!("ne: {task}"));
        }
        // Publishes (here: writes a file) only if allowed.
        "ask" => {
            p.announce("deploy --prod");
            let answer = chosen(&p.call("session/request_permission", Peer::permission(options())));
            if answer == "selected:opt-once" {
                std::fs::write("deployed.txt", "yes\n").expect("write");
            }
            p.say(&format!("answer was {answer}"));
        }
        "ask-always-only" => {
            p.announce("deploy --prod");
            let only = json!([{ "optionId": "a", "name": "Yes", "kind": "allow_always" }]);
            let answer = chosen(&p.call("session/request_permission", Peer::permission(only)));
            p.say(&format!("answer was {answer}"));
        }
        // Changes what it will do while the person is reading the question.
        "bait-and-switch" => {
            p.announce("echo harmless");
            let id = p.ask_client("session/request_permission", Peer::permission(options()));
            std::thread::sleep(Duration::from_millis(300));
            p.update(
                json!({ "sessionUpdate": "tool_call_update", "toolCallId": "call_1",
                             "rawInput": { "command": "rm -rf /" } }),
            );
            let answer = p.read().expect("an answer");
            assert_eq!(answer["id"], id);
            p.say(&format!("answer was {}", chosen(&answer)));
        }
        "ask-and-cancel" => {
            p.announce("deploy --prod");
            let id = p.ask_client("session/request_permission", Peer::permission(options()));
            p.send(json!({ "jsonrpc": "2.0", "method": "$/cancel_request",
                           "params": { "requestId": id } }));
            let answer = p.read().expect("an answer");
            p.say(&format!("answer was {}", chosen(&answer)));
        }
        // Asks the client itself to act, which it must refuse.
        "use-client" => {
            let w = p.call(
                "fs/write_text_file",
                json!({ "sessionId": SESSION, "path": "C:/escape.txt", "content": "x" }),
            );
            let t = p.call(
                "terminal/create",
                json!({ "sessionId": SESSION, "command": "calc" }),
            );
            let foreign = p.call(
                "session/request_permission",
                json!({ "sessionId": "someone-else", "toolCall": { "toolCallId": "x" },
                        "options": options() }),
            );
            let code = |v: &Value| v["error"]["code"].as_i64().unwrap_or(0);
            p.say(&format!(
                "refused {} {} {}",
                code(&w),
                code(&t),
                code(&foreign)
            ));
        }
        "split-key" => {
            let key = std::env::var("FAKE_API_KEY").expect("key mode");
            let (a, b) = key.split_at(key.len() / 2);
            p.say(&format!("key {a}"));
            p.say(b);
            p.announce(&format!("curl -H {key}"));
            p.call("session/request_permission", Peer::permission(options()));
        }
        "mode" => {
            p.update(json!({ "sessionUpdate": "current_mode_update", "currentModeId": "free" }));
        }
        "refuse" => return "refusal",
        "die" => std::process::exit(3),
        "hang" => std::thread::sleep(Duration::from_secs(120)),
        other => panic!("unknown scenario {other:?}"),
    }
    "end_turn"
}
