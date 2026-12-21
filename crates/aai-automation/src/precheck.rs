//! Cheap, model-free pre-checks.
//!
//! A scheduled "look for news and summarise it" automation would wake a model
//! every time it fires, even when there is nothing new. A pre-check is a
//! deterministic test that runs first; only when it finds something do the
//! workflow's steps (the model work) run.
//!
//! * [`PreCheck::PayloadMatches`] — a condition over the trigger (a webhook
//!   body, an event payload). Pure.
//! * [`PreCheck::FileChanged`] — a file's size, modification time and (for
//!   files up to [`MAX_HASHED_FILE_BYTES`]) content hash differ from the
//!   fingerprint committed after the last successful run. Done by the engine.
//! * [`PreCheck::Probe`] — anything that needs I/O the engine does not do
//!   itself (new items in a feed or an API since a cursor, new commits): the
//!   application's [`CheckProbe`] answers.
//!
//! ## Rules
//!
//! * **A failed check is a failure, never "nothing new".** A missing file, an
//!   unreachable feed, a probe that is not installed or a condition that
//!   cannot be evaluated fail the run (visible in history and in health) and
//!   start a backoff: further unprompted triggers are held until it passes.
//! * **Nothing new ends the run quietly** (`SucceededSilently`), without any
//!   step running.
//! * **The cursor moves only when a run succeeds.** The check's new cursor is
//!   kept on the run and committed when the run finishes successfully, so
//!   items found by a run that then fails are offered again next time.
//! * Runs started by hand skip the pre-check: a person asked for the work.
//! * While a run of the automation is unfinished its schedule starts no second
//!   one (unless its policy is to queue them): both would find the same change.
//!
//! The check's result is available to the steps as `check.found`,
//! `check.items`, `check.summary` (and `check.cursor`).

use crate::condition::Condition;
use crate::ids::{WorkflowId, WorkflowRunId};
use crate::model::{Trigger, TriggerInfo};
use crate::validate::{Severity, ValidationProblem};
use aai_core::id::CompanyId;
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Step id under which a run's pre-check is recorded. `@` cannot appear in a
/// workflow's own step ids, so it never collides with one.
pub const PRE_CHECK_STEP: &str = "@pre_check";

/// Files up to this size are hashed; larger ones are compared by size and
/// modification time only.
pub const MAX_HASHED_FILE_BYTES: u64 = 16 * 1024 * 1024;

const MAX_PROBE_KIND_LEN: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PreCheck {
    /// Holds when the condition is true of `{trigger, payload, event}`.
    /// For webhook and event triggers.
    PayloadMatches { condition: Condition },
    /// Holds when the file at `path` (absolute) changed since the last
    /// successful run. The first check only records a baseline.
    FileChanged { path: String },
    /// Asks the application's [`CheckProbe`] for new items since the cursor.
    Probe {
        /// e.g. `feed.new_items`, `github.new_commits`.
        kind: String,
        #[serde(default)]
        params: Value,
    },
}

impl PreCheck {
    pub fn label(&self) -> String {
        match self {
            PreCheck::PayloadMatches { condition } => {
                format!("payload matches `{}`", condition.source())
            }
            PreCheck::FileChanged { path } => format!("file changed: {path}"),
            PreCheck::Probe { kind, .. } => format!("probe {kind}"),
        }
    }
}

/// What a probe found.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProbeFindings {
    /// New items; empty means nothing new.
    pub items: Vec<Value>,
    /// The cursor to store once the run succeeds (`None` keeps the old one).
    pub cursor: Option<Value>,
    /// There was nothing to compare with yet: this check only recorded what
    /// is there now.
    #[serde(default)]
    pub first_look: bool,
}

/// Where a probe is being called from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeContext {
    pub run_id: WorkflowRunId,
    pub workflow_id: WorkflowId,
    pub workflow_name: String,
    pub company: Option<CompanyId>,
    pub trigger: TriggerInfo,
}

/// Deterministic, model-free checks the application performs for
/// [`PreCheck::Probe`]. Must not call a model. Return `Err` for anything that
/// went wrong (unreachable, unauthorised, unparseable): it is shown as a
/// failure and backed off, never treated as "nothing new".
#[async_trait]
pub trait CheckProbe: Send + Sync {
    async fn probe(
        &self,
        kind: &str,
        params: &Value,
        cursor: Option<&Value>,
        ctx: &ProbeContext,
    ) -> Result<ProbeFindings, String>;
}

/// The default: no probes. A `probe` pre-check fails visibly while this is installed.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoProbes;

#[async_trait]
impl CheckProbe for NoProbes {
    async fn probe(
        &self,
        kind: &str,
        _params: &Value,
        _cursor: Option<&Value>,
        _ctx: &ProbeContext,
    ) -> Result<ProbeFindings, String> {
        Err(format!("no check probe is installed for '{kind}'"))
    }
}

/// The result of one check, stored as the output of the [`PRE_CHECK_STEP`] record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckOutput {
    pub found: bool,
    #[serde(default)]
    pub items: Vec<Value>,
    /// Cursor to commit when the run succeeds.
    #[serde(default)]
    pub cursor: Option<Value>,
    /// Nothing to compare with yet; the check only recorded a baseline.
    #[serde(default)]
    pub first_look: bool,
    pub summary: String,
    pub checked_at: DateTime<Utc>,
}

/// Run a check. `Err` is a failed check (never "nothing new").
pub(crate) async fn evaluate(
    check: &PreCheck,
    cursor: Option<&Value>,
    probe: &dyn CheckProbe,
    ctx: &ProbeContext,
    now: DateTime<Utc>,
) -> Result<CheckOutput, String> {
    match check {
        PreCheck::PayloadMatches { condition } => payload_matches(condition, &ctx.trigger, now),
        PreCheck::FileChanged { path } => file_changed(path, cursor, now).await,
        PreCheck::Probe { kind, params } => {
            let findings = probe.probe(kind, params, cursor, ctx).await?;
            let found = !findings.items.is_empty();
            Ok(CheckOutput {
                found,
                first_look: findings.first_look && !found,
                summary: if found {
                    format!("{} new item(s) from {kind}", findings.items.len())
                } else if findings.first_look {
                    format!("first look at {kind}; baseline recorded")
                } else {
                    format!("nothing new from {kind}")
                },
                items: findings.items,
                cursor: findings.cursor.or_else(|| cursor.cloned()),
                checked_at: now,
            })
        }
    }
}

/// The document a `payload_matches` condition sees.
pub(crate) fn payload_document(trigger: &TriggerInfo) -> Value {
    json!({
        "trigger": {"kind": trigger.kind, "payload": trigger.payload, "event": trigger.event, "actor": trigger.actor},
        "payload": trigger.payload,
        "event": trigger.event,
    })
}

fn payload_matches(
    condition: &Condition,
    trigger: &TriggerInfo,
    now: DateTime<Utc>,
) -> Result<CheckOutput, String> {
    let holds = condition
        .eval(&payload_document(trigger))
        .map_err(|e| format!("the pre-check condition could not be evaluated: {e}"))?;
    Ok(CheckOutput {
        found: holds,
        items: if holds {
            vec![trigger.payload.clone()]
        } else {
            vec![]
        },
        cursor: None,
        first_look: false,
        summary: if holds {
            "the payload matches".into()
        } else {
            "the payload does not match".into()
        },
        checked_at: now,
    })
}

/// Size, modification time and (for small files) content hash.
async fn file_fingerprint(path: &str) -> Result<Value, String> {
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|e| format!("cannot read '{path}': {e}"))?;
    if !meta.is_file() {
        return Err(format!("'{path}' is not a file"));
    }
    let modified = meta
        .modified()
        .map(|t| DateTime::<Utc>::from(t).to_rfc3339())
        .map_err(|e| format!("cannot read the modification time of '{path}': {e}"))?;
    let sha256 = if meta.len() <= MAX_HASHED_FILE_BYTES {
        let bytes = tokio::fs::read(path)
            .await
            .map_err(|e| format!("cannot read '{path}': {e}"))?;
        Some(crate::webhook::hex(&Sha256::digest(&bytes)))
    } else {
        None
    };
    Ok(json!({"len": meta.len(), "modified": modified, "sha256": sha256}))
}

async fn file_changed(
    path: &str,
    cursor: Option<&Value>,
    now: DateTime<Utc>,
) -> Result<CheckOutput, String> {
    let current = file_fingerprint(path).await?;
    let (found, summary) = match cursor {
        None => (false, format!("first look at '{path}'; baseline recorded")),
        Some(previous) => {
            let changed = match (previous.get("sha256"), current.get("sha256")) {
                (Some(Value::String(a)), Some(Value::String(b))) => a != b,
                _ => {
                    previous.get("len") != current.get("len")
                        || previous.get("modified") != current.get("modified")
                }
            };
            if changed {
                (true, format!("'{path}' changed"))
            } else {
                (false, format!("'{path}' is unchanged"))
            }
        }
    };
    Ok(CheckOutput {
        found,
        items: if found {
            vec![json!({"path": path, "len": current["len"], "modified": current["modified"]})]
        } else {
            vec![]
        },
        cursor: Some(current),
        first_look: !found && cursor.is_none(),
        summary,
        checked_at: now,
    })
}

/// Wait after `failures` failed checks in a row: `initial` doubled per
/// further failure, never more than `max`.
pub fn backoff(failures: u32, initial: Duration, max: Duration) -> Duration {
    let doublings = failures.saturating_sub(1).min(30);
    let millis = initial
        .num_milliseconds()
        .max(0)
        .saturating_mul(1i64 << doublings);
    Duration::milliseconds(millis)
        .min(max)
        .max(Duration::zero())
}

/// Problems with a workflow's pre-check, for save-time validation.
pub(crate) fn validate(check: &PreCheck, trigger: &Trigger) -> Vec<ValidationProblem> {
    let mut out = Vec::new();
    let mut error = |path: &str, code: &str, message: String| {
        out.push(ValidationProblem {
            severity: Severity::Error,
            path: path.into(),
            code: code.into(),
            message,
        })
    };
    match check {
        PreCheck::PayloadMatches { condition } => {
            if !matches!(trigger, Trigger::Webhook { .. } | Trigger::Event { .. }) {
                error(
                    "pre_check",
                    "pre_check_needs_payload",
                    "a payload check needs a webhook or event trigger".into(),
                );
            }
            match condition.parse() {
                Err(e) => error("pre_check.condition", "invalid_condition", e.to_string()),
                Ok(expr) => {
                    for problem in expr.type_problems() {
                        error("pre_check.condition", "condition_type", problem);
                    }
                    for path in expr.paths() {
                        if !["trigger", "payload", "event"].contains(&path.root()) {
                            error(
                                "pre_check.condition",
                                "unknown_root",
                                format!(
                                    "`{path}` cannot be resolved: paths start with one of trigger, payload, event"
                                ),
                            );
                        }
                    }
                }
            }
        }
        PreCheck::FileChanged { path } => {
            if !std::path::Path::new(path.trim()).is_absolute() {
                error(
                    "pre_check.path",
                    "pre_check_path_not_absolute",
                    "the file to watch must be given as an absolute path".into(),
                );
            }
        }
        PreCheck::Probe { kind, .. } => {
            let well_formed = !kind.is_empty()
                && kind.len() <= MAX_PROBE_KIND_LEN
                && kind
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
            if !well_formed {
                error(
                    "pre_check.kind",
                    "invalid_probe_kind",
                    "the probe kind must be letters, digits, '.', '_' or '-'".into(),
                );
            }
        }
    }
    out
}
