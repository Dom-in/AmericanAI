//! SearXNG JSON API adapter.
//!
//! Verified 2026-12-17 against https://docs.searxng.org/dev/search_api.html:
//! `GET /search` with `q` (required), `format=json`, `pageno` (default 1),
//! `language`, `time_range` (`day` | `month` | `year`), `safesearch` (0 | 1 | 2).
//! JSON must be enabled by the instance operator under `search.formats` in
//! settings.yml; otherwise the instance answers 403.
//!
//! Response shape verified against the SearXNG source (`searx/webutils.py`,
//! `get_json_response`): top-level `query`, `results`, `answers`,
//! `corrections`, `infoboxes`, `suggestions`, `unresponsive_engines`; each
//! result carries `url`, `title`, `content`, `engine`, `publishedDate` among
//! other fields (`searx/result_types/_base.py`).

use super::{
    CostModel, SearchProvider, SearchQuery, SearchResponse, SearchResult, SecretLookup, TimeRange,
    api_client, clean, http_url, send_json, with_query,
};
use crate::{BrowserError, BrowserResult};
use async_trait::async_trait;
use url::Url;

pub struct SearxngSearch {
    endpoint: Url,
    client: reqwest::Client,
}

impl SearxngSearch {
    /// `base_url` is the instance root, e.g. `http://127.0.0.1:8888/`.
    pub fn new(base_url: &str) -> BrowserResult<Self> {
        let invalid = |message: String| BrowserError::InvalidUrl {
            url: base_url.to_string(),
            message,
        };
        let mut base = Url::parse(base_url.trim()).map_err(|e| invalid(e.to_string()))?;
        if !matches!(base.scheme(), "http" | "https") {
            return Err(invalid("SearXNG base URL must be http or https".into()));
        }
        if !base.username().is_empty() || base.password().is_some() {
            return Err(invalid(
                "credentials in the SearXNG base URL are not supported".into(),
            ));
        }
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path());
            base.set_path(&path);
        }
        let endpoint = base.join("search").map_err(|e| invalid(e.to_string()))?;
        Ok(Self {
            endpoint,
            client: api_client()?,
        })
    }
}

#[async_trait]
impl SearchProvider for SearxngSearch {
    fn name(&self) -> &str {
        "searxng"
    }

    fn cost_model(&self) -> CostModel {
        CostModel::SelfHosted {
            note: "SearXNG is open-source software the user hosts. There is no per-query fee to a vendor; the user bears the cost of running the instance, and its upstream engines may rate-limit or block it.".to_string(),
        }
    }

    async fn search(
        &self,
        query: &SearchQuery,
        _secrets: &dyn SecretLookup,
    ) -> BrowserResult<SearchResponse> {
        query.validate()?;
        let mut params: Vec<(&str, String)> = vec![
            ("q", query.query.clone()),
            ("format", "json".to_string()),
            ("pageno", query.page.to_string()),
            ("safesearch", (query.safe_search as u8).to_string()),
        ];
        if let Some(lang) = &query.language {
            params.push(("language", lang.clone()));
        }
        match query.time_range {
            None => {}
            Some(TimeRange::Day) => params.push(("time_range", "day".to_string())),
            Some(TimeRange::Month) => params.push(("time_range", "month".to_string())),
            Some(TimeRange::Year) => params.push(("time_range", "year".to_string())),
            Some(TimeRange::Week) => {
                return Err(BrowserError::Invalid(
                    "the SearXNG API supports time ranges of day, month and year, not week".into(),
                ));
            }
        }
        let err = |message: String| BrowserError::SearchProvider {
            provider: "searxng".to_string(),
            message,
        };
        let (status, value) = send_json(
            "searxng",
            self.client
                .get(with_query(&self.endpoint, &params))
                .header("accept", "application/json"),
        )
        .await?;
        if status == 403 {
            return Err(err("403 Forbidden: the instance has not enabled the JSON format (add `json` to search.formats in settings.yml)".to_string()));
        }
        if !(200..300).contains(&status) {
            return Err(err(format!(
                "http status {status}: {}",
                value.as_str().unwrap_or_default()
            )));
        }
        let items = value
            .get("results")
            .and_then(|r| r.as_array())
            .ok_or_else(|| err("response has no `results` array".to_string()))?;
        let mut results = Vec::new();
        for item in items {
            // `url` may be null for non-link result types; those are skipped.
            let Some(url) = item.get("url").and_then(|u| u.as_str()).and_then(http_url) else {
                continue;
            };
            let text = |key: &str| {
                item.get(key)
                    .and_then(|v| v.as_str())
                    .map(clean)
                    .filter(|s| !s.is_empty())
            };
            results.push(SearchResult {
                rank: u32::try_from(results.len() + 1).unwrap_or(u32::MAX),
                title: text("title").unwrap_or_default(),
                url,
                snippet: text("content").unwrap_or_default(),
                engine: text("engine"),
                published: text("publishedDate"),
            });
            if results.len() >= usize::try_from(query.max_results).unwrap_or(usize::MAX) {
                break;
            }
        }
        Ok(SearchResponse::new("searxng", &query.query, results, None))
    }
}
