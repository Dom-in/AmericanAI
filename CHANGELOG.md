# Changelog

No release has been made. Everything below is on `main` (last commit
`85b79a7`). Entries are grouped by area, oldest first within each group, with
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

### Engine only (added 2026-12-18)
- Multi-computer Bridge: pairing by one-time code, encrypted transport, task
  leases, remote models, reconnection (`22741c5`, migration `0012`).
- Automations: schedules, event triggers, conditional workflows, webhooks,
  run history (`22741c5`, migration `0014`).
- MCP client so MCP servers' tools can be registered (`22741c5`, `0016`).
- Skills packages with verification and permission review (`22741c5`, `0017`).
- Analytics: cost, performance and workforce reports from recorded data
  (`22741c5`, `0019`).
- Backup, restore and export (`22741c5`, `0020`).
- Security: users, roles, sessions, hash-chained audit trail (`22741c5`,
  `0021`); approvals only by a human actor, OS-backed key provider,
  credential-shaped redaction (`1ed16bc`); audit appends never lost under
  contention, with visible gap markers (`85b79a7`).
- CEO planning: objective to reviewable plan to approval to tasks
  (`22741c5`, `0022`).
- Agent toolkit: 30 employee tools for git, web research, memory, tasks and
  messages (`22741c5`); wired into the workforce with per-company git
  worktrees and role-based permissions (`9e6f0ee`).
- Workforce background `Worker`: runs assigned tasks within a concurrency
  limit, resumes interrupted runs, backs off on waiting work (`22741c5`).

### Company and task boundaries
- Task discussions belong to the task's company; other companies' employees
  cannot read, post, be mentioned into or search them (`a11175d`).
- Only the assignee or responsible manager may change a task's result,
  status, links or spec; results merge and never drop reviewer evidence
  (`a11175d`, `e75a0b5`).
- Deleting a company, task or employee removes its channels, notifications
  and memories (migrations `0023`, `0024`).
- Notifications and timelines name people and reasons instead of ids and
  codes (`85b79a7`).

### Desktop app (2026-12-18)
- Companies (from templates), org chart, employees (hire, suspend, retire,
  move), task list and detail, task board with drag moves, agents and run
  transcripts, reviews, tool approvals, notifications bell, status bar
  counts: 15 live screens (`ecd50ea`).
- Approvals decided through `aai-security` by the owner session; employees
  and the system are refused; emergency stop audited (`ecd50ea`).
- Chat goes through the router; startup recovery of interrupted work;
  waiting runs resume when an account recovers (`ecd50ea`).

### Documentation and tools
- Architecture, security and contributing documents (`4b3151b`); agent
  runtime document (`83660ed`); UI direction brief (`403609e`); documentation
  set under `docs/` (`54c0609`).
- Always-on-top build progress window, `tools/progress-monitor` (`52638d9`).
