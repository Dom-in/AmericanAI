//! The return address, driven over real connections.

use aai_oauth::{AnswerPage, Callback, LoopbackReturn, OAuthError, State};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const ISSUER: &str = "https://auth.example.com";

fn address(back: &LoopbackReturn) -> String {
    let uri = back.redirect_uri();
    let rest = uri.strip_prefix("http://").unwrap();
    rest.split_once('/').unwrap().0.to_string()
}

async fn send(address: &str, request: String) -> String {
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).await.unwrap();
    reply
}

async fn get(address: &str, target: &str) -> String {
    send(
        address,
        format!("GET {target} HTTP/1.1\r\nHost: {address}\r\n\r\n"),
    )
    .await
}

/// Bind, send the given query with `{state}` filled in, return the answer.
async fn answer(query: &str) -> Result<Callback, OAuthError> {
    let back = LoopbackReturn::bind("/callback", None).await.unwrap();
    let state = State::new().unwrap();
    let address = address(&back);
    let target = format!("/callback?{}", query.replace("{state}", state.as_str()));
    let page = AnswerPage::default();
    let (result, _) = tokio::join!(
        back.wait(&state, &page, Duration::from_millis(700)),
        get(&address, &target)
    );
    result
}

#[tokio::test]
async fn the_right_answer_is_taken_and_the_address_closes() {
    let back = LoopbackReturn::bind("/callback", None).await.unwrap();
    assert!(back.redirect_uri().starts_with("http://127.0.0.1:"));
    let state = State::new().unwrap();
    let address = address(&back);
    let page = AnswerPage {
        title: "Wróć <do> aplikacji".into(),
        text: "ok".into(),
    };
    let target = format!("/callback?code=a%2Bb&state={}", state.as_str());
    let (result, reply) = tokio::join!(
        back.wait(&state, &page, Duration::from_secs(10)),
        get(&address, &target)
    );
    assert_eq!(result.unwrap().into_code(ISSUER, false).unwrap(), "a+b");
    assert!(reply.starts_with("HTTP/1.1 200"));
    assert!(reply.contains("Wróć &lt;do&gt; aplikacji"));
    assert!(reply.contains("Referrer-Policy: no-referrer"));
    assert!(!reply.contains(state.as_str()) && !reply.contains("a+b"));
    // The page loads nothing, runs nothing, and its policy names its own style block.
    assert!(!reply.contains("http://") && !reply.contains("https://"));
    assert!(!reply.contains("<script") && !reply.contains("'unsafe-inline'"));
    let style = reply.split("<style>").nth(1).unwrap();
    let style = style.split("</style>").next().unwrap();
    let hash = STANDARD.encode(Sha256::digest(style.as_bytes()));
    assert!(reply.contains(&format!("style-src 'sha256-{hash}'")));
    assert!(TcpStream::connect(&address).await.is_err());
}

#[tokio::test]
async fn stray_requests_and_silent_connections_do_not_end_the_wait() {
    let back = LoopbackReturn::bind("/callback", None).await.unwrap();
    let state = State::new().unwrap();
    let address = address(&back);
    let page = AnswerPage::default();
    let visitor = async {
        let _silent = TcpStream::connect(&address).await.unwrap();
        let s = state.as_str();
        assert!(get(&address, "/favicon.ico").await.contains(" 404 "));
        for bad in [
            "/callback".to_string(),
            "/callback?code=x".to_string(),
            "/callback?code=x&state=wrong".to_string(),
            "/callback?error=access_denied&state=wrong".to_string(),
            format!("/callback?state={s}"),
            format!("/callback?code=x&error=y&state={s}"),
            format!("/callback?code=x&code=y&state={s}"),
        ] {
            assert!(get(&address, &bad).await.contains(" 400 "), "{bad}");
        }
        let target = format!("/callback?code=evil&state={s}");
        let other_name = format!("GET {target} HTTP/1.1\r\nHost: evil.example\r\n\r\n");
        assert!(send(&address, other_name).await.contains(" 400 "));
        let post = format!("POST {target} HTTP/1.1\r\nHost: {address}\r\n\r\n");
        assert!(send(&address, post).await.contains(" 405 "));
        get(&address, &format!("/callback?code=good&state={s}")).await
    };
    let (result, _) = tokio::join!(back.wait(&state, &page, Duration::from_secs(20)), visitor);
    assert_eq!(result.unwrap().into_code(ISSUER, false).unwrap(), "good");
}

#[tokio::test]
async fn nobody_answering_times_out() {
    let back = LoopbackReturn::bind("/callback", None).await.unwrap();
    let state = State::new().unwrap();
    let result = back
        .wait(&state, &AnswerPage::default(), Duration::from_millis(50))
        .await;
    assert!(matches!(result, Err(OAuthError::TimedOut)));
}

#[tokio::test]
async fn the_issuer_is_checked_before_anything_is_used() {
    let iss = "iss=https%3A%2F%2Fauth.example.com";
    let cases = [
        // (query, promised, accepted)
        (format!("code=c&state={{state}}&{iss}"), true, true),
        (format!("code=c&state={{state}}&{iss}"), false, true),
        (format!("code=c&state={{state}}&{iss}%2F"), false, false),
        ("code=c&state={state}".to_string(), true, false),
        ("code=c&state={state}".to_string(), false, true),
    ];
    for (query, promised, accepted) in cases {
        let result = answer(&query).await.unwrap().into_code(ISSUER, promised);
        match result {
            Ok(code) => assert!(accepted && code == "c", "{query} {promised}"),
            Err(OAuthError::WrongIssuer) => assert!(!accepted, "{query} {promised}"),
            Err(e) => panic!("{e}"),
        }
    }
}

#[tokio::test]
async fn a_refusal_is_reported_only_from_the_right_issuer() {
    let refused = "error=access_denied&error_description=No%0Athanks&state={state}";
    match answer(refused).await.unwrap().into_code(ISSUER, false) {
        Err(OAuthError::Refused { code, description }) => {
            assert_eq!(code, "access_denied");
            assert_eq!(description.as_deref(), Some("Nothanks"));
        }
        other => panic!("{other:?}"),
    }
    let spoofed = format!("{refused}&iss=https%3A%2F%2Fevil.example");
    assert!(matches!(
        answer(&spoofed).await.unwrap().into_code(ISSUER, false),
        Err(OAuthError::WrongIssuer)
    ));
}

#[tokio::test]
async fn odd_return_paths_are_refused() {
    for path in ["callback", "", "/a?b", "/a b", "/a\r\nX: y"] {
        assert!(LoopbackReturn::bind(path, None).await.is_err(), "{path:?}");
    }
}
