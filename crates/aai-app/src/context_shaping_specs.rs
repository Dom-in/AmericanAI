//! Schemas of the shaper's own runtime tools.

use aai_context::{FETCH_TOOL_NAME, MORE_TOOL_NAME};
use aai_gateway::ToolSpec;
use serde_json::json;

pub(super) fn fetch_spec() -> ToolSpec {
    ToolSpec {
        name: FETCH_TOOL_NAME.into(),
        description: "Read more of a tool output that was cut short. Use the id and offset given in the cut-off note.".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "id": {"type": "string"},
                "offset": {"type": "integer", "minimum": 0},
                "max_bytes": {"type": "integer", "minimum": 1}
            },
            "required": ["id", "offset"]
        }),
    }
}

pub(super) fn more_spec() -> ToolSpec {
    ToolSpec {
        name: MORE_TOOL_NAME.into(),
        description: "Load more of your allowed tools for the next turn.".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "groups": {"type": "array", "items": {"type": "string"}},
                "names": {"type": "array", "items": {"type": "string"}}
            }
        }),
    }
}
