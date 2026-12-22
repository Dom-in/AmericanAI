//! Pre-flight checks of one hop: cache hits, URL and domain rules, DNS pinning and robots.txt.

use crate::cache::CacheEntry;
use crate::provenance::{CacheStatus, Provenance, RedirectHop, RobotsOutcome};
use crate::robots::{ParsedRobots, RobotsRules};
use crate::rules::DomainRuleSet;
use crate::ssrf::{PinnedTarget, check_url, resolve_and_check};
use crate::{BrowserError, BrowserResult, DEFAULT_ROBOTS_TOKEN, LEGACY_ROBOTS_TOKEN};
use reqwest::header::LOCATION;
use url::Url;

use super::http::{parse_content_type, read_body};
use super::{FetchTrace, FetchedResponse, Fetcher};

const ROBOTS_MAX_BYTES: u64 = 512 * 1024;
const ROBOTS_MAX_REDIRECTS: usize = 5;

impl Fetcher {
    pub(super) fn cached_response(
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
    pub(super) fn static_checks(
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

    pub(super) async fn resolve(
        &self,
        url: &Url,
        trace: &mut FetchTrace,
    ) -> BrowserResult<PinnedTarget> {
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

    pub(super) async fn check_robots(
        &self,
        url: &Url,
        trace: &mut FetchTrace,
    ) -> BrowserResult<()> {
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
        let own_allowed = rules.is_allowed(&self.cfg.robots_token, &path);
        let blocking_token = if !own_allowed {
            Some(self.cfg.robots_token.as_str())
        } else if self.cfg.robots_token == DEFAULT_ROBOTS_TOKEN
            && rules.names(LEGACY_ROBOTS_TOKEN)
            && !rules.is_allowed(LEGACY_ROBOTS_TOKEN, &path)
        {
            Some(LEGACY_ROBOTS_TOKEN)
        } else {
            None
        };
        let Some(blocking_token) = blocking_token else {
            trace.note("robots", "allowed", format!("{source} for {origin}"));
            return Ok(());
        };
        let detail = match rules.as_ref() {
            RobotsRules::DisallowAll(why) => {
                format!("robots.txt unavailable, assuming disallow: {why}")
            }
            _ => format!("disallowed for user agent token {blocking_token:?}"),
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
    pub(super) async fn fetch_robots(&self, page: &Url) -> RobotsRules {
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
}
