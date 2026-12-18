//! The JSON Schemas of the structured outputs, and how they are attached to a
//! request.
//!
//! The schemas describe exactly what [`crate::plan::Plan`],
//! [`crate::critique::Critique`] and [`crate::replan::Replan`] deserialize
//! from: every object is closed (`additionalProperties: false`) and optional
//! values are spelled as `null`-able required properties, which is the form
//! strict structured-output modes accept.

use crate::prompts::CRITIQUE_CHECKLIST;
use aai_gateway::types::{ChatRequest, ToolSpec};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const PLAN_TOOL: &str = "submit_plan";
pub const CRITIQUE_TOOL: &str = "submit_critique";
pub const REPLAN_TOOL: &str = "submit_replan";

/// How the output contract is passed to the model.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StructuredOutput {
    /// As the single tool of the request (`ChatRequest::tools`), whose
    /// `input_schema` is the schema. The model answers with a tool call.
    /// Works with every provider that supports tools.
    #[default]
    Tool,
    /// As `ChatRequest::json_schema`. The model answers with JSON text.
    JsonSchema,
}

fn string_array() -> Value {
    json!({"type": "array", "items": {"type": "string"}})
}

fn nullable_string() -> Value {
    json!({"type": ["string", "null"]})
}

fn object(properties: Value) -> Value {
    let required: Vec<String> = properties
        .as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": properties,
        "required": required,
    })
}

fn owner_schema() -> Value {
    let mut schema = object(json!({
        "employee_id": {
            "type": ["string", "null"],
            "description": "Id of a roster member, copied exactly from the roster; null to let the application pick by role and skills."
        },
        "role": {"type": ["string", "null"], "enum": ["ceo", "director", "manager", "specialist", null]},
        "skills": string_array(),
        "reason": {"type": "string"},
    }));
    schema["type"] = json!(["object", "null"]);
    schema
}

fn estimate_schema() -> Value {
    let mut schema = object(json!({
        "value": {"type": "number", "exclusiveMinimum": 0},
        "unit": {"type": "string", "enum": ["points", "hours", "days"]},
        "basis": {"type": "string", "description": "What the number is based on. Required."},
    }));
    schema["type"] = json!(["object", "null"]);
    schema["description"] = json!("null unless a basis can be stated.");
    schema
}

/// Schema of one task. `with_milestone` is false for replans, whose new
/// tasks join the milestone of the task they are created for.
pub fn task_schema(with_milestone: bool) -> Value {
    let mut properties = json!({
        "key": {"type": "string", "pattern": "^[A-Za-z0-9._-]{1,64}$"},
        "title": {"type": "string"},
        "description": {"type": "string"},
        "kind": {
            "type": "string",
            "enum": ["feature", "bug", "improvement", "research", "tech_debt", "infrastructure", "documentation", "testing", "release", "other"]
        },
        "acceptance_criteria": {
            "type": "array",
            "minItems": 1,
            "items": {"type": "string"},
            "description": "Each one objectively checkable."
        },
        "required_skills": string_array(),
        "required_tools": string_array(),
        "priority": {"type": "string", "enum": ["low", "normal", "high", "critical"]},
        "estimate": estimate_schema(),
        "depends_on": string_array(),
        "suggested_owner": owner_schema(),
        "needs_human_approval": {"type": "boolean"},
        "approval_reason": nullable_string(),
    });
    if with_milestone && let Some(o) = properties.as_object_mut() {
        o.insert(
            "milestone".to_string(),
            json!({"type": "string", "description": "Key of one of the plan's milestones."}),
        );
    }
    object(properties)
}

/// JSON Schema of the plan the model must produce.
pub fn plan_schema() -> Value {
    object(json!({
        "project_name": {"type": "string"},
        "summary": {"type": "string"},
        "assumptions": string_array(),
        "open_questions": {
            "type": "array",
            "items": object(json!({
                "key": {"type": "string"},
                "question": {"type": "string"},
                "blocks": {"type": "array", "items": {"type": "string"}, "description": "Keys of the tasks that cannot start without the answer."},
            })),
        },
        "risks": {
            "type": "array",
            "items": object(json!({
                "description": {"type": "string"},
                "severity": {"type": "string", "enum": ["low", "medium", "high"]},
                "mitigation": nullable_string(),
            })),
        },
        "milestones": {
            "type": "array",
            "minItems": 1,
            "description": "In delivery order.",
            "items": object(json!({
                "key": {"type": "string"},
                "title": {"type": "string"},
                "description": {"type": "string"},
                "exit_criteria": {"type": "array", "minItems": 1, "items": {"type": "string"}},
            })),
        },
        "tasks": {"type": "array", "minItems": 1, "items": task_schema(true)},
        "staffing_gaps": {
            "type": "array",
            "items": object(json!({
                "skill": {"type": "string"},
                "needed_by": string_array(),
                "suggestion": {"type": "string"},
            })),
        },
    }))
}

/// JSON Schema of a critique.
pub fn critique_schema() -> Value {
    let checks: Vec<&str> = CRITIQUE_CHECKLIST.iter().map(|(id, _)| *id).collect();
    object(json!({
        "findings": {
            "type": "array",
            "items": object(json!({
                "check": {"type": "string", "enum": checks},
                "severity": {"type": "string", "enum": ["info", "warning", "blocker"]},
                "task_keys": string_array(),
                "message": {"type": "string"},
            })),
        },
        "verdict": {"type": "string", "enum": ["accept", "revise"]},
    }))
}

/// JSON Schema of a re-planning proposal.
pub fn replan_schema() -> Value {
    let variant = |action: &str, mut extra: Value| {
        if let Some(o) = extra.as_object_mut() {
            o.insert(
                "action".to_string(),
                json!({"type": "string", "enum": [action]}),
            );
        }
        object(extra)
    };
    let existing_ids = json!({
        "type": "array",
        "items": {"type": "string"},
        "description": "Ids of existing tasks from the context."
    });
    object(json!({
        "rationale": {"type": "string", "description": "Why this change addresses the stated cause."},
        "change": {
            "oneOf": [
                variant("split", json!({
                    "subtasks": {"type": "array", "minItems": 2, "items": task_schema(false)},
                })),
                variant("add_prerequisite", json!({
                    "prerequisites": {"type": "array", "minItems": 1, "items": task_schema(false)},
                })),
                variant("reorder", json!({
                    "add_dependencies": existing_ids.clone(),
                    "remove_dependencies": existing_ids,
                })),
                variant("reassign", json!({
                    "owner": {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "employee_id": {"type": ["string", "null"]},
                            "role": {"type": ["string", "null"], "enum": ["ceo", "director", "manager", "specialist", null]},
                            "skills": string_array(),
                            "reason": {"type": "string"},
                        },
                        "required": ["employee_id", "role", "skills", "reason"],
                    },
                })),
                variant("escalate", json!({
                    "question": {"type": "string"},
                    "options": string_array(),
                })),
            ],
        },
    }))
}

/// Attach an output contract to a request in the configured way.
pub fn attach(
    request: &mut ChatRequest,
    mode: StructuredOutput,
    tool_name: &str,
    description: &str,
    schema: Value,
) {
    match mode {
        StructuredOutput::Tool => {
            request.tools = vec![ToolSpec {
                name: tool_name.to_string(),
                description: description.to_string(),
                input_schema: schema,
            }];
            request.json_schema = None;
        }
        StructuredOutput::JsonSchema => {
            request.tools = Vec::new();
            request.json_schema = Some(schema);
        }
    }
}
