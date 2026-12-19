//! Host names and host allowlists, for network limits on third-party content.
//!
//! A skill, extension or marketplace package declares the hosts it needs
//! (`api.example.com`, `*.example.com`, `*`, or an IP literal). The tool layer
//! checks every connection a tool makes while such content is in play against
//! what the owner granted, outside the model. This module is the shared,
//! I/O-free part of that check: normalising a host the way it will be matched
//! and deciding whether an allowlist covers it.
//!
//! Hosts given to [`HostAllowlist::check`] should come from a URL parser that
//! has already applied IDNA (`bücher.example` -> `xn--bcher-kva.example`) and
//! IPv4 normalisation (`http://2130706433/` -> `127.0.0.1`), as the WHATWG
//! parser used by the HTTP tools does. Anything still non-ASCII here is
//! refused rather than guessed at.
//!
//! Matching rules:
//! * `api.example.com` matches that host only (case and one trailing dot ignored);
//! * `*.example.com` matches any subdomain, never `example.com` itself and never
//!   `evilexample.com`;
//! * `*` matches any public-looking DNS name;
//! * wildcards never match an IP literal or a special-use local name
//!   (`localhost`, `*.localhost`, `*.local`, `*.internal`, `*.home.arpa`,
//!   `*.lan`, single-label names): those must be named exactly.

use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// Longest host name accepted (DNS limit).
const MAX_HOST_LEN: usize = 253;

/// A host in the form it is matched in.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
pub enum Host {
    /// Lowercase ASCII DNS name without a trailing dot.
    Name(String),
    /// An IP address literal.
    Ip(IpAddr),
}

impl Host {
    /// Normalise a host: trims, lowercases, drops one trailing dot and the
    /// brackets of an IPv6 literal. Refuses empty, over-long, non-ASCII and
    /// userinfo-bearing input (`allowed.com@evil.com`), ports, paths and any
    /// character a DNS name cannot hold.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let s = raw.trim();
        if s.is_empty() {
            return Err("the host is empty".into());
        }
        if !s.is_ascii() {
            return Err(format!(
                "{s:?} is not ASCII; give international names in punycode (xn--...)"
            ));
        }
        if let Some(inner) = s.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            return inner
                .parse::<std::net::Ipv6Addr>()
                .map(|ip| Self::Ip(IpAddr::V6(ip)))
                .map_err(|_| format!("{s:?} is not an IPv6 address"));
        }
        if let Ok(ip) = s.parse::<IpAddr>() {
            return Ok(Self::Ip(ip));
        }
        let lower = s.to_ascii_lowercase();
        let name = lower.strip_suffix('.').unwrap_or(&lower);
        if name.is_empty() || name.len() > MAX_HOST_LEN {
            return Err(format!("{s:?} is not a usable host name"));
        }
        let labels_ok = name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        });
        if !labels_ok {
            return Err(format!(
                "{s:?} is not a host name (no userinfo, port, path or unusual characters)"
            ));
        }
        // A name whose last label is a number (`1.2.3`, `0x7f.1`, `evil.0x1`)
        // is an IPv4 spelling to resolvers and URL parsers; refuse it rather
        // than treat it as a name.
        let last = name.rsplit('.').next().unwrap_or(name);
        let hex = last
            .strip_prefix("0x")
            .is_some_and(|h| h.chars().all(|c| c.is_ascii_hexdigit()));
        if hex || last.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("{s:?} looks like an IP address but is not one"));
        }
        Ok(Self::Name(name.to_string()))
    }

    /// Whether wildcards may cover this host: a DNS name with at least two
    /// labels that is not a special-use local name.
    pub fn is_public_name(&self) -> bool {
        let Self::Name(n) = self else { return false };
        if !n.contains('.') || n == "localhost" {
            return false;
        }
        const LOCAL_SUFFIXES: [&str; 6] = [
            ".localhost",
            ".local",
            ".internal",
            ".home.arpa",
            ".lan",
            ".localdomain",
        ];
        !LOCAL_SUFFIXES.iter().any(|s| n.ends_with(s))
    }
}

impl std::fmt::Display for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Name(n) => f.write_str(n),
            Self::Ip(IpAddr::V6(ip)) => write!(f, "[{ip}]"),
            Self::Ip(ip) => write!(f, "{ip}"),
        }
    }
}

/// One allowlist entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HostPattern {
    /// `*`: any public DNS name.
    Any,
    /// `*.example.com`: any subdomain of `example.com` (stored without `*.`).
    Subdomains(String),
    /// One host, by name or IP literal.
    Exact(Host),
}

impl HostPattern {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let s = raw.trim();
        if s == "*" {
            return Ok(Self::Any);
        }
        if let Some(rest) = s.strip_prefix("*.") {
            return match Host::parse(rest)? {
                Host::Name(n) => Ok(Self::Subdomains(n)),
                Host::Ip(_) => Err(format!("{s:?}: a wildcard cannot cover an IP address")),
            };
        }
        if s.contains('*') {
            return Err(format!(
                "{s:?}: `*` is only allowed alone or as a leading `*.`"
            ));
        }
        Host::parse(s).map(Self::Exact)
    }

    pub fn matches(&self, host: &Host) -> bool {
        match self {
            Self::Exact(h) => h == host,
            Self::Any => host.is_public_name(),
            Self::Subdomains(suffix) => match host {
                Host::Name(n) => {
                    host.is_public_name()
                        && n.len() > suffix.len() + 1
                        && n.ends_with(suffix.as_str())
                        && n.as_bytes()[n.len() - suffix.len() - 1] == b'.'
                }
                Host::Ip(_) => false,
            },
        }
    }
}

impl std::fmt::Display for HostPattern {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Any => f.write_str("*"),
            Self::Subdomains(s) => write!(f, "*.{s}"),
            Self::Exact(h) => h.fmt(f),
        }
    }
}

/// A set of host patterns. Empty means no host at all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostAllowlist {
    patterns: Vec<HostPattern>,
}

impl HostAllowlist {
    /// The empty list: allows nothing.
    pub fn none() -> Self {
        Self::default()
    }

    /// Parse every entry. Entries that do not parse are left out (so they
    /// allow nothing) and returned with the reason, for the caller to report.
    pub fn parse<I, S>(entries: I) -> (Self, Vec<String>)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut patterns = Vec::new();
        let mut rejected = Vec::new();
        for e in entries {
            match HostPattern::parse(e.as_ref()) {
                Ok(p) if !patterns.contains(&p) => patterns.push(p),
                Ok(_) => {}
                Err(why) => rejected.push(why),
            }
        }
        patterns.sort();
        (Self { patterns }, rejected)
    }

    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    pub fn patterns(&self) -> &[HostPattern] {
        &self.patterns
    }

    /// Add one exact host (for example one a person approved).
    pub fn allow_exact(&mut self, host: Host) {
        let p = HostPattern::Exact(host);
        if !self.patterns.contains(&p) {
            self.patterns.push(p);
            self.patterns.sort();
        }
    }

    /// The first pattern that covers `host`, if any.
    pub fn matching(&self, host: &Host) -> Option<&HostPattern> {
        self.patterns.iter().find(|p| p.matches(host))
    }

    /// Normalise `raw` and check it. `Ok` carries the matching pattern.
    pub fn check(&self, raw: &str) -> Result<String, String> {
        let host = Host::parse(raw)?;
        self.matching(&host)
            .map(ToString::to_string)
            .ok_or_else(|| format!("{host} is not on the list"))
    }
}

#[cfg(test)]
#[path = "nethost_tests.rs"]
mod tests;
