//! What `uses:` steps set up in CI. They are never run locally; they become
//! prerequisites the owner's machine needs (a .NET SDK, a Node version, Rust
//! components) or are noted as not needed locally (checkout, caches).

use super::expr::{Scope, scalar, substitute};
use crate::source::SourceRef;
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PrereqKind {
    Rust {
        toolchain: Option<String>,
        components: Vec<String>,
        targets: Vec<String>,
    },
    Dotnet {
        version: Option<String>,
    },
    Node {
        version: Option<String>,
    },
    Python {
        version: Option<String>,
    },
    Java {
        version: Option<String>,
    },
    Go {
        version: Option<String>,
    },
    /// An action with no local equivalent; recorded so the owner knows CI uses it.
    Other {
        action: String,
    },
}

/// Something CI sets up before its commands run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiPrereq {
    pub kind: PrereqKind,
    pub source: SourceRef,
}

/// Actions that only matter inside CI (checkout, caching, artifacts).
const CI_ONLY: &[&str] = &[
    "actions/checkout",
    "actions/cache",
    "swatinem/rust-cache",
    "actions/upload-artifact",
    "actions/download-artifact",
    "actions/github-script",
    "mozilla-actions/sccache-action",
];

/// `owner/name` of an action reference, lower-cased (`owner/name@ref` -> `owner/name`).
fn action_name(uses: &str) -> String {
    uses.split('@')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

fn with_str(step: &Value, key: &str, scope: &Scope<'_>) -> Option<String> {
    let v = step.get("with")?.get(key)?;
    let raw = scalar(v)?;
    let (s, unresolved) = substitute(&raw, scope);
    (unresolved.is_empty() && !s.trim().is_empty()).then(|| s.trim().to_string())
}

fn list(s: Option<String>) -> Vec<String> {
    s.map(|s| {
        s.split([',', ' ', '\n'])
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .collect()
    })
    .unwrap_or_default()
}

/// Prerequisite recorded for a `uses:` step; `None` for CI-only actions.
pub(crate) fn prereq_for(
    uses: &str,
    step: &Value,
    scope: &Scope<'_>,
    source: SourceRef,
) -> Option<CiPrereq> {
    let name = action_name(uses);
    if name.starts_with("./") || name.starts_with("docker://") {
        return Some(CiPrereq {
            kind: PrereqKind::Other {
                action: uses.trim().to_string(),
            },
            source,
        });
    }
    if CI_ONLY.contains(&name.as_str()) {
        return None;
    }
    let version = |keys: &[&str]| keys.iter().find_map(|k| with_str(step, k, scope));
    let kind = match name.as_str() {
        "dtolnay/rust-toolchain"
        | "actions-rs/toolchain"
        | "actions-rust-lang/setup-rust-toolchain" => {
            // dtolnay's ref is the toolchain when it is not a commit hash.
            let from_ref = uses
                .split('@')
                .nth(1)
                .map(str::trim)
                .filter(|r| !(r.len() >= 32 && r.chars().all(|c| c.is_ascii_hexdigit())))
                .filter(|_| name == "dtolnay/rust-toolchain")
                .map(str::to_string);
            PrereqKind::Rust {
                toolchain: version(&["toolchain"]).or(from_ref),
                components: list(version(&["components"])),
                targets: list(version(&["targets", "target"])),
            }
        }
        "actions/setup-dotnet" => PrereqKind::Dotnet {
            version: version(&["dotnet-version"]),
        },
        "actions/setup-node" => PrereqKind::Node {
            version: version(&["node-version"]),
        },
        "actions/setup-python" => PrereqKind::Python {
            version: version(&["python-version"]),
        },
        "actions/setup-java" => PrereqKind::Java {
            version: version(&["java-version"]),
        },
        "actions/setup-go" => PrereqKind::Go {
            version: version(&["go-version"]),
        },
        _ => PrereqKind::Other { action: name },
    };
    Some(CiPrereq { kind, source })
}
