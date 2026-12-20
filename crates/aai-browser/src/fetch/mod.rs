//! Guarded HTTP(S) GET.
//!
//! One code path serves pages and robots.txt alike. For every hop it:
//! validates the URL, applies the scope's domain rules, resolves the host and
//! checks every address, consults robots.txt, waits for a rate-limit slot,
//! then connects **only** to the addresses that were checked. Redirects are
//! never followed by the HTTP client; each `Location` is a new hop through the
//! same checks.
//!
//! What this client cannot do, by construction: it has no cookie store (the
//! `cookies` feature of reqwest is not compiled in and no `Cookie` header is
//! ever set), it sends no `Authorization` header, it refuses URLs carrying
//! credentials, and it ignores system proxy settings (a proxy would resolve
//! names itself and defeat address pinning).

mod checks;
mod http;
mod request;

pub(crate) use http::read_body;
pub use request::{FetchRequest, FetchTrace, FetchedResponse, RobotsOverride};

use http::{header_string, ttl_chrono};

use crate::cache::{CacheEntry, CacheRepo};
use crate::provenance::{CacheStatus, Provenance, RedirectHop, RobotsOutcome, canonical_url};
use crate::ratelimit::HostLimiter;
use crate::robots::RobotsCache;
use crate::rules::DomainRuleSet;
use crate::ssrf::{BlockReason, Resolver};
use crate::types::{BrowserConfig, RobotsMode, sha256_hex};
use crate::{BrowserError, BrowserResult};
use reqwest::header::{CACHE_CONTROL, CONTENT_LANGUAGE, ETAG, LAST_MODIFIED, LOCATION};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use url::Url;

#[derive(Clone)]
pub struct Fetcher {
    cfg: Arc<BrowserConfig>,
    resolver: Arc<dyn Resolver>,
    limiter: Arc<HostLimiter>,
    robots: Arc<RobotsCache>,
    cache: Option<CacheRepo>,
}

struct ContentType {
    mime: String,
    charset: Option<String>,
}

impl Fetcher {
    /// `cache` is the response cache; `None` disables caching regardless of the configuration.
    pub fn new(
        cfg: BrowserConfig,
        resolver: Arc<dyn Resolver>,
        cache: Option<CacheRepo>,
    ) -> BrowserResult<Self> {
        cfg.validate()?;
        Ok(Self {
            limiter: Arc::new(HostLimiter::new(cfg.rate.clone())),
            robots: Arc::new(RobotsCache::new(cfg.robots_cache_ttl)),
            cfg: Arc::new(cfg),
            resolver,
            cache,
        })
    }

    pub fn config(&self) -> &BrowserConfig {
        &self.cfg
    }

    /// Fetch one URL under the configured limits. `rules` are the domain rules
    /// of the requesting scope. `trace` receives every policy decision.
    pub async fn fetch(
        &self,
        req: &FetchRequest,
        rules: &DomainRuleSet,
        trace: &mut FetchTrace,
    ) -> BrowserResult<FetchedResponse> {
        let total = match req.timeout {
            Some(t) => t.min(self.cfg.limits.total_timeout),
            None => self.cfg.limits.total_timeout,
        };
        let confined;
        let rules = match &req.confine_to {
            None => rules,
            Some(patterns) => {
                let (list, rejected) = aai_core::nethost::HostAllowlist::parse(patterns);
                for why in rejected {
                    trace.note("network_allowlist", "ignored", why);
                }
                confined = rules.clone().confined(list);
                &confined
            }
        };
        match tokio::time::timeout(total, self.fetch_inner(req, rules, total, trace)).await {
            Ok(result) => result,
            Err(_) => {
                let after_ms = u64::try_from(total.as_millis()).unwrap_or(u64::MAX);
                trace.note(
                    "limits",
                    "blocked",
                    format!("total timeout of {after_ms} ms reached"),
                );
                Err(BrowserError::Timeout {
                    url: req.url.clone(),
                    after_ms,
                })
            }
        }
    }

    async fn fetch_inner(
        &self,
        req: &FetchRequest,
        rules: &DomainRuleSet,
        total: Duration,
        trace: &mut FetchTrace,
    ) -> BrowserResult<FetchedResponse> {
        let parsed = Url::parse(req.url.trim()).map_err(|e| BrowserError::InvalidUrl {
            url: req.url.clone(),
            message: e.to_string(),
        })?;
        self.static_checks(&parsed, rules, trace)?;
        // Fetch the canonical form: no fragment, no tracking parameters.
        let start = Url::parse(&canonical_url(&parsed)).map_err(|e| BrowserError::InvalidUrl {
            url: req.url.clone(),
            message: e.to_string(),
        })?;
        let cache_key = start.to_string();
        let max_body = match req.max_body_bytes {
            Some(m) => m.min(self.cfg.limits.max_body_bytes),
            None => self.cfg.limits.max_body_bytes,
        };
        let robots_override = match (&req.robots_override, &self.cfg.robots) {
            (Some(o), _) => Some(o.clone()),
            (
                None,
                RobotsMode::Ignore {
                    authorized_by,
                    reason,
                },
            ) => Some(RobotsOverride {
                authorized_by: authorized_by.clone(),
                reason: reason.clone(),
            }),
            (None, RobotsMode::Respect) => None,
        };

        // Cache lookup.
        let cache = if self.cfg.cache.enabled && !req.bypass_cache {
            self.cache.as_ref()
        } else {
            None
        };
        let mut stale: Option<CacheEntry> = None;
        match cache {
            None => trace.note(
                "cache",
                "bypassed",
                "cache disabled or bypassed for this request",
            ),
            Some(repo) => match repo.get(&cache_key).await? {
                Some(entry) if entry.is_fresh(crate::types::now()) => {
                    // A stored redirect chain must still satisfy today's policy.
                    for hop in &entry.redirect_chain {
                        let to = Url::parse(&hop.to).map_err(|e| BrowserError::InvalidUrl {
                            url: hop.to.clone(),
                            message: e.to_string(),
                        })?;
                        self.static_checks(&to, rules, trace)?;
                    }
                    trace.note(
                        "cache",
                        "hit",
                        format!("fresh until {}", entry.expires_at.to_rfc3339()),
                    );
                    trace.note(
                        "robots",
                        "not_consulted",
                        "served from cache; no request was made",
                    );
                    return Ok(self.cached_response(
                        &req.url,
                        entry,
                        CacheStatus::Hit,
                        RobotsOutcome::NotConsulted,
                        None,
                        trace,
                    ));
                }
                Some(entry) if entry.has_validator() => {
                    trace.note(
                        "cache",
                        "stale",
                        "stored copy expired; revalidating with the origin",
                    );
                    stale = Some(entry);
                }
                Some(_) => trace.note(
                    "cache",
                    "stale",
                    "stored copy expired and has no validator; refetching",
                ),
                None => trace.note("cache", "miss", "no stored copy"),
            },
        }

        let mut current = start.clone();
        let mut visited: HashSet<String> = HashSet::from([current.to_string()]);
        let mut chain: Vec<RedirectHop> = Vec::new();
        loop {
            if !chain.is_empty() {
                self.static_checks(&current, rules, trace)?;
            }
            let target = self.resolve(&current, trace).await?;
            match &robots_override {
                Some(o) => trace.note(
                    "robots",
                    "overridden",
                    format!(
                        "ignored for {current}; authorized by {}: {}",
                        o.authorized_by, o.reason
                    ),
                ),
                None => self.check_robots(&current, trace).await?,
            }
            let validators = stale
                .as_ref()
                .filter(|e| e.final_url == current.as_str())
                .map(|e| (e.etag.clone(), e.last_modified.clone()));
            let sent_conditional = validators.is_some();
            let (mut resp, permit) = self
                .send(&current, &target, validators, total, trace)
                .await?;
            let status = resp.status();
            trace.status = Some(status.as_u16());
            trace.final_url = Some(current.to_string());

            if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
                drop(permit);
                let location = resp
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| BrowserError::HttpStatus {
                        status: status.as_u16(),
                        url: current.to_string(),
                    })?;
                let mut next = current
                    .join(location)
                    .map_err(|e| BrowserError::InvalidUrl {
                        url: location.to_string(),
                        message: e.to_string(),
                    })?;
                next.set_fragment(None);
                chain.push(RedirectHop {
                    from: current.to_string(),
                    to: next.to_string(),
                    status: status.as_u16(),
                });
                let max = self.cfg.limits.max_redirects;
                if chain.len() > usize::try_from(max).unwrap_or(usize::MAX) {
                    trace.note("redirect", "blocked", format!("more than {max} redirects"));
                    return Err(BrowserError::TooManyRedirects { max });
                }
                if !visited.insert(next.to_string()) {
                    trace.note("redirect", "blocked", format!("loop at {next}"));
                    return Err(BrowserError::RedirectLoop {
                        url: next.to_string(),
                    });
                }
                if current.scheme() == "https"
                    && next.scheme() == "http"
                    && !self.cfg.network.allow_https_downgrade
                {
                    trace.note(
                        "redirect",
                        "blocked",
                        format!("https to http downgrade to {next}"),
                    );
                    return Err(BrowserError::Blocked {
                        url: next.to_string(),
                        reason: BlockReason::HttpsDowngrade,
                    });
                }
                trace.note(
                    "redirect",
                    "followed",
                    format!("{} {} -> {}", status.as_u16(), current, next),
                );
                current = next;
                continue;
            }

            let robots_outcome = match &robots_override {
                Some(o) => RobotsOutcome::Overridden {
                    authorized_by: o.authorized_by.clone(),
                    reason: o.reason.clone(),
                },
                None => RobotsOutcome::Allowed,
            };

            if status.as_u16() == 304
                && sent_conditional
                && let (Some(entry), Some(repo)) = (stale.take(), cache)
            {
                let expires = crate::types::now() + ttl_chrono(self.cfg.cache.ttl);
                repo.refresh(&cache_key, expires).await?;
                trace.note("cache", "revalidated", "origin answered 304 Not Modified");
                return Ok(self.cached_response(
                    &req.url,
                    entry,
                    CacheStatus::Revalidated,
                    robots_outcome,
                    Some(chain),
                    trace,
                ));
            }
            if !status.is_success() {
                return Err(BrowserError::HttpStatus {
                    status: status.as_u16(),
                    url: current.to_string(),
                });
            }

            let ct = self.check_content_type(&resp, trace)?;
            let content_language = header_string(&resp, CONTENT_LANGUAGE);
            let etag = header_string(&resp, ETAG);
            let last_modified = header_string(&resp, LAST_MODIFIED);
            let no_store = header_string(&resp, CACHE_CONTROL).is_some_and(|v| {
                let v = v.to_ascii_lowercase();
                v.contains("no-store") || v.contains("private")
            });
            let (body, truncated) = read_body(
                &mut resp,
                max_body,
                self.cfg.limits.truncate_oversize,
                total,
            )
            .await
            .inspect_err(|e| {
                trace.note("limits", "blocked", e.to_string());
            })?;
            drop(permit);
            if truncated {
                trace.note(
                    "limits",
                    "truncated",
                    format!("body cut at {max_body} bytes"),
                );
            }
            let bytes = u64::try_from(body.len()).unwrap_or(u64::MAX);
            trace.bytes = bytes;
            let fetched_at = crate::types::now();
            let content_hash = sha256_hex(&body);
            let provenance = Provenance {
                requested_url: req.url.clone(),
                final_url: current.to_string(),
                redirect_chain: chain.clone(),
                fetched_at,
                status: status.as_u16(),
                content_hash: content_hash.clone(),
                content_type: ct.mime.clone(),
                charset: ct.charset.clone(),
                cache: if cache.is_some() {
                    CacheStatus::Miss
                } else {
                    CacheStatus::Bypassed
                },
                cache_hit: false,
                truncated,
                bytes,
                robots: robots_outcome,
            };
            if let Some(repo) = cache {
                if no_store {
                    trace.note(
                        "cache",
                        "not_stored",
                        "origin sent Cache-Control: no-store or private",
                    );
                } else {
                    let content_type = match &ct.charset {
                        Some(cs) => format!("{}; charset={cs}", ct.mime),
                        None => ct.mime.clone(),
                    };
                    repo.put(&CacheEntry {
                        cache_key: cache_key.clone(),
                        final_url: current.to_string(),
                        redirect_chain: chain,
                        status: status.as_u16(),
                        content_type,
                        content_language: content_language.clone(),
                        etag,
                        last_modified,
                        body: body.clone(),
                        content_hash,
                        truncated,
                        fetched_at,
                        expires_at: fetched_at + ttl_chrono(self.cfg.cache.ttl),
                    })
                    .await?;
                }
            }
            return Ok(FetchedResponse {
                provenance,
                body,
                content_language,
            });
        }
    }
}
