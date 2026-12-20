# MCP (Model Context Protocol)

`aai-mcp` is a client for Model Context Protocol servers: external programs or
HTTP services that offer tools. The crate connects to them, records the tools
they offer, and keeps each tool disabled until the owner has reviewed its
exact definition.

**Status: In progress.** The crate is uncommitted (source and migration
`0016_mcp.sql` are untracked). Its `lib.rs` changed from a one-line stub to a
real module list during the day this was written (2026-12-17), so the crate
may not have compiled as a whole before then. It has unit tests in the source
(about 60 when counted) and
[tests/stdio_client.rs](../../crates/aai-mcp/tests/stdio_client.rs) (30),
which drives the client against the crate's own test server binary
([src/bin/test_server.rs](../../crates/aai-mcp/src/bin/test_server.rs)) over
real stdio pipes. This document did not run them. Nothing in `aai-app`, `aai-tools`, the runtime or the desktop uses
the crate: **no MCP server can be added or called from the application.**

## Design rules stated in the code

From the crate documentation in
[crates/aai-mcp/src/lib.rs](../../crates/aai-mcp/src/lib.rs):

- **Servers are untrusted.** Tool names, descriptions, schemas and results
  are third-party input: stored, sanitised, size-limited, marked untrusted.
- **The owner decides.** Every tool starts disabled and at High risk. It
  becomes usable only after the owner approves its exact definition; if the
  server later changes the definition, the tool is blocked again.
- **Starting a local server is itself a decision.** A stdio server is a
  program on the owner's machine. It starts only after its exact command line
  was approved, with a minimal environment, inside a Windows Job Object so
  that its child processes cannot outlive the application.

## Parts

| Module | Role |
|--------|------|
| [manager/](../../crates/aai-mcp/src/manager/) | `McpManager`, the entry point: connections, tool reviews, calls |
| [client.rs](../../crates/aai-mcp/src/client.rs) | Negotiation, discovery and calls over a transport. Declares no client capabilities (no sampling, roots or elicitation) |
| [transport/stdio.rs](../../crates/aai-mcp/src/transport/stdio.rs) | A child process speaking newline-delimited JSON-RPC |
| [transport/http.rs](../../crates/aai-mcp/src/transport/http.rs) | Streamable HTTP |
| [transport/env.rs](../../crates/aai-mcp/src/transport/env.rs) | The minimal environment given to a server process (`EnvInherit::Minimal` by default); nothing credential-like unless granted by name |
| [policy.rs](../../crates/aai-mcp/src/policy.rs) | `ToolPolicy`: defaults are risk High, side effect Unknown, approval required |
| [hash.rs](../../crates/aai-mcp/src/hash.rs) | SHA-256 over canonical JSON; binds an approval to an exact definition or command line |
| [namespace.rs](../../crates/aai-mcp/src/namespace.rs) | Exposed tool names are `mcp.<server-slug>.<tool>`; a name is never reused for a different tool |
| [sanitize.rs](../../crates/aai-mcp/src/sanitize.rs) | Removes control, invisible, bidirectional-override and tag characters from server text and bounds its length |
| [result.rs](../../crates/aai-mcp/src/result.rs) | Tool results as `UntrustedContent`, size-bounded with visible truncation markers |
| [secrets.rs](../../crates/aai-mcp/src/secrets.rs) | `SecretRef`, `SecretLookup`: configurations hold references, never secret values |
| [import.rs](../../crates/aai-mcp/src/import.rs) | Imports the common `{"mcpServers": {...}}` JSON; literal credentials are lifted out into `ImportedSecret`s for the application to store |
| [store.rs](../../crates/aai-mcp/src/store.rs) | Tables `mcp_servers`, `mcp_launch_approvals`, `mcp_tools`, `mcp_calls`, `mcp_log` |

## Protocol revisions

[protocol/version.rs](../../crates/aai-mcp/src/protocol/version.rs) names one
"modern" revision, `2026-07-28` (stateless, per-request metadata), and four
"legacy" revisions with an `initialize` handshake: `2025-11-25`, `2025-06-18`,
`2025-03-26`, `2024-11-05`. The client probes for the modern form and falls
back.

This document did not check those revision identifiers or the described
behaviours against the published specification. The crate's own comments
refer to a README listing what its author verified; treat protocol
conformance as unverified until tested against real servers.

## Events

The manager publishes changes as `settings_changed` with `event` and
`server_id` fields. There are no MCP-specific event kinds.

## Not built

- Wiring: MCP tools are not registered with the tool gatekeeper in
  `aai-tools`, and the runtime cannot call them. The approval model here
  (per-tool review) and the one in `aai-tools` (per-call approval by risk)
  are separate and have not been joined.
- A UI for adding servers, reviewing tools or approving launch commands.
- A credential store behind `SecretLookup` in the application
  (`MemorySecrets` exists for tests).
- Tests against third-party MCP servers (the test server is part of this
  crate) and for the HTTP transport at integration level.
- Resources, prompts, sampling, elicitation: tools only.
- Browser sign-in for remote servers is built (`crates/aai-mcp/src/oauth`) and
  tested against a local fake server only. No real service has been tried, so
  none is listed as working.
