# Security Model

Security in AmericanAI is meant to be enforced by ordinary code outside any
model. This document states each rule, its status, and where it is enforced.
The detailed analysis, with test names and limits, is
[docs/architecture/SECURITY_MODEL.md](docs/architecture/SECURITY_MODEL.md).

Status as of commit `4a1bffd` plus the working tree on 2026-12-18. Nothing
here has had an external security review.

Status words: **Enforced** (committed code, tested), **Partial** (enforced
more narrowly than the rule says), **In progress** (uncommitted code),
**Planned** (no code).

## Rules

| # | Rule | Status | Where, and the limits |
|---|------|--------|-----------------------|
| 1 | Credentials are never stored in the database, config files or logs. | Enforced for provider keys | `crates/aai-gateway/src/secrets.rs`: keys go to Windows Credential Manager (service `AmericanAI`, entry `account:<id>`); the database holds `has_secret`. Test: `secrets_never_reach_the_database_and_are_removed_with_the_account` in `crates/aai-gateway/tests/contract.rs` (uses the in-memory store; the real keyring path has no automated test). No test asserts keys never reach logs. A provider error body that echoed a key would be stored in `last_error`. |
| 2 | Agents never receive credentials. | Enforced for provider keys | `ChatRequest` has no credential field; adapters add the key when sending. An agent with `shell.run` could still read credentials stored elsewhere on the machine (environment, dotfiles); the sensitive-path guard covers file tools only. |
| 3 | The UI cannot read a stored secret back. | Enforced | `apps/desktop/src-tauri/src/commands/accounts.rs` accepts a key and returns `has_secret` only; no command reads the secret store. The key passes through the webview once, when typed. |
| 4 | Model output cannot authorise actions. | Enforced in the engine; not in the app | `ToolRegistry::invoke` (`crates/aai-tools/src/registry.rs`) checks tool, permission, schema and `ApprovalPolicy` on every call; approvals are bound to an argument digest, employee and workspace and run once. Tests: `crates/aai-tools/tests/gatekeeper.rs`, `crates/aai-workforce/tests/tools.rs`. The runtime has no gate of its own: the rule holds only when the engine is built with `RegistryTools`. The desktop app starts no agent runs. |
| 5 | Critical actions always need a human. | Enforced | `ApprovalPolicy::decide` in `crates/aai-core/src/policy.rs` returns `RequireApproval` for `Critical` under every policy. Only as good as the risk assigned to each tool (`risk_catalogue_matches_the_product_spec`). |
| 6 | The user can stop everything. | Partial | Committed: `AppCore::set_emergency_stop` (`crates/aai-app/src/lib.rs`) persists the flag, cancels chat turns in flight and refuses new ones. That is all it stops, because chat is the only model activity the app starts. The tool gatekeeper denies everything while its own stop flag is set (`emergency_stop_denies_everything`), and the runtime pauses through `RunControl`, but in committed code neither is connected to `AppCore`'s flag. In progress: the working tree's `AppCore` passes one shared flag to chat, `RegistryTools`, the run engine's `RunControl` and the tool-approval path (`crates/aai-app/src/lib.rs`, `work.rs`). The uncommitted `aai-workforce` background worker also starts nothing while stopped (`nothing_starts_while_the_emergency_stop_is_engaged` in `crates/aai-workforce/tests/worker.rs`), but `AppCore` does not use that worker yet. A request already sent to a provider is cancelled locally but may still be billed. |
| 7 | Agents cannot grant themselves permissions. | Enforced in recruitment | `Recruiter` requires a recruit's tools to be a subset of the requester's and the company's. Tests: `crates/aai-org/tests/recruitment.rs`. The owner-level `OrgService::update_profile` is not restricted the same way. |
| 8 | Sensitive actions leave an audit trail. | Partial | The event log is **best-effort**: one subscriber on a lossy broadcast channel writes events after commit; if it lags, events are dropped with an error log; a crash between commit and publish loses the event; the `events` table is not tamper-evident. `aai-memory` and `aai-git` publish no events. Stronger per-subsystem records are written in the same code path as the action: `model_usage`, `tool_audit` (`every_invocation_writes_an_audit_row`), `tool_executions`, `handovers`, `git_trace`. |
| 9 | Repository, web and marketplace content is untrusted input. | Partial | Marking exists: `ToolOutput::untrusted` in `aai-tools`, `Untrusted<T>` in `aai-git`, untrusted wrapping and SSRF checks in `aai-browser`; in progress in `aai-mcp` and `aai-skills` (package scan before approval). Marking does not stop a model following injected instructions; the real defence is rule 4. Package scanning is not called by anything yet. |
| 10 | No unrestricted remote execution. | Holds (nothing is exposed); Bridge in progress | The application opens no listener. `aai-bridge` (uncommitted) implements pairing with one-time tickets, pinned device keys, an encrypted transport and per-device grants; see [docs/bridge/OVERVIEW.md](docs/bridge/OVERVIEW.md). |

## Approvals

- The gatekeeper can hold a call for approval and run an approved call
  exactly once (`approval_flow_pending_then_approved_runs_exactly_once` in
  `crates/aai-tools/tests/gatekeeper.rs`).
- A held call in an agent run does not run (`a_high_risk_action_is_held_for_approval_and_does_not_run`
  in `crates/aai-workforce/tests/tools.rs`).
- Committed code has no path to approve a held call and resume the run. The
  working tree adds `AppCore::approve_tool_call` and `reject_tool_call`
  (`crates/aai-app/src/work.rs`, in progress). There is no approval screen in
  the desktop app.

## Sandbox limits

The tool "sandbox" is a path check, not an operating-system sandbox.

- `Workspace::resolve` (`crates/aai-tools/src/workspace.rs`) keeps file tools
  inside a workspace folder: it rejects `..`, absolute and UNC paths, device
  names, alternate data streams and links that leave the root. It cannot
  detect a pre-existing hard link to an outside file, and there is a window
  between resolving and opening a path.
- `shell.run` (`crates/aai-tools/src/builtin/shell.rs`) starts real processes
  with the user's privileges. The allowlist only decides the risk level:
  allowlisted developer commands are Medium risk, anything else is High and
  needs the `shell.unrestricted` permission. **The allowlist is not a
  sandbox**: an allowlisted program (a build tool, for example) can still read
  or write anywhere the user can. The process gets no stdin, a scrubbed
  environment, capped output and a timeout that kills its process tree.
- `http.fetch` blocks private and local addresses; `http.local` is a separate
  permission.

## Other gaps

- No authentication inside the process: services trust the identity the
  caller passes. Acceptable for a single-user desktop process; must change
  before the Bridge or any remote client can reach them. `aai-security`
  (users, roles, app lock) is in progress.
- Data at rest is not encrypted: conversations, memory, messages and the event
  log are plain SQLite.
- Desktop webview: a content security policy and a minimal capability set
  (window controls, events, the listed commands; no shell, filesystem, HTTP or
  dialog plugins) are configured in `apps/desktop/src-tauri/tauri.conf.json`
  and `capabilities/default.json`. Not audited.
- No `cargo audit` or `cargo deny` configuration and no CI.

## Provider terms

AmericanAI uses only officially supported access: API keys and local
endpoints (`AuthMethod` has only `ApiKey` and `None`; OAuth is planned). It
does not extract session cookies, impersonate first-party clients or work
around subscription limits. A consumer subscription (Claude.ai, ChatGPT) is
not API access, and the app says so when an account is added.

## Reporting

This project is private. Report issues directly to the repository owner.
