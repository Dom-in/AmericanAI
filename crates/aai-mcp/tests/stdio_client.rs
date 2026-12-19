//! The protocol client against the independent test server, over real stdio pipes.

mod common;

use aai_mcp::McpError;
use aai_mcp::client::{CallOptions, ClientOptions, McpClient};
use aai_mcp::protocol::types::RawContent;
use aai_mcp::protocol::version::Era;
use aai_mcp::transport::stdio::StdioTransport;
use aai_mcp::transport::{ServerEvent, Transport, TransportLimits};
use common::*;
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn modern_server_is_discovered_without_a_handshake() {
    let (transport, client) = connect(&["--era", "modern"]).await;
    let session = client.session();
    assert_eq!(session.era, Era::Modern);
    assert_eq!(session.version, "2026-07-28");
    assert_eq!(session.server_info.unwrap().name, "aai-test-server");
    assert_eq!(
        session.instructions.as_deref(),
        Some("Test server instructions.")
    );
    // Every request carries the per-request metadata the server insists on.
    let result = client
        .call_tool(
            "echo",
            json!({"text": "hi"}),
            None,
            call_options(Duration::from_secs(5)),
        )
        .await
        .unwrap();
    assert_eq!(first_text(&result.content), "hi");
    transport.close().await;
}

#[tokio::test]
async fn legacy_server_falls_back_to_initialize() {
    let (transport, client) = connect(&["--era", "legacy", "--legacy-version", "2025-06-18"]).await;
    let session = client.session();
    assert_eq!(session.era, Era::Legacy);
    assert_eq!(session.version, "2025-06-18");
    assert_eq!(
        session.instructions.as_deref(),
        Some("Legacy test server instructions.")
    );
    let result = client
        .call_tool(
            "add",
            json!({"a": 2, "b": 40}),
            None,
            call_options(Duration::from_secs(5)),
        )
        .await
        .unwrap();
    assert_eq!(result.structured, Some(json!({"sum": 42.0})));
    transport.close().await;
}

#[tokio::test]
async fn oldest_supported_legacy_revision_is_accepted() {
    let (transport, client) = connect(&["--era", "legacy", "--legacy-version", "2024-11-05"]).await;
    assert_eq!(client.session().version, "2024-11-05");
    transport.close().await;
}

#[tokio::test]
async fn a_legacy_server_that_stays_silent_is_detected_by_timeout() {
    let started = Instant::now();
    let (transport, client) = connect(&["--era", "legacy", "--silent-discover"]).await;
    assert_eq!(client.session().era, Era::Legacy);
    assert!(
        started.elapsed() >= Duration::from_millis(4500),
        "the probe must have waited for its timeout"
    );
    transport.close().await;
}

#[tokio::test]
async fn a_remembered_legacy_server_skips_the_probe() {
    // With a probe this long, connecting quickly proves the probe was skipped.
    let options = ClientOptions {
        era_hint: Some(Era::Legacy),
        probe_timeout: Duration::from_secs(20),
        ..fast_options()
    };
    let started = Instant::now();
    let (transport, client) = connect_with(
        &["--era", "legacy", "--silent-discover"],
        TransportLimits::default(),
        options,
    )
    .await;
    assert_eq!(client.session().era, Era::Legacy);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "no probe timeout should have been paid"
    );
    transport.close().await;
}

#[tokio::test]
async fn a_stale_legacy_hint_recovers_on_a_modern_only_server() {
    let options = ClientOptions {
        era_hint: Some(Era::Legacy),
        ..fast_options()
    };
    let (transport, client) =
        connect_with(&["--era", "modern"], TransportLimits::default(), options).await;
    assert_eq!(client.session().era, Era::Modern);
    transport.close().await;
}

#[tokio::test]
async fn dual_era_server_is_used_in_its_modern_form() {
    let (transport, client) =
        connect(&["--era", "dual", "--supported", "2026-07-28,2025-11-25"]).await;
    assert_eq!(client.session().era, Era::Modern);
    transport.close().await;
}

#[tokio::test]
async fn a_modern_server_without_our_revision_is_used_through_a_common_legacy_one() {
    // The server answers discover with UnsupportedProtocolVersion listing a legacy revision we speak.
    let (transport, client) = connect(&[
        "--era",
        "dual",
        "--supported",
        "2027-01-01,2025-11-25",
        "--legacy-version",
        "2025-11-25",
    ])
    .await;
    let session = client.session();
    assert_eq!(
        (session.era, session.version.as_str()),
        (Era::Legacy, "2025-11-25")
    );
    transport.close().await;
}

#[tokio::test]
async fn no_common_revision_is_an_error_not_a_guess() {
    let transport = Arc::new(
        StdioTransport::start(
            &spec(&["--era", "modern", "--supported", "2027-01-01"]),
            TransportLimits::default(),
        )
        .unwrap(),
    );
    let error = McpClient::connect(transport.clone() as Arc<dyn Transport>, fast_options())
        .await
        .err()
        .expect("must not connect");
    assert!(
        matches!(&error, McpError::UnsupportedVersion { offered } if offered == &["2027-01-01".to_string()]),
        "{error:?}"
    );
    transport.close().await;

    let transport = Arc::new(
        StdioTransport::start(
            &spec(&["--era", "legacy", "--legacy-version", "2019-01-01"]),
            TransportLimits::default(),
        )
        .unwrap(),
    );
    let error = McpClient::connect(transport.clone() as Arc<dyn Transport>, fast_options())
        .await
        .err()
        .expect("must not connect");
    assert!(
        matches!(error, McpError::UnsupportedVersion { .. }),
        "{error:?}"
    );
    transport.close().await;
}

#[tokio::test]
async fn tool_list_is_paginated_to_the_end() {
    for era in ["modern", "legacy"] {
        let (transport, client) =
            connect(&["--era", era, "--page-size", "4", "--extra-tools", "30"]).await;
        let listing = client.list_tools().await.unwrap();
        assert_eq!(listing.tools.len(), 19 + 30, "{era}");
        assert!(listing.rejected.is_empty(), "{:?}", listing.rejected);
        let names: Vec<&str> = listing.tools.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"echo") && names.contains(&"filler_029"));
        assert_eq!(
            listing.ttl_ms,
            if era == "modern" { Some(60_000) } else { None }
        );
        transport.close().await;
    }
}

#[tokio::test]
async fn pagination_is_bounded() {
    let options = ClientOptions {
        max_pages: 3,
        ..fast_options()
    };
    let (transport, client) = connect_with(
        &["--page-size", "2", "--extra-tools", "30"],
        TransportLimits::default(),
        options,
    )
    .await;
    let listing = client.list_tools().await.unwrap();
    assert_eq!(listing.tools.len(), 6);
    assert!(
        listing
            .rejected
            .iter()
            .any(|r| r.reason.contains("stopped after 3 pages"))
    );

    let options = ClientOptions {
        max_items: 5,
        ..fast_options()
    };
    let (transport2, client) = connect_with(
        &["--extra-tools", "30"],
        TransportLimits::default(),
        options,
    )
    .await;
    let listing = client.list_tools().await.unwrap();
    assert_eq!(listing.tools.len(), 5);
    transport.close().await;
    transport2.close().await;
}

#[tokio::test]
async fn malformed_tool_entries_are_skipped_not_fatal() {
    let (transport, client) = connect(&["--bad-tools"]).await;
    let listing = client.list_tools().await.unwrap();
    assert_eq!(listing.tools.len(), 19);
    let reasons: Vec<&str> = listing.rejected.iter().map(|r| r.reason.as_str()).collect();
    assert!(reasons.contains(&"missing name"));
    assert!(reasons.contains(&"inputSchema is missing or not an object"));
    assert!(reasons.contains(&"duplicate tool name"));
    assert_eq!(listing.rejected.len(), 4);
    transport.close().await;
}

#[tokio::test]
async fn tool_errors_and_protocol_errors_are_distinguished() {
    let (transport, client) = connect(&[]).await;
    let failed = client
        .call_tool(
            "fail",
            json!({}),
            None,
            call_options(Duration::from_secs(5)),
        )
        .await
        .unwrap();
    assert!(failed.is_error);
    assert_eq!(first_text(&failed.content), "the tool failed on purpose");

    let error = client
        .call_tool(
            "rpc_error",
            json!({}),
            None,
            call_options(Duration::from_secs(5)),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&error, McpError::Rpc(rpc) if rpc.code == -32000 && rpc.message == "deliberate protocol error"),
        "{error:?}"
    );

    let error = client
        .call_tool(
            "no_such_tool",
            json!({}),
            None,
            call_options(Duration::from_secs(5)),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&error, McpError::Rpc(rpc) if rpc.code == -32602),
        "{error:?}"
    );

    let error = client
        .call_tool(
            "echo",
            json!([1, 2]),
            None,
            call_options(Duration::from_secs(5)),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, McpError::Invalid(_)));
    transport.close().await;
}

#[tokio::test]
async fn typed_content_is_preserved() {
    let (transport, client) = connect(&[]).await;
    let result = client
        .call_tool(
            "media",
            json!({}),
            None,
            call_options(Duration::from_secs(5)),
        )
        .await
        .unwrap();
    assert!(
        matches!(&result.content[0], RawContent::Image { mime_type, .. } if mime_type == "image/png")
    );
    assert!(
        matches!(&result.content[1], RawContent::ResourceLink { uri, .. } if uri == "memo://hello")
    );
    assert!(
        matches!(&result.content[2], RawContent::Resource { text: Some(text), .. } if text == "embedded text")
    );
    transport.close().await;
}

#[tokio::test]
async fn a_call_times_out_and_the_server_is_told_to_stop() {
    for era in ["modern", "legacy"] {
        let (transport, client) = connect(&["--era", era]).await;
        let started = Instant::now();
        let error = client
            .call_tool(
                "slow",
                json!({"ms": 5000}),
                None,
                call_options(Duration::from_millis(300)),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(&error, McpError::Timeout { method, .. } if method == "tools/call"),
            "{error:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        // The cancellation notification reached the server: it logs the abort on stderr.
        let mut cancelled = false;
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if transport
                .diagnostics()
                .log_tail
                .iter()
                .any(|l| l.contains("cancelled at step"))
            {
                cancelled = true;
                break;
            }
        }
        assert!(
            cancelled,
            "{era}: the server never saw the cancellation: {:?}",
            transport.diagnostics().log_tail
        );
        // The connection is still usable, and the late response (none here) does not confuse it.
        let ok = client
            .call_tool(
                "echo",
                json!({"text": "still alive"}),
                None,
                call_options(Duration::from_secs(5)),
            )
            .await
            .unwrap();
        assert_eq!(first_text(&ok.content), "still alive");
        transport.close().await;
    }
}

#[tokio::test]
async fn a_call_can_be_cancelled() {
    let (transport, client) = connect(&[]).await;
    let cancel = CancellationToken::new();
    let options = CallOptions {
        timeout: Duration::from_secs(30),
        cancel: cancel.clone(),
        progress: None,
    };
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        trigger.cancel();
    });
    let started = Instant::now();
    let error = client
        .call_tool("slow", json!({"ms": 10_000}), None, options)
        .await
        .unwrap_err();
    assert!(matches!(error, McpError::Cancelled), "{error:?}");
    assert!(started.elapsed() < Duration::from_secs(2));
    transport.close().await;
}

#[tokio::test]
async fn progress_is_reported_while_a_call_runs() {
    for era in ["modern", "legacy"] {
        let (transport, client) = connect(&["--era", era]).await;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let options = CallOptions {
            timeout: Duration::from_secs(10),
            cancel: CancellationToken::new(),
            progress: Some(tx),
        };
        let result = client
            .call_tool("slow", json!({"ms": 300}), None, options)
            .await
            .unwrap();
        assert_eq!(first_text(&result.content), "slept 300ms");
        let mut reports = Vec::new();
        while let Ok(progress) = rx.try_recv() {
            reports.push(progress);
        }
        assert_eq!(reports.len(), 10, "{era}");
        assert_eq!(reports[9].progress, 10.0);
        assert_eq!(reports[9].total, Some(10.0));
        assert_eq!(reports[0].message.as_deref(), Some("step 1"));
        transport.close().await;
    }
}

#[tokio::test]
async fn concurrent_calls_are_matched_to_their_own_responses() {
    let (transport, client) = connect(&[]).await;
    let client = Arc::new(client);
    let started = Instant::now();
    let mut tasks = Vec::new();
    for i in 0..24u64 {
        let client = client.clone();
        tasks.push(tokio::spawn(async move {
            // Slower calls are issued first, so responses arrive out of order.
            let slow = client.call_tool(
                "slow",
                json!({"ms": 600 - i * 20}),
                None,
                call_options(Duration::from_secs(10)),
            );
            let add = client.call_tool(
                "add",
                json!({"a": i, "b": 1000}),
                None,
                call_options(Duration::from_secs(10)),
            );
            let (slow, add) = tokio::join!(slow, add);
            (
                i,
                first_text(&slow.unwrap().content),
                add.unwrap().structured,
            )
        }));
    }
    for task in tasks {
        let (i, slow, add) = task.await.unwrap();
        assert_eq!(slow, format!("slept {}ms", 600 - i * 20));
        assert_eq!(add, Some(json!({"sum": (i + 1000) as f64})));
    }
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "calls must run concurrently, took {:?}",
        started.elapsed()
    );
    transport.close().await;
}

#[tokio::test]
async fn malformed_output_is_skipped_and_counted() {
    let (transport, client) = connect(&[]).await;
    let result = client
        .call_tool(
            "garbage",
            json!({}),
            None,
            call_options(Duration::from_secs(5)),
        )
        .await
        .unwrap();
    assert_eq!(first_text(&result.content), "survived");
    let diagnostics = transport.diagnostics();
    // Two unparseable lines; the response to an unknown id is ignored silently.
    assert_eq!(diagnostics.malformed_messages, 2);
    assert!(
        diagnostics
            .log_tail
            .iter()
            .any(|l| l.contains("ignored a malformed message"))
    );

    // A server that only ever sends garbage cannot hang the caller.
    let error = client
        .call_tool(
            "garbage_only",
            json!({}),
            None,
            call_options(Duration::from_millis(300)),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, McpError::Timeout { .. }));
    assert_eq!(transport.diagnostics().malformed_messages, 3);
    transport.close().await;
}

#[tokio::test]
async fn an_oversized_message_fails_its_request_and_nothing_else() {
    let limits = TransportLimits {
        max_message_bytes: 64 * 1024,
        ..TransportLimits::default()
    };
    let (transport, client) = connect_with(&[], limits, fast_options()).await;
    let started = Instant::now();
    let error = client
        .call_tool(
            "big",
            json!({"bytes": 2_000_000}),
            None,
            call_options(Duration::from_secs(20)),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error, McpError::MessageTooLarge { limit } if limit == 64 * 1024),
        "{error:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "must fail on arrival, not by timeout"
    );
    assert_eq!(transport.diagnostics().oversized_messages, 1);
    // Framing recovered: the next exchange works.
    let ok = client
        .call_tool(
            "big",
            json!({"bytes": 1000}),
            None,
            call_options(Duration::from_secs(5)),
        )
        .await
        .unwrap();
    assert_eq!(first_text(&ok.content).len(), 1000);
    transport.close().await;
}

#[tokio::test]
async fn a_crash_fails_in_flight_calls_and_closes_the_connection() {
    let (transport, client) = connect(&[]).await;
    let mut events = client.events();
    let pid = transport.pid();
    let client = Arc::new(client);
    let other = {
        let client = client.clone();
        tokio::spawn(async move {
            client
                .call_tool(
                    "slow",
                    json!({"ms": 5000}),
                    None,
                    call_options(Duration::from_secs(20)),
                )
                .await
        })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    let error = client
        .call_tool(
            "crash",
            json!({}),
            None,
            call_options(Duration::from_secs(10)),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, McpError::ConnectionClosed(_)), "{error:?}");
    assert!(matches!(
        other.await.unwrap().unwrap_err(),
        McpError::ConnectionClosed(_)
    ));
    assert!(client.is_closed());
    assert!(matches!(
        client
            .call_tool(
                "echo",
                json!({"text": "x"}),
                None,
                call_options(Duration::from_secs(1))
            )
            .await
            .unwrap_err(),
        McpError::ConnectionClosed(_)
    ));
    let closed = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Ok(ServerEvent::Closed { .. }) = events.recv().await {
                break;
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "a Closed event must be published");
    assert!(
        transport
            .diagnostics()
            .log_tail
            .iter()
            .any(|l| l.contains("crashing on request")),
        "stderr is captured"
    );
    transport.close().await;
    assert!(wait_gone(pid, Duration::from_secs(5)).await);
}

#[tokio::test]
async fn a_server_that_dies_at_startup_is_reported_with_its_stderr() {
    let transport = Arc::new(
        StdioTransport::start(&spec(&["--crash-on-start"]), TransportLimits::default()).unwrap(),
    );
    let error = McpClient::connect(transport.clone() as Arc<dyn Transport>, fast_options())
        .await
        .err()
        .expect("must not connect");
    assert!(matches!(error, McpError::ConnectionClosed(_)), "{error:?}");
    transport.close().await;
    assert!(
        transport
            .diagnostics()
            .log_tail
            .iter()
            .any(|l| l.contains("fatal: refusing to start")),
        "{:?}",
        transport.diagnostics().log_tail
    );
}

#[tokio::test]
async fn clean_shutdown_leaves_no_process_behind() {
    let (transport, client) = connect(&[]).await;
    let pid = transport.pid();
    let reported: u32 = first_text(
        &client
            .call_tool("pid", json!({}), None, call_options(Duration::from_secs(5)))
            .await
            .unwrap()
            .content,
    )
    .parse()
    .unwrap();
    assert_eq!(pid, reported);
    assert!(process_exists(pid));
    let started = Instant::now();
    client.close().await;
    assert!(
        wait_gone(pid, Duration::from_secs(5)).await,
        "the server process must be gone after close"
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "the server exits when stdin closes; no forced kill needed"
    );
    assert!(client.is_closed());
}

#[cfg(windows)]
#[tokio::test]
async fn the_whole_process_tree_dies_with_the_connection() {
    // Closed cleanly: the grandchild the server left behind is killed with the job.
    let (transport, client) = connect(&[]).await;
    let child: u32 = first_text(
        &client
            .call_tool(
                "spawn_child",
                json!({}),
                None,
                call_options(Duration::from_secs(5)),
            )
            .await
            .unwrap()
            .content,
    )
    .parse()
    .unwrap();
    assert!(process_exists(child));
    client.close().await;
    assert!(wait_gone(transport.pid(), Duration::from_secs(5)).await);
    assert!(
        wait_gone(child, Duration::from_secs(5)).await,
        "grandchild leaked after close"
    );

    // Dropped without closing (as when the application crashes): still nothing survives.
    let (transport, client) = connect(&[]).await;
    let pid = transport.pid();
    let child: u32 = first_text(
        &client
            .call_tool(
                "spawn_child",
                json!({}),
                None,
                call_options(Duration::from_secs(5)),
            )
            .await
            .unwrap()
            .content,
    )
    .parse()
    .unwrap();
    assert!(process_exists(pid) && process_exists(child));
    drop(client);
    drop(transport);
    assert!(
        wait_gone(pid, Duration::from_secs(5)).await,
        "server leaked after drop"
    );
    assert!(
        wait_gone(child, Duration::from_secs(5)).await,
        "grandchild leaked after drop"
    );
}

#[cfg(windows)]
#[tokio::test]
async fn cmd_shims_are_launched_like_npx_and_cleaned_up() {
    // `npx` on Windows is `npx.cmd`: a batch file that starts the real program.
    let dir = tempfile::tempdir().unwrap();
    let shim = dir.path().join("fake-npx.cmd");
    std::fs::write(
        &shim,
        format!("@echo off\r\n\"{}\" %*\r\n", server_exe().display()),
    )
    .unwrap();
    let mut env = spec(&[]).env;
    let path = format!(
        "{};{}",
        dir.path().display(),
        aai_mcp::transport::env::lookup(&env, "PATH").unwrap_or_default()
    );
    env.retain(|k, _| !k.eq_ignore_ascii_case("PATH"));
    env.insert("PATH".into(), path);

    let program = aai_mcp::transport::process::resolve_program("fake-npx", &env, None).unwrap();
    assert_eq!(program, shim);
    let process = aai_mcp::transport::process::ProcessSpec {
        program,
        args: vec![
            "--era".into(),
            "modern".into(),
            "--banner".into(),
            "hello from the shim & co".into(),
        ],
        cwd: None,
        env,
    };
    let transport = Arc::new(StdioTransport::start(&process, TransportLimits::default()).unwrap());
    let client = McpClient::connect(transport.clone() as Arc<dyn Transport>, fast_options())
        .await
        .unwrap();
    let server_pid: u32 = first_text(
        &client
            .call_tool("pid", json!({}), None, call_options(Duration::from_secs(5)))
            .await
            .unwrap()
            .content,
    )
    .parse()
    .unwrap();
    // The process we spawned is cmd.exe; the server is its child.
    assert_ne!(server_pid, transport.pid());
    assert!(
        transport
            .diagnostics()
            .log_tail
            .iter()
            .any(|l| l.contains("hello from the shim & co")),
        "{:?}",
        transport.diagnostics().log_tail
    );
    client.close().await;
    assert!(wait_gone(transport.pid(), Duration::from_secs(5)).await);
    assert!(
        wait_gone(server_pid, Duration::from_secs(5)).await,
        "the real server behind the shim leaked"
    );
}

#[tokio::test]
async fn stderr_is_captured_into_a_bounded_sanitised_log() {
    let limits = TransportLimits {
        log_lines: 5,
        ..TransportLimits::default()
    };
    let (transport, client) =
        connect_with(&["--banner", "starting up"], limits, fast_options()).await;
    for i in 0..12 {
        client
            .call_tool(
                "stderr",
                json!({"text": format!("line {i} \u{001b}[31mred\u{001b}[0m")}),
                None,
                call_options(Duration::from_secs(5)),
            )
            .await
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let tail = transport.diagnostics().log_tail;
    assert_eq!(tail.len(), 5);
    assert_eq!(tail[4], "line 11 [31mred[0m");
    transport.close().await;
}

#[tokio::test]
async fn legacy_server_pings_are_answered() {
    let (transport, client) = connect(&["--era", "legacy"]).await;
    let result = client
        .call_tool(
            "ping_client",
            json!({}),
            None,
            call_options(Duration::from_secs(8)),
        )
        .await
        .unwrap();
    assert_eq!(first_text(&result.content), "pong received");
    transport.close().await;
}

#[tokio::test]
async fn a_request_for_user_input_is_refused_not_faked() {
    let (transport, client) = connect(&["--era", "modern"]).await;
    let error = client
        .call_tool(
            "needs_input",
            json!({}),
            None,
            call_options(Duration::from_secs(5)),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, McpError::InputRequired), "{error:?}");
    transport.close().await;
}

#[tokio::test]
async fn tool_list_changes_are_announced_in_both_eras() {
    for era in ["modern", "legacy"] {
        let (transport, client) = connect(&["--era", era, "--list-changed"]).await;
        let mut events = client.events();
        assert!(client.watch_tool_list().await.unwrap());
        if era == "modern" {
            let ack = tokio::time::timeout(Duration::from_secs(3), events.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(ack, ServerEvent::SubscriptionAcknowledged);
        }
        assert_eq!(client.list_tools().await.unwrap().tools.len(), 19);
        client
            .call_tool(
                "trigger_list_changed",
                json!({}),
                None,
                call_options(Duration::from_secs(5)),
            )
            .await
            .unwrap();
        let event = tokio::time::timeout(Duration::from_secs(3), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(event, ServerEvent::ToolsListChanged, "{era}");
        assert_eq!(client.list_tools().await.unwrap().tools.len(), 20);
        transport.close().await;
    }
    // A server that does not advertise listChanged is not subscribed to.
    let (transport, client) = connect(&[]).await;
    assert!(!client.watch_tool_list().await.unwrap());
    transport.close().await;
}

#[tokio::test]
async fn resources_can_be_listed_and_read() {
    let (transport, client) = connect(&[]).await;
    let resources = client.list_resources().await.unwrap();
    assert_eq!(resources.len(), 1);
    assert_eq!(resources[0].uri, "memo://hello");
    let contents = client.read_resource("memo://hello").await.unwrap();
    assert_eq!(
        contents[0].text.as_deref(),
        Some("hello from the test server")
    );
    assert!(matches!(
        client.read_resource("memo://nope").await.unwrap_err(),
        McpError::Rpc(_)
    ));
    // The server declares no prompts capability, so nothing is asked.
    assert!(client.list_prompts().await.unwrap().is_empty());
    transport.close().await;
}
