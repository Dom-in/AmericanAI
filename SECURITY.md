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
| 10 | No unrestricted remote execution. | Holds | The Bridge is off by default and listens only on a private address the owner chose. A linked PC can ask for or give AI answers, after pairing with a one-time code confirmed on both PCs. It can hand over tasks only if the owner of the PC that does them set that up: files in one chosen folder, one AI model, a yes for each task or for a limited time, and no way to start programs. See [docs/bridge/OVERVIEW.md](docs/bridge/OVERVIEW.md). |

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

## New crates: rules

These rules come from the December 2026 crates (details per crate in
[docs/architecture/NEW_CRATES.md](docs/architecture/NEW_CRATES.md)). Unless a
rule says otherwise, the crate is built and tested but **being connected**:
the desktop app does not call it yet.

### Human-only actions

Some actions only a person may take: approving, creating a grant, restoring
from undo, importing a company, changing repository-sync settings, approving
an install, releasing the emergency stop.

- They require `Actor::Human`, which wraps a `HumanActor`
  (`crates/aai-security/src/actor.rs`). A `HumanActor` has no public
  constructor, no `Default` and no `Deserialize`; the only way to get one is
  a verified session from `aai-security`. Code that holds only an employee
  id, a string or model JSON cannot produce one. `compile_fail` doc tests
  check this.
- Rule: every crate uses this one type. A crate must not define its own
  "human" or "owner" type, flag or string. Moving the new crates that still
  have their own onto `HumanActor` is **being connected**.
- Text such as "approved" in model or tool output is never an approval.

### Standing grants

`aai-security::grants` adds "Allow for this run" and "Always allow" for one
exact tool call (matched by fingerprint). Migration `0034_standing_grants.sql`.
"Allow for 24 hours" (`GrantKind::Day`, migration `0135_timed_grants.sql`) is a
standing grant that ends after 24 hours of real time.
**Being connected** (`aai-tools` gets a `GrantCheck` trait; `aai-app`
implements it).

- Only a signed-in person with the right to approve that risk creates a grant.
- Destructive and Critical actions never get a grant. A fixed hard-refused
  list is refused at every autonomy level, whatever form the command takes.
- Standing grants expire. Run grants end with the run.
- 24-hour grants end at once, audited, when the clock is set back
  (`grants/timekeeper.rs`). The latest time seen is stored, so this holds
  across a restart. Not noticed: a clock set back while the app is closed that
  still shows a later time than the last one seen. 30-day grants keep their
  date.
- The Permissions screen asks the gatekeeper (`ToolRegistry::preview`), which
  shares its decision code with `invoke`. `aai-app/src/unasked/tests.rs`
  compares both for every tool.
- Every grant use is audited before the call runs; if the audit write fails,
  the call does not run.
- The emergency stop beats every grant.
- Delegated work never exceeds the delegator's autonomy.
- Suggested grants are never applied by themselves.

### External vendor agents

`aai-extagent` runs a vendor's own coding CLI (Claude Code, Gemini CLI, ...)
in an employee's worktree, so an owner can use a subscription without an API
key. **Being connected.** Per-vendor terms are in
[docs/integrations/MUST_SUPPORT.md](docs/integrations/MUST_SUPPORT.md).

- The owner signs in with the vendor's own CLI, in their own terminal.
  AmericanAI never reads, copies or moves vendor token files (for example
  `.claude\.credentials.json`), never stores vendor login tokens, never
  extracts cookies and never impersonates an official client.
- An auth mode the vendor's terms do not allow is refused.
- No auto-approve or permission-skipping flags (for example
  `--dangerously-skip-permissions`, `--yolo`, `--auto-approve`). AmericanAI's
  own approvals stay in charge.
- CLIs that load configuration from the repository run only on repositories
  the owner marked trusted.
- One run per subscription login at a time by default. AmericanAI does not
  work around usage limits.
- The launch spec is owner data, never model output; it is validated before
  each launch and approval is bound to its SHA-256. No shell, the prompt is
  never on the command line, secret-looking environment names are refused,
  paths stay in the worktree, nothing is installed. Output is fenced as
  untrusted, the diff is reviewable and the process tree can be killed.

### Repository sync and force-push leases

`aai-reposync` keeps agent branches and pull requests up to date with the
work branch. Migration `0044_repo_sync.sql`. **Being connected.**

- It never rewrites the work, default or protected branch, never touches a
  branch without an owning employee, and never deletes branches.
- It never merges, opens or retargets a pull request without the owner.
- Force-push only on agent-owned branches and only with a lease bound to the
  exact commit it expects; if the remote moved, the push fails.
- It respects the emergency stop and pauses. Settings changes need a human.

### Installs

`aai-projectkit` can offer to install a missing tool. **Being connected.**

- Only fixed winget recipes from the code. No free-text commands and no
  repository-supplied install steps.
- Each install needs an explicit owner click. The click approves one exact
  command, once, within 30 minutes, bound to its SHA-256.
- Windows UAC prompts are never suppressed.
- Repository content is untrusted data, never instructions. Check steps run
  through the approval-gated `shell.run`.

### Company import and export

`aai-bundle` exports a company setup as JSON and imports one in two steps:
preview, then apply. **Being connected.**

- Export never includes memory, transcripts, task history, audit records,
  accounts, keys, secret references or Bridge devices. Secrets and local
  paths become placeholders.
- Import needs a human. The preview shows every permission change (approval
  policy, employee tools) before anything is applied.
- Imported items start safe: employees offline with no account or file
  access, skills off, automations paused, MCP servers disabled and untrusted.
- The SHA-256 detects corruption, not who made the file.

### Telegram owner channel

`aai-ownerlink`: optional, **off by default**, Telegram first. Migration
`0047_owner_link.sql`. **Being connected.**

- The bot token lives only in Windows Credential Manager. Turning it off
  deletes the token and the pairing.
- One paired sender. Messages from anyone else are ignored and logged.
- Pairing codes and button tokens are stored only as SHA-256 digests. Each
  button works once and voids its siblings. Typed text never approves.
- Approving from the phone stays off until the channel is verified; until
  then approve and deny buttons are refused. Critical actions are never
  approved from the phone.
- `/stop` engages the emergency stop; releasing it is only possible at the
  computer.
- Outbound text is redacted. Messages pass through Telegram's servers.

### Discord presence

`aai-presence` shows "Playing AmericanAI" to the owner's Discord friends
through the local Discord app. **Being connected.** On by default at the
Basic level; one switch turns it off and clears it at once.

- Basic: "Running an AI company", the number of employees working, elapsed
  time, the logo and a "Try AmericanAI" button. No names.
- Detailed adds the company name and a short focus line (sanitised).
- Never shared: task text, prompts, file paths, conversations or secrets.
  `PresenceState` has no field for them, so they cannot be sent.
- Local IPC only, no network calls of its own. Discord not running is a
  normal state.

### Undo snapshots

`aai-undo` saves a file before an employee first writes it in a run.
Migration `0039_file_snapshots.sql`. **Being connected.**

- Paths must be absolute, without `..`, and resolve inside a configured root,
  links included.
- If the snapshot fails, the write is refused. Files over 64 MiB are refused.
- Only a human may restore. A file the owner changed after the run is a
  conflict and is left alone unless forced; whatever a restore overwrites is
  kept.
- Snapshots are plain files on disk, not encrypted.

### Dependency-class check

Every crate has a class (foundation, domain, tool, adapter, composition, app,
test); the table is in [ARCHITECTURE.md](ARCHITECTURE.md#dependency-rule).
`python tools/check-deps.py` fails on any dependency the table forbids. This
keeps security checks in `aai-security` (a foundation crate) and stops a
lower crate from reaching around them; `aai-ownerlink` and `aai-extagent` may
use `aai-gateway` for the OS `SecretStore` only, and the script checks that.
Known open exceptions are listed in NEW_CRATES.md. Not yet run in CI (there
is no CI).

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

Please report security problems privately through GitHub's private vulnerability
reporting (the repository's Security tab, "Report a vulnerability"), not in a
public issue. Include steps to reproduce and remove any secrets from logs.
