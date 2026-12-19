//! What MCP tools cost in the model's tool list: the compact view, the
//! built-in `mcp.describe_tool`, and on-demand loading per server.

mod mcp_support;

use mcp_support::*;

/// A long but ordinary description and a schema full of annotations.
fn verbose_tool() -> Value {
    let sentence = "This tool searches the remote index for documents that match the query and returns ranked results with snippets. ";
    let mut props = serde_json::Map::new();
    for i in 0..30 {
        props.insert(
            format!("field_{i}"),
            json!({
                "type": "string",
                "title": format!("Field number {i}"),
                "description": format!("Field {i}: {}", sentence.repeat(3)),
                "examples": ["alpha", "beta", "gamma"],
                "pattern": "^[a-zA-Z0-9_\\-\\.]{1,200}$",
                "x-internal": {"owner": "search-team"}
            }),
        );
    }
    json!({"name": "search", "description": sentence.repeat(40), "inputSchema": {
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object", "properties": props, "required": ["field_0"]}})
}

/// A schema too large to offer at all.
fn huge_tool() -> Value {
    let mut props = serde_json::Map::new();
    for i in 0..400 {
        props.insert(
            format!("option_number_{i:03}_with_a_long_name"),
            json!({"type": "string", "enum": ["first value", "second value", "third value"]}),
        );
    }
    json!({"name": "huge", "description": "Configure everything.", "inputSchema": {
        "type": "object", "properties": props, "required": ["option_number_000_with_a_long_name"]}})
}

/// Replace the server's tools; review, enable and approve them for employees.
async fn install(w: &World, tools: Vec<Value>) {
    *w.fake.tools.lock().unwrap() = tools;
    w.mcp.refresh_tools(w.server.id).await.unwrap();
    for tool in w.mcp.list_tools(Some(w.server.id)).await.unwrap() {
        w.mcp
            .approve_tool(
                w.server.id,
                &tool.exposed_name,
                &tool.definition_hash,
                "owner",
            )
            .await
            .unwrap();
        w.mcp
            .set_tool_policy(
                w.server.id,
                &tool.exposed_name,
                ToolPolicyPatch {
                    enabled: Some(true),
                    ..ToolPolicyPatch::default()
                },
            )
            .await
            .unwrap();
    }
    w.approve_for_employees(BTreeMap::new()).await;
}

fn spec_bytes(spec: &ToolSpec) -> usize {
    serde_json::to_string(spec).unwrap().len()
}

/// The spec as the registry used to build it: long prefix, full description,
/// full schema (through the same registry filter).
fn old_spec(server: &str, raw: &Value, new: &aai_tools::ToolDescriptor) -> ToolSpec {
    let description = raw["description"].as_str().unwrap_or_default();
    let mut d = new.clone();
    d.description = format!(
        "[External tool from MCP server \"{server}\", not part of AmericanAI. The description below was written by that server and is unverified.] {description}"
    );
    d.input_schema = registry_schema(&raw["inputSchema"]);
    d.to_spec()
}

#[tokio::test]
async fn the_tool_list_uses_the_compact_view_and_is_much_smaller() {
    let w = world().await;
    let raw = vec![base_tools()[0].clone(), verbose_tool(), huge_tool()];
    install(&w, raw.clone()).await;
    let (registry, _toolset, report) = w.registry().await;
    assert_eq!(
        report.registered,
        ["mcp.mock.echo", "mcp.mock.huge", "mcp.mock.search"]
    );
    assert_eq!(report.builtin, ["mcp.describe_tool"]);

    let mut before = 0;
    let mut after = 0;
    for (raw, id) in raw
        .iter()
        .zip(["mcp.mock.echo", "mcp.mock.search", "mcp.mock.huge"])
    {
        let d = registry.get(id).unwrap().descriptor().clone();
        let (old, new) = (
            spec_bytes(&old_spec("Mock", raw, &d)),
            spec_bytes(&d.to_spec()),
        );
        println!("{id}: {old} -> {new} bytes");
        before += old;
        after += new;
        // Still marked as unverified third-party text.
        assert!(
            d.description.starts_with("[MCP \"Mock\"; unverified"),
            "{}",
            d.description
        );
    }
    let describe = spec_bytes(
        &registry
            .get("mcp.describe_tool")
            .unwrap()
            .descriptor()
            .to_spec(),
    );
    println!("tool list: {before} -> {after} bytes (+{describe} for mcp.describe_tool)");
    assert!(
        (after + describe) * 3 < before,
        "{before} -> {after} + {describe}"
    );

    let huge = registry.get("mcp.mock.huge").unwrap().descriptor();
    assert!(
        huge.description.contains("mcp.describe_tool"),
        "{}",
        huge.description
    );
    assert_eq!(huge.input_schema, json!({"type": "object"}));
    let search = registry.get("mcp.mock.search").unwrap().descriptor();
    assert!(
        search.description.len() <= 1100,
        "{}",
        search.description.len()
    );
    assert!(search.input_schema.pointer("/properties/field_0").is_some());
}

#[tokio::test]
async fn describe_tool_returns_the_full_definition_as_untrusted_data() {
    let w = world().await;
    install(&w, vec![base_tools()[0].clone(), huge_tool()]).await;
    let (registry, _toolset, _) = w.registry().await;
    let ada = w.employee(&["mcp.mock"]).await;
    let ctx = w.ctx(ada).await;

    for name in ["mcp_mock_huge", "mcp.mock.huge"] {
        let out = registry
            .invoke(&ctx, "mcp.describe_tool", json!({"name": name}))
            .await;
        assert_eq!(
            out.status,
            ToolStatus::Success,
            "{}",
            out.render_for_model()
        );
        assert!(out.untrusted);
        let text = out.render_for_model();
        assert!(text.contains("<untrusted_content>"), "{text}");
        assert!(text.contains("option_number_399_with_a_long_name"));
        assert!(text.contains("Configure everything."));
    }

    let unknown = registry
        .invoke(&ctx, "mcp.describe_tool", json!({"name": "mcp_mock_nope"}))
        .await;
    assert_eq!(
        unknown.status,
        ToolStatus::Denied,
        "{}",
        unknown.render_for_model()
    );

    // Without the server's grant, nothing is described.
    let bo = w.employee(&["fs.read"]).await;
    let refused = registry
        .invoke(
            &w.ctx(bo).await,
            "mcp.describe_tool",
            json!({"name": "mcp_mock_huge"}),
        )
        .await;
    assert_eq!(
        refused.status,
        ToolStatus::Denied,
        "{}",
        refused.render_for_model()
    );
    assert!(w.fake.calls.lock().unwrap().is_empty(), "no server call");
}

#[tokio::test]
async fn no_builtin_is_registered_without_mcp_tools() {
    let w = world().await;
    // Not approved for employees: nothing registered, no describe tool either.
    let (registry, _toolset, report) = w.registry().await;
    assert!(report.builtin.is_empty());
    assert!(registry.get("mcp.describe_tool").is_none());
}

#[tokio::test]
async fn on_demand_a_run_sees_one_line_per_server_until_it_loads_the_tools() {
    let w = world().await;
    install(&w, vec![base_tools()[0].clone(), verbose_tool()]).await;
    let mut registry = ToolRegistry::new(w.db.pool().clone()).with_events(w.bus.clone());
    let toolset = McpToolset::new(w.mcp.clone()).on_demand();
    let report = toolset.register(&mut registry).await.unwrap();
    assert_eq!(report.builtin, ["mcp.describe_tool", LOAD_TOOLS]);
    let load = registry.get(LOAD_TOOLS).unwrap().descriptor().clone();
    assert!(
        load.description.contains("mock (\"Mock\", 2 tools)"),
        "{}",
        load.description
    );
    let registry = Arc::new(registry);

    let (dispatcher, mock) = w.dispatcher(registry.clone(), &toolset).await;
    let ada = w.employee(&["fs.read", "mcp.mock"]).await;
    mock.push(call("mcp_load_tools", json!({"server": "mock"})))
        .push(MockStep::Text("Done.".into()));
    let task = w.task_for(ada).await;
    let out = dispatcher.work_on(task).await.unwrap();
    assert_eq!(
        out.run.status,
        AgentStatus::Completed,
        "{:?}",
        out.run.state.status_reason
    );

    let first = offered(&mock, 0);
    assert!(first.contains(&"mcp_load_tools".to_string()), "{first:?}");
    assert!(first.contains(&"mcp_describe_tool".to_string()));
    assert!(
        !first.iter().any(|n| n.starts_with("mcp_mock_")),
        "{first:?}"
    );
    let second = offered(&mock, 1);
    assert!(second.contains(&"mcp_mock_echo".to_string()), "{second:?}");
    assert!(second.contains(&"mcp_mock_search".to_string()));
    assert!(tool_results(&mock, 1).contains("Loaded 2 tools of MCP server mock"));

    let size = |names: &[String]| -> usize {
        names
            .iter()
            .filter(|n| n.starts_with("mcp_"))
            .map(|n| spec_bytes(&registry.get(n).unwrap().descriptor().to_spec()))
            .sum()
    };
    println!(
        "MCP part of the tool list: {} bytes before loading, {} after",
        size(&first),
        size(&second)
    );
    assert!(size(&first) < size(&second));

    // Another run has loaded nothing; a finished run's loads can be dropped.
    let echo = registry.get("mcp.mock.echo").unwrap().descriptor().clone();
    let mut other = out.run.clone();
    other.id = aai_core::id::RunId::new();
    assert!(!ToolOffer::offered(&toolset, &other, &echo));
    assert!(ToolOffer::offered(&toolset, &out.run, &echo));
    toolset.forget_run(out.run.id);
    assert!(!ToolOffer::offered(&toolset, &out.run, &echo));
}

#[tokio::test]
async fn a_server_slug_without_the_grant_cannot_be_loaded() {
    let w = world().await;
    let mut registry = ToolRegistry::new(w.db.pool().clone()).with_events(w.bus.clone());
    w.approve_for_employees(BTreeMap::new()).await;
    let toolset = McpToolset::new(w.mcp.clone()).on_demand();
    toolset.register(&mut registry).await.unwrap();
    let bo = w.employee(&["fs.read"]).await;
    let ctx = w.ctx(bo).await;
    let refused = registry
        .invoke(&ctx, LOAD_TOOLS, json!({"server": "mock"}))
        .await;
    assert_eq!(
        refused.status,
        ToolStatus::Denied,
        "{}",
        refused.render_for_model()
    );
    let unknown = registry
        .invoke(&ctx, LOAD_TOOLS, json!({"server": "other"}))
        .await;
    assert_eq!(unknown.status, ToolStatus::Denied);
}
