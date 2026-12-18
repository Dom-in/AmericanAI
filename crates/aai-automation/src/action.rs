//! The seam between the engine and the application.
//!
//! The engine knows how to sequence, pause, retry and record steps. It does not
//! know how to create a task or run an agent: that is an [`ActionExecutor`]
//! supplied by the application. The [`ActionCatalog`] tells the engine (and the
//! visual editor) which action kinds exist, what parameters they take, how
//! risky they are and whether repeating them is safe.

use crate::ids::{WorkflowId, WorkflowRunId};
use crate::model::{ApprovalDecisionRecord, TriggerInfo};
use crate::template::is_templated;
use aai_core::RiskLevel;
use aai_core::id::CompanyId;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

/// A request to perform one action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionCall {
    /// Registered action kind, e.g. `task.create`, `employee.assign`,
    /// `agent.run`, `notify.owner`, `github.comment`, `report.generate`.
    pub kind: String,
    /// Parameters. In a definition, strings may contain `{{ path }}`
    /// placeholders; the executor always receives them already substituted.
    #[serde(default)]
    pub params: Value,
}

/// What an action reports back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ActionOutcome {
    /// Done. `output` is available to later steps as `steps.<id>.output`.
    Success { output: Value },
    /// Done, and there is nothing worth telling anyone ("no news today").
    /// The run ends immediately as `SucceededSilently`: later steps (typically
    /// the ones that notify) do not run and no notification is raised.
    NothingToReport,
    /// Did not work. `retryable` failures are retried per the retry policy.
    Failed { message: String, retryable: bool },
    /// The application's own approval system must clear this first. The run
    /// pauses; once approved through the service the action is executed again
    /// with [`RunContext::approval`] set.
    NeedsApproval { approval_ref: String },
}

impl ActionOutcome {
    pub fn success(output: Value) -> Self {
        Self::Success { output }
    }

    pub fn failed(message: impl Into<String>, retryable: bool) -> Self {
        Self::Failed {
            message: message.into(),
            retryable,
        }
    }
}

/// An approval that has been granted for the step being executed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalGrant {
    /// The reference the action returned in `NeedsApproval`, if that is how the approval arose.
    pub reference: Option<String>,
    pub decision: ApprovalDecisionRecord,
}

/// Everything an executor may need to know about where it is being called from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunContext {
    pub run_id: WorkflowRunId,
    pub workflow_id: WorkflowId,
    pub workflow_version: u32,
    pub workflow_name: String,
    pub company: Option<CompanyId>,
    pub step_id: String,
    /// 1-based attempt number of this step.
    pub attempt: u32,
    /// `"{run_id}:{step_id}:{attempt}"`. Stable for one attempt: if the app
    /// crashes mid-attempt and the attempt is repeated after restart, the key
    /// is the same, so the application can recognise and skip a side effect it
    /// already performed. A retry after a reported failure gets a new key.
    pub idempotency_key: String,
    /// True when this attempt is being repeated because the previous execution
    /// of it was interrupted (crash, restart).
    pub resumed_after_interruption: bool,
    pub trigger: TriggerInfo,
    /// True unless a person started the run by hand. Output produced by
    /// unprompted runs should be marked as such in the UI so it is not
    /// mistaken for a reply.
    pub unprompted: bool,
    /// Present when a human approved this step.
    pub approval: Option<ApprovalGrant>,
}

/// Performs actions on behalf of workflows. Implemented by the application.
///
/// Implementations should be safe to call again with the same
/// [`RunContext::idempotency_key`], and should return rather than hang: the
/// engine applies a per-attempt timeout and drops the future when it expires.
/// Long work (an agent run) is best started here and awaited with a
/// `wait_for_event` step.
#[async_trait]
pub trait ActionExecutor: Send + Sync {
    async fn execute(&self, action: &ActionCall, ctx: &RunContext) -> ActionOutcome;
}

/// Resolves secret references (webhook HMAC keys). Secrets live in the
/// application's secret store, never in workflow JSON or this crate's tables.
#[async_trait]
pub trait SecretLookup: Send + Sync {
    /// `Ok(None)` when no secret is stored under the reference.
    async fn lookup(&self, reference: &str) -> Result<Option<String>, String>;
}

/// A [`SecretLookup`] that knows no secrets. Webhooks that require a signature
/// are rejected while this is in use.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoSecrets;

#[async_trait]
impl SecretLookup for NoSecrets {
    async fn lookup(&self, _reference: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// The global emergency stop. Checked before every step and every trigger.
pub trait EmergencyStop: Send + Sync {
    fn engaged(&self) -> bool;
}

impl EmergencyStop for AtomicBool {
    fn engaged(&self) -> bool {
        self.load(Ordering::SeqCst)
    }
}

// ---------------------------------------------------------------------------
// Catalog
// ---------------------------------------------------------------------------

/// Description of one action kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionSpec {
    pub kind: String,
    /// Short label for the editor's palette.
    pub title: String,
    pub description: String,
    /// JSON Schema for `params`. The engine checks the subset described on
    /// [`ActionCatalog::check_params`]; the editor can use all of it to build a form.
    pub params_schema: Value,
    pub risk: RiskLevel,
    /// Whether executing the action twice is harmless. Decides what happens
    /// to a step that was interrupted by a crash: idempotent actions are
    /// repeated, others stop the run for human verification.
    pub idempotent: bool,
    /// Whether the action wakes a model (an agent run, a generated report).
    /// A run whose definition has such an action counts against the daily
    /// model-run caps. Defaults to true: an action nobody described is
    /// assumed to cost model time.
    #[serde(default = "uses_model_default")]
    pub uses_model: bool,
}

fn uses_model_default() -> bool {
    true
}

impl ActionSpec {
    pub fn new(kind: impl Into<String>, description: impl Into<String>) -> Self {
        let kind = kind.into();
        Self {
            title: kind.clone(),
            kind,
            description: description.into(),
            params_schema: serde_json::json!({"type": "object"}),
            risk: RiskLevel::Low,
            idempotent: false,
            uses_model: true,
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn schema(mut self, schema: Value) -> Self {
        self.params_schema = schema;
        self
    }

    pub fn risk(mut self, risk: RiskLevel) -> Self {
        self.risk = risk;
        self
    }

    pub fn idempotent(mut self, idempotent: bool) -> Self {
        self.idempotent = idempotent;
        self
    }

    /// Declare whether the action wakes a model (see [`Self::uses_model`]).
    pub fn uses_model(mut self, uses_model: bool) -> Self {
        self.uses_model = uses_model;
        self
    }
}

/// The registry of action kinds. Cloning shares the registry.
#[derive(Debug, Clone, Default)]
pub struct ActionCatalog {
    inner: Arc<RwLock<BTreeMap<String, ActionSpec>>>,
}

impl ActionCatalog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add or replace an action kind.
    pub fn register(&self, spec: ActionSpec) -> &Self {
        self.inner
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(spec.kind.clone(), spec);
        self
    }

    pub fn get(&self, kind: &str) -> Option<ActionSpec> {
        self.inner
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(kind)
            .cloned()
    }

    /// All action kinds, sorted by kind.
    pub fn list(&self) -> Vec<ActionSpec> {
        self.inner
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }

    /// Unknown actions count as non-idempotent: the safe assumption.
    pub fn is_idempotent(&self, kind: &str) -> bool {
        self.get(kind).is_some_and(|s| s.idempotent)
    }

    /// Unknown actions count as using a model: the safe assumption for caps.
    pub fn uses_model(&self, kind: &str) -> bool {
        self.get(kind).is_none_or(|s| s.uses_model)
    }

    /// Check parameters against an action's schema. Returns `(location, message)` pairs.
    ///
    /// Supported schema subset, applied recursively: `type` (string, number,
    /// integer, boolean, array, object, null, or a list of those), `required`,
    /// `properties`, `additionalProperties: false`, `enum`, `items`.
    ///
    /// A string containing a `{{ placeholder }}` has no known type until run
    /// time, so only its presence is checked.
    pub fn check_params(schema: &Value, params: &Value) -> Vec<(String, String)> {
        let mut out = Vec::new();
        // Absent params are treated as an empty object so `required` still applies.
        let empty = Value::Object(Default::default());
        check_schema(
            schema,
            if params.is_null() { &empty } else { params },
            "$",
            0,
            &mut out,
        );
        out
    }
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn type_matches(expected: &str, v: &Value) -> bool {
    let actual = type_name(v);
    expected == actual || (expected == "number" && actual == "integer")
}

fn check_schema(
    schema: &Value,
    value: &Value,
    at: &str,
    depth: usize,
    out: &mut Vec<(String, String)>,
) {
    if depth > 32 {
        return;
    }
    let Some(schema) = schema.as_object() else {
        return;
    };
    if value.as_str().is_some_and(is_templated) {
        return;
    }
    let expected: Vec<&str> = match schema.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    };
    if !expected.is_empty() && !expected.iter().any(|t| type_matches(t, value)) {
        out.push((
            at.to_string(),
            format!(
                "expected {}, found {}",
                expected.join(" or "),
                type_name(value)
            ),
        ));
        return;
    }
    if let Some(Value::Array(allowed)) = schema.get("enum")
        && !allowed.contains(value)
    {
        let list = allowed
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        out.push((at.to_string(), format!("must be one of {list}")));
    }
    match value {
        Value::Object(map) => {
            if let Some(Value::Array(required)) = schema.get("required") {
                for name in required.iter().filter_map(Value::as_str) {
                    if !map.contains_key(name) {
                        out.push((
                            format!("{at}.{name}"),
                            format!("required parameter `{name}` is missing"),
                        ));
                    }
                }
            }
            let props = schema.get("properties").and_then(Value::as_object);
            for (k, v) in map {
                match props.and_then(|p| p.get(k)) {
                    Some(sub) => check_schema(sub, v, &format!("{at}.{k}"), depth + 1, out),
                    None if schema.get("additionalProperties") == Some(&Value::Bool(false)) => {
                        out.push((format!("{at}.{k}"), format!("unknown parameter `{k}`")));
                    }
                    None => {}
                }
            }
        }
        Value::Array(items) => {
            if let Some(item_schema) = schema.get("items") {
                for (i, v) in items.iter().enumerate() {
                    check_schema(item_schema, v, &format!("{at}[{i}]"), depth + 1, out);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "type": "object",
            "required": ["title", "priority"],
            "additionalProperties": false,
            "properties": {
                "title": {"type": "string"},
                "priority": {"type": "string", "enum": ["low", "high"]},
                "estimate": {"type": "number"},
                "count": {"type": "integer"},
                "labels": {"type": "array", "items": {"type": "string"}},
                "assignee": {"type": ["string", "null"]},
                "meta": {"type": "object", "required": ["source"], "properties": {"source": {"type": "string"}}}
            }
        })
    }

    #[test]
    fn valid_params_pass() {
        let p = json!({"title": "t", "priority": "high", "estimate": 3, "count": 2, "labels": ["a"], "assignee": null, "meta": {"source": "x"}});
        assert!(ActionCatalog::check_params(&schema(), &p).is_empty());
    }

    #[test]
    fn every_problem_is_reported_with_its_location() {
        let p = json!({"priority": "urgent", "estimate": "big", "count": 1.5, "labels": ["a", 2], "meta": {}, "extra": 1});
        let got = ActionCatalog::check_params(&schema(), &p);
        let mut at: Vec<&str> = got.iter().map(|(a, _)| a.as_str()).collect();
        at.sort_unstable();
        assert_eq!(
            at,
            [
                "$.count",
                "$.estimate",
                "$.extra",
                "$.labels[1]",
                "$.meta.source",
                "$.priority",
                "$.title"
            ]
        );
    }

    #[test]
    fn missing_params_object_still_enforces_required() {
        let got = ActionCatalog::check_params(&schema(), &Value::Null);
        assert_eq!(got.len(), 2);
        let got = ActionCatalog::check_params(&schema(), &json!("not an object"));
        assert_eq!(
            got,
            vec![("$".to_string(), "expected object, found string".to_string())]
        );
    }

    #[test]
    fn templated_strings_satisfy_any_type() {
        let p = json!({"title": "{{ payload.title }}", "priority": "{{ payload.p }}", "estimate": "{{ payload.n }}", "labels": "{{ payload.labels }}"});
        assert!(ActionCatalog::check_params(&schema(), &p).is_empty());
    }

    #[test]
    fn catalog_registers_lists_and_defaults_to_non_idempotent() {
        let c = ActionCatalog::new();
        c.register(ActionSpec::new("task.create", "Create a task").idempotent(true))
            .register(ActionSpec::new("email.send", "Send mail").risk(RiskLevel::High));
        assert_eq!(
            c.list().iter().map(|s| s.kind.as_str()).collect::<Vec<_>>(),
            ["email.send", "task.create"]
        );
        assert!(c.is_idempotent("task.create"));
        assert!(!c.is_idempotent("email.send"));
        assert!(!c.is_idempotent("never.registered"));
        assert!(
            c.clone().get("email.send").is_some(),
            "clones share the registry"
        );
    }
}
