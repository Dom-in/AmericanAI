//! Secret detection over added lines.
//!
//! A fixed rule set recognises common credential formats; a generic rule
//! catches `secret = "<high-entropy value>"` style assignments. Findings never
//! include the matched value, so a report can be logged and shown safely.

use super::SecretDetection;
use super::patterns::PathMatcher;
use aai_security::KnownSecrets;
use aai_security::outgoing::find_outgoing_secrets;
use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretFinding {
    /// Which rule matched, e.g. `github_token`.
    pub rule: String,
}

/// `(name, regex)`: formats that are credentials by construction.
const SPECIFIC_RULES: &[(&str, &str)] = &[
    (
        "private_key",
        r"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY(?: BLOCK)?-----",
    ),
    (
        "aws_access_key_id",
        r"\b(?:AKIA|ASIA|AGPA|AIDA|AROA)[0-9A-Z]{16}\b",
    ),
    ("github_token", r"\bgh[pousr]_[A-Za-z0-9]{36,}\b"),
    (
        "github_fine_grained_token",
        r"\bgithub_pat_[A-Za-z0-9_]{40,}\b",
    ),
    ("gitlab_token", r"\bglpat-[A-Za-z0-9_\-]{20,}\b"),
    ("slack_token", r"\bxox[abprs]-[A-Za-z0-9\-]{10,}\b"),
    (
        "api_secret_key",
        r"\bsk-(?:ant-|proj-)?[A-Za-z0-9_\-]{24,}\b",
    ),
    ("google_api_key", r"\bAIza[0-9A-Za-z_\-]{35}\b"),
    ("stripe_secret_key", r"\b[sr]k_live_[0-9A-Za-z]{20,}\b"),
    (
        "jwt",
        r"\beyJ[A-Za-z0-9_\-]{10,}\.eyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}\b",
    ),
    (
        "credentials_in_url",
        r"[a-z][a-z0-9+.\-]*://[^/\s:@]+:[^/\s:@]{6,}@[^\s/]+",
    ),
];

/// `name = "value"` / `name: 'value'` where the name suggests a credential.
const GENERIC_RULE: &str = r#"(?i)\b[a-z0-9_\-.]*(?:api[_\-]?key|secret|token|passwd|password|private[_\-]?key|access[_\-]?key|auth)[a-z0-9_\-]*["']?\s*(?::|=|=>|:=)\s*["']([^"'\s]{16,})["']"#;

/// Values that are obviously placeholders, not credentials.
const PLACEHOLDER_HINTS: &[&str] = &[
    "example",
    "placeholder",
    "changeme",
    "change_me",
    "your_",
    "your-",
    "dummy",
    "redacted",
    "${",
    "{{",
    "<",
    "xxxx",
    "****",
    "todo",
];

/// Shannon entropy in bits per character.
pub fn shannon_entropy(s: &str) -> f64 {
    let total = s.chars().count();
    if total == 0 {
        return 0.0;
    }
    let mut counts = std::collections::HashMap::new();
    for c in s.chars() {
        *counts.entry(c).or_insert(0usize) += 1;
    }
    counts
        .values()
        .map(|&n| {
            let p = n as f64 / total as f64;
            -p * p.log2()
        })
        .sum()
}

/// What the owner took out of the repository's secret check.
pub(crate) struct SecretExemptions {
    off: bool,
    paths: PathMatcher,
    lines: Vec<Regex>,
}

impl SecretExemptions {
    /// A pattern that does not compile exempts nothing.
    pub fn new(cfg: &SecretDetection) -> Self {
        Self {
            off: !cfg.enabled,
            paths: PathMatcher::new(&cfg.exclude_paths, &mut Vec::new()),
            lines: cfg
                .allowlist
                .iter()
                .filter_map(|a| Regex::new(a).ok())
                .collect(),
        }
    }

    pub fn path(&self, path: &str) -> bool {
        self.off || self.paths.is_match(path)
    }

    pub fn line(&self, line: &str) -> bool {
        self.lines.iter().any(|r| r.is_match(line))
    }
}

pub(crate) struct SecretScanner {
    specific: Vec<(String, Regex)>,
    generic: Option<Regex>,
    allow: Vec<Regex>,
    min_entropy: f64,
}

impl SecretScanner {
    pub fn new(cfg: &SecretDetection, errors: &mut Vec<String>) -> Self {
        let mut specific = Vec::new();
        for (name, re) in SPECIFIC_RULES {
            match Regex::new(re) {
                Ok(r) => specific.push((name.to_string(), r)),
                Err(e) => errors.push(format!("built-in secret rule {name}: {e}")),
            }
        }
        for custom in &cfg.custom_patterns {
            match Regex::new(&custom.regex) {
                Ok(r) => specific.push((custom.name.clone(), r)),
                Err(e) => errors.push(format!("secret pattern {:?}: {e}", custom.name)),
            }
        }
        let generic = match Regex::new(GENERIC_RULE) {
            Ok(r) => Some(r),
            Err(e) => {
                errors.push(format!("built-in generic secret rule: {e}"));
                None
            }
        };
        let mut allow = Vec::new();
        for a in &cfg.allowlist {
            match Regex::new(a) {
                Ok(r) => allow.push(r),
                Err(e) => errors.push(format!("secret allowlist entry {a:?}: {e}")),
            }
        }
        Self {
            specific,
            generic,
            allow,
            min_entropy: cfg.min_entropy,
        }
    }

    fn allowed(&self, matched: &str, line: &str) -> bool {
        self.allow
            .iter()
            .any(|r| r.is_match(matched) || r.is_match(line))
    }

    /// First credential-looking thing on the line, if any.
    pub fn scan_line(&self, line: &str) -> Option<SecretFinding> {
        // Very long lines are minified bundles or data; cap the work per line.
        let line = crate::error::truncate(line, 4000);
        let line = line.as_str();
        for (name, re) in &self.specific {
            if let Some(m) = re.find(line)
                && !self.allowed(m.as_str(), line)
            {
                return Some(SecretFinding { rule: name.clone() });
            }
        }
        self.generic_assignment(line).or_else(|| {
            // The app's shared scanner knows more formats and disguises.
            let found = find_outgoing_secrets(line, &KnownSecrets::default())
                .into_iter()
                // Named values are the generic rule's, with the owner's own
                // threshold.
                .find(|f| f.kind != "named_value" && !self.allowed(&line[f.start..f.end], line))?;
            Some(SecretFinding {
                rule: found.kind.into(),
            })
        })
    }

    fn generic_assignment(&self, line: &str) -> Option<SecretFinding> {
        let caps = self.generic.as_ref()?.captures(line)?;
        let value = caps.get(1)?.as_str();
        let lower = value.to_ascii_lowercase();
        if PLACEHOLDER_HINTS.iter().any(|h| lower.contains(h)) {
            return None;
        }
        if shannon_entropy(value) < self.min_entropy || self.allowed(value, line) {
            return None;
        }
        Some(SecretFinding {
            rule: "generic_secret_assignment".into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scanner(cfg: &SecretDetection) -> SecretScanner {
        let mut errors = Vec::new();
        let s = SecretScanner::new(cfg, &mut errors);
        assert!(errors.is_empty(), "{errors:?}");
        s
    }

    fn rule(line: &str) -> Option<String> {
        scanner(&SecretDetection::default())
            .scan_line(line)
            .map(|f| f.rule)
    }

    // Fixtures are assembled at runtime so this file contains no literal that
    // a repository secret scanner would flag.
    fn fake(prefix: &str, n: usize) -> String {
        let alphabet = "aB3dE5gH7jK9mN1pQ2rS4tU6vW8xY0zC";
        format!(
            "{prefix}{}",
            alphabet.chars().cycle().take(n).collect::<String>()
        )
    }

    #[test]
    fn detects_known_credential_formats() {
        assert_eq!(
            rule("-----BEGIN RSA PRIVATE KEY-----").as_deref(),
            Some("private_key")
        );
        assert_eq!(
            rule("-----BEGIN OPENSSH PRIVATE KEY-----").as_deref(),
            Some("private_key")
        );
        assert_eq!(
            rule("-----BEGIN PRIVATE KEY-----").as_deref(),
            Some("private_key")
        );
        let aws = format!("aws_access_key_id = {}", fake("AKIA", 16).to_uppercase());
        assert_eq!(rule(&aws).as_deref(), Some("aws_access_key_id"));
        assert_eq!(
            rule(&format!("let t = \"{}\";", fake("ghp_", 36))).as_deref(),
            Some("github_token")
        );
        assert_eq!(
            rule(&format!("GH={}", fake("github_pat_", 60))).as_deref(),
            Some("github_fine_grained_token")
        );
        assert_eq!(
            rule(&format!("key: {}", fake("sk-ant-", 40))).as_deref(),
            Some("api_secret_key")
        );
        assert_eq!(
            rule(&format!(
                "url = postgres://admin:{}@db.internal/app",
                fake("", 12)
            ))
            .as_deref(),
            Some("credentials_in_url")
        );
    }

    #[test]
    fn the_shared_scanner_adds_formats_and_disguises() {
        let npm = fake("npm_", 36);
        assert_eq!(rule(&format!("x {npm}")).as_deref(), Some("npm_token"));
        let key = fake("ghp_", 36);
        let split = format!("let t = \"{}\" + \"{}\";", &key[..15], &key[15..]);
        assert_eq!(rule(&split).as_deref(), Some("github_token"));
    }

    #[test]
    fn detects_generic_high_entropy_assignments() {
        let v = fake("", 32);
        assert_eq!(
            rule(&format!("API_KEY = \"{v}\"")).as_deref(),
            Some("generic_secret_assignment")
        );
        assert_eq!(
            rule(&format!("  \"client_secret\": \"{v}\",")).as_deref(),
            Some("generic_secret_assignment")
        );
        assert_eq!(
            rule(&format!("db_password: '{v}'")).as_deref(),
            Some("generic_secret_assignment")
        );
    }

    #[test]
    fn does_not_flag_ordinary_code() {
        for line in [
            "let api_key = std::env::var(\"API_KEY\")?;",
            "password = \"changeme-please-now\"",
            "token = \"${GITHUB_TOKEN}\"",
            "secret = \"xxxxxxxxxxxxxxxxxxxxxxxx\"",
            "api_key = \"your_api_key_goes_here\"",
            "auth_header_name = \"aaaaaaaaaaaaaaaaaaaa\"",
            "let public_key = \"-----BEGIN PUBLIC KEY-----\";",
            "fn tokenize(input: &str) -> Vec<Token> {",
            "// see https://example.com/docs/tokens for details",
            "let short_token = \"abc123\";",
            "commit 3f2a9c1b7d4e5f60718293a4b5c6d7e8f9012345",
        ] {
            assert_eq!(rule(line), None, "false positive on: {line}");
        }
    }

    #[test]
    fn allowlist_suppresses_matching_findings() {
        let token = fake("ghp_", 36);
        let line = format!("token = \"{token}\" // docs fixture");
        let mut cfg = SecretDetection::default();
        assert!(scanner(&cfg).scan_line(&line).is_some());
        cfg.allowlist = vec!["docs fixture".into()];
        assert!(scanner(&cfg).scan_line(&line).is_none());
        cfg.allowlist = vec![format!("^{token}$")];
        assert!(scanner(&cfg).scan_line(&line).is_none());
    }

    #[test]
    fn custom_patterns_and_entropy_threshold() {
        let mut cfg = SecretDetection {
            custom_patterns: vec![super::super::CustomSecretPattern {
                name: "acme".into(),
                regex: r"\bACME-[0-9]{8}\b".into(),
            }],
            ..Default::default()
        };
        assert_eq!(
            scanner(&cfg)
                .scan_line("id = ACME-12345678")
                .map(|f| f.rule)
                .as_deref(),
            Some("acme")
        );
        cfg.min_entropy = 6.0;
        assert!(
            scanner(&cfg)
                .scan_line(&format!("api_key = \"{}\"", fake("", 32)))
                .is_none()
        );
    }

    #[test]
    fn entropy_is_sane() {
        assert_eq!(shannon_entropy(""), 0.0);
        assert_eq!(shannon_entropy("aaaa"), 0.0);
        assert!((shannon_entropy("abcd") - 2.0).abs() < 1e-9);
    }

    #[test]
    fn invalid_allowlist_is_reported() {
        let mut errors = Vec::new();
        SecretScanner::new(
            &SecretDetection {
                allowlist: vec!["(".into()],
                ..Default::default()
            },
            &mut errors,
        );
        assert_eq!(errors.len(), 1);
    }
}
