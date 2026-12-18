# AmericanAI Architecture

AmericanAI is an AI operating system: models supply intelligence, agents are
persistent employees, companies are organisations, projects are objectives,
tasks are the unit of work, and AmericanAI is the infrastructure connecting
them.

This document is the short map. Each subsystem has its own document under
[docs/architecture/](docs/architecture/INDEX.md), written from the code.
Status words used here: **Built** (committed, with tests), **Built, not
wired** (as Built, but the desktop app does not use it), **In progress**
(uncommitted source in the working tree), **Planned** (no code).
Status as of commit `4a1bffd` plus the working tree on 2026-12-18.

## Principles that shape the code

1. **Provider independence.** Conversations, runs and memory are stored in a
   provider-neutral format owned by AmericanAI. A provider is a wire adapter.
   Moving a run from one vendor to another is a re-encode, not a restart.
2. **Employees are records, not processes.** An employee is a row plus memory.
   Nothing runs while an employee has no work.
3. **Work is evidence-gated.** A task with acceptance criteria cannot be marked
   complete without passing evidence for each criterion. Progress is computed
   from task state, never reported by a model.
4. **Policy is enforced outside the model.** Permissions, approvals and the
   emergency stop are ordinary code. Model output can request an action; it
   cannot authorise one. See [SECURITY.md](SECURITY.md) for how far this holds
   today.
5. **Honest data.** Capabilities are yes / no / unknown. Prices come from the
   provider or the user, otherwise cost is recorded as unknown.

## Crates

| Crate | Responsibility | Status | Document |
|-------|----------------|--------|----------|
| `aai-core` | Typed UUIDv7 ids, `CoreError`, event bus, `RiskLevel` and `ApprovalPolicy` | Built | [EVENTS.md](docs/architecture/EVENTS.md) |
| `aai-storage` | SQLite pool (WAL, sqlx), embedded migrations, event log, settings | Built | [STORAGE.md](docs/architecture/STORAGE.md) |
| `aai-gateway` | Provider-neutral model API, 20 provider kinds, accounts, credentials, registry, usage, health | Built; used by the desktop app | [MODEL_GATEWAY.md](docs/architecture/MODEL_GATEWAY.md) |
| `aai-router` | Account and model selection with explanations, retry, fallback, context fitting, stats, policies | Built, not wired | [ROUTER.md](docs/architecture/ROUTER.md) |
| `aai-runtime` | Persistent agent runs, checkpoints, handovers, model switching, idempotent tool records, recovery | Built, not wired | [AGENT_RUNTIME.md](docs/architecture/AGENT_RUNTIME.md) |
| `aai-tasks` | Projects, tasks, dependency graph, evidence-gated completion, scheduler, board, milestones, history, time, pause, claims, saved views, reports | Built, not wired | [TASKS.md](docs/architecture/TASKS.md) |
| `aai-org` | Companies, departments, employees, hierarchy, templates, recruitment | Built, not wired | [ORGANISATION.md](docs/architecture/ORGANISATION.md) |
| `aai-tools` | Tool registry, permission and approval gatekeeper, audit, workspace path sandbox, built-in tools | Built, not wired | [docs/agents/TOOLS.md](docs/agents/TOOLS.md) |
| `aai-memory` | Scoped memory, FTS5 + vector hybrid search, dedupe, consolidation, context assembly | Built, not wired | [MEMORY.md](docs/architecture/MEMORY.md) |
| `aai-comms` | Channels, messages, task discussion, inbox, notifications | Built, not wired | [COMMUNICATION.md](docs/architecture/COMMUNICATION.md) |
| `aai-git` | git CLI wrapper, worktrees, repository policy, GitHub REST, PR modes, issue watcher | Built, not wired | [docs/integrations/GITHUB.md](docs/integrations/GITHUB.md) |
| `aai-browser` | Guarded web fetching, search adapters, extraction, research sessions with citations | Built, not wired | [crates/aai-browser/README.md](crates/aai-browser/README.md) |
| `aai-wintest` | Testing a running Windows app through UI Automation, capture, monitoring, evidence store | Built, not wired | [crates/aai-wintest/src/lib.rs](crates/aai-wintest/src/lib.rs) |
| `aai-workforce` | Where domain crates meet: `RoutedModels`, `Dispatcher`, `OrgStaff`, `RegistryTools` | Built, not wired; background `worker` in progress | [WORKFORCE.md](docs/architecture/WORKFORCE.md), [FAILOVER.md](docs/architecture/FAILOVER.md) |
| `aai-app` | `AppCore`, the composition root used by the desktop app | Built (gateway part); agent composition in progress | below |
| `aai-bridge` | Pairing, device identity, grants, leases, encrypted transport | In progress | [docs/bridge/OVERVIEW.md](docs/bridge/OVERVIEW.md) |
| `aai-mcp` | Model Context Protocol client | In progress | [docs/integrations/MCP.md](docs/integrations/MCP.md) |
| `aai-skills` | Skill packages: parse, scan, review, approve, assign | In progress | [docs/integrations/SKILLS.md](docs/integrations/SKILLS.md) |
| `aai-automation` | Schedules, triggers, conditional workflows, run history | In progress | none |
| `aai-analytics` | Reports computed from recorded data | In progress | none |
| `aai-security` | Local users and roles, app lock, authorisation, audit trail | In progress | none |
| `aai-backup` | Backup, restore and export archives | In progress | none |
| `aai-planner` | Objective to project plan, tasks and delegation | In progress (`lib.rs` is still a stub) | none |
| `aai-toolkit` | Agent tools over git, browser, memory, tasks and comms | In progress (`lib.rs` is still a stub) | none |
| `apps/desktop` | Tauri 2 + React + TypeScript shell over `AppCore` | Built; the only part a user runs | [apps/desktop/README.md](apps/desktop/README.md) |

"In progress" crates are workspace members whose source is not committed; at
`HEAD` a clean checkout does not load as a workspace (see [README.md](README.md)).

## Dependency rule

Every crate has a class. A crate may depend only on the classes its row
allows. Where a crate needs a fact owned by a crate it may not depend on, it
declares a small trait and a higher crate implements it.

| Class | Crates | May depend on |
|---|---|---|
| Foundation | `aai-core`, `aai-storage`, `aai-gateway`, `aai-security` | Foundation crates only |
| Domain | `aai-tools`, `aai-router`, `aai-tasks`, `aai-org`, `aai-memory`, `aai-comms`, `aai-git`, `aai-browser`, `aai-wintest`, `aai-mcp`, `aai-automation`, `aai-analytics`, `aai-backup`, `aai-planner`, `aai-bridge`; new: `aai-budget`, `aai-undo`, `aai-digest`, `aai-models`, `aai-staffing`, `aai-jobs`, `aai-notify`, `aai-ownerlink`, `aai-presence`, `aai-context` | Foundation |
| Tool | `aai-runtime`, `aai-skills`; new: `aai-retools`, `aai-codeindex`, `aai-researchkit`, `aai-extagent` | Foundation and `aai-tools` |
| Adapter | `aai-checkup`, `aai-bundle`, `aai-runreport`, `aai-reposync`, `aai-ciwatch`, `aai-projectkit` | Foundation, and the domain and tool crates they adapt. Never `aai-app`, a composition crate or another adapter |
| Composition | `aai-workforce`, `aai-toolkit`, `aai-assistant` | Anything except `aai-app` and test crates |
| App | `aai-app` | Anything except test crates |
| Test | `aai-e2e`, `aai-proptests` | Anything (dev-dependencies); nothing depends on them |

`aai-security` is a foundation crate because it defines `Actor` and the
human checks every crate must use. A tool crate builds on `aai-tools`: it
implements `aai_tools::Tool`, runs processes through it, or uses its fence
helpers.

Further rules:

- **New crates** (those in [NEW_CRATES.md](docs/architecture/NEW_CRATES.md))
  never depend on another new crate. They use a trait instead.
- **`aai-ownerlink` and `aai-extagent`** use `aai-gateway` for its
  `SecretStore` trait only.
- **Reading other crates' tables** is forbidden, with one documented,
  read-only exception: `aai-checkup` and `aai-digest`. The tables they read
  are listed in [CONVENTIONS.md](docs/development/CONVENTIONS.md#crate-boundaries).
- Only `[dependencies]` and `[build-dependencies]` are checked;
  dev-dependencies are free.

`python tools/check-deps.py` checks all of this from each `Cargo.toml` and
exits non-zero on a violation. A crate missing from its table also fails, so
a new crate must be given a class here and in the script.

`aai-assistant` connects domains, so it is a composition crate.
Known violation (2026-12-18): `aai-jobs` depends on `aai-org`; it is being
replaced by a trait that `aai-app` implements.

```
apps/desktop (src-tauri, outside the workspace)
      |
   aai-app ----------------------------+
      |                                |
 aai-workforce     aai-toolkit (wip)   aai-comms
  |  |  |  |  |       ...
  |  |  |  |  +-- aai-tools
  |  |  |  +----- aai-org
  |  |  +-------- aai-tasks
  |  +----------- aai-runtime --+
  +-------------- aai-router ---+-- aai-gateway
                                         |
 (every domain crate) ---------------- aai-storage
                                         |
                                     aai-core
```

`aai-runtime` uses `aai-gateway` only for its neutral types; it calls models
through its own `ModelClient` trait, which `aai-workforce::RoutedModels`
implements. The full table of seams (trait, declared in, implemented by) is in
[docs/architecture/OVERVIEW.md](docs/architecture/OVERVIEW.md).

## What `aai-app` composes

Committed (`HEAD`, [crates/aai-app/src/lib.rs](crates/aai-app/src/lib.rs)):
`AppCore` holds the database, the event bus and the gateway, runs the single
event-log persister, holds the emergency stop, and provides conversations and
chat turns (calling `Gateway::chat_stream` for the chosen account), activity
paging, usage time series, local server probes and preferences. Its
`Cargo.toml` depends on `aai-core`, `aai-storage` and `aai-gateway` only.

In progress (working tree, being changed by another engineer while this was
written): `AppCore::assemble` also builds `OrgService`, `TaskService`,
`Router`, the `ToolRegistry` with built-in tools, the runtime `Engine` over
`RoutedModels` and `RegistryTools`, the `Dispatcher` and the
`NotificationService`, all sharing one emergency-stop flag. New modules
`work.rs` (start, stop, resume and recover task work; review; approve or
reject held tool calls) and `views.rs` (read models for company, employee,
task and run screens). Chat turns are being moved onto `Router::chat_stream`
with the chosen account pinned first. None of this has a desktop command yet.

## Storage

One SQLite file (`americanai.db`) in the data directory, WAL mode, migrations
embedded in the binary. Ids are TEXT UUIDv7, timestamps RFC 3339 UTC. Each
domain crate owns its tables and repositories; each has a reserved migration
number (table in [CONTRIBUTING.md](CONTRIBUTING.md)). API keys are in Windows
Credential Manager, not in the database. See
[docs/architecture/STORAGE.md](docs/architecture/STORAGE.md).

PostgreSQL for shared deployments is planned; there is no code for it.

## Events

`aai-core::EventBus` is a bounded tokio broadcast channel (default capacity
1024); publishing never blocks. `AppCore` runs one subscriber that writes
every event to the `events` table, which feeds the activity screen. The
persister is lossy: if it lags, events are dropped and an error is logged.
Events are published after the database commit. The catalogue and its known
inconsistencies are in [docs/architecture/EVENTS.md](docs/architecture/EVENTS.md).

## Model path

- **Desktop chat (committed)**: `AppCore` -> `Gateway::chat_stream` on one
  account. No retry on another account.
- **Agent runs (engine only)**: `Engine` -> `ModelClient` (`RoutedModels`) ->
  `Router` -> `Gateway`. On a rate limit, quota exhaustion or outage the
  runtime writes a handover report, the router picks a replacement in the
  owner's fallback order, and the run continues from its checkpoint. Walked
  through in [docs/architecture/FAILOVER.md](docs/architecture/FAILOVER.md);
  tested in `crates/aai-runtime/tests/switching.rs` and
  `crates/aai-workforce/tests/failover.rs` with scripted providers.

## Desktop (`apps/desktop`)

Tauri 2 with a React and TypeScript front end. Tauri commands
(`src-tauri/commands.list`) are thin wrappers over `AppCore` and `Gateway`:
accounts, models, local probes, conversations and chat, usage, activity,
settings, emergency stop, system info. Bus events are forwarded to the
webview so views update without polling. No command returns a secret.
`src-tauri` is excluded from the root workspace and has its own lock file.

## Planned

- Bridge listener in the application (crate in progress, no listener).
- CEO planning loop (`aai-planner` registered, stub).
- Desktop screens for companies, employees, tasks, reviews and approvals.
- PostgreSQL backend, OAuth accounts, installer signing and auto-update.

## Testing strategy

- Unit tests beside the code; integration tests in each crate's `tests/`.
- Contract tests run provider adapters against local HTTP servers that speak
  each wire format.
- The mock provider drives routing, failover and agent tests at zero cost.
- In-memory SQLite gives every test a private database.
- `aai-wintest` tests drive a real fixture application on Windows.
- `scripts/check.ps1` runs format, lint, Rust tests and desktop checks.
  Details: [docs/development/TESTING.md](docs/development/TESTING.md).
