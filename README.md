# AmericanAI

A Windows-first AI operating system for building and running AI companies. You
own the company; AI employees with roles, managers, memory and tools do the
work. Models are interchangeable: when one provider hits a usage limit, work
is meant to move to another without losing progress.

Status: early development. Most of the engine is written and tested on its
own; the desktop application exposes only the model-gateway part of it so far.
[TASKLIST.md](TASKLIST.md) has the status of each item with the tests behind
it; [ROADMAP.md](ROADMAP.md) has the phases.

## What works today

Four levels, used in every root document:

- **Usable in the desktop app**: a user can do it from `apps/desktop`.
- **Engine only**: committed, with tests, but nothing in the desktop app
  calls it.
- **In progress**: source is in the working tree but not committed; it may not
  build.
- **Planned**: no code.

### Usable in the desktop app

The desktop app (Tauri 2 + React, `apps/desktop`) has eight live screens: Home,
AI Workspace (chat), AI Models, AI Accounts, Local AI, Analytics, Activity and
Settings. The other 14 areas in the navigation show a "planned" page.

- Add accounts for 20 provider kinds (Anthropic, OpenAI, Gemini, xAI,
  DeepSeek, Mistral, OpenRouter, Together, Fireworks, Groq, Perplexity, Cohere,
  Hugging Face, Ollama, LM Studio, llama.cpp, LocalAI, vLLM, custom
  OpenAI-compatible endpoints, and an offline mock). Several accounts per
  provider. API keys go to Windows Credential Manager; the UI cannot read them
  back.
- Discover models live from each account, add manual models, set overrides
  and a per-account default model.
- Probe local model servers on this machine.
- Chat with a chosen account and model, with streaming, cancel, and switching
  model or account between turns. In the committed code the chat turn calls
  the gateway directly for the chosen account
  ([crates/aai-app/src/chat.rs](crates/aai-app/src/chat.rs)): **if that
  account is rate-limited or down, the turn fails; there is no automatic
  failover in the app.** A change that routes chat through the router is in
  progress in the working tree.
- Usage and cost by account and model over time, from recorded requests
  (unknown prices are shown as unknown, not as zero).
- The activity feed (the persisted event log).
- A global emergency stop in the title bar. In the app it stops chat turns,
  which are the only model activity the app starts.

The gateway is covered by contract tests against local HTTP servers that speak
each wire format ([crates/aai-gateway/tests/contract.rs](crates/aai-gateway/tests/contract.rs)).
It has not been tested by automated tests against the real provider services.

### Engine only (committed and tested, not reachable from the app)

| Crate | What it does | Tests |
|-------|--------------|-------|
| `aai-router` | Explainable model selection, retry and fallback, context fitting, measured stats, policies | `crates/aai-router/tests/` |
| `aai-runtime` | Persistent agent runs, checkpoints, handover reports, model switching, idempotent tool records, crash recovery | `crates/aai-runtime/tests/switching.rs` |
| `aai-workforce` | Joins runtime, router, gateway, tasks, organisation and tools: an employee works a task, survives a provider limit, and the task lands in review | `crates/aai-workforce/tests/{dispatch,failover,tools,company}.rs` |
| `aai-tasks` | Projects, tasks, dependency graph, evidence-gated completion, scheduler, board, milestones, history, time, pause, claims, saved views, reports | `crates/aai-tasks/tests/` |
| `aai-org` | Companies, departments, employees, hierarchy, templates, recruitment | `crates/aai-org/tests/` |
| `aai-tools` | Tool registry, permission and approval gatekeeper, audit, workspace path sandbox, file/shell/HTTP/toolchain tools | `crates/aai-tools/tests/` |
| `aai-memory` | Six-level scoped memory, FTS5 + vector search, dedupe, consolidation, context assembly | `crates/aai-memory/tests/it/` |
| `aai-comms` | Channels, task discussion, inbox, notifications | `crates/aai-comms/tests/it/` |
| `aai-git` | Local git, worktrees, repository policy, GitHub REST, PR modes, issue watcher (tested against local repos and a loopback GitHub stand-in) | `crates/aai-git/tests/` |
| `aai-browser` | Guarded web fetching, search adapters, extraction, research sessions with citations | `crates/aai-browser/tests/` |
| `aai-wintest` | Drive a running Windows application through UI Automation and record evidence (tested against its own fixture app) | `crates/aai-wintest/tests/fixture_e2e.rs` |

Failover across accounts and providers is tested end to end in
`crates/aai-workforce/tests/failover.rs` with scripted mock providers, never
against a live provider.

### In progress (uncommitted)

- `aai-app` is being extended to compose the agent stack (organisation, tasks,
  router, runtime, tools, dispatcher, notifications) and to add task work,
  review and tool-approval operations. No desktop command calls them yet.
- `aai-workforce` background worker; chat through the router.
- New crates: `aai-bridge`, `aai-mcp`, `aai-skills`, `aai-automation`,
  `aai-analytics`, `aai-security`, `aai-backup`, `aai-planner`,
  `aai-toolkit`.

Known build problem: those nine crates are workspace members, but at `HEAD`
only their `Cargo.toml` is committed. A clean checkout of `HEAD` does not load
as a Cargo workspace (`cargo metadata` fails on the first such member). The
working tree builds only to the extent those crates do.

## Build

Requirements: Windows, Rust 1.100.1 MSVC (pinned in
[rust-toolchain.toml](rust-toolchain.toml)), Node and pnpm for the desktop app,
WebView2.

```
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -Quick   # fmt, tests, desktop checks
cargo test --workspace                                            # Rust tests only, no network or keys
cd apps/desktop; pnpm install; pnpm tauri dev                     # run the app
```

Building the installer: [docs/development/RELEASE.md](docs/development/RELEASE.md).

## Documents

- [docs/architecture/INDEX.md](docs/architecture/INDEX.md): every document, with the status of what it describes
- [ARCHITECTURE.md](ARCHITECTURE.md): crate map and dependency rule
- [docs/architecture/OVERVIEW.md](docs/architecture/OVERVIEW.md): one task end to end, where state lives
- [docs/architecture/AGENT_RUNTIME.md](docs/architecture/AGENT_RUNTIME.md): agent runs, checkpoints, handovers
- [docs/architecture/MODEL_GATEWAY.md](docs/architecture/MODEL_GATEWAY.md): providers and accounts
- [docs/design/UI_DIRECTION.md](docs/design/UI_DIRECTION.md): desktop UI direction
- [SECURITY.md](SECURITY.md), [CONTRIBUTING.md](CONTRIBUTING.md), [CHANGELOG.md](CHANGELOG.md)
- [docs/user-guide/GETTING_STARTED.md](docs/user-guide/GETTING_STARTED.md)
- [docs/research/](docs/research/)

## Progress monitor

`tools/progress-monitor/Start-ProgressMonitor.cmd` opens a small always-on-top
window showing what is being built and what remains.
