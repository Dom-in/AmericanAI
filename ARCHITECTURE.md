# AmericanAI Architecture

AmericanAI is an AI operating system: models supply intelligence, agents are
persistent employees, companies are organisations, projects are objectives,
tasks are the unit of work, and AmericanAI is the infrastructure connecting them.

This document describes the system as it is built and the shape it is growing
into. Sections marked **(planned)** describe design intent, not shipped code.
[TASKLIST.md](TASKLIST.md) is the source of truth for what is complete.

## Principles that shape the code

1. **Provider independence.** Conversations, tasks and memory are stored in a
   provider-neutral format owned by AmericanAI. A provider is a wire adapter.
   Moving a task from one vendor to another is a re-encode, not a restart.
2. **Employees are records, not processes.** An employee is a row plus memory.
   Nothing runs while an employee has no work. Activation is event-driven, so
   an organisation of hundreds costs nothing at idle.
3. **Work is evidence-gated.** A task with acceptance criteria cannot be marked
   complete without passing evidence for each criterion. Progress is computed
   from task state, never reported by a model.
4. **Policy is enforced outside the model.** Permissions, approvals, spending
   limits and the emergency stop are ordinary code. Model output can request
   an action; it cannot authorise one.
5. **Honest data.** Capabilities are yes / no / unknown. Prices come from the
   provider or the user, otherwise cost is recorded as unknown. Nothing is
   invented to fill a dashboard.

## Layout

```
crates/
  aai-core      ids, errors, event bus, risk levels and approval policy
  aai-storage   SQLite pool, migrations, durable event log, settings
  aai-gateway   Universal Model Gateway: providers, accounts, registry, usage, health
  aai-router    Intelligent Model Router: selection, fallback, context fitting, stats
  aai-org       Companies, departments, employees, hierarchy, recruitment
  aai-tasks     Projects, tasks, dependency graph, scheduler, progress
  aai-app       Composition root (AppCore) used by desktop, Bridge and tests
apps/
  desktop       Tauri 2 + React + TypeScript desktop application
docs/           Research, architecture, guides
```

Planned crates: `aai-runtime` (agent execution loop), `aai-tools` (tool
registry and sandbox), `aai-memory` (knowledge and retrieval), `aai-comms`
(messaging), `aai-bridge` (multi-machine service), `aai-git` (repositories).

### Dependency rule

Dependencies point one way:

```
desktop / bridge
      |
   aai-app  ------------------------------+
      |                                   |
 aai-router   aai-org   aai-tasks   (aai-runtime, aai-tools, ...)
      |           \        /
 aai-gateway       \      /
      |             \    /
      +--------- aai-storage
                     |
                 aai-core
```

Domain crates do not depend on each other. Where one needs facts from another
(the scheduler needs employee skills), it defines a small trait and `aai-app`
implements it. This keeps each subsystem testable alone and replaceable.

## Core (`aai-core`)

- **Typed ids**: `CompanyId`, `EmployeeId`, `TaskId` and so on wrap UUIDv7.
  They sort by creation time and cannot be confused with one another.
- **Event bus**: a bounded tokio broadcast channel. Publishing never blocks.
  `aai-app` runs the single subscriber that writes every event to the durable
  log, which is the audit trail and the activity feed.
- **Policy**: `RiskLevel` (low, medium, high, critical) and `ApprovalPolicy`
  decide allow / require approval / deny. Critical actions always need a
  human. The emergency stop denies everything.

## Storage (`aai-storage`)

SQLite in WAL mode through sqlx, with migrations embedded in the binary. Ids
are TEXT UUIDv7, timestamps RFC 3339 UTC. Structured fields are JSON columns
owned by Rust types. Each domain crate owns its repositories. See
[docs/architecture/DATABASE.md](docs/architecture/DATABASE.md).

PostgreSQL for shared, multi-user deployments is planned behind the same
repository interfaces.

## Model Gateway (`aai-gateway`)

Every model request passes through `Gateway`. Agents never hold credentials or
speak a provider protocol. See
[docs/architecture/MODEL_GATEWAY.md](docs/architecture/MODEL_GATEWAY.md).

- **Neutral types**: `ChatRequest`, `Message`, `ContentPart` (text, image,
  tool call, tool result), `ChatResponse`, `StreamEvent`.
- **Adapters**: OpenAI Chat Completions (also used for Gemini, xAI, DeepSeek,
  Mistral, OpenRouter, Together, Fireworks, Groq, Perplexity, Cohere, Hugging
  Face, LM Studio, llama.cpp, LocalAI, vLLM and custom endpoints), Anthropic
  Messages, Ollama (native discovery and model management), and a
  deterministic mock.
- **Accounts**: many per provider, with priority, group, monthly limit and
  health. API keys are held in Windows Credential Manager.
- **Registry**: models are discovered live from each account. User overrides
  are layered on top and survive rediscovery.
- **Usage**: one row per request with tokens, latency, outcome and cost.
- **Health**: failures are classified (transient, account unavailable, model
  incompatible, fatal). Rate limits and outages set a cooldown so a known-bad
  account is not hammered.

## Model Router (`aai-router`)

Chooses the account and model for each request from requirements
(capabilities, context size), intent (complexity, objective), preferences,
cost limits, account health and measured history, then executes with retry
and fallback. Each decision carries a score breakdown so the UI can explain
it. When the fallback model has a smaller context window, the request is
fitted without dropping the instructions or splitting tool call pairs.

## Organisation (`aai-org`)

Companies, departments and employees with a validated hierarchy (one CEO, no
cycles in the management chain), employment states, matrix reporting, company
templates and the recruitment engine. Recruitment is deterministic policy
code: a model may propose a role, but limits, authority and the rule that
nobody grants permissions they do not hold are enforced here.

## Tasks (`aai-tasks`)

Projects and tasks with an explicit state machine, a dependency graph with
cycle detection, automatic readiness promotion, evidence-gated completion, a
scheduler that matches ready tasks to available employees, and progress
computed from task state.

## Agent runtime (planned, Phase 4)

An activation is one bounded run of one employee on one task:

1. An event (task assigned, message received, schedule fired) enqueues an
   activation in a persistent queue.
2. A worker claims it, subject to concurrency and resource limits.
3. The context assembler builds the prompt from the employee profile, the
   task, relevant memory and recent communication, within a token budget.
4. The loop calls the router, executes requested tools through the tool
   registry (permission and approval checks happen there), and repeats within
   hard limits on steps, time and spend.
5. The result, evidence and usage are stored; events notify the manager.

State is persisted after every step so a crash or restart resumes the run.

## Bridge (planned, Phase 8)

A headless service embedding `AppCore`, joined to the main installation over
an authenticated, encrypted transport. It registers its hardware, local models
and toolchains, accepts task leases, and reports results. Leases with fencing
tokens prevent duplicate execution after a disconnect.

## Desktop (`apps/desktop`)

Tauri 2 with a React and TypeScript front end. Tauri commands are thin
wrappers over `AppCore`. Bus events are forwarded to the webview so views
update live without polling. Secrets are write-only from the UI.

## Testing strategy

- Unit tests beside the code for pure logic.
- Contract tests run provider adapters against local HTTP servers that speak
  each wire format.
- The mock provider drives routing, fallback and agent tests deterministically
  at zero cost.
- In-memory SQLite gives every test a private database.
