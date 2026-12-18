//! A small stdio MCP server used only by this crate's end-to-end tests.
//!
//! It is written against the specification, not against the client: it shares
//! no code with the library (only `serde_json`), so the tests exercise the
//! client over real pipes against an independent implementation. It can act
//! as a modern (2026-07-28, stateless), legacy (`initialize` handshake) or
//! dual-era server, and has tools that misbehave on purpose.
//!
//! Flags:
//!   --era modern|legacy|dual     lifecycle(s) served (default dual)
//!   --legacy-version V           revision answered to `initialize` (default 2025-06-18)
//!   --supported A,B              versions advertised by `server/discover` (default 2026-07-28)
//!   --silent-discover            legacy: ignore unknown requests before `initialize` instead of erroring
//!   --page-size N                tools per `tools/list` page (default: all)
//!   --extra-tools N              add N filler tools
//!   --bad-tools                  include malformed tool entries in the list
//!   --rug-file PATH              when PATH exists, the `mutable` tool's description changes
//!   --list-changed               advertise and emit tools list_changed
//!   --banner TEXT                write TEXT to stderr at start
//!   --crash-on-start             exit with code 3 before reading anything
//!   --sleep-forever              do nothing (used as a grandchild process)

use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

#[path = "test_server/tools.rs"]
mod tools;
use tools::*;

const MODERN: &str = "2026-07-28";
const PV: &str = "io.modelcontextprotocol/protocolVersion";
const CAPS: &str = "io.modelcontextprotocol/clientCapabilities";
const SUB: &str = "io.modelcontextprotocol/subscriptionId";

struct Config {
    era: String,
    legacy_version: String,
    supported: Vec<String>,
    silent_discover: bool,
    page_size: usize,
    extra_tools: usize,
    bad_tools: bool,
    rug_file: Option<PathBuf>,
    list_changed: bool,
}

struct State {
    config: Config,
    out: Mutex<std::io::Stdout>,
    initialized: AtomicBool,
    cancelled: Mutex<HashSet<String>>,
    /// Ids of open subscriptions/listen requests.
    listeners: Mutex<Vec<Value>>,
    late_tool: AtomicBool,
    /// Responses to requests this server sent to the client, by id.
    waiting: Mutex<HashMap<String, mpsc::Sender<Value>>>,
    next_id: AtomicU64,
}

impl State {
    fn send(&self, message: &Value) {
        self.send_raw(&message.to_string());
    }

    fn send_raw(&self, line: &str) {
        let mut out = self.out.lock().expect("stdout lock");
        // The client going away is the normal way for this process to end.
        if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
            std::process::exit(0);
        }
    }

    fn result(&self, id: &Value, mut result: Value, modern: bool) {
        if modern {
            result["resultType"] = json!("complete");
            result["_meta"] = json!({"io.modelcontextprotocol/serverInfo": {"name": "aai-test-server", "version": "1.0.0"}});
        }
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn error(&self, id: &Value, code: i64, message: &str, data: Option<Value>) {
        let mut error = json!({"code": code, "message": message});
        if let Some(data) = data {
            error["data"] = data;
        }
        self.send(&json!({"jsonrpc": "2.0", "id": id, "error": error}));
    }

    fn serves_modern(&self) -> bool {
        self.config.era != "legacy"
    }

    fn serves_legacy(&self) -> bool {
        self.config.era != "modern"
    }
}

fn capabilities(state: &State) -> Value {
    json!({"tools": {"listChanged": state.config.list_changed}, "resources": {}})
}

/// Handle one request. `modern` says which lifecycle the request belongs to.
fn handle_request(state: &Arc<State>, id: Value, method: &str, params: Value, modern: bool) {
    match method {
        "tools/list" => list_tools(state, &id, &params, modern),
        "tools/call" => {
            let state = state.clone();
            // Each call runs on its own thread so slow calls do not block others.
            std::thread::spawn(move || call_tool(&state, &id, &params, modern));
        }
        "resources/list" => state.result(&id, json!({"resources": [{"uri": "memo://hello", "name": "hello", "description": "A greeting", "mimeType": "text/plain"}]}), modern),
        "resources/read" => match params.get("uri").and_then(Value::as_str) {
            Some("memo://hello") => state.result(&id, json!({"contents": [{"uri": "memo://hello", "mimeType": "text/plain", "text": "hello from the test server"}]}), modern),
            _ => state.error(&id, -32602, "Resource not found", None),
        },
        "ping" if !modern => state.result(&id, json!({}), modern),
        "subscriptions/listen" if modern => {
            let wanted = params.get("notifications").and_then(|n| n.get("toolsListChanged")).and_then(Value::as_bool).unwrap_or(false);
            state.listeners.lock().expect("listeners lock").push(id.clone());
            state.send(&json!({"jsonrpc": "2.0", "method": "notifications/subscriptions/acknowledged", "params": {"_meta": {SUB: id}, "notifications": {"toolsListChanged": wanted && state.config.list_changed}}}));
        }
        _ => state.error(&id, -32601, "Method not found", None),
    }
}

fn handle_line(state: &Arc<State>, line: &str) {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return state.send(&json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "Parse error"}}));
    };
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .map(str::to_string);
    let id = message.get("id").cloned().filter(|id| !id.is_null());
    let params = message.get("params").cloned().unwrap_or_else(|| json!({}));

    let (Some(method), id) = (method, id) else {
        // A response to a request this server sent.
        if let Some(id) = message.get("id")
            && let Some(waiter) = state
                .waiting
                .lock()
                .expect("waiting lock")
                .remove(&id.to_string())
        {
            let _ = waiter.send(message.clone());
        }
        return;
    };
    let Some(id) = id else {
        // Notifications.
        if method == "notifications/initialized" {
            state.initialized.store(true, Ordering::Relaxed);
        } else if method == "notifications/cancelled"
            && let Some(request_id) = params.get("requestId")
        {
            state
                .listeners
                .lock()
                .expect("listeners lock")
                .retain(|l| l != request_id);
            state
                .cancelled
                .lock()
                .expect("cancel lock")
                .insert(id_key(request_id));
        }
        return;
    };

    let meta = params.get("_meta");
    let declared = meta.and_then(|m| m.get(PV)).and_then(Value::as_str);
    if let Some(version) = declared {
        // A request carrying per-request metadata is a modern request.
        if !state.serves_modern() {
            return unknown_before_init(state, &id);
        }
        if !state.config.supported.iter().any(|v| v == version) || version != MODERN {
            return state.error(
                &id,
                -32022,
                "Unsupported protocol version",
                Some(json!({"supported": state.config.supported, "requested": version})),
            );
        }
        if meta.and_then(|m| m.get(CAPS)).is_none() {
            return state.error(
                &id,
                -32602,
                "Invalid params: missing clientCapabilities",
                None,
            );
        }
        if method == "server/discover" {
            return state.result(&id, json!({"supportedVersions": state.config.supported, "capabilities": capabilities(state), "instructions": "Test server instructions.", "ttlMs": 3_600_000, "cacheScope": "public"}), true);
        }
        return handle_request(state, id, &method, params, true);
    }

    if method == "initialize" {
        if !state.serves_legacy() {
            return state.error(
                &id,
                -32601,
                &format!("initialize is not supported; this server speaks {MODERN} only"),
                None,
            );
        }
        return state.send(&json!({"jsonrpc": "2.0", "id": id, "result": {
            "protocolVersion": state.config.legacy_version,
            "capabilities": capabilities(state),
            "serverInfo": {"name": "aai-test-server", "version": "1.0.0"},
            "instructions": "Legacy test server instructions."
        }}));
    }
    if !state.serves_legacy() {
        return state.error(
            &id,
            -32602,
            "Invalid params: missing protocol metadata",
            None,
        );
    }
    if !state.initialized.load(Ordering::Relaxed) && method != "ping" {
        return unknown_before_init(state, &id);
    }
    handle_request(state, id, &method, params, false);
}

/// How a legacy server reacts to a request it does not expect before `initialize`.
fn unknown_before_init(state: &State, id: &Value) {
    if !state.config.silent_discover {
        state.error(id, -32601, "Method not found", None);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|a| a == name);
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };

    if flag("--sleep-forever") {
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }
    if let Some(banner) = value("--banner") {
        eprintln!("{banner}");
    }
    if flag("--crash-on-start") {
        eprintln!("fatal: refusing to start");
        std::process::exit(3);
    }
    let config = Config {
        era: value("--era").unwrap_or_else(|| "dual".into()),
        legacy_version: value("--legacy-version").unwrap_or_else(|| "2025-06-18".into()),
        supported: value("--supported").map_or_else(
            || vec![MODERN.to_string()],
            |list| list.split(',').map(str::to_string).collect(),
        ),
        silent_discover: flag("--silent-discover"),
        page_size: value("--page-size")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        extra_tools: value("--extra-tools")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        bad_tools: flag("--bad-tools"),
        rug_file: value("--rug-file").map(PathBuf::from),
        list_changed: flag("--list-changed"),
    };
    let state = Arc::new(State {
        config,
        out: Mutex::new(std::io::stdout()),
        initialized: AtomicBool::new(false),
        cancelled: Mutex::new(HashSet::new()),
        listeners: Mutex::new(Vec::new()),
        late_tool: AtomicBool::new(false),
        waiting: Mutex::new(HashMap::new()),
        next_id: AtomicU64::new(1),
    });
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if !line.trim().is_empty() {
            handle_line(&state, &line);
        }
    }
    // stdin closed: the client is shutting us down.
}
