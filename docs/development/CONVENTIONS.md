# Conventions

The rules the existing code follows, with the place each can be seen, and
step-by-step notes for the three most common extensions: a provider, a tool,
and an event kind.

**Status: descriptive.** These conventions are taken from
[CONTRIBUTING.md](../../CONTRIBUTING.md) and from reading the committed
crates. Nothing enforces them mechanically: there is no CI, no `clippy.toml`,
no `rustfmt.toml` and no workspace lint table. Where the code departs from a
rule, that is noted.

## Honesty rules

From `CONTRIBUTING.md`, and the reason this documentation set labels status
everywhere:

- A task is complete only when its acceptance criteria are met and tests
  pass.
- No fake data, simulated successes or placeholder features presented as
  working. Unbuilt areas say so (the desktop's planned screens state "not in
  this build").
- No hardcoded model lists, prices or rankings. Models are discovered; prices
  come from the provider or the owner, otherwise cost is unknown.

## Error handling

- Each crate has its own error enum built with `thiserror`
  (`ProviderError`, `RouterError`, `TaskError`, `ToolError`, ...).
- At crate boundaries errors convert to `aai_core::CoreError`: `NotFound`,
  `Invalid`, `Conflict`, `PermissionDenied`, `ApprovalRequired`, `Storage`,
  `Provider`, `Internal`. `CoreError::code()` gives a stable string for the
  UI.
- Errors are returned or logged, never swallowed. `unwrap` and `expect` are
  for tests and for conditions that cannot occur.
- Failures a caller must act on are classified, not stringly typed: see
  `ProviderError::class()` and `FailureClass`.
- A failed tool is an error *output* shown to the model, not a Rust error; a
  failed tool does not fail the run
  ([aai-runtime/src/tools.rs](../../crates/aai-runtime/src/tools.rs)).
- Corrupt stored data is reported (`StorageError::Corrupt`), never replaced
  with a default.

## Crate boundaries

- Every crate has a class (foundation, domain, tool, adapter, composition,
  app, test). The table and what each class may depend on are in
  [ARCHITECTURE.md](../../ARCHITECTURE.md#dependency-rule). In short:
  foundation crates are `aai-core`, `aai-storage`, `aai-gateway` and
  `aai-security`; domain crates depend on foundation crates only; tool
  crates may also depend on `aai-tools`; adapter crates may depend on the
  domain crates they adapt but never on `aai-app` or each other.
- Domain crates do not depend on each other. A crate that needs something
  from another domain declares a trait; a higher layer implements it. The
  list of such traits is in
  [../architecture/OVERVIEW.md](../architecture/OVERVIEW.md).
- A new crate never depends on another new crate, except through a trait.
- A new crate gets a class in ARCHITECTURE.md and in `tools/check-deps.py`
  before it is merged. Run `python tools/check-deps.py`; it must pass.
- `CONTRIBUTING.md` says these traits are implemented in `aai-app`. In the
  code they are implemented in `aai-workforce`, and `aai-app` does not yet
  depend on it. Follow the code: cross-domain glue goes in `aai-workforce`
  until the composition root is extended.
- `aai-core` holds only what every crate needs: ids, errors, the event type,
  the approval policy. Do not add domain types to it.
- Each crate owns its tables and its SQL. No crate queries another crate's
  tables. (Exception to be aware of: the foundation migration puts foreign
  keys from `tasks` to `companies` and `employees`.)
- Documented read-only exception: `aai-checkup` and `aai-digest` read other
  crates' tables directly and never write them. Adding a table to either
  list needs the same review as a new dependency.
  - `aai-checkup`: `agent_runs`, `backup_history`, `bridge_peers`,
    `companies`, `employees`, `mcp_launch_approvals`, `mcp_servers`,
    `mcp_tools`, `mcp_workforce_approvals`, `model_usage`,
    `provider_accounts`, `security_audit`, `security_policy_versions`,
    `security_state`, `skill_package_versions`, `skill_packages`, `tasks`,
    `tool_approvals`, `tool_audit`.
  - `aai-digest`: `agent_runs`, `assistant_conversations`,
    `assistant_proposals`, `comms_channels`, `comms_inbox`,
    `comms_messages`, `companies`, `employees`, `model_usage`,
    `notifications`, `planner_sessions`, `task_status_history`, `tasks`,
    `tool_approvals`.
- Duplicated names exist across crates and are different types:
  `aai_router::ModelRef` and `aai_runtime::ModelRef`;
  `aai_gateway::ProviderKind` and `aai_git::ProviderKind`;
  `aai_runtime::ToolOutput` and `aai_tools::ToolOutput`;
  `aai_org::ModelPolicy` and `aai_workforce::AgentModelPolicy`; `Summariser`
  in `aai-memory` and in `aai-comms`. Import with care and prefer a
  qualified path where both are in scope.

## Storage

- Ids are UUIDv7 text behind a typed wrapper. Timestamps are RFC 3339 UTC
  text with microseconds (`aai_storage::ts`). Structured values are JSON text.
- Runtime-built SQL contains only constants and is wrapped in
  `sqlx::AssertSqlSafe`; every value is bound.
- Mutations that must be atomic use one transaction. Events are published
  after commit.

Details: [../architecture/STORAGE.md](../architecture/STORAGE.md).

### Migrations

- A schema change is a new file in
  [crates/aai-storage/migrations/](../../crates/aai-storage/migrations/),
  named `NNNN_<owner>.sql`.
- **An applied migration is never edited.** The migrator stores a checksum.
- **Numbers are reserved per crate** by the lead before work starts, so that
  parallel work does not collide. The assignments observed are listed in
  `STORAGE.md`. The reservation list itself is not recorded anywhere in the
  repository; `0013` and `0014` are unaccounted for. Recording reservations
  in a file would remove the guesswork.
- A second migration for the same crate takes a new number (`0003_tasks`,
  then `0015_tasks_ext`).
- New columns must be nullable or have a constant default.
- Tables are prefixed with the owning subsystem in newer migrations
  (`comms_`, `git_`, `bridge_`, `mcp_`, `skill_`, `browser_`, `task_`,
  `tool_`).
- Because reserved numbers are delivered out of order, do not keep a
  development database across pulls.

## File size and structure

`CONTRIBUTING.md`: keep files focused; split by responsibility before a file
becomes a monolith. In practice services are split into a directory of files
by area (`aai-tasks/src/service/`, `aai-comms/src/service/`,
`aai-org/src/`), repositories are separate from services, and large test
modules live in their own file. There is no numeric limit. On 2026-12-17 the
largest source files were around 1,000 lines (`aai-bridge/src/hub.rs`,
`aai-wintest/src/runner.rs`, `aai-tasks/src/progress.rs`); treat that as the
point where a file should be split.

## Events

- Publish after the state change commits, never before.
- The summary is a complete sentence for a person. The payload is for
  programs.
- Ids in payloads use the suffix `_id` (`task_id`, `employee_id`,
  `company_id`, `account_id`).
- Existing payloads are inconsistent in several ways
  ([../architecture/EVENTS.md](../architecture/EVENTS.md)). For new events:
  use `from`/`to` for transitions, plain strings for names, and do not reuse
  a kind for a different entity.

## Dependencies

Every dependency needs a reason; significant ones are recorded in
`docs/research/TECHNOLOGY_DECISIONS.md`. Shared versions live in
`[workspace.dependencies]`.

## How to add a provider

For a service that speaks the OpenAI chat-completions protocol:

1. Add a variant to `ProviderKind` and to `ProviderKind::ALL` in
   [crates/aai-gateway/src/catalog.rs](../../crates/aai-gateway/src/catalog.rs).
2. Add its descriptor: display name, `Protocol::OpenAiChat`, default base
   URL, whether a key is required, whether it is local, and notes shown to
   the user.
3. If its model listing carries prices or capabilities in a non-standard
   shape, extend the parsing in the OpenAI-compatible adapter under
   [crates/aai-gateway/src/providers/](../../crates/aai-gateway/src/providers/).
4. Add a loopback contract test for anything provider-specific in
   [crates/aai-gateway/tests/contract.rs](../../crates/aai-gateway/tests/contract.rs).
5. Add the kind to the desktop's provider presentation if it needs an icon or
   label, and to [../integrations/PROVIDERS.md](../integrations/PROVIDERS.md).

For a new wire protocol: add a `Protocol` variant, implement the provider
trait in a new file under `providers/` (discovery, chat, streaming, error
mapping through `ProviderError::from_http`), register it in the provider
registry, and write contract tests for discovery, chat, streaming, tool calls
and each error class. Do not add a model list or a price table.

Authentication is limited to `AuthMethod::ApiKey` and `AuthMethod::None`. Do
not add session-cookie or client-impersonation access to consumer
subscriptions.

## How to add a tool

1. Implement `aai_tools::Tool` in
   [crates/aai-tools/src/builtin/](../../crates/aai-tools/src/builtin/): a
   `ToolDescriptor` (id `area.verb`, description, JSON input schema,
   permission, base risk, `Effect`, timeout, limits) and the execution.
2. Choose the `Effect` honestly: `Read` may be repeated after a crash,
   `Write` and `External` may not. Choose the base `RiskLevel` from what the
   worst valid call can do.
3. If risk depends on arguments, implement `assess`. It may raise risk or add
   required permissions, never lower them.
4. Resolve every path through the `Workspace` in the context. Mark output
   that originates outside the application as untrusted.
5. Add a permission constant in `descriptor.rs` (`perm`) if none fits, and
   register the tool in `register_builtins`.
6. **Map it for agents:** add the organisation tool id that should grant it
   to `permissions_for` in
   [crates/aai-workforce/src/tools.rs](../../crates/aai-workforce/src/tools.rs),
   and, if a new organisation id is needed, to
   [crates/aai-org/src/tools.rs](../../crates/aai-org/src/tools.rs). A tool
   that no organisation id grants cannot be used by any employee.
7. Tests: permission refused, schema rejected, sandbox escape refused, the
   approval path for the risk level, audit row written. Update the risk
   catalogue test (`risk_catalogue_matches_the_product_spec`) and
   [../agents/TOOLS.md](../agents/TOOLS.md).

## How to add an EventKind

1. Add the variant to `EventKind` in
   [crates/aai-core/src/event.rs](../../crates/aai-core/src/event.rs). It
   serialises as snake_case.
2. Publish it from exactly one crate, after commit. Reuse an existing kind
   only for the same entity and meaning.
3. Document publisher and payload in
   [../architecture/EVENTS.md](../architecture/EVENTS.md).
4. If the owner should be notified, add a case to
   [crates/aai-comms/src/notification/mapping.rs](../../crates/aai-comms/src/notification/mapping.rs)
   and a test in `tests/it/mapping.rs` that uses the payload the real
   publisher sends.
5. Add the kind to `EVENT_KINDS` in
   [apps/desktop/src/lib/api.ts](../../apps/desktop/src/lib/api.ts), which is
   a hand-maintained copy and was already behind when this was written.
6. Adding a variant is a breaking change for any exhaustive `match` on
   `EventKind`; build the whole workspace.
