//! Automation health: failure streaks, incidents and the summary the
//! Automations screen shows.
//!
//! * **Failure streak** — failed runs in a row. A successful run (also a quiet
//!   one) resets it; cancelled runs and held triggers leave it alone.
//! * **Incidents** — failures whose normalised error ([`normalise_error`]:
//!   ids, numbers and quoted values replaced) and failing step are the same
//!   are one incident, however often they repeat. The first occurrence opens
//!   it (the moment to notify the owner, once); a later success resolves it.
//!   A person can acknowledge an incident ("I know about this") with
//!   [`HumanActor`]; acknowledged incidents stay listed until resolved but
//!   no longer count as needing attention.
//! * **Held triggers** — a trigger that did not start a run because a daily
//!   model-run cap was reached or the pre-check is backing off is recorded as
//!   the automation's last skip, with its reason.

use crate::ids::{IncidentId, WorkflowId, WorkflowRunId};
use aai_core::id::CompanyId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Longest error text kept on a health row or an incident.
pub const MAX_ERROR_LEN: usize = 2000;
/// Longest normalised signature kept (and hashed).
const MAX_SIGNATURE_LEN: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    /// Never finished a run yet.
    New,
    /// Last run succeeded and no check is failing.
    Healthy,
    /// The last run failed, or the pre-check is failing, fewer times in a row
    /// than the attention threshold.
    Failing,
    /// Failed at least `EngineConfig::attention_after_failures` times in a row,
    /// or an incident is open and not acknowledged.
    NeedsAttention,
    /// Switched off.
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckOutcome {
    Found,
    NothingNew,
    Failed,
}

impl CheckOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            CheckOutcome::Found => "found",
            CheckOutcome::NothingNew => "nothing_new",
            CheckOutcome::Failed => "failed",
        }
    }
}

/// Repeated, identical failures of one automation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Incident {
    pub id: IncidentId,
    pub workflow_id: WorkflowId,
    pub fingerprint: String,
    /// The normalised error the occurrences share.
    pub signature: String,
    pub failed_step: Option<String>,
    /// The latest occurrence's error, with secret-looking values redacted.
    pub last_error: String,
    pub occurrences: u32,
    pub first_seen_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub last_run_id: Option<WorkflowRunId>,
    pub acknowledged_at: Option<DateTime<Utc>>,
    pub acknowledged_by: Option<String>,
    /// Occurrences after it was acknowledged.
    pub occurrences_since_ack: u32,
    pub resolved_at: Option<DateTime<Utc>>,
}

/// Pre-check state of an automation that has one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckHealth {
    pub last_checked_at: Option<DateTime<Utc>>,
    pub last_outcome: Option<CheckOutcome>,
    pub last_error: Option<String>,
    pub consecutive_failures: u32,
    /// Unprompted triggers are held until then.
    pub backoff_until: Option<DateTime<Utc>>,
}

/// Model runs counted against a daily cap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelRunUsage {
    pub today: u32,
    /// `None`: no cap.
    pub limit: Option<u32>,
    /// Start of the next counting day.
    pub resets_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompanyModelRuns {
    pub company: CompanyId,
    pub usage: ModelRunUsage,
}

/// Everything the Automations screen shows about one automation's health.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationHealth {
    pub workflow_id: WorkflowId,
    pub workflow_name: String,
    pub company: Option<CompanyId>,
    pub enabled: bool,
    pub status: HealthStatus,
    pub failure_streak: u32,
    pub last_success_at: Option<DateTime<Utc>>,
    pub last_failure_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    /// Last time a trigger was held instead of starting a run, and why.
    pub last_skip_at: Option<DateTime<Utc>>,
    pub last_skip_reason: Option<String>,
    /// Present when the automation has a pre-check.
    pub check: Option<CheckHealth>,
    /// Absent when the automation's steps use no model.
    pub model_runs: Option<ModelRunUsage>,
    pub preferred_model: Option<String>,
    /// Unresolved incidents, most recent first.
    pub open_incidents: Vec<Incident>,
}

/// Health of every automation in scope, with counts for badges.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthSummary {
    pub automations: Vec<AutomationHealth>,
    pub needs_attention: u32,
    pub failing: u32,
    pub paused: u32,
    pub open_incidents: u32,
    pub unacknowledged_incidents: u32,
    /// Model runs today per company in scope.
    pub companies: Vec<CompanyModelRuns>,
}

/// What recording a failed run did, also put on the `WorkflowFailed` event
/// (`failure_streak`, `incident_id`, `incident_new`) so the notification
/// layer can tell the owner once per incident instead of once per failure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailureRecord {
    pub failure_streak: u32,
    pub incident_id: IncidentId,
    /// True when this failure opened the incident.
    pub incident_new: bool,
    /// True when the incident was acknowledged before this failure.
    pub incident_acknowledged: bool,
}

/// A person, for decisions only people may take (acknowledging an incident).
/// Construct it only from a request a person made in the UI; employees and
/// automations must never be handed one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HumanActor(String);

impl HumanActor {
    /// Rejects empty names and names of non-human actors (`system`,
    /// `automation…`, `employee:…`, `agent:…`).
    pub fn new(name: impl Into<String>) -> Result<Self, String> {
        let name = name.into().trim().to_string();
        let lower = name.to_ascii_lowercase();
        if name.is_empty() {
            return Err("a person must be named".into());
        }
        if name.chars().count() > 200 {
            return Err("the name is too long".into());
        }
        let machine = lower == "system"
            || lower.starts_with("automation")
            || lower.starts_with("employee:")
            || lower.starts_with("agent:")
            || lower.starts_with("workflow:");
        if machine {
            return Err(format!("'{name}' is not a person"));
        }
        Ok(Self(name))
    }

    pub fn name(&self) -> &str {
        &self.0
    }
}

/// Cut a text to at most `max` characters, on a character boundary.
pub(crate) fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_string(),
    }
}

/// The error with its variable parts replaced, so two occurrences of "the
/// same" error compare equal: quoted values become `'…'`, UUIDs `<id>`, hex
/// strings of 8+ characters `<hex>`, digit runs `#`; case and whitespace are
/// folded.
pub fn normalise_error(error: &str) -> String {
    let chars: Vec<char> = error.to_lowercase().chars().collect();
    let mut out = String::with_capacity(chars.len());
    let mut token = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // A quote opens a quoted value only where a word cannot continue
        // ("it's" is not a quotation).
        let opens = matches!(c, '\'' | '"' | '`') && (i == 0 || !chars[i - 1].is_alphanumeric());
        if opens && let Some(len) = chars[i + 1..].iter().position(|&d| d == c) {
            flush_token(&mut token, &mut out);
            out.push(c);
            out.push('…');
            out.push(c);
            i += len + 2;
            continue;
        }
        if c.is_alphanumeric() || c == '-' {
            token.push(c);
        } else {
            flush_token(&mut token, &mut out);
            if !c.is_whitespace() {
                out.push(c);
            } else if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        }
        i += 1;
    }
    flush_token(&mut token, &mut out);
    clip(out.trim_end(), MAX_SIGNATURE_LEN)
}

fn flush_token(token: &mut String, out: &mut String) {
    if token.is_empty() {
        return;
    }
    let t = std::mem::take(token);
    if t.len() == 36 && uuid::Uuid::parse_str(&t).is_ok() {
        out.push_str("<id>");
    } else if t.len() >= 8
        && t.chars().all(|c| c.is_ascii_hexdigit())
        && t.chars().any(|c| c.is_ascii_digit())
    {
        out.push_str("<hex>");
    } else {
        let mut last_digit = false;
        for c in t.chars() {
            if c.is_ascii_digit() {
                if !last_digit {
                    out.push('#');
                }
                last_digit = true;
            } else {
                out.push(c);
                last_digit = false;
            }
        }
    }
}

/// `(fingerprint, signature)` of a failure: the hash identifies the incident,
/// the signature is what the owner reads.
pub fn fingerprint(step: Option<&str>, error: &str) -> (String, String) {
    let signature = normalise_error(error);
    let digest = Sha256::digest(format!("{}\n{signature}", step.unwrap_or("")).as_bytes());
    (crate::webhook::hex(&digest[..16]), signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_parts_do_not_split_an_incident() {
        let a = "Request to https://api.x.com/v1/items failed: HTTP 503 after 3 attempts (run 0193f6a2-6a8e-7cc1-9b8e-1234567890ab)";
        let b = "request to https://api.x.com/v2/items failed: HTTP 502 after 4 attempts (run 0193f6a2-0000-7cc1-9b8e-aaaaaaaaaaaa)";
        assert_eq!(normalise_error(a), normalise_error(b));
        assert_eq!(fingerprint(Some("fetch"), a), fingerprint(Some("fetch"), b));
        assert!(normalise_error(a).contains("<id>"));
    }

    #[test]
    fn different_errors_or_steps_are_different_incidents() {
        let a = "cannot read 'C:\\data\\in.csv': access denied";
        let b = "cannot read 'C:\\data\\other.csv': file not found";
        assert_ne!(fingerprint(None, a).0, fingerprint(None, b).0);
        assert_ne!(fingerprint(Some("x"), a).0, fingerprint(Some("y"), a).0);
        // Quoted values are masked, the rest of the message is kept.
        assert_eq!(normalise_error(a), "cannot read '…': access denied");
        let c = "cannot read 'D:\\elsewhere.csv': access denied";
        assert_eq!(fingerprint(None, a).0, fingerprint(None, c).0);
    }

    #[test]
    fn hashes_and_unmatched_quotes_are_handled() {
        assert_eq!(
            normalise_error("commit deadbeef12 not found"),
            "commit <hex> not found"
        );
        assert_eq!(normalise_error("it's broken"), "it's broken");
        assert_eq!(
            normalise_error("can't open \"my file 2.txt\" now"),
            "can't open \"…\" now"
        );
        assert_eq!(normalise_error("  Mixed   CASE "), "mixed case");
        let long = "x".repeat(5000);
        assert!(normalise_error(&long).chars().count() <= MAX_SIGNATURE_LEN + 1);
    }

    #[test]
    fn only_people_can_be_human_actors() {
        assert_eq!(HumanActor::new(" Dana ").unwrap().name(), "Dana");
        for bad in ["", "  ", "system", "automation", "Employee:42", "agent:x"] {
            assert!(HumanActor::new(bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn clip_respects_character_boundaries() {
        assert_eq!(clip("äöü", 2), "äö…");
        assert_eq!(clip("abc", 5), "abc");
    }
}
