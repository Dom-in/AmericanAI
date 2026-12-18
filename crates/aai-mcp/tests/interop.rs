//! Interoperability with a real third-party server. Ignored by default
//! because it needs Node.js and downloads a package from the npm registry:
//!
//! ```text
//! cargo test -p aai-mcp --test interop -- --ignored
//! ```

mod common;

use aai_mcp::client::McpClient;
use aai_mcp::config::EnvInherit;
use aai_mcp::transport::env::{build_env, parent_env};
use aai_mcp::transport::process::{ProcessSpec, resolve_program};
use aai_mcp::transport::stdio::StdioTransport;
use aai_mcp::transport::{Transport, TransportLimits};
use common::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
#[ignore = "needs Node.js and network access to the npm registry"]
async fn the_reference_everything_server_works_through_npx() {
    let env = build_env(parent_env(), EnvInherit::Minimal, &[], &BTreeMap::new());
    // On Windows this resolves to the `npx.cmd` shim, which is the point of the test.
    let program = resolve_program("npx", &env, None).expect("npx is on PATH");
    let spec = ProcessSpec {
        program,
        args: vec![
            "-y".into(),
            "@modelcontextprotocol/server-everything".into(),
        ],
        cwd: None,
        env,
    };
    let transport =
        Arc::new(StdioTransport::start(&spec, TransportLimits::default()).expect("npx starts"));
    let pid = transport.pid();
    // The first run downloads the package, so the probe has to be patient.
    let options = aai_mcp::client::ClientOptions {
        probe_timeout: Duration::from_secs(120),
        request_timeout: Duration::from_secs(120),
        ..Default::default()
    };
    let client = McpClient::connect(transport.clone() as Arc<dyn Transport>, options)
        .await
        .expect("negotiation succeeds");
    println!(
        "negotiated {:?} {}",
        client.session().era,
        client.session().version
    );

    let listing = client.list_tools().await.unwrap();
    assert!(
        listing.tools.iter().any(|t| t.name == "echo"),
        "tools: {:?}",
        listing.tools.iter().map(|t| &t.name).collect::<Vec<_>>()
    );
    let result = client
        .call_tool(
            "echo",
            json!({"message": "hello from AmericanAI"}),
            None,
            call_options(Duration::from_secs(30)),
        )
        .await
        .unwrap();
    assert!(first_text(&result.content).contains("hello from AmericanAI"));

    client.close().await;
    assert!(
        wait_gone(pid, Duration::from_secs(10)).await,
        "the npx process tree must be gone"
    );
}
