use super::*;
use crate::descriptor::PermissionSet;
use crate::workspace::Workspace;
use aai_core::id::{EmployeeId, RunId};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn ctx(perms: &[&str]) -> (tempfile::TempDir, ToolContext) {
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let permissions: PermissionSet = perms.iter().copied().collect();
    (
        dir,
        ToolContext::new(RunId::new(), EmployeeId::new(), ws).with_permissions(permissions),
    )
}

/// A tiny loopback HTTP server: no network access needed.
async fn serve() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let request = String::from_utf8_lossy(&request).into_owned();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                let reply = |status: &str, headers: &str, body: &[u8]| {
                    let mut out = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n", body.len()).into_bytes();
                    out.extend_from_slice(body);
                    out
                };
                let response = match path.as_str() {
                    "/hello" => reply(
                        "200 OK",
                        "Content-Type: text/plain\r\n",
                        b"hello from loopback",
                    ),
                    "/big" => reply(
                        "200 OK",
                        "Content-Type: text/plain\r\n",
                        "0123456789".repeat(5000).as_bytes(),
                    ),
                    "/binary" => reply(
                        "200 OK",
                        "Content-Type: application/octet-stream\r\n",
                        &[0u8, 1, 2, 3, 0, 255],
                    ),
                    "/redirect" => reply("302 Found", "Location: /hello\r\n", b""),
                    "/loop" => reply("302 Found", "Location: /loop\r\n", b""),
                    "/to-other" => reply("302 Found", "Location: http://localhost/hello\r\n", b""),
                    "/to-file" => {
                        reply("302 Found", "Location: file:///C:/Windows/win.ini\r\n", b"")
                    }
                    "/echo-method" => reply(
                        "200 OK",
                        "Content-Type: text/plain\r\n",
                        request.lines().next().unwrap_or("").as_bytes(),
                    ),
                    "/hang" => {
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        return;
                    }
                    _ => reply("404 Not Found", "Content-Type: text/plain\r\n", b"nope"),
                };
                let _ = socket.write_all(&response).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    addr
}

#[test]
fn address_classification() {
    let local = [
        "127.0.0.1",
        "127.8.8.8",
        "10.0.0.1",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "169.254.169.254",
        "0.0.0.0",
        "100.64.0.1",
        "192.0.0.1",
        "192.0.2.1",
        "198.18.0.1",
        "198.51.100.7",
        "203.0.113.9",
        "224.0.0.1",
        "240.0.0.1",
        "255.255.255.255",
        "::1",
        "::",
        "fe80::1",
        "fc00::1",
        "fd12:3456::1",
        "ff02::1",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
        "::ffff:169.254.169.254",
        "::127.0.0.1",
        "64:ff9b::7f00:1",
        "64:ff9b::a00:1",
        "2002:7f00:1::1",
        "2002:c0a8:101::1",
        "2001:db8::1",
        "fec0::1",
    ];
    for ip in local {
        assert!(
            !is_public_ip(ip.parse().unwrap()),
            "{ip} must be treated as local"
        );
    }
    let public = [
        "1.1.1.1",
        "8.8.8.8",
        "93.184.216.34",
        "172.32.0.1",
        "100.128.0.1",
        "2606:4700:4700::1111",
        "::ffff:8.8.8.8",
        "64:ff9b::808:808",
    ];
    for ip in public {
        assert!(is_public_ip(ip.parse().unwrap()), "{ip} is public");
    }
}

#[test]
fn rejects_non_http_schemes_credentials_and_garbage() {
    for url in [
        "file:///C:/Windows/win.ini",
        "ftp://example.com/x",
        "data:text/plain,hi",
        "javascript:alert(1)",
        "gopher://x",
        "not a url",
        "//example.com",
    ] {
        assert!(
            matches!(parse_url(url), Err(ToolError::InvalidArguments(_))),
            "{url}"
        );
    }
    assert!(matches!(
        parse_url("https://user:pw@example.com/"),
        Err(ToolError::InvalidArguments(_))
    ));
    assert!(matches!(
        parse_url("https://token@example.com/"),
        Err(ToolError::InvalidArguments(_))
    ));
    assert!(parse_url("https://example.com/path?q=1").is_ok());
}

#[tokio::test]
async fn blocks_local_destinations_without_the_permission() {
    let server = serve().await;
    let (_d, ctx) = ctx(&[perm::HTTP_FETCH]);
    let tool = HttpFetch::new();
    let urls = [
        format!("http://127.0.0.1:{}/hello", server.port()),
        format!("http://localhost:{}/hello", server.port()),
        format!("http://[::1]:{}/hello", server.port()),
        format!("http://[::ffff:127.0.0.1]:{}/hello", server.port()),
        // Alternative spellings of 127.0.0.1 that URL parsing normalises.
        format!("http://2130706433:{}/hello", server.port()),
        format!("http://0x7f.0.0.1:{}/hello", server.port()),
        format!("http://127.1:{}/hello", server.port()),
        "http://169.254.169.254/latest/meta-data/".to_string(),
        "http://10.0.0.1/".to_string(),
        "http://192.168.1.1/admin".to_string(),
        "http://0.0.0.0/".to_string(),
    ];
    for url in urls {
        let err = tool.execute(&ctx, json!({"url": url})).await.unwrap_err();
        assert!(
            matches!(err, ToolError::BlockedAddress(_)),
            "{url} => {err:?}"
        );
    }
}

#[test]
fn literal_local_addresses_demand_the_permission_at_assessment() {
    let (_d, ctx) = ctx(&[perm::HTTP_FETCH]);
    let tool = HttpFetch::new();
    let a = tool
        .assess(&ctx, &json!({"url": "http://127.0.0.1:8080/x?token=abc"}))
        .unwrap();
    assert_eq!(a.extra_permissions, vec![perm::HTTP_LOCAL.to_string()]);
    assert!(
        !a.summary.contains("abc"),
        "query strings are kept out of summaries: {}",
        a.summary
    );
    let a = tool
        .assess(&ctx, &json!({"url": "https://example.com/"}))
        .unwrap();
    assert!(a.extra_permissions.is_empty());
    assert_eq!(a.risk, RiskLevel::Low);
}

#[tokio::test]
async fn fetches_from_loopback_when_local_endpoints_are_permitted() {
    let server = serve().await;
    let (_d, ctx) = ctx(&[perm::HTTP_FETCH, perm::HTTP_LOCAL]);
    let tool = HttpFetch::new();
    let out = tool
        .execute(
            &ctx,
            json!({"url": format!("http://127.0.0.1:{}/hello", server.port())}),
        )
        .await
        .unwrap();
    assert!(out.untrusted, "web content is always untrusted");
    assert_eq!(out.data["status"], 200);
    assert!(
        out.content.ends_with("hello from loopback"),
        "{}",
        out.content
    );

    // A hostname goes through resolution and address pinning.
    let out = tool
        .execute(
            &ctx,
            json!({"url": format!("http://localhost:{}/echo-method", server.port())}),
        )
        .await
        .unwrap();
    assert!(out.content.contains("GET /echo-method"), "{}", out.content);

    let out = tool
        .execute(
            &ctx,
            json!({"url": format!("http://127.0.0.1:{}/missing", server.port())}),
        )
        .await
        .unwrap();
    assert_eq!(out.data["status"], 404);
    assert_eq!(out.data["ok"], false);
}

#[tokio::test]
async fn caps_the_response_size() {
    let server = serve().await;
    let (_d, ctx) = ctx(&[perm::HTTP_FETCH, perm::HTTP_LOCAL]);
    let out = HttpFetch::new()
        .execute(
            &ctx,
            json!({"url": format!("http://127.0.0.1:{}/big", server.port()), "max_bytes": 1000}),
        )
        .await
        .unwrap();
    assert!(out.truncated);
    assert_eq!(out.data["bytes"], 1000);
    assert!(
        out.content
            .contains("[... response truncated at 1000 bytes ...]")
    );
}

#[tokio::test]
async fn binary_bodies_are_not_returned() {
    let server = serve().await;
    let (_d, ctx) = ctx(&[perm::HTTP_FETCH, perm::HTTP_LOCAL]);
    let out = HttpFetch::new()
        .execute(
            &ctx,
            json!({"url": format!("http://127.0.0.1:{}/binary", server.port())}),
        )
        .await
        .unwrap();
    assert_eq!(out.data["binary"], true);
    assert!(out.content.contains("[binary content omitted: 6 bytes"));
}

#[tokio::test]
async fn redirects_are_followed_and_each_hop_is_vetted() {
    let server = serve().await;
    let (_d, ctx) = ctx(&[perm::HTTP_FETCH, perm::HTTP_LOCAL]);
    let tool = HttpFetch::new();
    let base = format!("http://127.0.0.1:{}", server.port());

    let out = tool
        .execute(&ctx, json!({"url": format!("{base}/redirect")}))
        .await
        .unwrap();
    assert_eq!(out.data["redirects"], 1);
    assert!(out.content.ends_with("hello from loopback"));

    let err = tool
        .execute(&ctx, json!({"url": format!("{base}/to-file")}))
        .await
        .unwrap_err();
    assert!(
        matches!(err, ToolError::Network(ref m) if m.contains("refused redirect")),
        "{err:?}"
    );

    let err = tool
        .execute(&ctx, json!({"url": format!("{base}/loop")}))
        .await
        .unwrap_err();
    assert!(
        matches!(err, ToolError::Network(ref m) if m.contains("redirects")),
        "{err:?}"
    );
}

#[tokio::test]
async fn enforces_the_time_limit() {
    let server = serve().await;
    let (_d, ctx) = ctx(&[perm::HTTP_FETCH, perm::HTTP_LOCAL]);
    let started = Instant::now();
    let err = HttpFetch::new()
        .execute(
            &ctx,
            json!({"url": format!("http://127.0.0.1:{}/hang", server.port()), "timeout_secs": 1}),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, ToolError::Timeout(_)), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
async fn package_network_scope_is_checked_on_every_hop() {
    use crate::netscope::NetworkScope;
    use std::sync::Arc;
    let addr = serve().await;
    let base = format!("http://{addr}");
    let tool = HttpFetch::new();
    let (_d, ctx) = ctx(&[perm::HTTP_FETCH, perm::HTTP_LOCAL]);
    let scoped = |hosts: &[&str]| {
        ctx.clone().with_network_scope(Arc::new(
            NetworkScope::new().with_package("acme.tools", hosts.iter().copied()),
        ))
    };

    // Declared, with a same-host redirect: fetched.
    let ok = scoped(&["127.0.0.1"]);
    let out = tool
        .execute(&ok, json!({"url": format!("{base}/redirect")}))
        .await
        .unwrap();
    assert!(out.content.contains("hello from loopback"));

    // A redirect to an undeclared host is refused at that hop.
    let err = tool
        .execute(&ok, json!({"url": format!("{base}/to-other")}))
        .await
        .unwrap_err();
    assert!(
        matches!(err, ToolError::NetworkNotDeclared { ref host, .. } if host == "localhost"),
        "{err:?}"
    );

    // No declaration: no network, not even the first hop. `*` never covers an IP literal.
    for hosts in [&[][..], &["*"][..], &["localhost"][..]] {
        let err = tool
            .execute(&scoped(hosts), json!({"url": format!("{base}/hello")}))
            .await
            .unwrap_err();
        assert_eq!(err.code(), "network_not_declared", "{hosts:?}");
    }

    // The tool reports its first destination to the gatekeeper.
    match tool.network_targets(&ctx, &json!({"url": format!("{base}/hello")})) {
        NetTargets::Urls(urls) => assert_eq!(urls[0].host_str(), Some("127.0.0.1")),
        other => panic!("{other:?}"),
    }
}
