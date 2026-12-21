# AmericanAI Architecture

AmericanAI is an AI operating system: models supply intelligence, agents are
persistent employees, companies are organisations, projects are objectives,
tasks are the unit of work, and AmericanAI is the infrastructure connecting
them.

This document is the short map. Each subsystem has its own document under
[docs/architecture/](docs/architecture/INDEX.md), written from the code.
Status as of the working tree on 2026-12-18. Crates added in December 2026
(marked *new*) are not committed yet.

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

All 49 workspace crates. The class decides what a crate may depend on (see
[Dependency rule](#dependency-rule)). Status: **In the app** (the desktop app
uses it), **uncommitted screen** (works in a build of the working tree),
**Commands only** (app commands exist, no screen), **not connected** (its app
commands answer "not connected yet"), **Built, not wired** (has tests;
`aai-app` does not use it).

| Crate | Class | Purpose | Status | Document |
|-------|-------|---------|--------|----------|
| `aai-core` | Foundation | Typed UUIDv7 ids, `CoreError`, event bus, `RiskLevel` and `ApprovalPolicy` | In the app | [EVENTS.md](docs/architecture/EVENTS.md) |
| `aai-storage` | Foundation | SQLite pool (WAL, sqlx), embedded migrations, event log, settings | In the app | [STORAGE.md](docs/architecture/STORAGE.md) |
| `aai-gateway` | Foundation | Provider-neutral model API, 45 provider kinds with per-provider profiles, accounts, OS key store, registry, usage, health | In the app | [MODEL_GATEWAY.md](docs/architecture/MODEL_GATEWAY.md) |
| `aai-security` | Foundation | `Actor` and human checks, local users and roles, authorisation, hash-chained audit trail, standing approvals (grants) | In the app (approvals, audit); grants not wired | [SECURITY_MODEL.md](docs/architecture/SECURITY_MODEL.md) |
| `aai-oauth` | Foundation | Browser sign-in building blocks: PKCE, state, a one-shot 127.0.0.1 return address, the system browser | Wired (ChatGPT and MCP sign-in) | [lib.rs](crates/aai-oauth/src/lib.rs) |
| `aai-tools` | Domain | Tool registry, permission and approval gatekeeper, workspace path check, file, shell, HTTP and toolchain tools | In the app (employee runs) | [docs/agents/TOOLS.md](docs/agents/TOOLS.md) |
| `aai-router` | Domain | Account and model selection with explanations, retry, fallback chains, context fitting, stats, policies | In the app (chat and runs); fallback chains not wired | [ROUTER.md](docs/architecture/ROUTER.md) |
| `aai-tasks` | Domain | Projects, tasks, dependency graph, evidence-gated completion, scheduler, board, milestones, history, time, pause, search | In the app | [TASKS.md](docs/architecture/TASKS.md) |
| `aai-org` | Domain | Companies, departments, employees, templates (AmericasM included), recruitment, scoped pause, wake and quiet-run rules | In the app; pause not checked by runs | [ORGANISATION.md](docs/architecture/ORGANISATION.md) |
| `aai-memory` | Domain | Scoped memory, FTS5 + vector search, dedupe, consolidation, context assembly, lessons | Partly wired (lessons reach runs) | [MEMORY.md](docs/architecture/MEMORY.md) |
| `aai-comms` | Domain | Channels, messages, task discussion, inbox, notifications | In the app (notifications); channels not wired | [COMMUNICATION.md](docs/architecture/COMMUNICATION.md) |
| `aai-git` | Domain | git CLI wrapper with hardened config, worktrees, repository policy, GitHub REST, PR modes, issue watcher | Used by employee tools; no screen | [GITHUB.md](docs/integrations/GITHUB.md) |
| `aai-browser` | Domain | Guarded web fetching, search, extraction, research sessions with citations | Used by employee tools; no screen | [README](crates/aai-browser/README.md) |
| `aai-wintest` | Domain | Testing a running Windows app through UI Automation, capture, evidence store | Built, not wired | [lib.rs](crates/aai-wintest/src/lib.rs) |
| `aai-mcp` | Domain | Model Context Protocol client under AmericanAI's permission rules | In the app (uncommitted screen) | [MCP.md](docs/integrations/MCP.md) |
| `aai-automation` | Domain | Schedules, triggers, conditional workflows, run history, health | In the app (uncommitted screen) | [HEALTH_WIRING.md](crates/aai-automation/HEALTH_WIRING.md) |
| `aai-analytics` | Domain | Reports computed from recorded data | In the app (uncommitted Reports screen) | [README](crates/aai-analytics/README.md) |
| `aai-backup` | Domain | Backup, restore and company export archives | In the app (uncommitted Backups screen) | none |
| `aai-planner` | Domain | Objective to project plan, tasks and delegation (CEO planning) | In the app | none |
| `aai-bridge` | Domain | Pairing, device identity, grants, leases, encrypted transport between computers | Built, not wired | [OVERVIEW.md](docs/bridge/OVERVIEW.md) |
| `aai-budget` | Domain (*new*) | Spending caps per company and employee, a gate before model calls | Commands only; not enforced | [README](crates/aai-budget/README.md) |
| `aai-undo` | Domain (*new*) | Snapshots before employee file writes, change list, restore | Commands only; no snapshots taken yet | [README](crates/aai-undo/README.md) |
| `aai-digest` | Domain (*new*) | What needs the owner's attention, waiting-on-you badges, Today summary | Commands only; no screen | [README](crates/aai-digest/README.md) |
| `aai-models` | Domain (*new*) | Model catalogue: discovered and manual models, capabilities, prices, access tiers | Commands only; screen not routed | [WIRING.md](crates/aai-models/WIRING.md) |
| `aai-staffing` | Domain (*new*) | Model tiers, position requirements, eligibility, fallback-chain proposals | Partly wired; wizard not routed | [WIRING.md](crates/aai-staffing/WIRING.md) |
| `aai-jobs` | Domain (*new*) | Job profiles (Researcher, Reverse Engineer, ...), matching work to jobs, hire proposals | Partly wired; hiring not connected | [WIRING.md](crates/aai-jobs/WIRING.md) |
| `aai-notify` | Domain (*new*) | Which waiting-on-you items raise a desktop toast, and the taskbar badge | Built, not wired | [WIRING.md](crates/aai-notify/WIRING.md) |
| `aai-ownerlink` | Domain (*new*) | Optional Telegram owner channel: notices, allow-once or deny, emergency stop | Built, not wired | [WIRING.md](crates/aai-ownerlink/WIRING.md) |
| `aai-presence` | Domain (*new*) | Discord Rich Presence with privacy settings | Built, not wired | [WIRING.md](crates/aai-presence/WIRING.md) |
| `aai-context` | Domain (*new*) | Token saving: output truncation, history compaction, schema trimming, cache plans (pure functions) | Built, not wired | [WIRING.md](crates/aai-context/WIRING.md) |
| `aai-voice` | Domain (*new*) | The microphone and loudspeaker, speech to text and text to speech on this computer in a worker process, checked model downloads | In the app | [lib.rs](crates/aai-voice/src/lib.rs) |
| `aai-runtime` | Tool | Persistent agent runs, checkpoints, handovers, model switching, idempotent tool records, recovery | In the app | [AGENT_RUNTIME.md](docs/architecture/AGENT_RUNTIME.md) |
| `aai-skills` | Tool | Skill packages: parse, scan, review, approve, assign; 15 built-in skills; proposals and curator | In the app (uncommitted screen) | [SKILLS.md](docs/integrations/SKILLS.md) |
| `aai-retools` | Tool (*new*) | Read-only reverse-engineering tools: file id, PE/ELF/Mach-O headers, strings, entropy, diff | Registered as employee tools | [WIRING.md](crates/aai-retools/WIRING.md) |
| `aai-codeindex` | Tool (*new*) | Code navigation: symbol index, repo map, outlines, bounded grep (read-only) | Built, not wired | [WIRING.md](crates/aai-codeindex/WIRING.md) |
| `aai-researchkit` | Tool (*new*) | Research notebook per task: sources, quotes, claims, citation lint | Built, not wired | [WIRING.md](crates/aai-researchkit/WIRING.md) |
| `aai-extagent` | Tool (*new*) | Runs a vendor's own coding CLI (Claude Code, Antigravity, Copilot CLI, ...) in a worktree | Built, not wired | [WIRING.md](crates/aai-extagent/WIRING.md) |
| `aai-checkup` | Adapter (*new*) | Check-my-setup scanner with findings and safe fixes | Run command only; fixes not connected | [README](crates/aai-checkup/README.md) |
| `aai-bundle` | Adapter (*new*) | Company export and import as versioned JSON (preview, then apply) | Commands only; no screen | [README](crates/aai-bundle/README.md) |
| `aai-runreport` | Adapter (*new*) | Fact-based report of what a finished or stopped run did | In `AppCore`; not called at run end | [README](crates/aai-runreport/README.md) |
| `aai-reposync` | Adapter (*new*) | Keeps work branches, worktrees and PRs up to date with the base branch | Commands not connected | [WIRING.md](crates/aai-reposync/WIRING.md) |
| `aai-ciwatch` | Adapter (*new*) | Failed GitHub Actions checks on an agent's PR become one fix task | Commands not connected | [WIRING.md](crates/aai-ciwatch/WIRING.md) |
| `aai-projectkit` | Adapter (*new*) | How a repository is built and tested, its rules, missing-tool install under approval | Built, not wired | [WIRING.md](crates/aai-projectkit/WIRING.md) |
| `aai-workforce` | Composition | Where domain crates meet: `RoutedModels`, `Dispatcher`, `Worker`, organisation and tool adapters | In the app | [WORKFORCE.md](docs/architecture/WORKFORCE.md), [FAILOVER.md](docs/architecture/FAILOVER.md) |
| `aai-toolkit` | Composition | Employee tools over git, web research, memory, tasks and messaging | In the app (employee runs) | [README](crates/aai-toolkit/README.md) |
| `aai-assistant` | Composition | Main assistant: delegates the owner's requests to companies, proposals, clarifications | In the app (uncommitted screen) | [PROPOSALS_WIRING.md](crates/aai-assistant/PROPOSALS_WIRING.md) |
| `aai-app` | App | `AppCore`, the composition root the desktop app uses | In the app | below |
| `aai-e2e` | Test (*new*) | End-to-end scenarios through `AppCore`'s public API | Test only | none |
| `aai-proptests` | Test (*new*) | Property tests for code that reads untrusted input | Test only | [README](crates/aai-proptests/README.md) |
| `apps/desktop` | outside the workspace | Tauri 2 + React + TypeScript shell over `AppCore` | The part a user runs | [apps/desktop/README.md](apps/desktop/README.md) |

## Dependency rule

Every crate has a class. A crate may depend only on the classes its row
allows. Where a crate needs a fact owned by a crate it may not depend on, it
declares a small trait and a higher crate implements it.

| Class | Crates | May depend on |
|---|---|---|
| Foundation | `aai-core`, `aai-storage`, `aai-gateway`, `aai-security`, `aai-oauth` | Foundation crates only |
| Domain | `aai-tools`, `aai-router`, `aai-tasks`, `aai-org`, `aai-memory`, `aai-comms`, `aai-git`, `aai-browser`, `aai-wintest`, `aai-mcp`, `aai-automation`, `aai-analytics`, `aai-backup`, `aai-planner`, `aai-bridge`; new: `aai-budget`, `aai-undo`, `aai-digest`, `aai-models`, `aai-staffing`, `aai-jobs`, `aai-notify`, `aai-ownerlink`, `aai-presence`, `aai-context`, `aai-voice` | Foundation |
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
On 2026-12-18 `check-deps.py` reports 47 crates and 0 violations.

```
apps/desktop (src-tauri, outside the workspace)
      |
   aai-app ----------------------------+
      |                                |
 aai-workforce     aai-toolkit         aai-comms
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

`AppCore` ([crates/aai-app/src/lib.rs](crates/aai-app/src/lib.rs)) holds the
database, the event bus and the gateway, runs the event-log persister and
holds the emergency stop. `AppCore::assemble` builds `OrgService`,
`TaskService`, `Router`, the `ToolRegistry` (built-in, workforce and
reverse-engineering tools), the runtime `Engine` over `RoutedModels` and
`RegistryTools`, the `Dispatcher`, the background `Worker`, notifications,
planning, the main assistant, automations, MCP, skills, backups and
analytics, all sharing one emergency-stop flag. Modules such as `work.rs`
(start, stop, resume and recover task work; reviews; held tool calls) and
`views.rs` (read models for the screens) back the desktop commands.

Since December 2026 it also builds the model catalogue, staffing, job
profiles, budgets, undo, the digest and company bundles. The runtime hooks
for those (budget gate before a model call, grant check before a tool call,
pause check in the worker, undo snapshot before a write, run report at the
end of a run) are not in place yet; see [TASKLIST.md](TASKLIST.md).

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

- **Desktop chat**: `AppCore` -> `Router::chat_stream` with the chosen
  account first; a limited account falls back to the next one.
- **Agent runs**: `Engine` -> `ModelClient` (`RoutedModels`) ->
  `Router` -> `Gateway`. On a rate limit, quota exhaustion or outage the
  runtime writes a handover report, the router picks a replacement in the
  owner's fallback order, and the run continues from its checkpoint. Walked
  through in [docs/architecture/FAILOVER.md](docs/architecture/FAILOVER.md);
  tested in `crates/aai-runtime/tests/switching.rs` and
  `crates/aai-workforce/tests/failover.rs` with scripted providers.

## Desktop (`apps/desktop`)

Tauri 2 with a React and TypeScript front end. Tauri commands
(`src-tauri/commands.list`) are thin wrappers over `AppCore`. Bus events are
forwarded to the webview so views update without polling. No command
returns a secret. Commands for features that are built but not connected
return the error code `not_connected`. The UI is translated into eight
languages (`src/lib/i18n`); backend errors carry stable codes that the UI
translates ([docs/i18n/ERROR_CODES.md](docs/i18n/ERROR_CODES.md)). The
in-app updater uses `tauri-plugin-updater` behind four app commands
([RELEASE.md](docs/development/RELEASE.md)). `src-tauri` is excluded from the
root workspace and has its own lock file.

## Planned

- Bridge listener in the application (crate built, no listener).
- PostgreSQL backend.
- OAuth sign-in only where a provider officially supports it.
- Code signing (not set up by the owner's choice; installers are unsigned).

## Testing strategy

- Unit tests beside the code; integration tests in each crate's `tests/`.
- Contract tests run provider adapters against local HTTP servers that speak
  each wire format.
- The mock provider drives routing, failover and agent tests at zero cost.
- In-memory SQLite gives every test a private database.
- `aai-wintest` tests drive a real fixture application on Windows.
- `scripts/check.ps1` runs format, lint, Rust tests and desktop checks.
  Details: [docs/development/TESTING.md](docs/development/TESTING.md).
