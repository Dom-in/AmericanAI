# aai-mcp

AmericanAI's Model Context Protocol **client**. It connects external MCP
servers (local processes over stdio, remote servers over Streamable HTTP) and
makes their tools available to employees under AmericanAI's own permission
rules. The crate has no dependency on `aai-tools`, `aai-runtime`, `aai-org`,
`aai-tasks` or `aai-router`; it uses `aai-gateway` only for the
`ToolSpec` type and the `SecretStore` sign-in tokens are kept in.

Everything a server sends (names, descriptions, schemas, results, stderr) is
treated as untrusted input from a third party.

## Protocol state, as verified

Checked against primary sources on 2026-12-17 and 2026-12-18.

| Fact | Source |
| --- | --- |
| The current revision is **2026-07-28**. | <https://modelcontextprotocol.io/specification/latest> |
| 2026-07-28 is stateless: no `initialize`, no sessions. Every request carries `_meta` keys `io.modelcontextprotocol/protocolVersion`, `/clientInfo`, `/clientCapabilities`. `server/discover` is mandatory and returns `supportedVersions`, `capabilities`, server info, `instructions`, `ttlMs`. `ping` is removed; roots, sampling and logging are deprecated; HTTP+SSE is deprecated; Tasks is an extension. | <https://modelcontextprotocol.io/specification/2026-07-28/changelog>, <https://modelcontextprotocol.io/specification/2026-07-28/server/discover.md>, <https://modelcontextprotocol.io/specification/2026-07-28/basic/index.md> |
| Results carry `resultType` (`complete` or `input_required`; absent means complete). Errors `-32020` header mismatch, `-32021` missing required client capability, `-32022` unsupported protocol version with `data.supported`. | <https://modelcontextprotocol.io/specification/2026-07-28/basic/index.md>, <https://modelcontextprotocol.io/specification/2026-07-28/basic/lifecycle.md> |
| Version negotiation and backward compatibility: probe `server/discover`; a discover result or one of the modern errors means a modern server; any other error or no answer means a legacy server, which gets `initialize`. | <https://modelcontextprotocol.io/specification/2026-07-28/basic/lifecycle.md> |
| Streamable HTTP in 2026-07-28: POST only, headers `MCP-Protocol-Version`, `Mcp-Method`, `Mcp-Name` (base64 form `=?base64?...?=` for values that are not plain ASCII), `Mcp-Param-*` from `x-mcp-header` schema annotations (tools with invalid annotations must not be offered), closing the response stream cancels the request, no `Mcp-Session-Id`, no GET stream, no `Last-Event-ID`. | <https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http.md> |
| stdio: newline-delimited JSON-RPC on stdin/stdout, stderr is free-form logging, shutdown by closing stdin. | <https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio.md> |
| Change notifications in 2026-07-28 go through `subscriptions/listen`, acknowledged by `notifications/subscriptions/acknowledged`. | <https://modelcontextprotocol.io/specification/2026-07-28/basic/patterns/subscriptions.md> |
| Cancellation (`notifications/cancelled` on stdio and legacy HTTP), progress tokens, tools (pagination, `isError`, annotations are hints from an untrusted server). | The cancellation, progress and tools pages of the 2026-07-28 specification; tools: <https://modelcontextprotocol.io/specification/2026-07-28/server/tools.md> |
| Legacy revisions (2025-11-25 and earlier): `initialize` + `notifications/initialized`, the server answers with the version it will use; over HTTP an `Mcp-Session-Id` from the initialize response, 404 means the session expired, optional GET stream, DELETE ends the session, cancellation by `notifications/cancelled`. | <https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle.md>, <https://modelcontextprotocol.io/specification/2025-11-25/basic/transports.md> |
| The official Rust SDK is `rmcp` 3.16.0 (Apache-2.0, published 2026-12-17, MSRV 1.88, four releases in the preceding two weeks). It implements 2026-07-28 and stays compatible with 2025-11-25 and earlier through a discover-then-fallback mode; it does not implement the 2024-11-05 HTTP+SSE transport. | <https://crates.io/api/v1/crates/rmcp>, <https://raw.githubusercontent.com/modelcontextprotocol/rust-sdk/main/README.md> |

## What is implemented

| Revision | stdio | Streamable HTTP |
| --- | --- | --- |
| 2026-07-28 (stateless) | yes | yes |
| 2025-11-25, 2025-06-18, 2025-03-26 | yes | yes (sessions, re-initialise on 404, `notifications/cancelled`, DELETE on close) |
| 2024-11-05 | yes | **no**: that revision's HTTP transport is the separate, deprecated HTTP+SSE transport, which is not implemented |

Negotiation: `server/discover` first. A discover result or a modern error
keeps the client in the modern revision (falling back to `initialize` only
when the server's supported list contains a legacy revision this client
speaks). Any other error, or no answer within `probe_timeout` (5 s by
default), means a legacy server and the client sends `initialize`. The result
is remembered per server (`mcp_servers.era_hint`) so a legacy server that
ignores unknown requests costs the probe timeout once, not on every start; a
stale hint is recovered from.

Client features: `tools/list` with pagination (bounded pages and entries,
repeated cursors detected), tool-list change notifications in both eras,
`tools/call` with progress, cancellation and timeout, `resources/list`,
`resources/read`, `prompts/list`, `prompts/get`, legacy `ping` requests from
servers answered.

### Not implemented (stated plainly)

* **Client ID Metadata Documents** for browser sign-in. The specification
  prefers them, but they need a document hosted at an https address of ours.
  Until then a server's sign-in service must accept dynamic registration, or
  the owner registers an app there and enters its id.
* **Servers without protected resource metadata** (revision 2025-03-26's
  sign-in, where the server's own origin was the sign-in service).
* **The 2024-11-05 HTTP+SSE transport.**
* **SSE resumption** (`Last-Event-ID`) for legacy streams. A broken stream
  fails its request.
* **Multi-round-trip requests / elicitation.** A result with
  `resultType: "input_required"` is refused with `McpError::InputRequired`.
* **Sampling, roots, `logging/setLevel`.** The client declares no
  capabilities. Server-initiated requests other than legacy `ping` are
  declined with "method not found".
* **Extensions**: Tasks, Skills, Apps.
* **`outputSchema` validation.** Structured content is size-capped and passed
  on marked untrusted; it is not validated against the schema.
* **`ttlMs` as a cache contract.** It is used only as "refresh the tool list
  before the next call when it is older than this", bounded by
  `McpConfig::tool_list_ttl`.
* **Resource subscriptions.** Prompts are available on `McpClient` but are not
  surfaced through `McpManager`.
* **Automatic retry of a call that was in flight when a server crashed.** The
  call fails; the next call restarts the server. Tools may not be idempotent.
* **Process-tree termination on platforms other than Windows.** There the
  direct child is killed; a server's own children are not tracked. Windows is
  the tested platform.

## Why a hand-written client and not `rmcp`

`rmcp` was evaluated in a scratch project on this machine (Windows 11, Rust
1.100 MSVC): it builds without trouble, 131 crates in its lock file, a 47 s
cold build, and about a dozen crates this workspace does not already have
(`jiff` and friends, `nix`, `process-wrap`, `sse-stream`, ...). It supports
the revisions needed. **Weight, build time and Windows support are not reasons
to avoid it.**

The reasons this crate has its own focused client:

1. **The untrusted boundary is the point of this crate.** The client must cap
   the size of every message before it is buffered, survive malformed and
   oversized frames without losing the connection, and fail exactly the request
   concerned. That needs control of the framing layer. How `rmcp` behaves on
   these inputs was **not audited**, so this is a statement about control, not
   a claim that `rmcp` gets it wrong.
2. **Process handling is AmericanAI's own.** Servers are started suspended,
   put in a Job Object that kills the tree when the handle closes, started
   without a console window, with a scrubbed environment and a bounded stderr
   log, mirroring `aai-tools`. An SDK's process transport would have to be
   bypassed anyway.
3. **Release cadence.** Four SDK releases in two weeks around a new protocol
   revision; the surface used here (JSON-RPC, two transports, a handful of
   methods) is small enough to own.
4. **No new crates in the dependency tree.**

The cost is that protocol changes have to be followed by hand. The
`transport::Transport` trait is the seam: an `rmcp`-backed transport could
replace the two here without touching the manager or the security model.

## Browser sign-in (OAuth)

`src/oauth/` follows the authorisation chapter of revision 2026-07-28
(<https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization>,
read on 2026-12-20). It was tested against a local fake only
(`tests/sign_in.rs`). **No third-party server has been tried.**

`McpManager::sign_in_plan` asks the server and returns who signs in and which
rights are asked for, to show before anything happens. `sign_in` then opens
the system browser, waits on 127.0.0.1 and keeps the tokens; `sign_out`
withdraws them at the service (RFC 7009, when offered) and deletes them, and
`remove_server` does the same first.

* Required of the service: metadata that names itself correctly, https, PKCE
  with `S256`. Otherwise the browser is not opened.
* The answer must carry our `state` and, when present or promised, the right
  `iss` (RFC 9207) before the code is used.
* `resource` (RFC 8707) is sent with every request for a token, and a token is
  sent only to the address it was issued for.
* Where requests may go: the internet; a private address only on the server's
  own host, if that host has no public address; this computer only when the
  owner typed `localhost` or a loopback address. Every lookup is checked and
  the connection goes to a checked address. With a system proxy the proxy
  resolves names, so only addresses written as numbers are checked.
* The sign-in page may be on another host than the service's own address. The
  plan names it, and a sign-in is refused if it is another one by then.
* Scopes: the server's challenge, else its metadata, plus `offline_access`
  when offered, plus what was given before. A later "insufficient scope" is
  remembered and asked for at the next sign-in, never automatically.
* Tokens and client secrets are only in the operating system's credential
  store, under `mcp.oauth.<server id>`. `mcp_sign_ins` has the rest.
* Access tokens are renewed a minute early or when the server answers 401,
  one renewal at a time. Only a refusal by the service ends a sign-in; an
  outage does not.

## Security model

* **Local servers need launch approval.** Starting a program is a high-risk
  action. `approve_launch` records a hash of the launch spec (command,
  arguments, working directory, environment variable names and their recipes,
  inheritance settings). Any change to the spec gives a different hash and the
  server will not start until it is approved again. An approval names the hash
  the user was shown; a mismatch is refused.
* **Minimal environment.** A server gets a small allowlist of system
  variables (`PATH`, `SystemRoot`, `TEMP`, ...), never the parent's
  environment. Variables whose names contain `KEY`, `TOKEN`, `SECRET`,
  `PASSWORD` (and similar) are not inherited even in the wider
  `AllExceptSensitive` mode unless named in `env_passthrough`.
* **Secrets are references.** Config holds `SecretTemplate`s: literal text and
  `SecretRef`s. Values are resolved through the `SecretLookup` trait at launch
  or connect time and are never written to the database, logs, events or
  errors. Importing an `mcpServers` config turns `${VAR}` references into
  secret references and lifts credentials found in clear (sensitive-looking
  env values, all header values) out of the config, returning them once in
  `ImportReport::secrets_found` for the application to store.
* **Tools start disabled.** Every discovered tool, on every server, at any
  time, is recorded disabled, risk High, side effect Unknown, approval
  required. The user reviews a definition (`approve_tool`, bound to the
  definition hash shown) and then enables it (`set_tool_policy`).
* **Server annotations are display only.** `readOnlyHint` and the like appear
  in `McpToolInfo::hints`. No code path reads them to set risk or approval.
* **Rug-pull detection.** The hash of name, title, description, input schema,
  output schema and annotations is stored at approval. When a server later
  advertises a different definition the tool is blocked
  (`McpError::ToolDefinitionChanged`), it is no longer offered to models, a
  `tool_definition_changed` log entry and event are written, and the user is
  shown the approved description beside the new one. Changing the definition
  back does not restore the approval.
* **Per-call approval.** Needed when the tool's policy says so, when the
  server's trust level is `Untrusted` (the default), or when the risk is
  Critical. `McpError::ApprovalRequired` carries a digest of the exact
  arguments; `CallApproval` must repeat it, so an approval cannot be reused for
  different arguments.
* **Sanitised descriptions and schemas.** Control, invisible, bidirectional
  and tag characters are removed; text is capped by trust level (512 / 2048 /
  8192 characters) with a visible marker; schemas lose `$comment`, `examples`
  and `x-mcp-header` and are bounded in depth and size. Tool specs given to
  models are prefixed with their provenance.
* **Results are typed untrusted content** (`McpToolResult`,
  `UntrustedContent`), capped (256 KiB text, 5 MiB binary, 256 KiB
  structured, 64 items) with truncation markers. `to_model_text()` wraps the
  output in an `<untrusted-mcp-result>` frame whose delimiter cannot be forged
  from inside.
* **Namespacing.** Tools are exposed as `mcp.<server-slug>.<tool>`. Slugs are
  unique, names are restricted to `[A-Za-z0-9_.-]`, collisions get a numeric
  suffix, names in `McpConfig::reserved_tool_names` (the application's
  built-ins) cannot be taken, and an assigned name is stable.
* **Scope.** A server is visible to everyone, or to listed company and
  employee ids. Ids are opaque strings to this crate.
* **Remote servers.** `https` only, except loopback hosts; no credentials in
  URLs; redirects are not followed; configured headers are marked sensitive.
* **Audit.** Every call attempt, including refused ones, is written to
  `mcp_calls` with caller, argument digest (never the arguments), outcome,
  duration, size and approver.

## Employee use (workforce approval)

Enabling a tool makes it callable from the application. Giving a server's
tools to AI employees is a second decision, `approve_for_workforce(server,
tool_list_hash, risk_overrides, approved_by)`, bound to a hash over every
present tool's name and definition hash (`workforce_server(id)` shows it).
Servers marked `Untrusted` cannot be approved. A refresh that finds a
different list deletes the approval (`workforce_approval_invalidated` log
entry and event); changing the list back does not restore it. Calls with
`CallRequest::for_workforce` are refused with `McpError::WorkforceNotApproved`
unless the approval matches, checked before connecting and again after the
pre-call tool-list refresh. `aai-workforce` (`McpToolset`) turns approved
servers' enabled tools into registry tools; risk overrides set there are the
only way an employee-facing risk goes below Medium. `McpError::class()`
classifies failures (refused, invalid request, timeout, cancelled,
unavailable, server fault, internal).

## Limits

| Limit | Default |
| --- | --- |
| One protocol message (either direction) | 8 MiB |
| Tool arguments | 1 MiB |
| Tool name / description / schema accepted from a server | 128 chars / 64 KiB / 256 KiB |
| Listing pages / entries | 50 / 1000 |
| stderr log kept | 200 lines of 2000 chars |
| Probe / request / call / connect timeouts | 5 s / 30 s / 120 s / 10 s |
| Idle shutdown | 10 min |
| Restart backoff | first restart immediate, then 1 s doubling to 60 s; reset after 30 s healthy |

All are fields of `McpConfig`.

## Using it

```rust,ignore
let manager = McpManager::new(&db, bus, secrets /* Arc<dyn SecretLookup> */, McpConfig::default());

let report = manager.import_config(pasted_json, &ImportOptions::new(AccessScope::company(company_id))).await?;
// store report.secrets_found in the vault, ask the user for report.secrets_required

let launch = manager.launch_status(server.id).await?;            // show launch.command to the user
manager.approve_launch(server.id, &launch.spec_hash.unwrap(), user).await?;

manager.refresh_tools(server.id).await?;                         // starts the server, lists tools (all disabled)
for tool in manager.list_tools(Some(server.id)).await? { /* show; tool.untrusted is always true */ }
manager.approve_tool(server.id, &tool.exposed_name, &tool.definition_hash, user).await?;
manager.set_tool_policy(server.id, &tool.exposed_name, ToolPolicyPatch { enabled: Some(true), ..Default::default() }).await?;

let specs = manager.tool_specs_for(&scope).await?;               // for the model request
match manager.call(&scope, "mcp.github.create_issue", args, cancel).await {
    Err(McpError::ApprovalRequired { args_digest, .. }) => { /* ask the user, then call_with(CallRequest { approval, .. }) */ }
    other => { /* McpToolResult: untrusted */ }
}
```

`McpError` converts into `aai_core::CoreError`.

Events: `aai_core::EventKind` has no MCP variants and is outside this crate,
so events are published as `EventKind::SettingsChanged` with
`payload.source = "mcp"`, `payload.event` (one of `server_added`,
`server_updated`, `server_removed`, `server_connected`,
`server_connect_failed`, `server_crashed`, `launch_approved`,
`launch_revoked`, `tools_discovered`, `tool_approved`, `tool_policy_changed`,
`tool_definition_changed`) and `payload.server_id`. The same entries are kept
durably in `mcp_log` (`McpManager::security_log`).

## Storage

Migration `crates/aai-storage/migrations/0016_mcp.sql`: `mcp_servers`,
`mcp_launch_approvals`, `mcp_tools`, `mcp_calls`, `mcp_log`.
Migration `0026_mcp_workforce.sql`: `mcp_workforce_approvals`.
Migration `0091_mcp_sign_ins.sql`: `mcp_sign_ins` (no secrets).

## Layout

| Path | Responsibility |
| --- | --- |
| `src/config.rs`, `secrets.rs`, `import.rs` | Server configuration, secret references, `mcpServers` import |
| `src/protocol/` | Revisions, JSON-RPC classification, header mirroring, wire types |
| `src/transport/` | `Transport` trait; stdio (process, Job Object, environment); Streamable HTTP; SSE parser |
| `src/client.rs` | Negotiation and the protocol operations over a transport |
| `src/oauth/` | Browser sign-in: discovery, registration, tokens, renewal, sign-out |
| `src/policy.rs`, `sanitize.rs`, `namespace.rs`, `hash.rs`, `result.rs` | The security model's building blocks |
| `src/store.rs` | Database access |
| `src/manager/` | `McpManager`: servers, connections, tools, calls |
| `src/bin/test_server.rs` | An independent stdio MCP server used by the tests (std and `serde_json` only; it shares no code with the client) |

## Tests

```text
cargo test -p aai-mcp --target-dir target/agent-mcp
```

No test in the default run downloads anything or leaves loopback. The stdio
tests run the test server binary over real pipes and check process cleanup by
pid; the HTTP tests run an axum server in-process.

`tests/interop.rs` holds one ignored test that runs the reference
`@modelcontextprotocol/server-everything` through `npx` (which needs Node.js
and the npm registry): `cargo test -p aai-mcp --test interop -- --ignored`.
It has **not been run**; interoperability with third-party servers is so far
established only against the specification and this crate's own test servers.

## Dependencies beyond the workspace's

| Crate | Why |
| --- | --- |
| `sha2` | Definition, launch-spec and argument hashes |
| `tokio-util` | `CancellationToken` |
| `parking_lot` | Short non-async locks in the transports |
| `base64` | `Mcp-Name` / `Mcp-Param-*` header encoding required by 2026-07-28 |
| `windows-sys` (Windows only) | Job Objects, suspended process creation, thread resume |
| `axum`, `tempfile` (dev) | In-process HTTP test server, temporary files |

All of these were already in the workspace's lock file through other crates.
