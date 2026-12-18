# Changelog

No release has been made. Everything below is on `main` (last commit
`4a1bffd`). Entries are grouped by area, oldest first within each group, with
the commit that added them. "Engine only" means committed with tests but not
reachable from the desktop app.

## Unreleased

### Foundation
- Cargo workspace; `aai-core` with typed UUIDv7 ids, error type, event bus,
  risk levels and approval policy; `aai-storage` with SQLite (WAL), embedded
  migrations, durable event log and settings (`635c1bb`).
- `AppCore` composition root with a persisted emergency stop (`4ea838f`).
- `.cargo/config.toml` turns off incremental builds, because per-agent target
  directories filled the disk (`ac90cd5`).

### Model gateway (used by the desktop app)
- Provider-neutral chat API with streaming and tool calls; adapters for the
  OpenAI Chat Completions protocol, Anthropic Messages, Ollama and a
  deterministic mock; 20 provider kinds; several accounts per provider with
  keys in Windows Credential Manager; live model registry with user
  overrides; usage and cost recording; classified failures with account
  health and cooldowns (`4ea838f`).
- Contract tests against local HTTP servers (`4b3151b`).
- Per-account default model, or automatic (`52638d9`, migration `0011`).

### Engine only
- Agent runtime: persistent runs with step checkpoints, progress notes,
  handover reports written before a replacement model is chosen, model
  switching, idempotent tool execution records, crash recovery, 16 agent
  statuses (`52638d9`). Recovery also picks up runs left in Recovering
  (`e5239e8`).
- Model router: explainable candidate scoring, fallback, context fitting,
  measured per-model statistics, routing policies (`f38aa11`).
- Task engine: state machine, dependency graph, evidence-gated completion,
  scheduler, progress from task state (`d3cea64`). Extensions: board columns
  through the state machine, custom columns, atomic claims, milestones and
  roadmap, status history with actor and cause, time from status intervals,
  project pause and resume, dependency override with authority, links,
  saved views, search, period reports, timeline (`54c0609`, migration `0015`).
- Workforce: router-backed model client for the runtime, owner fallback
  order, end-to-end failover tests with scripted providers (`7582c89`);
  dispatcher from task to run to review with one unfinished run per task
  (`3af7550`); organisation adapter and tool registry adapter with per-run
  grants (`59ee383`); owner's default fallback order, employee model policy
  reaching the router, `unbacked_tools` report (`e5239e8`).
- Memory: six-level scoped memory, FTS5 + vector hybrid search, dedupe,
  consolidation, context assembly within a token budget (`e257d0e`).
- Organisation: companies, departments, employees, hierarchy, templates,
  recruitment with no self-granted permissions; communication: channels, task
  discussion, inbox, notifications (`828af7d`). Tool-approval holds map to
  "Approval needed" notifications (`e5239e8`).
- Tool system: registry, permission and approval gatekeeper, audit, workspace
  path sandbox, file, shell, HTTP and toolchain tools (`ac90cd5`).
- Git and GitHub: git CLI wrapper, worktrees, repository policy, GitHub REST
  provider, pull-request modes, issue watcher; tested against local
  repositories and a loopback GitHub stand-in (`738a415`).
- Windows application testing through UI Automation, with a fixture
  application and an evidence store (`54c0609`, migration `0013`).
- Web research: SSRF-safe fetching, extraction, search adapters, research
  sessions with citations (`e5239e8`, migration `0018`).

### Desktop app
- Tauri 2 + React shell with eight live screens: Home, AI Workspace (chat),
  AI Models, AI Accounts, Local AI, Analytics, Activity, Settings; the other
  14 areas show a planned page. Command palette, light and dark themes,
  emergency stop in the title bar (`738a415`).
- Chat turns, conversations, activity paging, usage time series, local server
  probes and preferences in `aai-app` (`738a415`).

### Registered, source not yet committed
- `aai-skills`, `aai-browser`, `aai-analytics`, `aai-backup`, `aai-security`
  (`91db760`; `aai-browser` since filled in), `aai-planner` (`79e1d8c`),
  `aai-toolkit` (`4a1bffd`). Together with `aai-bridge`, `aai-mcp` and
  `aai-automation`, nine workspace members have only a `Cargo.toml` at
  `HEAD`, so a clean checkout of `HEAD` does not build.

### Documentation and tools
- Architecture, security and contributing documents (`4b3151b`); agent
  runtime document (`83660ed`); UI direction brief (`403609e`); documentation
  set under `docs/` (`54c0609`).
- Always-on-top build progress window, `tools/progress-monitor` (`52638d9`).
