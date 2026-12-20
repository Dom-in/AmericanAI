# Changelog

The first release is **v0.1.0**. The next one, **v0.1.1**, is being built on
the `dev` branch. Numbers like (#40) are pull requests.

Words used below:
- **In the app**: you can use it from the desktop app.
- **Backend ready, not yet in the app**: the code and its tests exist, but no
  screen uses it, or its app commands still answer "not connected yet".
- **Engine only** (older entries): committed with tests, no screen.

## v0.1.1 (unreleased)

Merged into `dev`. Most of v0.1.1 connects work that v0.1.0 had as "backend
ready" to the app and to employee runs.

### Added

Marketplace
- Marketplace has its own icon in the left rail, with Skills, Apps and
  Agents tabs. Agents is still planned (#51).
- Skills tab: a Featured row, categories, a detail page, sources and the
  **AmericanAI Essentials** pack of 17 new original skills (#55, #56).
  Skill sources can be public GitHub repositories or a skill index. Every
  package is scanned and reviewed before approval. Only built-ins are marked
  Official.
- Apps tab: GitHub, Linear, Notion, Trello, Jira and Confluence, Stripe,
  Grafana and Playwright, connected as MCP servers with keys in the credential
  store, plus an honest test of their tools. Slack is listed, but OAuth is not
  supported yet. Telegram points to the phone link (#64, #65).

Work and review
- Review inbox: one ranked list of everything waiting on you, with fixed-rule
  risk ranking, file diffs and a refusal to approve an item that changed
  (#47).
- Cost preview before a task runs, and a live spent / cap meter (#48).
- Rewind a run's chat and files to step N, and continue from there (#49).
- Undo snapshots before employee file writes; the Undo screen restores real
  runs (#30).
- Run report attached to the task when a run ends (#34).
- Plan, then approve, then run, for large or risky tasks (#61).
- Owner event hooks: notify, start an automation or post a webhook when an
  app event happens (#43).
- Wake rules (timers, runs at the same time) and the quiet-run indicator
  (#44).
- Assistant inbox (staff proposals, clarifications) and "Save as skill" from
  a finished run (#36).
- Import review: fill in placeholders and accept looser permissions one at a
  time (#21).

Company and staffing
- Staffing: the right model per position. The boss sets up hires within your
  rules. New company wizard with a checked boss model (#33).
- Hiring from the Researcher and Reverse Engineer job profiles, with their
  tools registered (#37).
- External CLI agents: the Agent apps screen, launch gate and repository
  trust (#31). Employees staffed on an agent CLI now do their tasks through it
  (#53).
- Subscription usage windows, shown only as the vendor CLI reports them
  (#58).

Models and providers
- Connection test that says first whether it is billed, catalogue refresh
  and local server detection (#25).
- Model catalogue and provider dashboard screens. Local AI uses detection
  (#26).
- Local model capability probe: tool calls, JSON, speed and context (#42).
- Router fallback for employee runs, with switch-back (#23).

Phone and notifications
- Telegram phone link end to end: approvals and `/stop` from a paired phone
  (#40).
- Desktop notifications, quiet hours and the taskbar badge (#39).
- First-run Discord and update choices saved in the backend. Discord presence
  is connected (#22).

Repositories and CI
- Repository sync in the app: the Repositories screen, connecting a
  repository, sync settings, and an approval queue for held pushes and
  branch clean-up. Opened pull requests trigger the `pr.opened` owner hook
  (#60).
- CI watch in the app: fix tasks for newly failing CI, a fix-attempt cap
  (1 to 10) and the `ci.failed` owner hook (#62).
- AmericasM defaults: connecting `Vonsek/AmericasM` sets its sync settings
  (work branch and PR base `dev`, branch per change), and the AmericasM dev
  team template enables the AmericasM Expert skill for its named roles (#66).
- Overlap detection and expiring file leases for parallel tasks: a task that
  shares a file with running work waits (or warns, per company), with badges
  on the board (#68).

Setup and checkup
- Project setup, prerequisite checks and the missing-tool popup (#29).
- Checkup runs and applies its safe fixes (#38).

Research
- Ruflo study and candidates RF-01 to RF-08 (#14).
- User-demand feature gaps FG-01 to FG-15 (#18).

### Changed

- The budget gate is checked before every model call of an agent run (#15).
- Standing and per-run grants are checked for every tool call of a run (#16).
- "Allow for this run" and "Always allow" work on the approval card (#41).
- Scoped pauses now hold and park real work (#28).
- Token shaping: prompt-cache marks, cache token usage and a request shaper
  (#27).
- `cargo` and `git` output is filtered before it reaches the model (#45).
- The prompt-cache prefix stays stable, tool steps get a larger output cap,
  and Bedrock gets cache points (#46).
- Repository `AGENTS.md` and similar files reach runs as untrusted project
  notes (#32).
- Pre-approved installs run through the tool gatekeeper (#52).
- Budgets and Permissions show the current safety settings. Backend errors
  carry translation keys (#19).
- Large `aai-workforce` files split into modules, with no change in behaviour
  (#20).
- Dependabot opens update pull requests against `dev` (#17).

### Fixed

- Sidebar and menu links were underlined (#50).
- Three intermittent bridge test failures: an in-memory database lost on
  cancel, a reconcile race, and a repeat offer after a decline (#67).

### Security

- Destructive-command guard: recursive deletes, hard resets, force-pushes,
  dropped databases and similar always ask, and the files are saved first
  (#57).
- Loop breaker and re-delegation cap stop runaway runs (#24).
- Per-package network allowlists for skills, enforced in the tool layer
  (#54). One source of truth for a skill's network hosts (#59).
- Undo restore and run rewind are authorised through the security service by
  role and company; the paired phone is refused (#63).
- The phone link refuses approvals while the app is locked (#40).

## v0.1.0 (2026-12-18)

### Latest work

Written after commit `804c571` and merged in pull request #11. Before the
merge the whole workspace was tested together (3,431 tests, including a run
with short Windows temp paths), plus clippy, fmt and the front-end checks.
Where a crate was not re-checked, its row in [TASKLIST.md](TASKLIST.md) says so.

#### Added

Models and accounts
- 45 provider kinds (was 20), among them Amazon Bedrock (with AWS SigV4
  request signing), Azure AI Foundry, IBM watsonx, NVIDIA NIM, Cerebras,
  DeepInfra, Novita, SambaNova, SiliconFlow, Baidu Qianfan, Alibaba Model
  Studio, Tencent Hunyuan, Z.ai, Moonshot, MiniMax, Cloudflare Workers AI,
  Vercel AI Gateway, LiteLLM, Jan and GPT4All. Each has a profile that
  classifies its errors and reads its model list. The account screen offers
  all 45.
- Model catalogue (`aai-models`): discovered and manual models with
  capabilities, prices and access tier. Backend ready, not yet in the app
  (the catalogue screen is built but has no route; "Refresh" is not
  connected).
- Fallback chains with switch-back to the primary account when it recovers
  (`aai-router`, migration `0035`). Backend ready; the chain editor screen is
  not connected.
- Staffing (`aai-staffing`): model tiers, position requirements, eligibility
  and fallback-chain proposals for each position. Most staffing commands
  work; the "new company with a boss" wizard is built but not yet in the app.
- Vendor app sign-in (`aai-extagent`): runs the vendor's own coding CLI
  (Claude Code, Antigravity, GitHub Copilot CLI and others where the vendor
  allows it) in an employee's worktree. Backend ready, not yet in the app.
- Local AI: detection of more local runtimes (Jan, GPT4All and others).
  Backend ready; the Local AI screen does not use it yet.

Employees and work
- Job profiles (`aai-jobs`) such as Researcher and Reverse Engineer. The job
  list is in the app's commands; hiring from a profile is not connected yet.
- Reverse-engineering tools (`aai-retools`): read-only file identification,
  PE/ELF/Mach-O headers, strings, hexdump, entropy, diff and ZIP listing.
  Registered as employee tools.
- Research notebook (`aai-researchkit`), code navigation tools
  (`aai-codeindex`), repository sync (`aai-reposync`), CI watcher
  (`aai-ciwatch`), project rules and the missing-tool installer
  (`aai-projectkit`). Backend ready, not yet in the app.
- Token saving (`aai-context`): tool-output truncation, history compaction,
  tool-schema trimming and prompt-cache plans. Backend ready; agent runs do
  not use it yet.
- Budget caps per company and employee (`aai-budget`), standing approvals
  ("Allow always", `aai-security` grants), undo of an employee's file changes
  (`aai-undo`), the setup checkup (`aai-checkup`), company export and import
  (`aai-bundle`), run reports (`aai-runreport`) and the owner digest
  (`aai-digest`). Built into the app's core and commands, but there is no
  screen for them yet, and runs do not yet check budgets or grants, take undo
  snapshots or write run reports.
- Scoped pause of an employee, department or company (`aai-org`). The pause
  buttons on the company and employee screens record the pause; the
  background worker does not check it yet, so work is not held yet.
- AmericasM company template (`aai-org`). Applying its repository defaults
  and skill after creation is not connected yet.
- Ten more built-in skills (15 in total), including AmericasM Expert and
  token-frugal working. Skill proposals from reviewed work and a curator that
  marks unused skills stale (backend ready; "save a run as a skill" is not
  connected).
- Main assistant: proposals for approval and a reason for each delegation
  (backend ready; some screens not connected).
- Automation health: failure streaks, grouped errors and a cheap pre-check
  (backend ready).
- Telegram owner link (`aai-ownerlink`, off by default), desktop
  notifications (`aai-notify`) and Discord presence (`aai-presence`). Backend
  ready, not yet in the app.

Desktop app
- The app is available in eight languages: English, Polish, Swedish, German,
  Spanish, French, Ukrainian and Portuguese (Brazil). Pick one in Settings or
  on first run. The translations are machine-made and have not yet been
  reviewed by native speakers.
- Error messages from the backend carry stable codes and are shown in the
  chosen language.
- Screens now in the app: Main assistant, Automations, MCP servers, Skills,
  Reports, AI Resources, Backups, Onboarding, Search, and Settings → Updates.
- Auto-update from GitHub releases, checked against the update signing key.
  It starts working once the first release is published.

Tooling and tests
- CI workflow, tag-triggered release workflow, Dependabot and issue
  templates (`007e9f2`).
- `tools/check-deps.py` checks every crate's dependencies against its class
  (`007e9f2`).
- End-to-end test crate (`aai-e2e`) and property tests for code that reads
  untrusted input (`aai-proptests`).

#### Changed

- Screens and translation files load only when opened, so the app starts
  with a much smaller first download (about 2,444 kB to 678 kB of
  JavaScript).
- A model with a price of 0 is shown as "$0 / $0", never as "Free".
- **Test connection** says before it runs whether the test is billed:
  Billed (a 1-token chat request, sent only after you confirm), Not billed
  (local providers) or Unknown (cloud model-list and account-info checks). A
  public model list no longer counts as proof that a key works.
- Task search uses a search index (migration `0032`): a title edit on
  20,000 tasks went from 9.5 ms to 0.31 ms. The task list is still loaded in
  full.
- Many large source files were split into smaller ones.

#### Fixed

- Streaming replies no longer break when a character is split across two
  network chunks (`aai-gateway`).
- The router saved some times in the wrong unit (nanoseconds read as
  microseconds).
- A built-in skill was held for review at every start-up because the scanner
  mistook `| shell.run` for a pipe into a shell.
- A shell-policy file that could not be read was treated as empty; it is now
  an error.
- Webhook signatures with a leading `+` are refused (`aai-git`).

#### Security

- Git commands ignore risky repository settings: hooks, fsmonitor,
  submodules, signing programs and unsafe transport protocols (`aai-git`).
- Shell commands need approval when the project's own files could change
  what they run (for example a `.cargo/config` or `rust-toolchain` file)
  (`aai-tools`).
- The "never allow" list for standing approvals can no longer be bypassed
  with wildcards, moves or overwrites (`aai-security`).
- A vendor CLI run cannot plant configuration for the next run in
  git-ignored files (`aai-extagent`).
- Restoring a backup needs a signed restore marker, so another program
  cannot plant one (`aai-backup`).
- Importing a company resets its approval policy and tool permissions to the
  defaults instead of copying them (`aai-backup`, `aai-bundle`).
- Summaries of untrusted tool output stay fenced and are not sent as the
  owner's words (`aai-context`).
- Telegram pairing and unpairing need a signed-in person (`aai-ownerlink`;
  not tested yet).
- MCP results: the MIME type is cleaned and the whole body is defused at
  once, so a fence tag split across parts no longer gets through (`aai-mcp`).
- Budget, repository sync and project setup accept only a verified person,
  not a look-alike type.

### Earlier work (committed)

Each entry names the commit that added it.

#### Added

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

#### Changed

- Desktop: number and date formatters are cached, and old chat messages are
  not re-rendered while a reply streams (`8dbf8d8`).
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

#### Security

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

#### Docs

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
- Token-saving research per provider (`docs/integrations/TOKEN_SAVING.md`,
  `2fa22b5`) and an audit of where AmericanAI's own prompts spend tokens
  (`docs/development/TOKEN_AUDIT.md`, `60287a0`).
- Must-support research: more vendor sign-in apps and free-key options
  (`139dae5`).
- Translation guide, glossary and error-code list under `docs/i18n/`, and
  the Discord presence page (being committed now).
