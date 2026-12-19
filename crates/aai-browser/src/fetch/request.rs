//! What a fetch is asked for, and what it returns.

use crate::provenance::{PolicyDecision, Provenance};
use serde::{Deserialize, Serialize};
use std::time::Duration;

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
    /// Host patterns every hop of this request must match, on top of the
    /// scope's domain rules (`api.example.com`, `*.example.com`, `*`, IP
    /// literals; see [`aai_core::nethost`]). `Some(empty)` allows no host.
    /// Set by the tool layer when a run carries third-party package content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confine_to: Option<Vec<String>>,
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
    pub(super) fn note(&mut self, check: &str, outcome: &str, detail: impl Into<String>) {
        self.decisions
            .push(PolicyDecision::new(check, outcome, detail));
    }
}
