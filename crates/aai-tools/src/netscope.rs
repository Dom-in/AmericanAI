//! Network allowlists of third-party packages, as the gatekeeper enforces them.
//!
//! When a run carries content from a third-party skill, extension or
//! marketplace package, the runtime attaches a [`NetworkScope`] to the
//! [`ToolContext`](crate::ToolContext): for each such package, the hosts the
//! owner granted it at install (always a subset of what its manifest
//! declared). Every network tool call of that run is then checked in code,
//! never by the model:
//!
//! * before the call, by the gatekeeper, against the URLs the tool reports in
//!   [`Tool::network_targets`](crate::Tool::network_targets);
//! * on every redirect hop, by the tool itself through [`NetworkScope::check_url`].
//!
//! A host no package of the run was granted is not reached: the call is held
//! for a person's one-time approval when someone can answer, and refused
//! otherwise; both are audited. Standing and run grants never widen the list.
//! A package without a declaration gets no network at all.
//!
//! The scope cannot tell which of several packages in one run "asked" for a
//! call (a model's tool call carries no trustworthy attribution), so the
//! hosts of all packages in the run are allowed together. It also cannot
//! limit what an external process (a shell command, an MCP server, a coding
//! CLI) does on its own sockets: that needs OS-level egress control.

use crate::error::ToolError;
use aai_core::nethost::{Host, HostAllowlist};
use reqwest::Url;
use std::collections::BTreeMap;

/// Where a call will connect, as the tool reports it before it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetTargets {
    /// The call makes no network connection.
    None,
    /// The call connects to these URLs first. Redirects are re-checked by the tool.
    Urls(Vec<Url>),
    /// The call only reaches a service this installation configured (for
    /// example the web search provider), never a host the call chooses.
    InstalledService,
    /// The tool cannot say in advance which hosts it will contact.
    Unknown,
}

impl NetTargets {
    /// One URL as written in a tool's arguments; `Unknown` when it does not parse.
    pub fn url(raw: &str) -> Self {
        match Url::parse(raw.trim()) {
            Ok(u) => Self::Urls(vec![u]),
            Err(_) => Self::Unknown,
        }
    }
}

/// The hosts a run's third-party packages were granted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkScope {
    /// Package id -> hosts the owner granted it.
    packages: BTreeMap<String, HostAllowlist>,
    /// Exact hosts a person approved for one call (set only while running
    /// that approved call).
    approved: HostAllowlist,
    /// Set when the run's package content could not be determined: nothing is allowed.
    closed: Option<String>,
}

impl NetworkScope {
    pub fn new() -> Self {
        Self::default()
    }

    /// A scope that allows no host, because what is in the run is not known.
    pub fn closed(reason: impl Into<String>) -> Self {
        Self {
            closed: Some(reason.into()),
            ..Self::default()
        }
    }

    /// Add a package and the hosts the owner granted it. Entries that are not
    /// valid host patterns allow nothing (and are logged).
    pub fn with_package<I, S>(mut self, package_id: impl Into<String>, granted_hosts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let package_id = package_id.into();
        let (list, rejected) = HostAllowlist::parse(granted_hosts);
        for why in rejected {
            tracing::warn!(package = %package_id, reason = %why, "ignoring a granted network host that is not a valid pattern");
        }
        match self.packages.get_mut(&package_id) {
            Some(existing) => {
                // Never expected (one grant per package); merge exactly.
                let mut merged: Vec<String> = existing
                    .patterns()
                    .iter()
                    .map(ToString::to_string)
                    .collect();
                merged.extend(list.patterns().iter().map(ToString::to_string));
                *existing = HostAllowlist::parse(merged).0;
            }
            None => {
                self.packages.insert(package_id, list);
            }
        }
        self
    }

    /// The packages whose content is in the run.
    pub fn packages(&self) -> Vec<&str> {
        self.packages.keys().map(String::as_str).collect()
    }

    pub fn is_closed(&self) -> bool {
        self.closed.is_some()
    }

    /// Every allowed pattern, for a component that checks hosts itself (the
    /// browser's per-hop domain rules). Empty when the scope is closed.
    pub fn confinement(&self) -> Vec<String> {
        if self.closed.is_some() {
            return Vec::new();
        }
        let mut out: Vec<String> = self
            .packages
            .values()
            .chain(std::iter::once(&self.approved))
            .flat_map(|l| l.patterns().iter().map(ToString::to_string))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// This scope plus exact hosts a person approved for one call.
    pub(crate) fn with_approved(mut self, hosts: impl IntoIterator<Item = Host>) -> Self {
        for h in hosts {
            self.approved.allow_exact(h);
        }
        self
    }

    /// Check one connection target. `Ok` says what allowed it.
    pub fn check_url(&self, url: &Url) -> Result<String, ToolError> {
        let host = url_host(url).map_err(|reason| ToolError::NetworkNotDeclared {
            host: url.host_str().unwrap_or("(none)").to_string(),
            reason,
        })?;
        self.check_host(&host)
    }

    /// Check one normalised host.
    pub fn check_host(&self, host: &Host) -> Result<String, ToolError> {
        let refuse = |reason: String| ToolError::NetworkNotDeclared {
            host: host.to_string(),
            reason,
        };
        if let Some(why) = &self.closed {
            return Err(refuse(format!(
                "network access is closed for this run: {why}"
            )));
        }
        for (package, list) in &self.packages {
            if let Some(p) = list.matching(host) {
                return Ok(format!("granted to {package} as {p}"));
            }
        }
        if let Some(p) = self.approved.matching(host) {
            return Ok(format!("approved by a person for this call ({p})"));
        }
        Err(refuse(self.not_declared_reason()))
    }

    fn not_declared_reason(&self) -> String {
        let packages = if self.packages.is_empty() {
            "this run's third-party content".to_string()
        } else {
            self.packages.keys().cloned().collect::<Vec<_>>().join(", ")
        };
        format!(
            "no package in this run ({packages}) declared it and was granted it at install; \
             a person can approve this one call, or approve a package version that declares it"
        )
    }
}

/// The host of a URL in matching form. Refuses URLs with userinfo
/// (`http://allowed.com@evil.com/`) or without a host. The URL parser has
/// already applied IDNA and IPv4 normalisation for http(s).
pub fn url_host(url: &Url) -> Result<Host, String> {
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URLs with embedded credentials are not allowed".into());
    }
    match url.host_str() {
        None | Some("") => Err("the URL has no host".into()),
        Some(h) => Host::parse(h),
    }
}

/// The hosts of the URLs a call reports, for an approved call's scope.
pub(crate) fn hosts_of(targets: &NetTargets) -> Vec<Host> {
    match targets {
        NetTargets::Urls(urls) => urls.iter().filter_map(|u| url_host(u).ok()).collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
#[path = "netscope_tests.rs"]
mod tests;
