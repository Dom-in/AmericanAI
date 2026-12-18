# AmericanAI Roadmap

Phases are ordered by dependency, not by the order features were requested.
Each phase ends in something that can be run and tested. Item-level status
with test evidence is in [TASKLIST.md](TASKLIST.md).

The guiding rule for sequencing: **AmericanAI owns the employee; a model is a
replaceable worker.** Everything that makes that true (gateway, router,
runtime with handovers) comes before features that depend on agents doing
long-running work.

## Phase states

| State | Meaning |
|-------|---------|
| Done | Integrated into the desktop app and usable there |
| Engine built | Committed crates with tests; not reachable from the app |
| In progress | Uncommitted code in the working tree |
| Not started | No code |

Status as of commit `9e6f0ee` on 2026-12-18.

| Phase | Deliverable | State | Code |
|-------|-------------|-------|------|
| 1. Foundation | Workspace, core primitives, storage, event log, emergency stop | Done | `aai-core`, `aai-storage`, `aai-app` |
| 2. Provider infrastructure | Gateway, accounts, discovery, streaming, health, usage | Done (chat uses one chosen account; no failover in the app) | `aai-gateway`, desktop |
| 3. Model routing | Selection, failover, context fitting, measured performance | Engine built; chat-through-router in progress | `aai-router` |
| 4. Agent runtime | Persistent runs, checkpoints, handovers, idempotent tools, recovery | Engine built; background `Worker` runs assigned tasks continuously; composition in `aai-app` in progress | `aai-runtime`, `aai-workforce` |
| 5. AI companies | Companies, departments, employees, hierarchy, recruitment, templates | Engine built | `aai-org` |
| 6. Work management | Projects, tasks, dependencies, scheduler, evidence-gated completion, board, milestones, history, time, saved views, reports | Engine built | `aai-tasks` |
| 7. Workforce control centre | Overview, Task Board, Tasklist, Agents, Departments, Projects, Activity, Reviews, Reports, AI Resources | In progress (read models in `aai-app/src/views.rs`; no screens) | desktop, `aai-app` |
| 8. Tools and development | Tool registry, workspace sandbox, Git worktrees, GitHub, issue watcher, PR modes | Engine built; 30 employee tools in `aai-toolkit` wired into `aai-workforce` with per-company Git worktrees; push and PR held for approval; app wiring in progress | `aai-tools`, `aai-git`, `aai-toolkit` |
| 9. Memory and communication | Six-level memory, retrieval, channels, inbox, notifications | Engine built | `aai-memory`, `aai-comms` |
| 10. Autonomous projects | CEO planning: objective to project to tasks to delegation to review | Engine built (objective to reviewable plan to approval to tasks); not yet in the app | `aai-planner` |
| 11. Bridge | Multi-computer execution, remote models, pairing | Engine built (pairing, encrypted transport, task leases); not yet in the app | `aai-bridge` |
| 12. Real-world testing | Windows app automation and browser research with evidence | Engine built | `aai-wintest`, `aai-browser` |
| 13. Intelligence and learning | Outcome-measured improvement, skills, benchmarks | Engine built for skills and analytics; outcome-driven learning not started | `aai-skills`, `aai-analytics` |
| 14. Marketplace | Templates, skills, tools, packaging | Not started (package handling in `aai-skills`) | - |
| 15. Production readiness | Installer, updates, backups, migration, audits, users and roles | Backup, restore, users, roles, audit and human-only approvals built; app wiring in progress; unsigned NSIS installer builds; no updater | `aai-backup`, `aai-security`, `aai-automation`; [RELEASE.md](docs/development/RELEASE.md) |

Automation (schedules, triggers, workflows: `aai-automation`) and MCP
(`aai-mcp`) engines are built and belong to phases 10 and 8; neither is in the app yet.

## Desktop phase list (apps/desktop/src/app/nav.ts)

The desktop app has its own `ROADMAP` table, shown on the "planned" page of
each unbuilt area. It does not match this document:

| Desktop phase | Desktop areas | Phases here |
|---------------|---------------|-------------|
| 1 Foundation | Home, AI Workspace, AI Models, AI Accounts, Local AI, Analytics, Activity, Settings (all live) | 1, 2 |
| 2 Organisation | Companies, Departments, Employees | 5 |
| 3 Work | Projects, Tasks, Workflows, Communication (and model routing in its summary) | 3, 6, 7, 9, 10 |
| 4 Engineering | Repositories, Development, Testing | 8, 12 |
| 5 Knowledge | Knowledge Base, Skills | 9, 13 |
| 6 Network | Bridge Network, Marketplace | 11, 14 |

Differences: the numbering conflicts (desktop "Phase 2" is Organisation; here
phase 2 is provider infrastructure); the desktop list has no agent runtime,
workforce control centre or production-readiness phase; and its comment says
`aai-org`, `aai-tasks` and `aai-router` are "in development", although all
three are committed with tests. A user reading a planned page sees the desktop
numbering. Aligning the two is a desktop change (not made here).

## Near-term order of work

1. Finish and commit the `aai-app` composition (organisation, tasks, router,
   runtime, tools via `register_workforce_tools`, dispatcher, worker,
   approvals via `aai-security`, notifications).
2. Route desktop chat through the router so the app fails over (in progress).
3. Desktop: companies, employees, task board, reviews and tool approvals, AI
   resources, fallback-order editor.
4. Call `Engine::recover_interrupted` at start-up and resume waiting runs when
   an account recovers (in progress in `aai-app/src/work.rs`).
5. Feed memory and task discussion into agent context.
6. CEO planning loop.

## Ideas adopted from research

From the OpenBot study ([docs/research/OPENBOT.md](docs/research/OPENBOT.md)),
adopted as patterns only, never code or assets:

- Limit bars and a usage page over the gateway's real usage and health data.
- Per-employee autonomy presets: Workspace only, Ask first, Full access.
  Default is Ask first.
- Issue watcher guard-rails: per-repository allowed actions, report-only by
  default, stop after two failed fix attempts, never merge or force-push
  without approval.
- A first task that can be checked, so a new user sees the activity trail and
  evidence immediately.
- Versioned employee and company templates.
- Skills as plain `SKILL.md` folders.
- Scheduled routines that may report "nothing to report" silently.
- Bridge pairing by one-time code with no open inbound port.
