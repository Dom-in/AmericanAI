//! The skill source fetcher against a loopback server: hosts, redirects and downloads.

use super::*;
use aai_browser::NetworkPolicy;
use std::net::IpAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Resolves every name in `names` to loopback; anything else fails.
struct Loopback(Vec<String>);

#[async_trait]
impl Resolver for Loopback {
    async fn resolve(&self, host: &str, _port: u16) -> std::io::Result<Vec<IpAddr>> {
        if self.0.iter().any(|h| h == host) {
            Ok(vec!["127.0.0.1".parse().unwrap()])
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no such host",
            ))
        }
    }
}

fn fetcher(allowed: &[&str]) -> SkillSourceFetcher {
    let mut cfg = BrowserConfig {
        network: NetworkPolicy::loopback_for_tests(),
        robots: RobotsMode::Ignore {
            authorized_by: "test".into(),
            reason: "test".into(),
        },
        allowed_content_types: vec!["application/json".into(), "application/zip".into()],
        ..BrowserConfig::default()
    };
    cfg.rate.min_interval_per_host = Duration::ZERO;
    cfg.limits.total_timeout = Duration::from_secs(10);
    SkillSourceFetcher::with(
        cfg,
        Arc::new(Loopback(vec!["source.test".into(), "evil.test".into()])),
        allowed.iter().map(|h| h.to_string()).collect(),
        false,
        Limits::default(),
    )
    .unwrap()
}

#[tokio::test]
async fn a_redirect_to_a_host_the_source_does_not_own_is_refused() {
    let real = serve_redirecting().await;
    let f = fetcher(&["source.test"]);

    let ok = f
        .fetch_document(&format!("http://source.test:{real}/ok.json"), 1024)
        .await
        .unwrap();
    assert!(String::from_utf8(ok).unwrap().contains("\"format\""));

    let err = f
        .fetch_document(&format!("http://source.test:{real}/index.json"), 1024)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("evil.test"), "{err}");
}

/// A server whose `/index.json` redirects to `evil.test` on its own port.
async fn serve_redirecting() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let resp = match path.as_str() {
                    "/index.json" => format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://evil.test:{port}/stolen.json\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    ),
                    "/ok.json" | "/stolen.json" => {
                        let body = r#"{"format":1,"packages":[]}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    }
                    _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string(),
                };
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    port
}

#[tokio::test]
async fn other_hosts_are_refused_before_any_request() {
    let f = fetcher(&["source.test"]);
    let err = f
        .fetch_document("http://evil.test:1/index.json", 1024)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("not the host of this skill source"), "{err}");
    let tmp = tempfile::tempdir().unwrap();
    let err = f
        .fetch(
            &Locator::Http {
                url: "http://evil.test:1/a.zip".into(),
                sha256: None,
            },
            tmp.path(),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("not the host"), "{err}");
}

#[tokio::test]
async fn production_fetchers_are_https_only_and_github_aware() {
    let source = Source {
        id: aai_skills::SourceId::new(),
        name: "x".into(),
        kind: SourceKind::Git,
        location: "https://github.com/acme/skills".into(),
        enabled: true,
        last_refreshed_at: None,
        last_error: None,
        created_at: aai_core::now(),
    };
    let f = SkillSourceFetcher::for_source(&source, Limits::default()).unwrap();
    assert!(
        f.check_url("https://codeload.github.com/acme/skills/zip/HEAD")
            .is_ok()
    );
    assert!(f.check_url("http://github.com/acme/skills").is_err());
    assert!(f.check_url("https://example.com/a.zip").is_err());

    assert_eq!(
        github_archive_url("https://github.com/acme/skills.git", None).unwrap(),
        "https://codeload.github.com/acme/skills/zip/HEAD"
    );
    assert_eq!(
        github_archive_url("https://github.com/acme/skills", Some("v1.2")).unwrap(),
        "https://codeload.github.com/acme/skills/zip/v1.2"
    );
    assert!(github_archive_url("https://gitlab.com/acme/skills", None).is_err());
    assert!(github_archive_url("https://github.com/acme", None).is_err());
    assert!(github_archive_url("https://github.com/acme/skills", Some("../x")).is_err());
    assert_eq!(
        allowed_hosts("https://skills.example.com/index.json"),
        ["skills.example.com"]
    );
    assert!(allowed_hosts("not a url").is_empty());
}
