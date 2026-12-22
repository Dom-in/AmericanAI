//! robots.txt, rate limiting, caching and domain rules against loopback servers.

#[path = "../common/mod.rs"]
mod common;

mod cache;
mod robots;

use aai_browser::{
    AuditOutcome, BlockReason, BrowserError, BrowserService, CacheStatus, FetchRequest,
    LEGACY_ROBOTS_TOKEN,
    RequestContext, RobotsMode, RobotsOutcome, RobotsOverride, RuleAction, RuleScope, Scope,
};
use aai_core::EventBus;
use aai_storage::Db;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use common::{MapResolver, ctx, serve, service, test_config};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn html(body: &'static str) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body)
}
