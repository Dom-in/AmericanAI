//! Shared helpers for the end-to-end tests.
#![allow(dead_code)]

use aai_mcp::client::{CallOptions, ClientOptions, McpClient};
use aai_mcp::config::EnvInherit;
use aai_mcp::protocol::types::RawContent;
use aai_mcp::transport::env::{build_env, parent_env};
use aai_mcp::transport::process::ProcessSpec;
use aai_mcp::transport::stdio::StdioTransport;
use aai_mcp::transport::{Transport, TransportLimits};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// The independent test server built from `src/bin/test_server.rs`.
pub fn server_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_aai-mcp-test-server"))
}

pub fn spec(args: &[&str]) -> ProcessSpec {
    ProcessSpec {
        program: server_exe(),
        args: args.iter().map(|a| a.to_string()).collect(),
        cwd: None,
        env: build_env(parent_env(), EnvInherit::Minimal, &[], &BTreeMap::new()),
    }
}

/// Options for tests. The probe timeout is generous: a freshly built test
/// server can take well over a second to start on a loaded machine (antivirus
/// scans of a new executable), and a probe that times out falls back to the
/// legacy era, which makes modern-era tests fail for the wrong reason.
pub fn fast_options() -> ClientOptions {
    ClientOptions {
        probe_timeout: Duration::from_secs(5),
        request_timeout: Duration::from_secs(10),
        ..ClientOptions::default()
    }
}

/// Start the test server with `args` and negotiate with it.
pub async fn connect(args: &[&str]) -> (Arc<StdioTransport>, McpClient) {
    connect_with(args, TransportLimits::default(), fast_options()).await
}

pub async fn connect_with(
    args: &[&str],
    limits: TransportLimits,
    options: ClientOptions,
) -> (Arc<StdioTransport>, McpClient) {
    let transport =
        Arc::new(StdioTransport::start(&spec(args), limits).expect("test server starts"));
    let client = McpClient::connect(transport.clone() as Arc<dyn Transport>, options)
        .await
        .expect("negotiation succeeds");
    (transport, client)
}

pub fn call_options(timeout: Duration) -> CallOptions {
    CallOptions {
        timeout,
        cancel: CancellationToken::new(),
        progress: None,
    }
}

/// Text of the first text item of a raw result.
pub fn first_text(content: &[RawContent]) -> String {
    content
        .iter()
        .find_map(|c| match c {
            RawContent::Text { text } => Some(text.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// Whether a process with this id currently exists.
pub fn process_exists(pid: u32) -> bool {
    if cfg!(windows) {
        let output = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .expect("tasklist runs");
        String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\""))
    } else {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
}

/// Wait until the process is gone; false if it is still there after `within`.
pub async fn wait_gone(pid: u32, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    loop {
        if !process_exists(pid) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
