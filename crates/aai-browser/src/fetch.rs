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

use crate::cache::{CacheEntry, CacheRepo};
use crate::provenance::{
    CacheStatus, PolicyDecision, Provenance, RedirectHop, RobotsOutcome, canonical_url,
};
use crate::ratelimit::{HostLimiter, HostPermit};
use crate::robots::{ParsedRobots, RobotsCache, RobotsRules};
use crate::rules::DomainRuleSet;
use crate::ssrf::{BlockReason, PinnedTarget, Resolver, check_url, resolve_and_check};
use crate::types::{BrowserConfig, RobotsMode, sha256_hex};
use crate::{BrowserError, BrowserResult};
use reqwest::header::{
    ACCEPT, ACCEPT_ENCODING, CACHE_CONTROL, CONTENT_ENCODING, CONTENT_LANGUAGE, CONTENT_TYPE, ETAG,
    IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED, LOCATION,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;
use url::Url;

const ROBOTS_MAX_BYTES: u64 = 512 * 1024;
const ROBOTS_MAX_REDIRECTS: usize = 5;
const ACCEPT_VALUE: &str =
    "text/html,application/xhtml+xml,text/plain;q=0.9,application/json;q=0.9,*/*;q=0.1";

/// A user's decision to ignore robots.txt for one request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RobotsOverride {
    pub authorized_by: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchRequest {
    pub url: String,
    /// Ignore robots.txt for this request. Recorded in provenance and audit.
    pub robots_override: Option<RobotsOverride>,
    /// Skip the cache (neither read nor written).
    pub bypass_cache: bool,
    /// Lower the configured body limit for this request. Cannot raise it.
    pub max_body_bytes: Option<u64>,
    /// Lower the configured total timeout for this request. Cannot raise it.
    pub timeout: Option<Duration>,
}

impl FetchRequest {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            ..Self::default()
        }
    }
}

/// Raw result of a fetch: decoded body bytes plus provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedResponse {
    pub provenance: Provenance,
    pub body: Vec<u8>,
    pub content_language: Option<String>,
}

/// What happened during a fetch, filled in whether it succeeds or fails, so the
/// audit record is complete either way.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FetchTrace {
    pub decisions: Vec<PolicyDecision>,
    pub bytes: u64,
    pub final_url: Option<String>,
    pub status: Option<u16>,
}

impl FetchTrace {
    fn note(&mut self, check: &str, outcome: &str, detail: impl Into<String>) {
        self.decisions
            .push(PolicyDecision::new(check, outcome, detail));
    }
}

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

    fn cached_response(
        &self,
        requested: &str,
        entry: CacheEntry,
        status: CacheStatus,
        robots: RobotsOutcome,
        chain: Option<Vec<RedirectHop>>,
        trace: &mut FetchTrace,
    ) -> FetchedResponse {
        let ct = parse_content_type(&entry.content_type);
        let bytes = u64::try_from(entry.body.len()).unwrap_or(u64::MAX);
        trace.bytes = bytes;
        trace.final_url = Some(entry.final_url.clone());
        trace.status = Some(entry.status);
        FetchedResponse {
            provenance: Provenance {
                requested_url: requested.to_string(),
                final_url: entry.final_url,
                redirect_chain: chain.unwrap_or(entry.redirect_chain),
                fetched_at: entry.fetched_at,
                status: entry.status,
                content_hash: entry.content_hash,
                content_type: ct.mime,
                charset: ct.charset,
                cache: status,
                cache_hit: true,
                truncated: entry.truncated,
                bytes,
                robots,
            },
            body: entry.body,
            content_language: entry.content_language,
        }
    }

    /// Checks that need no network: URL shape, literal addresses, domain rules.
    fn static_checks(
        &self,
        url: &Url,
        rules: &DomainRuleSet,
        trace: &mut FetchTrace,
    ) -> BrowserResult<()> {
        if let Err(reason) = check_url(url, &self.cfg.network) {
            trace.note("ssrf", "blocked", format!("{url}: {reason}"));
            return Err(BrowserError::Blocked {
                url: url.to_string(),
                reason,
            });
        }
        let host = url.host_str().unwrap_or_default();
        match rules.check(host) {
            Ok(detail) => {
                trace.note("domain_rules", "allowed", format!("{host}: {detail}"));
                Ok(())
            }
            Err(e) => {
                trace.note("domain_rules", "blocked", e.to_string());
                Err(e)
            }
        }
    }

    async fn resolve(&self, url: &Url, trace: &mut FetchTrace) -> BrowserResult<PinnedTarget> {
        match resolve_and_check(url, &self.cfg.network, self.resolver.as_ref()).await {
            Ok(t) => {
                let addrs: Vec<String> = t.addrs.iter().map(|a| a.to_string()).collect();
                trace.note(
                    "ssrf",
                    "allowed",
                    format!("{} pinned to {}", t.host, addrs.join(", ")),
                );
                Ok(t)
            }
            Err(e) => {
                trace.note("ssrf", "blocked", e.to_string());
                Err(e)
            }
        }
    }

    async fn check_robots(&self, url: &Url, trace: &mut FetchTrace) -> BrowserResult<()> {
        let origin = url.origin().ascii_serialization();
        let (rules, cached) = match self.robots.get(&origin) {
            Some(r) => (r, true),
            None => {
                let fetched = self.fetch_robots(url).await;
                (self.robots.put(&origin, fetched), false)
            }
        };
        let path = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_string(),
        };
        let source = if cached {
            "cached robots.txt"
        } else {
            "robots.txt fetched"
        };
        if rules.is_allowed(&self.cfg.robots_token, &path) {
            trace.note("robots", "allowed", format!("{source} for {origin}"));
            return Ok(());
        }
        let detail = match rules.as_ref() {
            RobotsRules::DisallowAll(why) => {
                format!("robots.txt unavailable, assuming disallow: {why}")
            }
            _ => format!(
                "disallowed for user agent token {:?}",
                self.cfg.robots_token
            ),
        };
        trace.note(
            "robots",
            "blocked",
            format!("{source} for {origin}: {detail}"),
        );
        Err(BrowserError::RobotsDisallowed {
            url: url.to_string(),
            detail,
        })
    }

    /// Fetch and parse robots.txt for the origin of `page`. Failures become rules, never errors.
    async fn fetch_robots(&self, page: &Url) -> RobotsRules {
        let mut current = match page.join("/robots.txt") {
            Ok(u) => u,
            Err(e) => return RobotsRules::DisallowAll(e.to_string()),
        };
        // Policy decisions for robots.txt hops are not part of the page's audit trail.
        let mut scratch = FetchTrace::default();
        for _ in 0..=ROBOTS_MAX_REDIRECTS {
            let target = match self.resolve(&current, &mut scratch).await {
                Ok(t) => t,
                Err(e) => return RobotsRules::DisallowAll(e.to_string()),
            };
            let (mut resp, _permit) = match self
                .send(
                    &current,
                    &target,
                    None,
                    self.cfg.limits.total_timeout,
                    &mut scratch,
                )
                .await
            {
                Ok(r) => r,
                Err(e) => return RobotsRules::DisallowAll(e.to_string()),
            };
            let status = resp.status();
            if status.is_redirection() {
                let next = resp
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|l| current.join(l).ok());
                match next {
                    Some(n) => {
                        current = n;
                        continue;
                    }
                    None => {
                        return RobotsRules::DisallowAll(format!(
                            "robots.txt redirect ({status}) without a usable Location"
                        ));
                    }
                }
            }
            if status.is_success() {
                return match read_body(
                    &mut resp,
                    ROBOTS_MAX_BYTES,
                    true,
                    self.cfg.limits.total_timeout,
                )
                .await
                {
                    Ok((body, _)) => {
                        RobotsRules::Parsed(ParsedRobots::parse(&String::from_utf8_lossy(&body)))
                    }
                    Err(e) => RobotsRules::DisallowAll(e.to_string()),
                };
            }
            if status.is_client_error() {
                return RobotsRules::AllowAll;
            }
            return RobotsRules::DisallowAll(format!("robots.txt returned {status}"));
        }
        RobotsRules::DisallowAll("too many redirects fetching robots.txt".to_string())
    }

    /// Send one GET to an already-checked target. The connection can only go to `target.addrs`.
    async fn send(
        &self,
        url: &Url,
        target: &PinnedTarget,
        validators: Option<(Option<String>, Option<String>)>,
        total: Duration,
        trace: &mut FetchTrace,
    ) -> BrowserResult<(reqwest::Response, HostPermit)> {
        let permit = self.limiter.acquire(&target.host).await?;
        if permit.waited >= Duration::from_millis(5) {
            trace.note(
                "rate_limit",
                "waited",
                format!("{} ms for {}", permit.waited.as_millis(), target.host),
            );
        }
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(self.cfg.limits.connect_timeout)
            .timeout(total)
            .user_agent(self.cfg.user_agent.as_str());
        if !target.ip_literal {
            // Pin: the client may only use the addresses that passed the policy.
            builder = builder.resolve_to_addrs(&target.host, &target.addrs);
        }
        let client = builder
            .build()
            .map_err(|e| BrowserError::Network(format!("http client: {e}")))?;
        let mut rb = client
            .get(url.clone())
            .header(ACCEPT, ACCEPT_VALUE)
            .header(ACCEPT_ENCODING, "gzip");
        if let Some((etag, last_modified)) = validators {
            if let Some(etag) = etag {
                rb = rb.header(IF_NONE_MATCH, etag);
            }
            if let Some(lm) = last_modified {
                rb = rb.header(IF_MODIFIED_SINCE, lm);
            }
        }
        let resp = rb.send().await.map_err(|e| net_err(url, total, &e))?;
        Ok((resp, permit))
    }

    fn check_content_type(
        &self,
        resp: &reqwest::Response,
        trace: &mut FetchTrace,
    ) -> BrowserResult<ContentType> {
        let raw = header_string(resp, CONTENT_TYPE).unwrap_or_default();
        let ct = parse_content_type(&raw);
        let allowed = &self.cfg.allowed_content_types;
        let listed = |m: &str| allowed.iter().any(|a| a.eq_ignore_ascii_case(m));
        let ok = !ct.mime.is_empty()
            && (listed(&ct.mime)
                || (ct.mime.ends_with("+json") && listed("application/json"))
                || (ct.mime.ends_with("+xml") && listed("application/xml")));
        if ok {
            trace.note("content_type", "allowed", ct.mime.clone());
            Ok(ct)
        } else {
            trace.note(
                "content_type",
                "blocked",
                format!("{raw:?} is not on the allowlist"),
            );
            Err(BrowserError::ContentTypeNotAllowed { content_type: raw })
        }
    }
}

fn ttl_chrono(ttl: Duration) -> chrono::Duration {
    chrono::Duration::from_std(ttl).unwrap_or(chrono::Duration::MAX)
}

fn header_string(resp: &reqwest::Response, name: reqwest::header::HeaderName) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_content_type(raw: &str) -> ContentType {
    let mut parts = raw.split(';');
    let mime = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let charset = parts.find_map(|p| {
        let (k, v) = p.split_once('=')?;
        k.trim()
            .eq_ignore_ascii_case("charset")
            .then(|| v.trim().trim_matches('"').to_ascii_lowercase())
    });
    ContentType {
        mime,
        charset: charset.filter(|c| !c.is_empty()),
    }
}

fn net_err(url: &Url, total: Duration, e: &reqwest::Error) -> BrowserError {
    if e.is_timeout() {
        return BrowserError::Timeout {
            url: url.to_string(),
            after_ms: u64::try_from(total.as_millis()).unwrap_or(u64::MAX),
        };
    }
    // reqwest's Display hides the cause; walk the chain so the audit record is useful.
    let mut msg = e.to_string();
    let mut source = std::error::Error::source(e);
    while let Some(s) = source {
        msg.push_str(": ");
        msg.push_str(&s.to_string());
        source = s.source();
    }
    BrowserError::Network(msg)
}

/// Read a response body with a hard cap, enforced while streaming, and decode
/// gzip with the same cap on the decoded size. Returns the body and whether it
/// was truncated.
pub(crate) async fn read_body(
    resp: &mut reqwest::Response,
    max: u64,
    truncate: bool,
    total: Duration,
) -> BrowserResult<(Vec<u8>, bool)> {
    let encoding = resp
        .headers()
        .get(CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let gzip = match encoding.as_str() {
        "" | "identity" => false,
        "gzip" | "x-gzip" => true,
        other => return Err(BrowserError::UnsupportedEncoding(other.to_string())),
    };
    if !truncate && resp.content_length().is_some_and(|len| len > max) {
        return Err(BrowserError::BodyTooLarge { limit: max });
    }
    let cap = usize::try_from(max).unwrap_or(usize::MAX);
    let mut wire: Vec<u8> = Vec::new();
    let mut truncated = false;
    let url = resp.url().clone();
    while let Some(chunk) = resp.chunk().await.map_err(|e| net_err(&url, total, &e))? {
        let room = cap - wire.len();
        if chunk.len() > room {
            if !truncate {
                return Err(BrowserError::BodyTooLarge { limit: max });
            }
            wire.extend_from_slice(&chunk[..room]);
            truncated = true;
            break;
        }
        wire.extend_from_slice(&chunk);
    }
    if !gzip {
        return Ok((wire, truncated));
    }
    let mut out = Vec::new();
    // Read at most one byte past the cap so an over-limit stream is detectable
    // without ever inflating more than cap + 1 bytes.
    let mut limited = flate2::read::GzDecoder::new(wire.as_slice()).take(max.saturating_add(1));
    if let Err(e) = limited.read_to_end(&mut out) {
        // A stream cut at the wire limit ends abruptly; keep what decoded.
        if !truncated {
            return Err(BrowserError::Network(format!("invalid gzip body: {e}")));
        }
    }
    if out.len() > cap {
        if !truncate {
            return Err(BrowserError::DecompressionLimit { limit: max });
        }
        out.truncate(cap);
        truncated = true;
    }
    Ok((out, truncated))
}
