//! The Streamable HTTP transport against an in-process server (axum on a
//! loopback port). Nothing here touches the network beyond 127.0.0.1.

mod common;

use aai_core::EventBus;
use aai_mcp::client::{CallOptions, ClientOptions, McpClient};
use aai_mcp::transport::http::HttpTransport;
use aai_mcp::transport::{ServerEvent, Transport, TransportLimits};
use aai_mcp::{
    AccessScope, CallScope, CancellationToken, ConnectionState, Era, HttpAuth, HttpConfig,
    McpConfig, McpError, McpManager, McpTransport, MemorySecrets, NewMcpServer, SecretRef,
    SecretTemplate, ToolPolicyPatch, TrustLevel,
};
use aai_storage::Db;
use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use common::*;
use serde_json::{Value, json};
use std::convert::Infallible;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Modern,
    Legacy,
}

/// One request as the server saw it.
#[derive(Clone)]
struct Seen {
    http_method: &'static str,
    headers: HeaderMap,
    body: Value,
}

impl Seen {
    fn rpc_method(&self) -> &str {
        self.body
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

struct Mock {
    mode: Mode,
    /// Answer requests with an SSE stream instead of a JSON body.
    sse: bool,
    /// Required bearer token, if any.
    token: Option<&'static str>,
    seen: Mutex<Vec<Seen>>,
    /// Requests refused for lack of authorisation.
    refused: AtomicU64,
    sessions: Mutex<Vec<String>>,
    next_session: AtomicU64,
    /// Set when a client went away while a slow call was still running.
    abandoned: AtomicBool,
}

impl Mock {
    fn new(mode: Mode) -> Self {
        Self {
            mode,
            sse: false,
            token: None,
            seen: Mutex::new(Vec::new()),
            refused: AtomicU64::new(0),
            sessions: Mutex::new(Vec::new()),
            next_session: AtomicU64::new(1),
            abandoned: AtomicBool::new(false),
        }
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn count(&self, rpc_method: &str) -> usize {
        self.seen()
            .iter()
            .filter(|s| s.rpc_method() == rpc_method)
            .count()
    }

    fn last(&self, rpc_method: &str) -> Seen {
        self.seen()
            .into_iter()
            .rev()
            .find(|s| s.rpc_method() == rpc_method)
            .unwrap_or_else(|| panic!("the server never saw {rpc_method}"))
    }
}

fn tools() -> Value {
    json!([
        {"name": "echo", "description": "Echo the text back.", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}},
        {"name": "slow", "description": "Sleep, then answer.", "inputSchema": {"type": "object", "properties": {"ms": {"type": "integer"}}}},
        {"name": "big", "description": "A large answer.", "inputSchema": {"type": "object", "properties": {"bytes": {"type": "integer"}}}},
        {"name": "gr\u{fc}\u{df}e", "description": "A name that is not ASCII.", "inputSchema": {"type": "object"}},
        {"name": "regional", "description": "Routed by region.", "inputSchema": {"type": "object", "properties": {
            "region": {"type": "string", "x-mcp-header": "Region"}, "query": {"type": "string"}}}},
        {"name": "bad_header", "description": "Breaks the header rules.", "inputSchema": {"type": "object", "properties": {
            "blob": {"type": "object", "x-mcp-header": "Blob"}}}}
    ])
}

fn rpc_error(status: StatusCode, id: &Value, code: i64, message: &str) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
            .to_string(),
    )
        .into_response()
}

fn json_result(id: &Value, result: Value) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string(),
    )
        .into_response()
}

fn sse_frame(message: &Value) -> String {
    format!("event: message\ndata: {message}\n\n")
}

/// An SSE response fed from a channel; the sender learns when the client goes away.
fn sse_response() -> (tokio::sync::mpsc::Sender<String>, Response) {
    let (tx, rx) = tokio::sync::mpsc::channel::<String>(16);
    let stream = futures::stream::unfold(rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|frame| (Ok::<_, Infallible>(frame), rx))
    });
    let response = Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .body(Body::from_stream(stream))
        .unwrap();
    (tx, response)
}

async fn handle_post(State(mock): State<Arc<Mock>>, headers: HeaderMap, body: String) -> Response {
    if let Some(token) = mock.token
        && headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            != Some(&format!("Bearer {token}"))
    {
        mock.refused.fetch_add(1, Ordering::Relaxed);
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(body) = serde_json::from_str::<Value>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let seen = Seen {
        http_method: "POST",
        headers: headers.clone(),
        body: body.clone(),
    };
    mock.seen.lock().unwrap().push(seen.clone());
    let id = body.get("id").cloned().unwrap_or(Value::Null);
    let method = seen.rpc_method().to_string();
    let params = body.get("params").cloned().unwrap_or_else(|| json!({}));

    match mock.mode {
        Mode::Modern => {
            if method == "initialize" {
                return rpc_error(StatusCode::BAD_REQUEST, &id, -32601, "Method not found");
            }
            // A modern server checks that the headers repeat the body.
            let version_ok = seen.header("mcp-protocol-version") == Some("2026-07-28")
                && params
                    .pointer("/_meta/io.modelcontextprotocol~1protocolVersion")
                    .and_then(Value::as_str)
                    == Some("2026-07-28");
            if !version_ok || seen.header("mcp-method") != Some(method.as_str()) {
                return rpc_error(StatusCode::BAD_REQUEST, &id, -32020, "Header mismatch");
            }
            if params
                .pointer("/_meta/io.modelcontextprotocol~1clientCapabilities")
                .is_none()
            {
                return rpc_error(
                    StatusCode::BAD_REQUEST,
                    &id,
                    -32602,
                    "Missing client capabilities",
                );
            }
        }
        Mode::Legacy => {
            if method == "server/discover" {
                return rpc_error(StatusCode::BAD_REQUEST, &id, -32601, "Method not found");
            }
            if method == "initialize" {
                let session = format!(
                    "session-{}",
                    mock.next_session.fetch_add(1, Ordering::Relaxed)
                );
                mock.sessions.lock().unwrap().push(session.clone());
                let result = json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "mock-legacy", "version": "1"}});
                let mut response = json_result(&id, result);
                response
                    .headers_mut()
                    .insert("mcp-session-id", session.parse().unwrap());
                return response;
            }
            match seen.header("mcp-session-id") {
                None => return rpc_error(StatusCode::BAD_REQUEST, &id, -32600, "Missing session"),
                Some(session) if !mock.sessions.lock().unwrap().iter().any(|s| s == session) => {
                    return StatusCode::NOT_FOUND.into_response();
                }
                Some(_) => {}
            }
            if id.is_null() {
                // A notification or a response: acknowledged, no body.
                return StatusCode::ACCEPTED.into_response();
            }
        }
    }

    match method.as_str() {
        "server/discover" => json_result(
            &id,
            json!({
                "supportedVersions": ["2026-07-28"],
                "capabilities": {"tools": {"listChanged": true}},
                "_meta": {"io.modelcontextprotocol/serverInfo": {"name": "mock-modern", "version": "2"}},
                "instructions": "Use the tools."
            }),
        ),
        "tools/list" => json_result(&id, json!({"tools": tools()})),
        "subscriptions/listen" => {
            let (tx, response) = sse_response();
            tokio::spawn(async move {
                let _ = tx.send(sse_frame(&json!({"jsonrpc": "2.0", "method": "notifications/subscriptions/acknowledged", "params": {}}))).await;
                tokio::time::sleep(Duration::from_millis(100)).await;
                let _ = tx
                    .send(sse_frame(
                        &json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}),
                    ))
                    .await;
                tx.closed().await;
            });
            response
        }
        "tools/call" => call_tool(&mock, &id, &params).await,
        _ => rpc_error(StatusCode::OK, &id, -32601, "Method not found"),
    }
}

async fn call_tool(mock: &Arc<Mock>, id: &Value, params: &Value) -> Response {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let text = |t: String| json!({"content": [{"type": "text", "text": t}]});
    match name {
        "slow" => {
            let ms = arguments.get("ms").and_then(Value::as_u64).unwrap_or(100);
            let token = params.pointer("/_meta/progressToken").cloned();
            let (tx, response) = sse_response();
            let (mock, id) = (mock.clone(), id.clone());
            tokio::spawn(async move {
                if let Some(token) = token {
                    let progress = json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progressToken": token, "progress": 1, "total": 2, "message": "halfway"}});
                    let _ = tx.send(sse_frame(&progress)).await;
                }
                tokio::select! {
                    () = tx.closed() => mock.abandoned.store(true, Ordering::Relaxed),
                    () = tokio::time::sleep(Duration::from_millis(ms)) => {
                        let _ = tx.send(sse_frame(&json!({"jsonrpc": "2.0", "id": id, "result": text("done".into())}))).await;
                    }
                }
            });
            response
        }
        "big" => json_result(
            id,
            text("x".repeat(arguments.get("bytes").and_then(Value::as_u64).unwrap_or(0) as usize)),
        ),
        "not_json" => (
            [(header::CONTENT_TYPE, "application/json")],
            "{\"jsonrpc\": \"2.0\", oops",
        )
            .into_response(),
        "html" => (
            [(header::CONTENT_TYPE, "text/html")],
            "<html>gateway</html>",
        )
            .into_response(),
        "boom" => (StatusCode::INTERNAL_SERVER_ERROR, "upstream exploded").into_response(),
        "wrong_id" => json_result(&json!(987_654), text("for someone else".into())),
        "sse_garbage" => {
            let (tx, response) = sse_response();
            let id = id.clone();
            tokio::spawn(async move {
                let _ = tx
                    .send(": a comment\n\ndata: this is not json\n\n".to_string())
                    .await;
                let _ = tx.send(sse_frame(&json!({"jsonrpc": "2.0", "id": id, "result": text("after garbage".into())}))).await;
            });
            response
        }
        _ => {
            let reply = text(
                arguments
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or(name)
                    .to_string(),
            );
            if mock.sse {
                let (tx, response) = sse_response();
                let frame = sse_frame(&json!({"jsonrpc": "2.0", "id": id, "result": reply}));
                tokio::spawn(async move {
                    let _ = tx.send(frame).await;
                });
                response
            } else {
                json_result(id, reply)
            }
        }
    }
}

async fn handle_get(State(mock): State<Arc<Mock>>, headers: HeaderMap) -> Response {
    mock.seen.lock().unwrap().push(Seen {
        http_method: "GET",
        headers,
        body: Value::Null,
    });
    StatusCode::METHOD_NOT_ALLOWED.into_response()
}

async fn handle_delete(State(mock): State<Arc<Mock>>, headers: HeaderMap) -> Response {
    if let Some(session) = headers.get("mcp-session-id").and_then(|v| v.to_str().ok()) {
        mock.sessions.lock().unwrap().retain(|s| s != session);
    }
    mock.seen.lock().unwrap().push(Seen {
        http_method: "DELETE",
        headers,
        body: Value::Null,
    });
    StatusCode::OK.into_response()
}

/// Serve `mock` on a loopback port; returns the endpoint URL.
async fn serve(mock: Mock) -> (Arc<Mock>, String) {
    let mock = Arc::new(mock);
    let app = Router::new()
        .route(
            "/mcp",
            post(handle_post).get(handle_get).delete(handle_delete),
        )
        .with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (mock, url)
}

fn http_options() -> ClientOptions {
    ClientOptions {
        mirror_param_headers: true,
        ..fast_options()
    }
}

async fn client_for(
    url: &str,
    headers: Vec<(String, String)>,
    limits: TransportLimits,
) -> Result<McpClient, McpError> {
    let transport = Arc::new(HttpTransport::new(
        url,
        headers,
        limits,
        Duration::from_secs(5),
    )?);
    McpClient::connect(transport as Arc<dyn Transport>, http_options()).await
}

async fn client(url: &str) -> McpClient {
    client_for(url, Vec::new(), TransportLimits::default())
        .await
        .expect("negotiation succeeds")
}

fn quick() -> CallOptions {
    call_options(Duration::from_secs(10))
}

#[tokio::test]
async fn a_modern_server_is_used_statelessly_with_mirrored_headers() {
    let (mock, url) = serve(Mock::new(Mode::Modern)).await;
    let client = client(&url).await;
    let session = client.session();
    assert_eq!(
        (session.era, session.version.as_str()),
        (Era::Modern, "2026-07-28")
    );
    assert_eq!(session.server_info.unwrap().name, "mock-modern");
    assert_eq!(
        mock.count("initialize"),
        0,
        "a modern server is never sent initialize"
    );

    let listing = client.list_tools().await.unwrap();
    assert_eq!(listing.tools.len(), 5);
    // A tool whose header annotations break the rules must not be offered on this transport.
    assert_eq!(listing.rejected.len(), 1);
    assert_eq!(listing.rejected[0].name, "bad_header");

    let result = client
        .call_tool("echo", json!({"text": "over http"}), None, quick())
        .await
        .unwrap();
    assert_eq!(first_text(&result.content), "over http");
    let call = mock.last("tools/call");
    assert_eq!(call.header("mcp-protocol-version"), Some("2026-07-28"));
    assert_eq!(call.header("mcp-method"), Some("tools/call"));
    assert_eq!(call.header("mcp-name"), Some("echo"));
    assert_eq!(
        call.header("mcp-session-id"),
        None,
        "the modern revision has no sessions"
    );
    assert!(
        call.header("accept").unwrap().contains("text/event-stream")
            && call.header("accept").unwrap().contains("application/json")
    );
    assert_eq!(
        call.body["params"]["_meta"]["io.modelcontextprotocol/clientInfo"]["name"],
        "AmericanAI"
    );

    // Names that are not plain ASCII travel base64-encoded in the header.
    client
        .call_tool("gr\u{fc}\u{df}e", json!({}), None, quick())
        .await
        .unwrap();
    assert_eq!(
        mock.last("tools/call").header("mcp-name"),
        Some("=?base64?Z3LDvMOfZQ==?=")
    );

    // Annotated arguments are repeated as Mcp-Param-* headers.
    let regional = listing.tools.iter().find(|t| t.name == "regional").unwrap();
    client
        .call_tool(
            "regional",
            json!({"region": "eu-west-1", "query": "q"}),
            Some(&regional.input_schema),
            quick(),
        )
        .await
        .unwrap();
    let call = mock.last("tools/call");
    assert_eq!(call.header("mcp-param-region"), Some("eu-west-1"));
    assert_eq!(call.header("mcp-param-query"), None);

    client.close().await;
    assert!(
        mock.seen().iter().all(|s| s.http_method == "POST"),
        "no GET stream and no DELETE in the modern revision"
    );
}

#[tokio::test]
async fn sse_responses_deliver_progress_then_the_result() {
    let mut mock = Mock::new(Mode::Modern);
    mock.sse = true;
    let (_mock, url) = serve(mock).await;
    let client = client(&url).await;
    assert_eq!(
        first_text(
            &client
                .call_tool("echo", json!({"text": "streamed"}), None, quick())
                .await
                .unwrap()
                .content
        ),
        "streamed"
    );

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let options = CallOptions {
        timeout: Duration::from_secs(10),
        cancel: CancellationToken::new(),
        progress: Some(tx),
    };
    let result = client
        .call_tool("slow", json!({"ms": 150}), None, options)
        .await
        .unwrap();
    assert_eq!(first_text(&result.content), "done");
    let progress = rx
        .try_recv()
        .expect("a progress notification arrived before the result");
    assert_eq!(progress.message.as_deref(), Some("halfway"));

    // Junk on the stream is skipped, not fatal.
    assert_eq!(
        first_text(
            &client
                .call_tool("sse_garbage", json!({}), None, quick())
                .await
                .unwrap()
                .content
        ),
        "after garbage"
    );
    assert_eq!(client.diagnostics().malformed_messages, 1);
}

#[tokio::test]
async fn abandoning_a_modern_request_closes_its_stream() {
    let (mock, url) = serve(Mock::new(Mode::Modern)).await;
    let client = client(&url).await;

    let error = client
        .call_tool(
            "slow",
            json!({"ms": 30_000}),
            None,
            call_options(Duration::from_millis(200)),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, McpError::Timeout { .. }), "{error:?}");
    let mut noticed = false;
    for _ in 0..60 {
        if mock.abandoned.load(Ordering::Relaxed) {
            noticed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(noticed, "the server never saw the stream close");
    assert_eq!(
        mock.count("notifications/cancelled"),
        0,
        "the modern revision cancels by closing the stream"
    );

    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        trigger.cancel();
    });
    let options = CallOptions {
        timeout: Duration::from_secs(10),
        cancel,
        progress: None,
    };
    assert!(matches!(
        client
            .call_tool("slow", json!({"ms": 30_000}), None, options)
            .await
            .unwrap_err(),
        McpError::Cancelled
    ));
    // The client is still usable.
    assert!(
        client
            .call_tool("echo", json!({"text": "still here"}), None, quick())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_legacy_server_gets_initialize_and_a_session() {
    let (mock, url) = serve(Mock::new(Mode::Legacy)).await;
    let client = client(&url).await;
    let session = client.session();
    assert_eq!(
        (session.era, session.version.as_str()),
        (Era::Legacy, "2025-06-18")
    );
    assert_eq!(mock.count("server/discover"), 1);
    assert_eq!(mock.count("initialize"), 1);
    assert_eq!(mock.count("notifications/initialized"), 1);
    assert_eq!(mock.last("initialize").header("mcp-session-id"), None);
    assert_eq!(
        mock.last("notifications/initialized")
            .header("mcp-session-id"),
        Some("session-1")
    );

    assert_eq!(client.list_tools().await.unwrap().tools.len(), 5);
    let result = client
        .call_tool("echo", json!({"text": "legacy"}), None, quick())
        .await
        .unwrap();
    assert_eq!(first_text(&result.content), "legacy");
    let call = mock.last("tools/call");
    assert_eq!(call.header("mcp-session-id"), Some("session-1"));
    assert_eq!(call.header("mcp-protocol-version"), Some("2025-06-18"));
    assert_eq!(
        call.header("mcp-method"),
        None,
        "header mirroring belongs to the modern revision only"
    );
    assert!(call.body["params"].get("_meta").is_none());

    // The server forgets the session: the client starts a new one and repeats the refused request.
    mock.sessions.lock().unwrap().clear();
    let result = client
        .call_tool("echo", json!({"text": "after expiry"}), None, quick())
        .await
        .unwrap();
    assert_eq!(first_text(&result.content), "after expiry");
    assert_eq!(mock.count("initialize"), 2);
    assert_eq!(
        mock.last("tools/call").header("mcp-session-id"),
        Some("session-2")
    );

    // Legacy cancellation is an explicit notification.
    let error = client
        .call_tool(
            "slow",
            json!({"ms": 30_000}),
            None,
            call_options(Duration::from_millis(200)),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, McpError::Timeout { .. }));
    let mut cancelled = false;
    for _ in 0..60 {
        if mock.count("notifications/cancelled") == 1 {
            cancelled = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(cancelled, "notifications/cancelled was never sent");
    assert!(mock.last("notifications/cancelled").body["params"]["requestId"].is_u64());

    // Closing ends the session explicitly.
    client.close().await;
    let delete = mock
        .seen()
        .into_iter()
        .find(|s| s.http_method == "DELETE")
        .expect("the session was deleted");
    assert_eq!(delete.header("mcp-session-id"), Some("session-2"));
    assert!(mock.sessions.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_authorisation_failure_is_reported_as_such_and_not_retried_as_another_revision() {
    let mut mock = Mock::new(Mode::Modern);
    mock.token = Some("s3cret-token");
    let (mock, url) = serve(mock).await;

    let error = client_for(&url, Vec::new(), TransportLimits::default())
        .await
        .err()
        .expect("must fail");
    assert!(matches!(error, McpError::Auth { status: 401 }), "{error:?}");
    assert_eq!(
        mock.refused.load(Ordering::Relaxed),
        1,
        "one refused probe; no fallback to initialize"
    );

    let error = client_for(
        &url,
        vec![("Authorization".into(), "Bearer wrong".into())],
        TransportLimits::default(),
    )
    .await
    .err()
    .expect("must fail");
    assert!(matches!(error, McpError::Auth { status: 401 }));
    assert!(
        !format!("{error:?} {error}").contains("wrong"),
        "credentials never appear in errors"
    );

    let client = client_for(
        &url,
        vec![("Authorization".into(), "Bearer s3cret-token".into())],
        TransportLimits::default(),
    )
    .await
    .unwrap();
    assert!(
        client
            .call_tool("echo", json!({"text": "in"}), None, quick())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn bad_responses_fail_their_request_only() {
    let (_mock, url) = serve(Mock::new(Mode::Modern)).await;
    let limits = TransportLimits {
        max_message_bytes: 64 * 1024,
        ..TransportLimits::default()
    };
    let client = client_for(&url, Vec::new(), limits).await.unwrap();

    let error = client
        .call_tool("big", json!({"bytes": 300_000}), None, quick())
        .await
        .unwrap_err();
    assert!(
        matches!(error, McpError::MessageTooLarge { limit: 65_536 }),
        "{error:?}"
    );
    assert!(matches!(
        client
            .call_tool("not_json", json!({}), None, quick())
            .await
            .unwrap_err(),
        McpError::Protocol(_)
    ));
    assert!(matches!(
        client
            .call_tool("html", json!({}), None, quick())
            .await
            .unwrap_err(),
        McpError::Protocol(_)
    ));
    let error = client
        .call_tool("boom", json!({}), None, quick())
        .await
        .unwrap_err();
    assert!(
        matches!(&error, McpError::Http { status: 500, detail } if detail.contains("upstream exploded")),
        "{error:?}"
    );
    // A response for some other request id is not ours.
    assert!(matches!(
        client
            .call_tool("wrong_id", json!({}), None, quick())
            .await
            .unwrap_err(),
        McpError::Protocol(_)
    ));
    // An oversized request is refused before it is sent.
    let error = client
        .call_tool("echo", json!({"text": "y".repeat(100_000)}), None, quick())
        .await
        .unwrap_err();
    assert!(matches!(error, McpError::MessageTooLarge { .. }));

    assert_eq!(
        first_text(
            &client
                .call_tool("echo", json!({"text": "fine"}), None, quick())
                .await
                .unwrap()
                .content
        ),
        "fine"
    );
    assert_eq!(client.diagnostics().oversized_messages, 1);
}

#[tokio::test]
async fn an_unreachable_server_is_a_transport_error() {
    // Bind and drop to get a port nothing listens on.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    drop(listener);
    let error = client_for(&url, Vec::new(), TransportLimits::default())
        .await
        .err()
        .expect("must fail");
    assert!(matches!(error, McpError::Transport(_)), "{error:?}");
}

#[tokio::test]
async fn change_notifications_arrive_over_a_listen_stream() {
    let (mock, url) = serve(Mock::new(Mode::Modern)).await;
    let client = client(&url).await;
    let mut events = client.events();
    assert!(client.watch_tool_list().await.unwrap());
    let first = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first, ServerEvent::SubscriptionAcknowledged);
    let second = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second, ServerEvent::ToolsListChanged);
    let listen = mock.last("subscriptions/listen");
    assert_eq!(
        listen.body["params"]["notifications"]["toolsListChanged"],
        true
    );
    assert_eq!(listen.header("mcp-method"), Some("subscriptions/listen"));
    client.close().await;
}

#[tokio::test]
async fn a_legacy_server_without_a_get_stream_is_tolerated() {
    let (mock, url) = serve(Mock::new(Mode::Legacy)).await;
    let transport = Arc::new(
        HttpTransport::new(
            &url,
            Vec::new(),
            TransportLimits::default(),
            Duration::from_secs(5),
        )
        .unwrap(),
    );
    let mut events = transport.events();
    transport.set_protocol(aai_mcp::transport::ProtocolState {
        era: Some(Era::Legacy),
        version: Some("2025-06-18".into()),
    });
    transport.listen(None).await.unwrap();
    let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(&event, ServerEvent::SubscriptionEnded { reason } if reason.contains("405")),
        "{event:?}"
    );
    assert!(mock.seen().iter().any(|s| s.http_method == "GET"));
}

async fn manager(secrets: Arc<MemorySecrets>) -> McpManager {
    let db = Db::open_in_memory().await.unwrap();
    let config = McpConfig {
        probe_timeout: Duration::from_millis(800),
        ..McpConfig::default()
    };
    McpManager::new(&db, EventBus::new(64), secrets, config)
}

#[tokio::test]
async fn the_manager_uses_a_remote_server_with_a_bearer_token_from_the_secret_store() {
    let mut mock = Mock::new(Mode::Modern);
    mock.token = Some("s3cret-token");
    let (mock, url) = serve(mock).await;
    let secrets = Arc::new(MemorySecrets::new());
    let manager = manager(secrets.clone()).await;

    let mut config = HttpConfig::new(url);
    config.auth = HttpAuth::Bearer {
        token: SecretRef::new("remote-token"),
    };
    config
        .headers
        .insert("X-Tenant".into(), SecretTemplate::plain("acme"));
    let mut new = NewMcpServer::new(
        "Remote",
        McpTransport::Http(config),
        AccessScope::everyone(),
    );
    new.trust = TrustLevel::Standard;
    let server = manager.add_server(new).await.unwrap();

    // Nothing is launched locally, so there is no launch approval; the secret is needed though.
    let status = manager.status(server.id).await.unwrap();
    assert!(!status.launch.required);
    assert_eq!(status.state, ConnectionState::Disconnected);
    assert!(matches!(
        manager.connect(server.id).await.unwrap_err(),
        McpError::SecretMissing(_)
    ));

    secrets.set("remote-token", "not-the-token");
    let error = manager.connect(server.id).await.unwrap_err();
    assert!(matches!(error, McpError::Auth { status: 401 }), "{error:?}");
    assert!(
        manager
            .status(server.id)
            .await
            .unwrap()
            .last_error
            .is_some()
    );

    secrets.set("remote-token", "s3cret-token");
    let mut status = manager.connect(server.id).await;
    if matches!(status, Err(McpError::Backoff { .. })) {
        tokio::time::sleep(Duration::from_millis(1200)).await;
        status = manager.connect(server.id).await;
    }
    let status = status.unwrap();
    assert!(status.connected);
    assert_eq!(status.protocol_version.as_deref(), Some("2026-07-28"));
    assert_eq!(status.pid, None);
    assert_eq!(
        mock.last("server/discover").header("x-tenant"),
        Some("acme")
    );

    // Remote tools start disabled like any others, and the header-rule breaker is not offered at all.
    let tools = manager.list_tools(Some(server.id)).await.unwrap();
    assert_eq!(tools.len(), 5);
    assert!(tools.iter().all(|t| !t.policy.enabled && !t.usable));
    let caller = CallScope::employee("company-1", "employee-1");
    assert!(manager.tool_specs_for(&caller).await.unwrap().is_empty());

    let regional = tools.iter().find(|t| t.name == "regional").unwrap();
    manager
        .approve_tool(server.id, "regional", &regional.definition_hash, "tester")
        .await
        .unwrap();
    let patch = ToolPolicyPatch {
        enabled: Some(true),
        requires_approval: Some(false),
        ..Default::default()
    };
    let exposed = manager
        .set_tool_policy(server.id, "regional", patch)
        .await
        .unwrap()
        .exposed_name;
    assert_eq!(exposed, "mcp.remote.regional");
    // The schema shown to models has the routing annotation stripped; the header is still sent.
    let specs = manager.tool_specs_for(&caller).await.unwrap();
    assert!(!specs[0].input_schema.to_string().contains("x-mcp-header"));
    let result = manager
        .call(
            &caller,
            &exposed,
            json!({"region": "us-east-2", "query": "hello"}),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(result.text(), "regional");
    let call = mock.last("tools/call");
    assert_eq!(call.header("mcp-param-region"), Some("us-east-2"));
    assert_eq!(call.header("authorization"), Some("Bearer s3cret-token"));

    // The token is only ever a reference in the database.
    manager.shutdown().await;
}

#[tokio::test]
async fn remote_servers_must_use_https_unless_they_are_local() {
    let manager = manager(Arc::new(MemorySecrets::new())).await;
    let plain = NewMcpServer::new(
        "Plain",
        McpTransport::Http(HttpConfig::new("http://mcp.example.com/mcp")),
        AccessScope::everyone(),
    );
    assert!(matches!(
        manager.add_server(plain).await.unwrap_err(),
        McpError::Invalid(_)
    ));
    let with_credentials = NewMcpServer::new(
        "Creds",
        McpTransport::Http(HttpConfig::new("https://user:pw@mcp.example.com/mcp")),
        AccessScope::everyone(),
    );
    assert!(matches!(
        manager.add_server(with_credentials).await.unwrap_err(),
        McpError::Invalid(_)
    ));
    let fine = NewMcpServer::new(
        "Fine",
        McpTransport::Http(HttpConfig::new("https://mcp.example.com/mcp")),
        AccessScope::everyone(),
    );
    assert!(manager.add_server(fine).await.is_ok());
}
