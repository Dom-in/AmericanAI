# Token notes for aai-mcp

What aai-mcp now does to keep MCP tools cheap, and what is left for the
runtime (aai-workforce / aai-runtime), which owns which tools a run is offered.
Background: docs/development/TOKEN_AUDIT.md, item 9.

## Done in this crate

- `model_view` module: the compact view a model gets of each tool.
  - Description: sanitised, then cut to `TokenCaps::description_bytes`
    (default 1KB) at a sentence or word boundary, with an ellipsis.
  - Input schema: annotations dropped (`$schema`, `$comment`, `examples`,
    `title`, `x-*`, long `pattern`s, descriptions deeper than
    `nested_description_depth`), then validation-only keywords, then defaults,
    formats and nested descriptions, until it fits `schema_bytes` (default
    8KB). `type`, `properties`, `required`, `enum`, `const` are always kept.
    If nothing fits, the model gets `{"type":"object"}` and the description
    says "Schema too large: call mcp.describe_tool to see it".
  - Prefix: `[MCP "<server>"; unverified third-party text] ` (about 12
    tokens instead of about 35).
- `McpManager::tool_specs_for` returns the compact view.
- `WorkforceTool::model_view(&server, &caps)` gives the same view for the
  registry path; `McpManager::token_caps_for(slug)` gives the caps.
- `McpManager::describe_tool(scope, exposed_name)` returns the full
  (sanitised, uncapped) definition, under the same gates as `tool_specs_for`.
- Calls are checked against the full stored schema before they are sent
  (`model_view::check_arguments`: top-level `required`, and `type`, `enum`,
  `const` of top-level properties). The server still enforces its own schema.
- Tool-call result text is capped at `TokenCaps::result_text_bytes` (default
  16KB, never above `ResultLimits::max_text_bytes`), keeping the start and the
  end with a marker in between. There is no "fetch the rest" mechanism in the
  crate (results are not stored), so the marker tells the model to call again
  with narrower arguments.
- Settings: `McpConfig::token_settings: TokenSettings { defaults, servers }`,
  serde with defaults; `servers` is keyed by server slug and overrides any
  subset of the caps.

- `model_view::describe_tool_view()`: the ready-made compact view (about
  300 bytes) of the built-in `mcp.describe_tool` tool, so the runtime only has
  to register it (item 2 below).
- Tool lists are cached per server (`tools_ttl`, resynced on
  `list_changed`), and `tool_specs_for` sorts by name so the offered list is
  stable for prompt caching.
- Measured in `tests/token_sizes.rs` (default caps, Standard trust):
  small tool 328 -> 238 bytes, verbose tool 16,826 -> 6,891, huge schema
  28,869 -> 151 (schema withheld); set total 46,023 -> 7,280 bytes (85% less,
  about 11.5k -> 1.8k tokens). A 246KB text result: 246,154 -> 16,697 bytes.

## Needs runtime changes (not done here)

1. aai-workforce `McpRegistryTool::new` (src/mcp_tools.rs ~line 424) still
   builds its own description with the long prefix and the full sanitised
   schema. It should use `tool.model_view(server, &manager.token_caps_for(&server.slug))`
   for `description` and `input_schema` (still passed through `registry_schema`).
2. Register a built-in `mcp.describe_tool` tool (one argument, `name`) that
   calls `McpManager::describe_tool` and returns the result as untrusted data.
   Without it, tools whose schema was withheld are hard to call correctly.
3. Offer MCP tools only when the task needs them: today every usable tool of
   every open, in-scope server is offered on every step. Put them behind
   `tools_more` (or a per-server "load tools" step), so a run sees one line
   per server until it asks for that server's tools. That decision lives in
   the run's tool offer (`ToolOffer` in aai-workforce), not in this crate.
4. Pass `token_settings` from the app's settings file into `McpConfig` so
   users can set per-server overrides. Done: `aai-app` reads the
   `mcp.token_settings` setting (`extensions::mcp_config`).
