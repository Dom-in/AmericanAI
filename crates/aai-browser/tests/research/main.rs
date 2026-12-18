//! Research sessions (budget, sources, citations) and search adapters against
//! loopback fakes of the documented API shapes.
#[path = "../common/mod.rs"]
mod common;

mod budgets;
mod fakes;
mod search;
mod sessions;

use aai_browser::{
    AuditKind, AuditOutcome, BraveSearch, BrowserError, BrowserResult, BrowserService, BudgetKind,
    CostModel, FetchRequest, InjectionCategory, SafeSearch, SearchProvider, SearchQuery,
    SearxngSearch, SecretLookup, SessionBudget, TimeRange, Trust,
};
use aai_core::{CoreError, EventBus};
use aai_storage::Db;
use async_trait::async_trait;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use common::{ctx, serve, service, test_config};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ARTICLE: &str = "<html><head><title>Tidal Energy — 2026 Review</title></head><body>\
<h1>Tidal Energy</h1><p>Capacité installée: 512 MW à la fin de l’année. Global tidal capacity reached 512 MW in 2026.</p>\
<p>Costs fell by 18% compared with 2024.</p></body></html>";

async fn site() -> String {
    let app = Router::new()
        .route(
            "/article",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                    ARTICLE,
                )
            }),
        )
        .route(
            "/other",
            get(|| async { ([(header::CONTENT_TYPE, "text/plain")], "A second source.") }),
        )
        .route(
            "/big",
            get(|| async { ([(header::CONTENT_TYPE, "text/plain")], "z".repeat(5000)) }),
        )
        .route(
            "/moved",
            get(|| async { (StatusCode::FOUND, [(header::LOCATION, "/article")]) }),
        );
    serve(app).await
}

fn budget(pages: u32, bytes: u64, secs: u64) -> SessionBudget {
    SessionBudget {
        max_pages: pages,
        max_bytes: bytes,
        max_duration: Duration::from_secs(secs),
    }
}
