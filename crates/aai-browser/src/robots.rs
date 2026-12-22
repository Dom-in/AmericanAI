//! robots.txt parsing and matching (RFC 9309), plus a per-origin cache.
//!
//! Fetching robots.txt goes through the same guarded request path as any other
//! URL; that lives in `fetch`. This module is pure logic.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    allow: bool,
    pattern: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Group {
    agents: Vec<String>,
    rules: Vec<Rule>,
}

/// The rules of one origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RobotsRules {
    /// No usable robots.txt (4xx): everything is allowed (RFC 9309 section 2.3.1.3).
    AllowAll,
    /// robots.txt could not be reached (5xx, network failure): assume complete
    /// disallow (RFC 9309 section 2.3.1.4). The string says what went wrong.
    DisallowAll(String),
    Parsed(ParsedRobots),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedRobots {
    groups: Vec<Group>,
}

impl ParsedRobots {
    pub fn parse(text: &str) -> Self {
        let mut groups: Vec<Group> = Vec::new();
        let mut current: Option<Group> = None;
        // True while the last meaningful line was a user-agent line, so that
        // consecutive user-agent lines share one group.
        let mut collecting_agents = false;
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim();
            match key.as_str() {
                "user-agent" => {
                    if !collecting_agents {
                        if let Some(g) = current.take() {
                            groups.push(g);
                        }
                        current = Some(Group::default());
                    }
                    if let Some(g) = current.as_mut() {
                        g.agents.push(value.to_ascii_lowercase());
                    }
                    collecting_agents = true;
                }
                "allow" | "disallow" => {
                    collecting_agents = false;
                    // Rules before any user-agent line belong to no group and are ignored.
                    if let Some(g) = current.as_mut()
                        && !value.is_empty()
                    {
                        g.rules.push(Rule {
                            allow: key == "allow",
                            pattern: value.to_string(),
                        });
                    }
                }
                // Sitemap, crawl-delay and unknown records neither start nor end a group.
                _ => {}
            }
        }
        if let Some(g) = current {
            groups.push(g);
        }
        Self { groups }
    }

    /// Whether a group names `token` itself (not only `*`).
    pub fn names(&self, token: &str) -> bool {
        let token = token.to_ascii_lowercase();
        self.groups.iter().any(|g| g.agents.contains(&token))
    }

    /// Whether `token` may fetch `path` (path plus optional `?query`).
    pub fn is_allowed(&self, token: &str, path: &str) -> bool {
        if path == "/robots.txt" {
            return true;
        }
        let token = token.to_ascii_lowercase();
        let specific: Vec<&Group> = self
            .groups
            .iter()
            .filter(|g| g.agents.contains(&token))
            .collect();
        let chosen: Vec<&Group> = if specific.is_empty() {
            self.groups
                .iter()
                .filter(|g| g.agents.iter().any(|a| a == "*"))
                .collect()
        } else {
            specific
        };
        // Longest matching pattern wins; on a tie, allow wins.
        let mut best: Option<(usize, bool)> = None;
        for rule in chosen.iter().flat_map(|g| g.rules.iter()) {
            if pattern_matches(&rule.pattern, path) {
                let len = rule.pattern.len();
                best = match best {
                    Some((l, a)) if l > len || (l == len && a) => Some((l, a)),
                    _ => Some((len, rule.allow)),
                };
            }
        }
        best.is_none_or(|(_, allow)| allow)
    }
}

/// Match a robots pattern: prefix match with `*` wildcards and an optional `$` end anchor.
fn pattern_matches(pattern: &str, path: &str) -> bool {
    let (pattern, anchored) = match pattern.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut pos = 0usize;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            if !path.starts_with(part) {
                return false;
            }
            pos = part.len();
        } else if i == parts.len() - 1 && anchored {
            // The last literal must end the path, at or after the current position.
            return path.len() >= pos + part.len() && path.ends_with(part);
        } else {
            match path[pos..].find(part) {
                Some(found) => pos += found + part.len(),
                None => return false,
            }
        }
    }
    !anchored || pos == path.len()
}

impl RobotsRules {
    pub fn is_allowed(&self, token: &str, path: &str) -> bool {
        match self {
            Self::AllowAll => true,
            Self::DisallowAll(_) => path == "/robots.txt",
            Self::Parsed(p) => p.is_allowed(token, path),
        }
    }

    /// Whether the rules have a group of their own for `token`.
    pub fn names(&self, token: &str) -> bool {
        matches!(self, Self::Parsed(p) if p.names(token))
    }
}

/// In-memory cache of rules per origin (`scheme://host:port`).
#[derive(Debug)]
pub struct RobotsCache {
    ttl: Duration,
    entries: Mutex<HashMap<String, (Instant, Arc<RobotsRules>)>>,
}

impl RobotsCache {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: Mutex::new(HashMap::new()),
        }
    }

    pub fn get(&self, origin: &str) -> Option<Arc<RobotsRules>> {
        let mut map = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        match map.get(origin) {
            Some((at, rules)) if at.elapsed() < self.ttl => Some(rules.clone()),
            Some(_) => {
                map.remove(origin);
                None
            }
            None => None,
        }
    }

    pub fn put(&self, origin: &str, rules: RobotsRules) -> Arc<RobotsRules> {
        let rules = Arc::new(rules);
        let mut map = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        if map.len() >= 4096 {
            let ttl = self.ttl;
            map.retain(|_, (at, _)| at.elapsed() < ttl);
        }
        map.insert(origin.to_string(), (Instant::now(), rules.clone()));
        rules
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# comment
User-agent: *
Disallow: /private/
Allow: /private/public-note.html
Disallow: /*.pdf$
Disallow: /search?*q=

User-agent: AmericanAI-Research
User-agent: otherbot
Disallow: /no-research/
Crawl-delay: 5
Allow: /

Sitemap: https://example.com/sitemap.xml
";

    #[test]
    fn wildcard_group_applies_to_unknown_agents() {
        let r = ParsedRobots::parse(SAMPLE);
        assert!(r.is_allowed("somebot", "/"));
        assert!(!r.is_allowed("somebot", "/private/x"));
        assert!(
            r.is_allowed("somebot", "/private/public-note.html"),
            "longest match wins"
        );
        assert!(!r.is_allowed("somebot", "/files/report.pdf"));
        assert!(
            r.is_allowed("somebot", "/files/report.pdf.html"),
            "$ anchors the end"
        );
        assert!(!r.is_allowed("somebot", "/search?lang=en&q=x"));
        assert!(r.is_allowed("somebot", "/search"));
    }

    #[test]
    fn specific_group_replaces_the_wildcard_group() {
        let r = ParsedRobots::parse(SAMPLE);
        assert!(!r.is_allowed("americanai-research", "/no-research/page"));
        assert!(
            r.is_allowed("AmericanAI-Research", "/private/x"),
            "the * group no longer applies"
        );
        assert!(!r.is_allowed("OtherBot", "/no-research/"));
    }

    #[test]
    fn empty_disallow_and_missing_groups_allow_everything() {
        let r = ParsedRobots::parse("User-agent: *\nDisallow:\n");
        assert!(r.is_allowed("x", "/anything"));
        let r = ParsedRobots::parse("User-agent: onlythis\nDisallow: /\n");
        assert!(r.is_allowed("x", "/anything"));
        assert!(!r.is_allowed("onlythis", "/anything"));
        assert!(ParsedRobots::parse("").is_allowed("x", "/"));
    }

    #[test]
    fn robots_txt_itself_is_always_fetchable() {
        let r = ParsedRobots::parse("User-agent: *\nDisallow: /\n");
        assert!(!r.is_allowed("x", "/"));
        assert!(r.is_allowed("x", "/robots.txt"));
        assert!(!RobotsRules::DisallowAll("down".into()).is_allowed("x", "/a"));
        assert!(RobotsRules::AllowAll.is_allowed("x", "/a"));
    }

    #[test]
    fn tie_between_allow_and_disallow_allows() {
        let r = ParsedRobots::parse("User-agent: *\nDisallow: /page\nAllow: /page\n");
        assert!(r.is_allowed("x", "/page"));
    }

    #[test]
    fn cache_returns_entries_until_ttl() {
        let c = RobotsCache::new(Duration::from_millis(40));
        assert!(c.get("http://a").is_none());
        c.put("http://a", RobotsRules::AllowAll);
        assert_eq!(*c.get("http://a").unwrap(), RobotsRules::AllowAll);
        std::thread::sleep(Duration::from_millis(60));
        assert!(c.get("http://a").is_none(), "expired entries are dropped");
    }
}
