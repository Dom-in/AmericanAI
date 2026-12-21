# Architecture overview

AmericanAI is a Rust workspace of small crates plus a Tauri desktop shell. The
domain crates (gateway, router, runtime, tasks, organisation, memory,
communication) each own their rules and their tables and are tested alone;
`aai-workforce` is the one crate where they are joined into "an employee works
on a task". The desktop application currently uses only the gateway part of
that stack.

**Status: mixed.** The table below gives the status of each crate. The most
important fact for a reader: the task -> agent run -> failover -> review path
is **built and tested but not wired into the application**. `aai-app` (the
composition root the desktop uses) depends only on `aai-core`, `aai-storage`
and `aai-gateway`
([crates/aai-app/Cargo.toml](../../crates/aai-app/Cargo.toml)).

Statuses used across these documents:

| Status | Meaning |
|--------|---------|
| Built and tested | Committed (at `738a415`), with tests named in the document |
| Built, not wired | As above, but nothing in `aai-app` or the desktop calls it |
| In progress | Uncommitted and changing; described as seen on 2026-12-17 |
| Planned | No code |

"Tested" means tests exist in the named file. The author of these documents
read the tests but did not execute them; see
[../development/TESTING.md](../development/TESTING.md).

## Crate map

Checked against `git ls-files` and the working tree on 2026-12-17.

| Crate | Responsibility | Status | Document |
|-------|----------------|--------|----------|
| `aai-core` | Typed ids, `CoreError`, `EventBus`/`EventKind`, `RiskLevel`/`ApprovalPolicy` | Built and tested | [EVENTS.md](EVENTS.md), [SECURITY_MODEL.md](SECURITY_MODEL.md) |
| `aai-storage` | SQLite pool, migrations, `EventLog`, `Settings` | Built and tested | [STORAGE.md](STORAGE.md) |
| `aai-gateway` | Provider accounts, credentials, model registry, one request through one account, usage, health | Built and tested; used by the desktop | [MODEL_GATEWAY.md](MODEL_GATEWAY.md), [../integrations/PROVIDERS.md](../integrations/PROVIDERS.md) |
| `aai-router` | Choose account and model, explain the choice, retry and fall back, fit context | Built, not wired | [ROUTER.md](ROUTER.md) |
| `aai-runtime` | Persistent agent runs, checkpoints, handover reports, model switching, tool execution records | Built, not wired | [AGENT_RUNTIME.md](AGENT_RUNTIME.md), [../agents/HANDOVER.md](../agents/HANDOVER.md) |
| `aai-tasks` | Projects, tasks, dependency graph, evidence-gated completion, scheduler, progress | Built, not wired; a large extension is in progress in the working tree | [TASKS.md](TASKS.md) |
| `aai-org` | Companies, departments, employees, hierarchy, templates, recruitment | Built, not wired | [ORGANISATION.md](ORGANISATION.md), [../agents/EMPLOYEES.md](../agents/EMPLOYEES.md) |
| `aai-memory` | Scoped memories, hybrid search, dedupe, consolidation, context assembly, the Knowledge Base | Built, wired | [MEMORY.md](MEMORY.md) |
| `aai-comms` | Channels, messages, task discussion, inbox, owner notifications | Built, not wired | [COMMUNICATION.md](COMMUNICATION.md) |
| `aai-workforce` | `RoutedModels` (runtime's model client over router and gateway), `Dispatcher` (task -> run -> review), `OrgStaff` (employee records), `RegistryTools` (tool registry under per-run grants) | Built, not wired | [WORKFORCE.md](WORKFORCE.md), [FAILOVER.md](FAILOVER.md) |
| `aai-app` | `AppCore`: database, bus, gateway, event persister, emergency stop, chat turns, activity, usage series, local probes, preferences | Built; unit tests inline; used by the desktop | [../user-guide/getting-started.md](../user-guide/getting-started.md) |
| `apps/desktop` | Tauri 2 + React shell over `AppCore` | Built (committed in `738a415`); the only part a user can run | [../user-guide/getting-started.md](../user-guide/getting-started.md) |
| `aai-tools` | Tool registry, gatekeeper, approvals, audit, workspace sandbox, built-in tools | Built and tested; reachable from agent runs through `aai-workforce`; not wired into the application | [../agents/TOOLS.md](../agents/TOOLS.md) |
| `aai-git` | git CLI wrapper, worktrees, repository policy, GitHub provider, PR modes, issue watcher | Built and tested against local git and a loopback GitHub stand-in; not wired | [../integrations/GITHUB.md](../integrations/GITHUB.md) |
| `aai-bridge` | Device identity, pairing, grants, leases, Noise transport, protocol | Built; the application uses pairing and inference | [../bridge/OVERVIEW.md](../bridge/OVERVIEW.md) |
| `aai-mcp` | Model Context Protocol client | In progress | [../integrations/MCP.md](../integrations/MCP.md) |
| `aai-skills` | Skill packages: parse, scan, review, approve, assign | In progress | [../integrations/SKILLS.md](../integrations/SKILLS.md) |
| `aai-automation`, `aai-wintest`, `aai-browser`, `aai-analytics`, `aai-security`, `aai-backup` | See [INDEX.md](INDEX.md) | In progress | none yet |

Committed-state caveat: three commits landed while these documents were
being written (`ac90cd5` tools, `59ee383` workforce adapters, `738a415`
desktop and git). At `738a415`, nine workspace members (`aai-bridge`,
`aai-mcp`, `aai-skills`, `aai-automation`, `aai-wintest`, `aai-browser`,
`aai-analytics`, `aai-security`, `aai-backup`) have only their `Cargo.toml`
tracked; their `src/` directories are untracked, as are migrations `0012` and
`0015` to `0018` and the `aai-tasks` extension. Cargo cannot load a workspace
with a member that has no source, so a clean checkout of `HEAD` is not
expected to build. The working tree does contain the files. This was
determined from `git ls-files`, not by trying a clean checkout.

## The dependency rule

Domain crates do not depend on each other. Where one needs a fact owned by
another, it declares a small trait and a higher layer implements it.

```mermaid
graph TD
  desktop[apps/desktop] --> app[aai-app]
  app --> gateway[aai-gateway]
  workforce[aai-workforce] --> router[aai-router]
  workforce --> runtime[aai-runtime]
  workforce --> tasks[aai-tasks]
  workforce --> org[aai-org]
  workforce --> tools[aai-tools]
  tools --> storage
  workforce --> gateway
  router --> gateway
  runtime --> gateway
  gateway --> storage[aai-storage]
  tasks --> storage
  org --> storage
  memory[aai-memory] --> storage
  comms[aai-comms] --> storage
  storage --> core[aai-core]
```

Points that differ from the diagram in the root `ARCHITECTURE.md`:

- `aai-runtime` depends on `aai-gateway` only for the neutral types
  (`ChatRequest`, `Message`, `ToolSpec`, `CallContext`). It never calls the
  gateway; it calls the `ModelClient` trait.
- `aai-app` does not depend on `aai-workforce` or on any domain crate other
  than the gateway. The crates meet in `aai-workforce`, and nothing constructs
  a `Dispatcher` outside its tests.
- `aai-workforce` also depends on `aai-org` and `aai-tools` (commit
  `59ee383`), which the root diagram does not show.

The seams (trait, where declared, who implements it today):

| Trait | Declared in | Implemented by |
|-------|-------------|----------------|
| `ModelClient` | [aai-runtime/src/model.rs](../../crates/aai-runtime/src/model.rs) | `RoutedModels` in [aai-workforce/src/models.rs](../../crates/aai-workforce/src/models.rs); scripted fakes in runtime tests |
| `ToolExecutor` | [aai-runtime/src/tools.rs](../../crates/aai-runtime/src/tools.rs) | `NoTools`; `RegistryTools` in [aai-workforce/src/tools.rs](../../crates/aai-workforce/src/tools.rs) over `aai_tools::ToolRegistry` |
| `RunPreparer` | [aai-workforce/src/dispatch.rs](../../crates/aai-workforce/src/dispatch.rs) | `RegistryTools` (builds the run's tool grant before each activation) |
| `RunControl` | [aai-runtime/src/engine.rs](../../crates/aai-runtime/src/engine.rs) | Test doubles. Nothing connects it to `AppCore`'s emergency stop |
| `EmployeeDirectory` | [aai-workforce/src/dispatch.rs](../../crates/aai-workforce/src/dispatch.rs) | `OrgStaff` in [aai-workforce/src/org.rs](../../crates/aai-workforce/src/org.rs); test doubles |
| `WorkforceView` | [aai-tasks/src/scheduler.rs](../../crates/aai-tasks/src/scheduler.rs) | `OrgStaff`; test doubles |
| `Directory` | [aai-comms/src/directory.rs](../../crates/aai-comms/src/directory.rs) | Test doubles only |
| `Embedder`, `Summariser` | [aai-memory/src/embed.rs](../../crates/aai-memory/src/embed.rs), [aai-memory/src/maintain.rs](../../crates/aai-memory/src/maintain.rs) | Deterministic local defaults (`HashingEmbedder`, `DeterministicSummariser`) |
| `SecretStore` | [aai-gateway/src/secrets.rs](../../crates/aai-gateway/src/secrets.rs) | `KeyringStore`, `MemorySecretStore` |

## One task, from creation to completion

This is the path exercised by
[crates/aai-workforce/tests/dispatch.rs](../../crates/aai-workforce/tests/dispatch.rs)
against in-memory SQLite and scripted mock providers. It is not reachable from
the desktop application.

```mermaid
sequenceDiagram
  participant O as Caller
  participant T as TaskService
  participant D as Dispatcher
  participant E as Engine
  participant M as RoutedModels
  participant R as Router
  participant G as Gateway
  O->>T: create_task / assign
  O->>D: work_on(task_id)
  D->>T: get_task, transition(InProgress)
  D->>E: start(StartRun) unless an unfinished run exists
  D->>E: run(run_id)
  loop each step
    E->>M: select(needs, estimate, exclude) when no model is serving
    M->>R: explain(RoutingRequest)
    E->>M: call(model, request, ctx)
    M->>G: chat(account, request, ctx)
    G-->>E: response or classified failure
    E->>E: persist message, counters, tool records
  end
  E-->>D: RunReport
  D->>T: complete / record_result + Reviewing / fail / Blocked / Waiting
```

1. `TaskService::create_task` stores the task and publishes `task_created`.
   Its initial status follows its dependencies.
2. `TaskService::assign` sets the assignee.
3. `Dispatcher::work_on(task_id)` refuses finished or unassigned tasks, looks
   for an unfinished run (`open_run`) and either continues it or calls
   `Engine::start`
   ([aai-workforce/src/dispatch.rs](../../crates/aai-workforce/src/dispatch.rs)).
4. `Engine::run` loops: pause check, settle pending tool calls, select a model
   if none is serving, rebuild the request from persisted state, call the
   model, persist the result
   ([aai-runtime/src/engine.rs](../../crates/aai-runtime/src/engine.rs)). A
   model failure leads to a handover report and a switch; see
   [FAILOVER.md](FAILOVER.md).
5. The dispatcher maps how the run ended onto the task:

   | Run ended as | Task becomes |
   |--------------|--------------|
   | `Completed`, task has no acceptance criteria | `Completed` |
   | `Completed`, task has acceptance criteria | result recorded, then `Reviewing` |
   | `Failed` | `Failed` (`FailureCategory::Unknown`) |
   | `Blocked` | `Blocked` with the agent's reason |
   | `WaitingForResources` or `Paused` | `Waiting` |

6. A task in `Reviewing` completes only when someone calls
   `TaskService::complete` with passing evidence for every criterion. Nothing
   in the codebase performs that review automatically.

## Where state lives

| State | Location | Owner |
|-------|----------|-------|
| Everything durable | One SQLite file, `americanai.db`, in the data directory | `aai_storage::Db`; see [STORAGE.md](STORAGE.md) |
| API keys | OS credential store (Windows Credential Manager), service `AmericanAI`, entry `account:<account id>` | `aai_gateway::KeyringStore` |
| Activity history | `events` table | One persister task started by `AppCore` |
| Live events | In-process `EventBus` (tokio broadcast, default capacity 1024) | `aai-core`; see [EVENTS.md](EVENTS.md) |
| Emergency stop | `settings` key `emergency_stop`, mirrored in memory | `AppCore` |
| Routing policies | `settings` key `router.policies` | `aai-router` |
| Runs in flight | `agent_runs`, `run_messages`, `tool_executions`, `handovers` | `aai-runtime` |
| Chat turns in flight | Memory only | `aai-app` |
| Logs | `<data dir>/logs/americanai.<date>.log` | Desktop shell |

The data directory is `%APPDATA%\com.americanai.desktop` unless
`AMERICANAI_DATA_DIR` is set ([apps/desktop/README.md](../../apps/desktop/README.md)).

## Known gaps at this level

- No composition root for agents: nothing builds `Engine`, `Router`,
  `TaskService`, `OrgService`, `MemoryService`, `CommsService` and
  `Dispatcher` together outside test fixtures.
- Tools reach agent runs only where a caller builds the engine with
  `RegistryTools`; today that is one test file
  ([aai-workforce/tests/tools.rs](../../crates/aai-workforce/tests/tools.rs)).
  There is no way to approve a held tool call from the application.
- Memory and communication are not consulted by the runtime or the dispatcher.
- Nothing calls `Engine::recover_interrupted` at application start, and
  nothing calls `Router::record_task_outcome`, outside tests.
- The emergency stop held by `AppCore` gates chat turns only. It is not
  connected to `RunControl`. `RegistryTools::new` accepts an
  `Arc<AtomicBool>` stop flag for tools, but no code passes `AppCore`'s.
