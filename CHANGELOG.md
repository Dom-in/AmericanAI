# Changelog

No release has been made. Everything below is committed on `main` (last
commit `804c571`). Work that exists only in the working tree is **not** listed
here; see [TASKLIST.md](TASKLIST.md) for it. "Engine only" means committed
with tests but not reachable from the desktop app. Each entry names the
commit that added it.

## Unreleased

### Added

Foundation and storage
- Cargo workspace; `aai-core` with typed UUIDv7 ids, error type, event bus,
  risk levels and approval policy; `aai-storage` with SQLite (WAL), embedded
  migrations, durable event log and settings (`635c1bb`).
- `AppCore` composition root with a persisted emergency stop (`4ea838f`).
- Database indexes for a busy workforce, with a test that fails if 60 hot
  queries fall back to full scans (`6076b84`, migration `0031`).

Model gateway and routing (used by the desktop app)
- Provider-neutral chat API with streaming and tool calls; adapters for the
  OpenAI Chat Completions protocol, Anthropic Messages, Ollama and a
  deterministic mock; 20 provider kinds; several accounts per provider with
  keys in Windows Credential Manager; live model registry with user
  overrides; usage and cost recording; classified failures with account
  health and cooldowns (`4ea838f`). Contract tests against local HTTP
  servers (`4b3151b`).
- Per-account default model, or automatic (`52638d9`, migration `0011`).
- Model router: explainable candidate scoring, fallback, context fitting,
  measured per-model statistics, routing policies (`f38aa11`).

Engine only
- Agent runtime: persistent runs with step checkpoints, progress notes,
  handover reports written before a replacement model is chosen, model
  switching, idempotent tool execution records, crash recovery (`52638d9`,
  `e5239e8`).
- Task engine: state machine, dependency graph, evidence-gated completion,
  scheduler (`d3cea64`); board columns, atomic claims, milestones, roadmap,
  status history, time from status intervals, project pause, dependency
  override, links, saved views, search, period reports, timeline (`54c0609`).
- Memory: six-level scoped memory, keyword + vector search, dedupe,
  consolidation, context assembly within a token budget (`e257d0e`).
- Organisation (companies, departments, employees, templates, recruitment)
  and communication (channels, task discussion, inbox, notifications)
  (`828af7d`).
- Tool system: registry, permission and approval gatekeeper, audit, workspace
  path check, file, shell, HTTP and toolchain tools (`ac90cd5`).
- Git and GitHub: git CLI wrapper, worktrees, repository policy, GitHub REST
  provider, pull-request modes, issue watcher (`738a415`).
- Windows application testing through UI Automation (`54c0609`).
- Web research with safe fetching and citations (`e5239e8`).
- Workforce: router-backed model client, owner fallback order, dispatcher
  from task to run to review, organisation and tool adapters (`7582c89`,
  `3af7550`, `59ee383`, `e5239e8`); background `Worker` (`22741c5`).
- Multi-computer Bridge, automations, MCP client, skill packages (with five
  built-in skills), analytics, backup and restore, local users and roles, CEO
  planning engine, 30-tool employee toolkit (`22741c5`); toolkit wired into
  the workforce with per-company git worktrees (`9e6f0ee`).
- Employees learn from reviewed work: send-backs, verified acceptances and
  repeated failures become per-employee lessons that reach later runs on any
  model; the owner can delete lessons or turn learning off (`9f2fc77`,
  migration `0025`).
- Automations do real work: create, assign and start tasks, notify, post to a
  channel, with a loop guard, rate limit and emergency-stop check
  (`9f2fc77`).
- Employees can use owner-approved MCP tools and granted skills; approval is
  tied to the server's tool list and revoked when it changes (`f4c1875`,
  migration `0026`).
- Main assistant (`aai-assistant`): one conversation that delegates work to
  companies as real tasks or plans and reports back once (`80ac2a6`,
  migration `0030`).

Desktop app
- Tauri 2 + React shell: Home, AI Workspace (chat), AI Models, AI Accounts,
  Local AI, Analytics, Activity, Settings, command palette, themes,
  emergency stop in the title bar (`738a415`).
- Companies, org chart, employees, task list and board, agents and run
  transcripts, reviews, tool approvals, notifications bell, status bar
  counts (`ecd50ea`).
- Projects, CEO planning (objective to plan to approval to tasks) and audit
  log screens, with a banner when the audit trail fails its check
  (`d01b822`).
- Chat goes through the router and fails over to another account; startup
  recovery of interrupted work (`ecd50ea`).

Tools
- Always-on-top build progress window, `tools/progress-monitor` (`52638d9`).

### Changed

- A held tool call now pauses its run in a new "waiting for approval" state;
  the decision is fed back as that call's result and the run continues from
  there without repeating it (`d01b822`).
- A task shows as in progress only once its run has really started;
  failures return it and the worker backs off (`d01b822`).
- The provider's "retry after" time is carried through the router and used
  for waiting runs (`d01b822`).
- Waiting runs resume when an account recovers (`ecd50ea`).
- Mentions never break a post: people who may not read a channel are
  dropped with a reason and the post still goes through (`c70d426`).
- System task actions record where they came from (automation, worker,
  planner, run) and the timeline shows it (`c70d426`, migration `0027`).
- Notifications and timelines name people and reasons instead of ids and
  codes (`85b79a7`).
- Whole Rust workspace formatted with rustfmt defaults; 1,922 tests passed
  afterwards (`cb6d019`).
- Progress window no longer scans build output or linked folders, which had
  kept it from appearing (`7439948`).
- `.cargo/config.toml` turns off incremental builds, because per-agent target
  directories filled the disk (`ac90cd5`).

### Security

- Moving a provider account to another server address now requires a new key,
  so a stored key is never sent to a server it was not made for (`5d195c9`).
- SECURITY.md documents the rules for the new crates (`a23f281`).
- Approvals can only be given by a real person; OS-backed key storage;
  precise redaction of credential-shaped text (`1ed16bc`).
- Approvals and reviews in the app are decided through `aai-security` by the
  owner session; employees and the system are refused; the emergency stop is
  audited (`ecd50ea`, `d01b822`).
- The audit trail never loses records under load and marks any gap (`85b79a7`).
- Company boundaries: other companies' employees cannot read, post to, be
  mentioned into or search a task discussion (`a11175d`).
- Only the assignee or responsible manager may change a task; results never
  drop reviewer evidence; deleting a company, task or employee cleans up its
  channels, notifications and memories (`a11175d`, `e75a0b5`).
- Untrusted tool output can no longer break out of its fence, whatever the
  spelling of the tag; Critical tools, untrusted MCP servers and MCP tools the
  owner marked for approval are always held for a person (`6669d05`).
- The MCP result and planner data fences are hardened the same way
  (`f1b1aaf`).
- Notification events carry ids only, never message text (`c70d426`).

### Docs

- Architecture, security and contributing documents (`4b3151b`); agent
  runtime (`83660ed`); documentation set under `docs/` (`54c0609`).
- UI direction brief (`403609e`), with team map and Today panel ideas
  (`805cec2`).
- Owner's user guide under `docs/user-guide/`; outdated pages removed
  (`89e2639`).
- Research on five similar agent apps (`6e6b2c3`).
- Task list matched to commits; provider integration tracker (`50cdfe7`).
- README rewritten with diagrams, an honest status table and the safety
  model (`0601dd4`).
- One fact sheet per provider for 45 providers, aggregators and local
  runtimes, plus a safe local-detection design (`8959c97`).
- Map of the new crates (`NEW_CRATES.md`) and research on the seven products
  the owner requires (`MUST_SUPPORT.md`) (`977ba31`).
- Provider tracker says which subscriptions may be used, and how (`9250020`).
- Integration plan for wiring the new crates and screens (`07f64ad`).
- Provider updates: Mistral plan API allowance, end of Gemini CLI Google
  sign-in, DeepSeek URL; README says subscription sign-in happens only in the
  vendor's own app, where allowed (`a1380b8`).
- Plain-language owner's guide under `docs/user/` with "available now" and
  "coming soon" labels (`804c571`).
