//! Agent profile files (`contents.role_templates` with
//! `"kind": "americanai.agent"`): what the reviewer should know before
//! approving. The format itself is validated by aai-jobs when an agent is
//! added to a company; here the scan only reports, like every other check.

use super::{Finding, FindingKind, Report, Severity};
use crate::manifest::Permissions;
use serde_json::Value;

/// The `kind` an AmericanAI agent profile file declares (same as aai-jobs).
const AGENT_KIND: &str = "americanai.agent";

/// Keys that would choose a model, a provider or a price.
const MODEL_KEYS: &[&str] = &[
    "model",
    "models",
    "model_id",
    "preferred_model",
    "preferred_models",
    "provider",
    "account",
    "price",
    "pricing",
    "cost",
    "free",
];

pub(super) fn check_agent_file(r: &mut Report, path: &str, value: &Value, requested: &Permissions) {
    let Some(obj) = value.as_object() else {
        return;
    };
    if obj.get("kind").and_then(Value::as_str) != Some(AGENT_KIND) {
        return;
    }
    for key in obj.keys() {
        if MODEL_KEYS.contains(&key.to_ascii_lowercase().as_str()) {
            r.push(Finding::new(
                Severity::High,
                FindingKind::InvalidContent,
                Some(path),
                format!(
                    "the agent profile sets \"{key}\": agent packages may recommend a model class only, never a model, provider or price. It cannot be added to a company"
                ),
            ));
        }
    }
    let tools = obj
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    for tool in tools {
        if !requested.tools.contains(tool) {
            r.push(Finding::new(
                Severity::Medium,
                FindingKind::PermissionMismatch,
                Some(path),
                format!(
                    "the agent profile asks for the tool \"{tool}\" but the manifest does not request it; a hire from it will not get it"
                ),
            ));
        }
    }
}
