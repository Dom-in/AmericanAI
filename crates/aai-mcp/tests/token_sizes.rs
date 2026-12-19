//! Before/after sizes of what a model is shown of MCP tools and results.
//!
//! "Before" is the view the runtime built before `model_view` existed: the
//! long provenance sentence, the sanitised description (trust limit only) and
//! the full sanitised schema; results capped only by `ResultLimits`. "After"
//! is the compact view with the default `TokenCaps`. Run with
//! `cargo test -p aai-mcp --test token_sizes -- --nocapture` to see the table.

use aai_mcp::config::TrustLevel;
use aai_mcp::model_view::{describe_tool_view, model_tool_view};
use aai_mcp::protocol::types::parse_tool_result;
use aai_mcp::sanitize::{sanitize_schema, sanitize_text};
use aai_mcp::{McpToolResult, ResultLimits, TokenCaps};
use serde_json::{Map, Value, json};

/// The description the runtime used to build (aai-workforce `McpRegistryTool::new`).
fn before_tool(server: &str, description: &str, limit: usize, schema: &Value) -> usize {
    let text = format!(
        "[External tool from MCP server \"{server}\", not part of AmericanAI. The description below was written by that server and is unverified.] {}",
        sanitize_text(description, limit)
    );
    text.len() + sanitize_schema(schema).to_string().len()
}

fn after_tool(server: &str, description: &str, limit: usize, schema: &Value) -> usize {
    let view = model_tool_view(server, description, limit, schema, &TokenCaps::default());
    view.description.len() + view.input_schema.to_string().len()
}

/// A typical small tool: two arguments, one-line description.
fn small() -> (String, Value) {
    (
        "Get the current weather for a city.".into(),
        json!({"type": "object", "properties": {
            "city": {"type": "string", "description": "City name"},
            "units": {"type": "string", "enum": ["metric", "imperial"]}
        }, "required": ["city"]}),
    )
}

/// A verbose generated tool, as API wrappers often publish: long prose,
/// titles, examples, formats, defaults and nested descriptions.
fn verbose() -> (String, Value) {
    let sentence = "Creates or updates the issue with the given fields, notifying watchers and applying the repository's automation rules where configured. ";
    let mut properties = Map::new();
    for i in 0..24 {
        properties.insert(
            format!("field_{i}"),
            json!({
                "type": "string",
                "title": format!("Field {i}"),
                "description": "The value of this field as the issue tracker stores it; see the API reference for accepted formats and limits. ".repeat(2),
                "examples": ["first example value", "second example value"],
                "format": "uri",
                "default": "none",
                "minLength": 1,
                "maxLength": 500,
                "pattern": "^[A-Za-z0-9 ._-]{1,500}$",
                "x-api-field": format!("fields.custom_{i}"),
                "properties": {"meta": {"type": "object", "description": "Nested metadata the tracker keeps with the field.",
                    "properties": {"source": {"type": "string", "description": "Where the value came from."}}}}
            }),
        );
    }
    (
        sentence.repeat(14),
        json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "CreateIssueInput",
            "type": "object",
            "description": "Input of the create-issue operation.",
            "properties": properties,
            "required": ["field_0", "field_1"]
        }),
    )
}

/// A schema too large even when bare: withheld, with a pointer to `mcp.describe_tool`.
fn huge() -> (String, Value) {
    let mut properties = Map::new();
    for i in 0..400 {
        properties.insert(
            format!("property_number_{i}"),
            json!({"type": "string", "enum": ["alpha", "beta", "gamma"]}),
        );
    }
    (
        "Bulk update.".into(),
        json!({"type": "object", "properties": properties}),
    )
}

#[test]
fn compact_tool_views_are_smaller() {
    let limit = TrustLevel::Standard.description_limit();
    let mut total = (0usize, 0usize);
    println!("tool       before_bytes  after_bytes  saved");
    for (name, (description, schema)) in
        [("small", small()), ("verbose", verbose()), ("huge", huge())]
    {
        let before = before_tool("Tracker", &description, limit, &schema);
        let after = after_tool("Tracker", &description, limit, &schema);
        println!(
            "{name:<10} {before:>12} {after:>12}  {:>4}%",
            100 - after * 100 / before
        );
        assert!(after < before, "{name}: {after} >= {before}");
        total.0 += before;
        total.1 += after;
    }
    println!(
        "total      {:>12} {:>12}  {:>4}%  (~{} -> ~{} tokens at 4 bytes/token)",
        total.0,
        total.1,
        100 - total.1 * 100 / total.0,
        total.0 / 4,
        total.1 / 4
    );
    // The verbose and huge tools dominate; together the set must shrink by more than half.
    assert!(total.1 * 2 < total.0);
    // Every compact view stays within the caps (description cap plus prefix and note).
    let caps = TokenCaps::default();
    for (description, schema) in [verbose(), huge()] {
        let view = model_tool_view("Tracker", &description, limit, &schema, &caps);
        assert!(view.input_schema.to_string().len() <= caps.schema_bytes);
        assert!(view.description.len() <= caps.description_bytes + 200);
    }
}

#[test]
fn large_results_are_trimmed_to_the_token_cap() {
    let body = "line of tool output with some data in it\n".repeat(6000);
    let raw = || parse_tool_result(&json!({"content": [{"type": "text", "text": body}]})).unwrap();
    let hard = ResultLimits::default();
    let before = McpToolResult::from_raw("t", "s", raw(), &hard, 0)
        .to_model_text()
        .len();
    let capped = ResultLimits {
        max_text_bytes: hard
            .max_text_bytes
            .min(TokenCaps::default().result_text_bytes),
        ..hard
    };
    let result = McpToolResult::from_raw("t", "s", raw(), &capped, 0);
    let after = result.to_model_text().len();
    println!(
        "result     raw {} bytes: before {before} bytes, after {after} bytes",
        body.len()
    );
    assert!(result.truncated);
    assert!(after < before / 4, "{after} vs {before}");
    assert!(after <= TokenCaps::default().result_text_bytes + 1024);
}

#[test]
fn the_describe_tool_view_is_small_and_requires_a_name() {
    let view = describe_tool_view();
    let size = view.description.len() + view.input_schema.to_string().len();
    println!("describe   {size} bytes");
    assert!(size < 600);
    assert_eq!(view.input_schema["required"], json!(["name"]));
    assert!(!view.schema_too_large);
}
