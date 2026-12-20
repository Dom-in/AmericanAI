//! Known credential formats.

use super::*;

/// A known credential format.
pub struct Pattern {
    pub kind: &'static str,
    /// Regular expression. When it has a capture group named `s`, only that
    /// group is the secret; otherwise the whole match is.
    pub regex: &'static str,
    /// Where the format comes from. "official" means the vendor documents at
    /// least the prefix; "observed" means it is a convention taken from
    /// secret scanners (gitleaks / trufflehog) because the vendor publishes
    /// no format.
    pub source: &'static str,
}

/// Known formats. Lengths are lower bounds on purpose: vendors document
/// prefixes but change lengths, and a pattern that is too exact silently
/// stops matching. Sources were checked in December 2026.
pub const PATTERNS: &[Pattern] = &[
    Pattern {
        kind: "private_key_pem",
        regex: r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|\z)",
        source: "RFC 7468 textual encoding",
    },
    Pattern {
        kind: "anthropic_api_key",
        regex: r"\bsk-ant-[a-z]{2,8}[0-9]{2}-[A-Za-z0-9_-]{20,}",
        source: "prefix official (platform.claude.com/docs: api keys, admin api keys: sk-ant-api03-, sk-ant-admin01-, sk-ant-api01-); length observed",
    },
    Pattern {
        kind: "openrouter_api_key",
        regex: r"\bsk-or-v1-[0-9a-f]{64}\b",
        source: "observed (trufflehog openrouter detector)",
    },
    Pattern {
        kind: "openai_api_key",
        regex: r"\bsk-(?:proj|svcacct|admin|None)-[A-Za-z0-9_-]{20,}",
        source: "observed (gitleaks; OpenAI publishes no format)",
    },
    Pattern {
        kind: "openai_api_key_legacy",
        regex: r"\bsk-[A-Za-z0-9]{20}T3BlbkFJ[A-Za-z0-9]{20}\b",
        source: "observed (gitleaks; the T3BlbkFJ infix is not documented by OpenAI)",
    },
    Pattern {
        kind: "sk_prefixed_key",
        regex: r"\bsk-(?:[A-Za-z0-9_-]{32,}|[A-Za-z0-9]{20,})",
        source: "convention shared by several AI providers (generic catch-all; 20+ when unbroken by - or _)",
    },
    Pattern {
        kind: "github_token",
        regex: r"\bgh[pour]_[A-Za-z0-9]{36,255}\b",
        source: "official prefixes (docs.github.com: about authentication to GitHub; github.blog 2021-03-31 token formats); length observed",
    },
    Pattern {
        kind: "github_app_installation_token",
        regex: r"\bghs_[A-Za-z0-9._-]{36,}",
        source: "official (github.blog changelog 2026-04-24 / 2026-10-02: stateless ghs_<appid>_<JWT>, variable length); covers the legacy 36-char form too",
    },
    Pattern {
        kind: "github_fine_grained_pat",
        regex: r"\bgithub_pat_[A-Za-z0-9_]{36,255}\b",
        source: "official prefix (docs.github.com); length observed",
    },
    Pattern {
        kind: "gitlab_token",
        regex: r"\bgl(?:pat|oas|dt|rtr?|cbt|ptt|ft|imt|agent|wt|soat|ffct)-[A-Za-z0-9_.-]{20,}",
        source: "official prefixes (docs.gitlab.com/security/tokens); length observed, routable tokens are longer",
    },
    Pattern {
        kind: "aws_access_key_id",
        regex: r"\b(?:AKIA|ASIA|ABIA|ACCA)[A-Z2-7]{16}\b",
        source: "official prefixes (docs.aws.amazon.com IAM reference_identifiers); 20-character length observed",
    },
    Pattern {
        kind: "stripe_key",
        regex: r"\b(?:sk|rk)_(?:org_)?(?:live|test)_[A-Za-z0-9]{10,}\b",
        source: "official prefixes (docs.stripe.com/keys); length not published",
    },
    Pattern {
        kind: "stripe_webhook_secret",
        regex: r"\bwhsec_[A-Za-z0-9+/=]{16,}",
        source: "official prefix (docs.stripe.com/webhooks); length not published",
    },
    Pattern {
        kind: "slack_token",
        regex: r"\b(?:xoxe\.)?xox[abeoprs]-[A-Za-z0-9-]{10,}",
        source: "official prefixes xoxb-/xoxp-/xoxe- (docs.slack.dev/authentication/tokens); xoxa-/xoxr-/xoxs-/xoxo- observed legacy",
    },
    Pattern {
        kind: "slack_app_token",
        regex: r"\b(?:xoxe\.)?(?:xapp|xwfp)-[A-Za-z0-9-]{10,}",
        source: "official prefixes (docs.slack.dev/authentication/tokens)",
    },
    Pattern {
        kind: "google_api_key",
        regex: r"\bAIza[0-9A-Za-z_-]{35}",
        source: "observed (Google shows a 39-character example only; regex from gitleaks). Also used for Gemini API keys",
    },
    Pattern {
        kind: "google_oauth_secret",
        regex: r"\b(?:GOCSPX-[A-Za-z0-9_-]{20,}|ya29\.[A-Za-z0-9_-]{20,})",
        source: "observed convention, not confirmed against Google documentation",
    },
    Pattern {
        kind: "huggingface_token",
        regex: r"\b(?:hf|api_org)_[A-Za-z0-9]{30,}\b",
        source: "official prefix hf_ (huggingface.co/docs/hub/security-tokens); length observed",
    },
    Pattern {
        kind: "groq_api_key",
        regex: r"\bgsk_[A-Za-z0-9]{40,}\b",
        source: "observed (trufflehog groq detector)",
    },
    Pattern {
        kind: "xai_api_key",
        regex: r"\bxai-[A-Za-z0-9_]{40,}",
        source: "observed (trufflehog xai detector)",
    },
    Pattern {
        kind: "perplexity_api_key",
        regex: r"\bpplx-[A-Za-z0-9]{32,}\b",
        source: "observed (gitleaks)",
    },
    Pattern {
        kind: "replicate_api_token",
        regex: r"\br8_[A-Za-z0-9_-]{30,}",
        source: "observed (trufflehog replicate detector)",
    },
    Pattern {
        kind: "npm_token",
        regex: r"\bnpm_[A-Za-z0-9]{36}\b",
        source: "official prefix (github.blog changelog 2021-09-23); length observed",
    },
    Pattern {
        kind: "pypi_token",
        regex: r"\bpypi-[A-Za-z0-9_-]{85,}",
        source: "official (docs.pypi.org/api/secrets)",
    },
    Pattern {
        kind: "sendgrid_api_key",
        regex: r"\bSG\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}",
        source: "prefix and 69-character length in Twilio SendGrid docs; segment split observed",
    },
    Pattern {
        kind: "digitalocean_token",
        regex: r"\bdo[opr]_v1_[a-f0-9]{64}\b",
        source: "official prefixes (docs.digitalocean.com 2022 api-token-format); length observed",
    },
    Pattern {
        kind: "twilio_api_key_sid",
        regex: r"\bSK[0-9a-fA-F]{32}\b",
        source: "official (twilio.com/docs/glossary/what-is-a-sid)",
    },
    Pattern {
        kind: "telegram_bot_token",
        regex: r"\b[0-9]{5,16}:A[A-Za-z0-9_-]{34}",
        source: "observed (core.telegram.org shows an example only; regex from gitleaks)",
    },
    Pattern {
        kind: "discord_webhook_token",
        regex: r"(?i)\bdiscord(?:app)?\.com/api/(?:v[0-9]{1,3}/)?webhooks/[0-9]{15,20}/(?P<s>[A-Za-z0-9_-]{20,})",
        source: "path official (docs.discord.com/developers/resources/webhook: /webhooks/{webhook.id}/{webhook.token}); length observed",
    },
    Pattern {
        kind: "jwt",
        regex: r"\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
        source: "RFC 7519 compact serialisation (base64url of a JSON header starts with eyJ)",
    },
    Pattern {
        kind: "authorization_value",
        regex: r"(?i)\b(?:bearer|basic|token)\s+(?P<s>[A-Za-z0-9._~+/=-]{12,})",
        source: "RFC 6750 / RFC 7617 Authorization header values",
    },
    Pattern {
        kind: "url_password",
        regex: r"\b[a-zA-Z][a-zA-Z0-9+.-]*://[^\s/:@]*:(?P<s>[^\s/@]+)@",
        source: "RFC 3986 userinfo",
    },
];

pub(super) struct Compiled {
    pub(super) kind: &'static str,
    pub(super) regex: Regex,
}

/// Compiled once. The patterns are constants of this file; a pattern that does
/// not compile is a programming error caught by `every_pattern_compiles`.
pub(super) static COMPILED: LazyLock<Vec<Compiled>> = LazyLock::new(|| {
    PATTERNS
        .iter()
        .filter_map(|p| match Regex::new(p.regex) {
            Ok(regex) => Some(Compiled {
                kind: p.kind,
                regex,
            }),
            Err(e) => {
                tracing::error!(kind = p.kind, error = %e, "secret pattern does not compile");
                None
            }
        })
        .collect()
});
