//! Fetcher limits and SSRF protection against loopback servers.

#[path = "../common/mod.rs"]
mod common;

mod body;
mod confine;
mod network;

use aai_browser::{
    AuditOutcome, BlockReason, BrowserConfig, BrowserError, BrowserService, CacheStatus,
    FetchRequest, NetworkPolicy, RobotsMode, RobotsOutcome, RuleAction, RuleScope,
};
use aai_core::EventBus;
use aai_storage::Db;
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use common::{MapResolver, ctx, serve, service, test_config};
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn html(body: &'static str) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body)
}

fn redirect(to: &str) -> Response {
    (StatusCode::FOUND, [(header::LOCATION, to.to_string())]).into_response()
}

fn blocked_reason(e: &BrowserError) -> BlockReason {
    match e {
        BrowserError::Blocked { reason, .. } => reason.clone(),
        other => panic!("expected Blocked, got {other:?}"),
    }
}

fn chunked(total_chunks: usize, chunk: usize) -> Response {
    let stream = futures::stream::iter(
        (0..total_chunks).map(move |_| Ok::<_, std::io::Error>(vec![b'a'; chunk])),
    );
    Response::builder()
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from_stream(stream))
        .unwrap()
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}
