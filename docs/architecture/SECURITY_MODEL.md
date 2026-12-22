# Security model as implemented

The root [SECURITY.md](../../SECURITY.md) states ten rules. This document
checks each one against the code: where it is enforced, what test shows it,
and where the enforcement stops.

**Status: mixed.** Rules 1, 2, 3, 5 and 7 are enforced and tested in committed
code. Rule 4 is enforced inside `aai-tools` and applies to agent runs that
are built with the workforce tool adapter; the application builds none. Rules 6 and 8 are enforced more narrowly than
SECURITY.md's wording suggests. Rules 9 and 10 have in-progress code and no
user-reachable feature. Nothing here has had an external security review.

## Rule by rule

| # | Rule | Verdict |
|---|------|---------|
| 1 | Credentials never in the database, config or logs | Enforced for provider keys; tested |
| 2 | Agents never receive credentials | Holds by construction for provider keys |
| 3 | The UI cannot read a stored secret back | Holds; no command returns a secret |
| 4 | Model output cannot authorise actions | Enforced in `aai-tools` and its workforce adapter; tested; no approval UI |
| 5 | Critical actions always need a human | Enforced in `ApprovalPolicy::decide`; tested |
| 6 | The user can stop everything | Partly: stops chat turns only |
| 7 | Agents cannot grant themselves permissions | Enforced in recruitment; tested |
| 8 | Sensitive actions leave an audit trail | Partly: best-effort event log, with gaps |
| 9 | External content is untrusted input | In progress in several crates; not end to end |
| 10 | No unrestricted remote execution | Holds: off by default, a linked PC can ask for or give AI answers and, if the owner there allows it, hand over tasks limited to files in one folder; no programs |

### 1. Credentials are never stored in the database, config files or logs

- `SecretStore` ([crates/aai-gateway/src/secrets.rs](../../crates/aai-gateway/src/secrets.rs));
  `KeyringStore` writes to the OS credential store under service `AmericanAI`,
  entry `account:<id>`. `provider_accounts` holds only `has_secret`.
- Test: `secrets_never_reach_the_database_and_are_removed_with_the_account` in
  [crates/aai-gateway/tests/contract.rs](../../crates/aai-gateway/tests/contract.rs),
  using `MemorySecretStore`. The real keyring path is not exercised by an
  automated test.
- Limits: any process running as the same Windows user can read Credential
  Manager entries. Logs: no test asserts that keys never reach log output; it
  relies on adapters not logging headers. Provider error bodies are stored in
  `last_error` and in conversation error records; a provider that echoed a key
  in an error body would have it persisted.
- Other secrets follow the same pattern in in-progress crates: git tokens
  (`TokenStore`, entry `git-account:<id>`), MCP secrets (`SecretRef`), bridge
  private keys (`KeyStore`).

### 2. Agents never receive credentials

Requests are built from `ChatRequest`, which has no credential field; the
adapter adds the key when sending. `ProviderAccount` serialises `has_secret`
only. Limit: an agent with a shell or file tool could read credentials that
exist elsewhere on the machine (environment variables, dotfiles). `aai-tools`
has a sensitive-path deny list with its own permission
(`sensitive_files_need_their_own_permission`), which the workforce adapter
never grants to an agent. That covers the file tools only: a command started
by `shell.run` is not confined by it. The MCP transport passes a minimal
environment to servers; it is not wired to a running agent.

### 3. The UI cannot read a stored secret back

The Tauri commands in
[apps/desktop/src-tauri/src/commands/](../../apps/desktop/src-tauri/src/commands/)
accept a key on `account_add` and `account_update` and return
`ProviderAccount`. No command reads from the secret store. Limit: the key
passes through the webview once, when typed.

### 4. Model output cannot authorise actions

- `aai_core::policy::ApprovalPolicy::decide(risk, emergency_stop)` is a pure
  function ([crates/aai-core/src/policy.rs](../../crates/aai-core/src/policy.rs)).
- `aai_tools::ToolRegistry::invoke` applies it on every call, after checking
  that the tool exists, that the employee holds the permission, and that the
  arguments match the schema. A tool's own `assess` step may raise the risk or
  demand more permissions, never lower them. Approvals are bound to a digest
  of the arguments, the employee and the workspace, and run exactly once.
  Tests: [crates/aai-tools/tests/gatekeeper.rs](../../crates/aai-tools/tests/gatekeeper.rs)
  (`a_tool_without_its_permission_never_runs`,
  `approval_flow_pending_then_approved_runs_exactly_once`,
  `concurrent_use_of_one_approval_runs_it_once`,
  `approvals_are_bound_to_employee_workspace_and_current_permissions`).
- For agent runs, `RegistryTools`
  ([crates/aai-workforce/src/tools.rs](../../crates/aai-workforce/src/tools.rs))
  builds the permission set from stored organisation data before each
  activation and never from model output. Tests in
  [crates/aai-workforce/tests/tools.rs](../../crates/aai-workforce/tests/tools.rs):
  `a_tool_the_employee_lacks_is_refused_even_if_the_model_asks_for_it`,
  `a_high_risk_action_is_held_for_approval_and_does_not_run`.
- Gaps: the runtime itself has no gate; the rule holds only when the engine
  is constructed with `RegistryTools`. There is no approval UI and no code
  path that resumes a run with an approved call.

### 5. Critical actions always need a human

`decide` returns `RequireApproval` for `RiskLevel::Critical` under all three
policies, including `AllowWithinLimits`. Covered by the policy unit tests in
`aai-core` and `policy_levels_decide_what_is_held` in the gatekeeper tests.
Limit: the rule is only as good as the risk assigned to each tool; the
catalogue is asserted by `risk_catalogue_matches_the_product_spec`.

### 6. The user can stop everything

- `AppCore::set_emergency_stop` persists `emergency_stop`, cancels running
  chat turns and publishes `emergency_stop`; `ensure_running` refuses new
  turns ([crates/aai-app/src/lib.rs](../../crates/aai-app/src/lib.rs)). The
  flag survives a restart.
- `decide` returns `Deny` for every risk level while stopped (its doc comment
  describes a softer behaviour for reads; the code denies everything). The
  gatekeeper honours this: `emergency_stop_denies_everything`.
- Gap: the three are not connected. `AppCore`'s flag is not the
  `Arc<AtomicBool>` that `RegistryTools` hands to `ToolContext`, and it does
  not implement the runtime's `RunControl`. Today that is harmless because the application starts no agent
  runs; it becomes a defect the moment it does. A model request already sent
  to a provider is cancelled locally but may still be billed.

### 7. Agents cannot grant themselves permissions

`Recruiter` requires a recruit's tools to be a subset of the requester's and
of the company's `allowed_tools`, and re-checks at execution. Tests in
[crates/aai-org/tests/recruitment.rs](../../crates/aai-org/tests/recruitment.rs):
`agents_cannot_grant_permissions_beyond_their_own`,
`tampering_with_an_approved_proposal_does_not_bypass_the_rules`,
`policy_limits_and_the_tool_ceiling_deny_requests`. Gaps:
`OrgService::update_profile` is the owner-level path and is not restricted in
the same way, so any code able to call it can change permissions. The
organisation's tool ids are translated to gatekeeper permissions by
`permissions_for`, which never yields the elevated permissions
(`role_grants_never_yield_elevated_permissions`; see
[../agents/TOOLS.md](../agents/TOOLS.md)).

### 8. Sensitive actions leave an audit trail

SECURITY.md says every domain mutation publishes an event persisted to an
append-only log. As built:

- Most mutations in gateway, org, tasks and runtime publish events
  ([EVENTS.md](EVENTS.md)). `aai-memory` and `aai-git` publish none.
- Persistence is one subscriber on a lossy broadcast channel; a lagging
  persister drops events and logs a warning.
- The `events` table has no update or delete API, and nothing at the database
  level prevents modification. It is not tamper-evident.
- Events are published after commit. A crash between commit and publish loses
  the event.
- Stronger trails exist per subsystem and are written in the same code path
  as the action: `model_usage` (every model request), `tool_executions`
  (runtime), `tool_audit` (every gatekeeper decision,
  `every_invocation_writes_an_audit_row`), `handovers`, and in progress
  `git_trace`, `bridge_audit`, `mcp_calls`, `skill_audit`, `browser_audit`.

### 9. Repository, web and marketplace content is untrusted input

Marked planned in SECURITY.md. Code exists (`aai-tools` and `aai-git` committed, the rest in progress):

| Crate | Mechanism |
|-------|-----------|
| `aai-tools` | `ToolOutput::untrusted`; file reads are marked (`read_returns_whole_files_marked_untrusted`) |
| `aai-git` | `Untrusted<T>` wrapper with no `Deref` or `Display`; content must be rendered through `render_delimited` |
| `aai-mcp` | Server-supplied names and descriptions are sanitised; results are wrapped as untrusted; new tools start disabled |
| `aai-skills` | Packages are hidden from agents until approved; approval is bound to a content hash; a static scan runs before review (its text checks are heuristics) |
| `aai-browser` | SSRF checks, robots handling, provenance records |

Gaps: marking content as untrusted does not stop a model from following
instructions inside it. The effective defence is rule 4, the gatekeeper. The
tool registry's `render_for_model` wraps untrusted results in a delimited
block telling the model to treat them as data; the runtime adds no framing of
its own. Package scanning exists only as the in-progress static scan in
`aai-skills`, which nothing calls yet.

Text that tries to give orders ("ignore your previous instructions") is found by
`aai_security::injection::orders`, a short list of English phrases. The fence
then says so to the model, and the owner gets a quiet notice
(`OrdersInContent`). Nothing is stopped for it: a rewording or another language
is missed, and a text about the subject reads the same.

### What leaves is checked for secrets

Before a tool call that can reach outside runs, the gatekeeper looks for
credentials in it (`aai-tools`, `outgoing.rs`): known key formats, values whose
field name says they are secret, and every credential stored in the app, also
when it is cut into pieces, base64, hex or percent-encoded. A hit holds the call
as critical risk, so no policy and no grant lets it through and the phone cannot
allow it. The owner or an admin sees the kind of secret and where it was going,
and may deny it or send it once. If nobody can answer, or the check cannot run,
nothing is sent.

A decision covers what was held and nothing later. For a push that is the commit
the branch was at, for a pull request also where it left its base and the text;
after any change the call is refused and has to be asked again. An allowed push
sends exactly that commit.

The secret is cut out of the request, the audit trail, the notices, the answer of
the call and the call in the transcript of the run. The cut-out part waits in the
credential store. It is deleted with the decision, and at start-up and every hour
when the request can no longer run (`held_secrets`).

| Way out | Checked |
|---------|---------|
| Web requests and searches, research | the address and the words |
| MCP servers and Marketplace apps | every argument |
| `git.commit` | the message; the repository's rules refuse a secret in the files |
| `git.push` | every commit `origin` does not have: messages, file names, added lines, also of files marked binary |
| Pull requests opened by an employee | title and description |
| Programs (`shell.run`, `cargo`) | the command line only |
| What an outside agent asks permission for | the request, unless it is about files here |
| Pull requests the app opens itself for finished work | not a tool call, so not held: `GitService::check_leaving` refuses it |
| Discord and phone messages about the work | not held; secrets of a known format are cut out |
| Webhooks of an automation | not needed: a person sets the address, and only the automation's name, the event and ids are sent |

Not covered:

- What a program does once it runs, including what it reads from files.
- What an outside agent (Claude Code, Codex) does with its own tools and
  network without asking. Its files are checked when they are committed or
  published through the app.
- Text sent to the AI provider that runs the employee, also when that is a paired PC.
- Encryption, compression, one letter at a time, pictures, and a secret of an
  unknown format cut over several calls.
- The rest of the transcript of a run: a file or an answer that held the secret,
  and what the employee writes about it in its own words.
- An employee who may run programs can change the local record of what `origin`
  has, and so hide a commit from the check of a push.

**Pages shown in a message.** HTML and SVG in an answer, or in a file an employee
made, are shown as a preview (`features/chat/rich/PreviewFrame.tsx`). The page is
never put into the app's own document. It is held by several locks, and each of
them is enough for what it covers:

- an `iframe` with an empty `sandbox`: no scripts, forms, new windows, downloads,
  shared origin, or navigation of the app;
- its own content policy, `default-src 'none'`, with only inline styles and
  `data:` pictures: no network. The app's policy applies inside it as well, and
  keeps the frame from being sent to another address;
- `inert`: no click, key or focus reaches it;
- before that, everything that loads, runs, embeds or links is taken out
  (`previewRules.ts`), and very large or deeply nested pages are shown as code.

A line of the app's own under every preview says that the AI made it and that its
buttons do nothing. `apps/desktop/tools/check-previews.mjs` tries the known ways
out in a real browser or in the running app and counts what reaches a server.
Previews that run JavaScript do not exist.

### 10. No unrestricted remote execution

The Bridge Network page links the owner's own PCs so that one can use the AI
models running on another. It is off by default and listens only on a private
address the owner chose. `aai-bridge` provides pairing with one-time codes
confirmed on both PCs, pinned device keys, a Noise-encrypted transport and
per-device grants that default to resource reports only; see
[../bridge/OVERVIEW.md](../bridge/OVERVIEW.md). The application installs no
handler for remote commands, files or logs.

A task from the main PC runs only after the owner of the PC that does it set
that up. It is an ordinary local task under the local rules, with file tools for
one folder and no way to start programs; the section "Tasks" there lists every
limit and what stops the work.

## Gaps not tied to one rule

- **No authentication inside the process.** Services trust the identity the
  caller states (`Participant`, `Approver`, employee ids). This is acceptable
  for a single-user desktop process and must be revisited before the Bridge or
  any remote client can reach those services.
- **Data at rest is not encrypted.** Conversations, memories, messages and
  the event log are plain SQLite.
- **The tool sandbox is a path check, not an OS sandbox.** `Workspace` states
  its own limits (hard links, time-of-check races). `shell.run` executes real
  processes with the user's privileges; see "What the shell guard does not
  block" below.
- **Webview hardening** (content security policy, the Tauri capability set)
  was not audited for this document.
- **Dependencies:** no `cargo audit` or `cargo deny` configuration and no CI
  exist in the repository.
- **Consumer subscriptions:** the application never uses session cookies or
  imitates a vendor's client. That is a design rule
  ([../integrations/PROVIDERS.md](../integrations/PROVIDERS.md)); `AuthMethod`
  has only `ApiKey` and `None`.

## What the shell guard does not block

`shell.run` refuses ssh programs (OpenSSH's and PuTTY's, also when named in a
launcher's arguments such as `cmd /c ssh`) and any command that sets git's
ssh command. It gives each employee's commands a home folder of their own and
keeps the owner's global git config, credential helper, askpass program and
extra HTTP headers out of their git
([classify.rs](../../crates/aai-tools/src/builtin/shell_policy/classify.rs),
[home.rs](../../crates/aai-tools/src/process/home.rs),
[env.rs](../../crates/aai-tools/src/process/env.rs)).
These are checks on names and on the environment. The owner's command deny
list (`format`, `diskpart`, `reg`, ...) is a name check too: it looks at the
program and, for launchers, interpreters given inline code, `find -exec`,
`awk` with `system()` and git given configuration (`-c`, `--config-env`,
aliases), at the words of the arguments. A list of names is never complete. The command still runs as the
owner's user, with everything that user can read and full network access.
Not blocked:

- a script that builds a program name or setting at run time (`& ('s'+'sh')`,
  an encoded command, a downloaded tool). Running arbitrary scripts needs the
  `shell.unrestricted` permission and, under the default policy, the owner's
  approval of that command;
- files in the owner's profile read by their full path, including `~\.ssh`;
- programs that find the profile from the system rather than from
  `USERPROFILE` or `HOME`, such as Windows' OpenSSH;
- logins kept under `%APPDATA%` and `%LOCALAPPDATA%` (for example the GitHub
  CLI and the Google Cloud CLI), which are not moved;
- the Rust toolchain's `CARGO_HOME`, kept so builds work, with any crates.io
  token stored in it;
- the ssh-agent pipe `\\.\pipe\openssh-ssh-agent` and Pageant, open to every
  process of the user (a Job Object does not restrict named pipes);
- the Windows Credential Manager reached directly (including the Git
  Credential Manager's entries), and browser cookies;
- what allowed build and test commands run: `npm run`, `npm test`,
  `cargo build`, `cargo test`, `cargo fmt`, `make`, `pytest` and
  `dotnet build` run project files the employee can edit (package scripts,
  `build.rs`, Makefiles, test files, MSBuild targets), so the guard never sees
  the commands inside them;
- the network: commands can reach any address, upload what they read and
  download and run tools (`network_scope` limits AmericanAI's own network
  tools, not processes a command starts);
- AmericanAI's own data folder (`%APPDATA%\com.americanai.desktop`: the
  database, logs, backups, and the sign-ins agent apps keep for further
  accounts in `agent-accounts`) and the home folders of other employees, all
  owned by the same user.

On Linux and macOS the same holds: commands run as the owner's account, so
`~/.ssh`, `ssh-agent` (`SSH_AUTH_SOCK` is dropped, but the socket can be
found), the keyring (GNOME Keyring, KWallet, macOS Keychain), `~/.config`
logins (for example `gh`, `gcloud`), AmericanAI's data folder and other
employees' homes stay reachable.

Only running employees' commands under a separate Windows account or in an
AppContainer would close these (on Linux a separate user or a sandbox such
as bubblewrap; on macOS a separate user or the App Sandbox). Until then, approve an unrestricted command
only when you understand its command line.
