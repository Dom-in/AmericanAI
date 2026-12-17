//! Brave Search API adapter (web search).
//!
//! Verified 2026-12-17 against
//! https://api-dashboard.search.brave.com/app/documentation/web-search/get-started:
//! `GET https://api.search.brave.com/res/v1/web/search`, API key in the
//! `X-Subscription-Token` header; parameters `q`, `count` (max 20), `offset`
//! (zero-based page index, max 9), `search_lang`, `safesearch`
//! (`off` | `moderate` | `strict`), `freshness` (`pd` | `pw` | `pm` | `py`),
//! `text_decorations`. Response: `web.results[]` with `title`, `url`,
//! `description`; `query.more_results_available`.
//!
//! Cost (https://brave.com/search/api/, same date): a paid, usage-billed API.
//! The listed Search plan is USD 5 per 1,000 requests with USD 5 of monthly
//! credit included. It is not a free service.

use super::{
    CostModel, SafeSearch, SearchProvider, SearchQuery, SearchResponse, SearchResult, SecretLookup,
    TimeRange, api_client, clean, http_url, send_json, with_query,
};
use crate::{BrowserError, BrowserResult};
use async_trait::async_trait;
use url::Url;

pub const BRAVE_API_BASE: &str = "https://api.search.brave.com/";
const MAX_COUNT: u32 = 20;
const MAX_OFFSET: u32 = 9;

pub struct BraveSearch {
    endpoint: Url,
    secret_ref: String,
    client: reqwest::Client,
}

impl BraveSearch {
    /// `secret_ref` names the API key in the host's secret store; the key
    /// itself is looked up for each request and never kept.
    pub fn new(secret_ref: impl Into<String>) -> BrowserResult<Self> {
        Self::with_base_url(BRAVE_API_BASE, secret_ref)
    }

    /// Use a different API host (a gateway, or a local fake in tests).
    pub fn with_base_url(base_url: &str, secret_ref: impl Into<String>) -> BrowserResult<Self> {
        let invalid = |message: String| BrowserError::InvalidUrl {
            url: base_url.to_string(),
            message,
        };
        let mut base = Url::parse(base_url.trim()).map_err(|e| invalid(e.to_string()))?;
        if !matches!(base.scheme(), "http" | "https") {
            return Err(invalid("Brave API base URL must be http or https".into()));
        }
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path());
            base.set_path(&path);
        }
        let endpoint = base
            .join("res/v1/web/search")
            .map_err(|e| invalid(e.to_string()))?;
        Ok(Self {
            endpoint,
            secret_ref: secret_ref.into(),
            client: api_client()?,
        })
    }
}

#[async_trait]
impl SearchProvider for BraveSearch {
    fn name(&self) -> &str {
        "brave"
    }

    fn cost_model(&self) -> CostModel {
        CostModel::PaidMetered {
            note: "Brave Search API is a paid, usage-billed service on the user's own Brave account (listed 2026-12-17: USD 5 per 1,000 requests on the Search plan, with USD 5 of monthly credit). Every query made here is billable.".to_string(),
        }
    }

    async fn search(
        &self,
        query: &SearchQuery,
        secrets: &dyn SecretLookup,
    ) -> BrowserResult<SearchResponse> {
        query.validate()?;
        if query.page - 1 > MAX_OFFSET {
            return Err(BrowserError::Invalid(format!(
                "the Brave Search API serves at most {} pages",
                MAX_OFFSET + 1
            )));
        }
        let key = secrets
            .lookup(&self.secret_ref)
            .await?
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| BrowserError::MissingSecret {
                reference: self.secret_ref.clone(),
            })?;
        let mut params: Vec<(&str, String)> = vec![
            ("q", query.query.clone()),
            ("count", query.max_results.min(MAX_COUNT).to_string()),
            ("offset", (query.page - 1).to_string()),
            ("text_decorations", "false".to_string()),
            (
                "safesearch",
                match query.safe_search {
                    SafeSearch::Off => "off",
                    SafeSearch::Moderate => "moderate",
                    SafeSearch::Strict => "strict",
                }
                .to_string(),
            ),
        ];
        if let Some(lang) = &query.language {
            params.push(("search_lang", lang.clone()));
        }
        if let Some(range) = query.time_range {
            let code = match range {
                TimeRange::Day => "pd",
                TimeRange::Week => "pw",
                TimeRange::Month => "pm",
                TimeRange::Year => "py",
            };
            params.push(("freshness", code.to_string()));
        }
        let err = |message: String| BrowserError::SearchProvider {
            provider: "brave".to_string(),
            message,
        };
        let request = self
            .client
            .get(with_query(&self.endpoint, &params))
            .header("accept", "application/json")
            .header("x-subscription-token", key.trim());
        let (status, value) = send_json("brave", request).await?;
        if !(200..300).contains(&status) {
            let hint = match status {
                401 | 403 => " (the API key was rejected)",
                429 => " (rate limit or quota reached)",
                _ => "",
            };
            return Err(err(format!(
                "http status {status}{hint}: {}",
                value.as_str().unwrap_or_default()
            )));
        }
        // A response with no `web` section is a valid "no web results" answer.
        let items = value
            .get("web")
            .and_then(|w| w.get("results"))
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        let mut results = Vec::new();
        for item in &items {
            let Some(url) = item.get("url").and_then(|u| u.as_str()).and_then(http_url) else {
                continue;
            };
            let text = |key: &str| {
                item.get(key)
                    .and_then(|v| v.as_str())
                    .map(clean)
                    .unwrap_or_default()
            };
            results.push(SearchResult {
                rank: u32::try_from(results.len() + 1).unwrap_or(u32::MAX),
                title: text("title"),
                url,
                snippet: text("description"),
                engine: None,
                published: None,
            });
            if results.len() >= usize::try_from(query.max_results).unwrap_or(usize::MAX) {
                break;
            }
        }
        let more = value
            .get("query")
            .and_then(|q| q.get("more_results_available"))
            .and_then(|m| m.as_bool());
        Ok(SearchResponse::new("brave", &query.query, results, more))
    }
}
