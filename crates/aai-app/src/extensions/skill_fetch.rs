//! The network side of skill sources: downloads for one source the owner added.
//!
//! aai-skills never opens a socket; it asks a [`Fetcher`]. This one goes
//! through aai-browser's guarded HTTP client, so every request gets the same
//! checks web research gets: the URL is validated and refused if it carries
//! credentials, each host is resolved and every address checked (no private,
//! loopback or link-local targets), the connection is pinned to the checked
//! addresses, system proxies are ignored, no cookies or `Authorization`
//! header are ever sent, bodies are size-capped while reading, and redirects
//! are not followed by the client: each `Location` is a new hop through all
//! of the checks again.
//!
//! On top of that, a fetcher is built for **one source** and reaches only
//! that source's host (plus, for a GitHub repository, GitHub's download
//! host). An index that points its archives at another host, or a redirect to
//! one, is refused. Only `https://` is used.
//!
//! What comes back is untrusted bytes on disk. aai-skills copies, scans and
//! queues it for review; nothing is run, and an index's checksum is checked
//! against the downloaded archive before anything is extracted.

use aai_browser::{
    BrowserConfig, DomainRule, DomainRuleSet, FetchLimits, FetchRequest, FetchTrace,
    Fetcher as Http, Resolver, RobotsMode, RuleAction, RuleScope, SystemResolver,
};
use aai_skills::{
    Fetched, Fetcher, Limits, LocalFetcher, Locator, OFFICIAL_DOWNLOAD_HOST, SkillError,
    SkillResult, Source, SourceKind, unpack_repository_archive,
};
use async_trait::async_trait;
use reqwest::Url;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Hosts GitHub serves repository snapshots and release files from.
const GITHUB_HOSTS: &[&str] = &[
    "github.com",
    "codeload.github.com",
    "raw.githubusercontent.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

const USER_AGENT: &str = concat!(
    "AmericanAI-Skills/",
    env!("CARGO_PKG_VERSION"),
    " (skill source download)"
);

/// Downloads for one skill source.
pub struct SkillSourceFetcher {
    http: Http,
    rules: DomainRuleSet,
    allowed: Vec<String>,
    require_https: bool,
    limits: Limits,
}

/// The hosts a source may reach: its own, and GitHub's download hosts when it is on GitHub.
pub fn allowed_hosts(location: &str) -> Vec<String> {
    let Some(host) = Url::parse(location.trim())
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
    else {
        return Vec::new();
    };
    let mut hosts = vec![host.clone()];
    if GITHUB_HOSTS.contains(&host.as_str()) {
        for h in GITHUB_HOSTS {
            if !hosts.iter().any(|x| x == h) {
                hosts.push((*h).to_string());
            }
        }
    }
    hosts
}

/// The snapshot download for a public GitHub repository URL
/// (`https://github.com/<owner>/<repo>[.git]`), at `reference` or the default branch.
pub fn github_archive_url(repo: &str, reference: Option<&str>) -> Result<String, String> {
    let url = Url::parse(repo.trim()).map_err(|e| format!("{repo:?} is not a URL: {e}"))?;
    if url.scheme() != "https" || url.host_str() != Some("github.com") {
        return Err(
            "only public GitHub repositories (https://github.com/<owner>/<repo>) can be used as git sources".into(),
        );
    }
    let parts: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    let [owner, repo] = parts.as_slice() else {
        return Err("a GitHub source is https://github.com/<owner>/<repo>".into());
    };
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    let safe = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            && s != "."
            && s != ".."
    };
    if !safe(owner) || !safe(repo) {
        return Err(
            "the GitHub owner or repository name has characters that are not allowed".into(),
        );
    }
    let reference = reference.unwrap_or("HEAD");
    if !reference
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
        || reference.contains("..")
    {
        return Err(format!("{reference:?} is not a branch, tag or commit name"));
    }
    Ok(format!(
        "https://codeload.github.com/{owner}/{repo}/zip/{reference}"
    ))
}

impl SkillSourceFetcher {
    /// The production fetcher for `source`.
    pub fn for_source(source: &Source, limits: Limits) -> SkillResult<Self> {
        Self::reaching(
            allowed_hosts(&source.location),
            "single package download from a skill source the owner added",
            limits,
        )
    }

    /// The fetcher for official skills: GitHub's file host and nothing else.
    pub fn for_official(limits: Limits) -> SkillResult<Self> {
        Self::reaching(
            vec![OFFICIAL_DOWNLOAD_HOST.to_string()],
            "download of an official skill the owner chose",
            limits,
        )
    }

    fn reaching(allowed: Vec<String>, reason: &str, limits: Limits) -> SkillResult<Self> {
        let cfg = BrowserConfig {
            user_agent: USER_AGENT.to_string(),
            // Not crawling: one download the owner asked for.
            robots: RobotsMode::Ignore {
                authorized_by: "owner (skill download)".into(),
                reason: reason.into(),
            },
            limits: FetchLimits {
                total_timeout: Duration::from_secs(120),
                connect_timeout: Duration::from_secs(10),
                max_body_bytes: limits.max_archive_bytes,
                max_redirects: 5,
                truncate_oversize: false,
            },
            allowed_content_types: [
                "application/zip",
                "application/x-zip-compressed",
                "application/octet-stream",
                "application/json",
                "text/plain",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            ..BrowserConfig::default()
        };
        Self::with(cfg, Arc::new(SystemResolver), allowed, true, limits)
    }

    /// A fetcher with an explicit client configuration (tests use loopback and plain HTTP).
    pub(crate) fn with(
        cfg: BrowserConfig,
        resolver: Arc<dyn Resolver>,
        allowed: Vec<String>,
        require_https: bool,
        limits: Limits,
    ) -> SkillResult<Self> {
        // An empty allow-list would mean "no list in effect" to the client: refuse instead.
        if allowed.is_empty() {
            return Err(SkillError::Fetch(
                "this source has no host that may be contacted".into(),
            ));
        }
        let now = aai_core::now();
        let rules = DomainRuleSet::new(
            allowed
                .iter()
                .map(|h| DomainRule {
                    id: format!("skill-source:{h}"),
                    scope: RuleScope::Global,
                    pattern: h.clone(),
                    action: RuleAction::Allow,
                    created_by: "skill source".into(),
                    created_at: now,
                })
                .collect(),
        );
        let http = Http::new(cfg, resolver, None).map_err(|e| SkillError::Fetch(e.to_string()))?;
        Ok(Self {
            http,
            rules,
            allowed,
            require_https,
            limits,
        })
    }

    /// Whether `url` is on a host this source may reach (and https when required).
    pub fn check_url(&self, url: &str) -> SkillResult<()> {
        let parsed =
            Url::parse(url).map_err(|e| SkillError::Fetch(format!("{url:?} is not a URL: {e}")))?;
        if self.require_https && parsed.scheme() != "https" {
            return Err(SkillError::Fetch(format!("{url} is not https")));
        }
        let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        if !self.allowed.contains(&host) {
            return Err(SkillError::Fetch(format!(
                "{host} is not the host of this skill source; only {} may be contacted",
                self.allowed.join(", ")
            )));
        }
        Ok(())
    }

    async fn download(&self, url: &str, max_bytes: u64) -> SkillResult<Vec<u8>> {
        self.check_url(url)?;
        let mut req = FetchRequest::new(url);
        req.bypass_cache = true;
        req.max_body_bytes = Some(max_bytes);
        let mut trace = FetchTrace::default();
        let resp = self
            .http
            .fetch(&req, &self.rules, &mut trace)
            .await
            .map_err(|e| SkillError::Fetch(format!("downloading {url}: {e}")))?;
        // The client re-checked every hop against the source's hosts; say where it ended.
        if let Some(last) = resp.provenance.redirect_chain.last() {
            self.check_url(&last.to).map_err(|e| {
                SkillError::Fetch(format!("downloading {url} was redirected away: {e}"))
            })?;
        }
        Ok(resp.body)
    }
}

#[async_trait]
impl Fetcher for SkillSourceFetcher {
    async fn fetch(&self, locator: &Locator, scratch: &Path) -> SkillResult<Fetched> {
        match locator {
            Locator::Folder { .. } | Locator::Archive { .. } => {
                LocalFetcher.fetch(locator, scratch).await
            }
            Locator::Http { url, .. } => {
                let bytes = self.download(url, self.limits.max_archive_bytes).await?;
                let target = scratch.join("download.zip");
                tokio::fs::write(&target, bytes)
                    .await
                    .map_err(|e| SkillError::Fetch(format!("saving the download: {e}")))?;
                Ok(Fetched::Archive(target))
            }
            Locator::Git { url, reference, .. } => {
                let archive_url = github_archive_url(url, reference.as_deref())
                    .map_err(SkillError::Unsupported)?;
                let bytes = self
                    .download(&archive_url, self.limits.max_archive_bytes)
                    .await?;
                let zip = scratch.join("repository.zip");
                tokio::fs::write(&zip, bytes).await.map_err(|e| {
                    SkillError::Fetch(format!("saving the repository snapshot: {e}"))
                })?;
                let dest = scratch.join("repository");
                let limits = self.limits.clone();
                let root = tokio::task::spawn_blocking(move || {
                    unpack_repository_archive(&zip, &dest, &limits)
                })
                .await
                .map_err(|e| {
                    SkillError::Fetch(format!("unpacking the repository failed: {e}"))
                })??;
                Ok(Fetched::Folder(root))
            }
        }
    }

    async fn fetch_document(&self, url: &str, max_bytes: u64) -> SkillResult<Vec<u8>> {
        self.download(url, max_bytes).await
    }
}

/// Whether a source needs the network (and so this fetcher) at all.
pub fn is_network(kind: SourceKind) -> bool {
    matches!(kind, SourceKind::Git | SourceKind::HttpIndex)
}

#[cfg(test)]
#[path = "skill_fetch_tests.rs"]
mod tests;
