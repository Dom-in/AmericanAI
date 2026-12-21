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
| In progress | Uncommitted code in the working tree, or built but not connected |
| Not started | No code |

Status as of the working tree on 2026-12-18 (last commit `5fbd44b`).

| Phase | Deliverable | State | Code |
|-------|-------------|-------|------|
| 1. Foundation | Workspace, core primitives, storage, event log, emergency stop | Done | `aai-core`, `aai-storage`, `aai-app` |
| 2. Provider infrastructure | Gateway, accounts, discovery, streaming, health, usage | Done for 20 provider kinds; 45 kinds and the model catalogue in progress | `aai-gateway`, `aai-models`, desktop |
| 3. Model routing | Selection, failover, context fitting, measured performance | Done (chat and runs go through the router); fallback chains with switch-back and the chain editor in progress | `aai-router`, `aai-staffing` |
| 4. Agent runtime | Persistent runs, checkpoints, handovers, idempotent tools, recovery | Done; continuous company work loop and token saving (`aai-context`) in progress | `aai-runtime`, `aai-workforce`, `aai-context` |
| 5. AI companies | Companies, departments, employees, hierarchy, recruitment, templates | Done; job profiles, scoped pause and boss-with-fallbacks wizard in progress | `aai-org`, `aai-jobs`, `aai-staffing` |
| 6. Work management | Projects, tasks, dependencies, scheduler, evidence-gated completion, board, milestones, history, time, saved views, reports | Done for tasks, board, projects and milestones; saved views, time and search engine built | `aai-tasks` |
| 7. Workforce control centre | Overview, Task Board, Tasklist, Agents, Departments, Projects, Activity, Reviews, Reports, AI Resources | Mostly done; Reports, AI Resources and Search screens in progress (uncommitted); Today digest built, no screen | desktop, `aai-app`, `aai-digest` |
| 8. Tools and development | Tool registry, workspace sandbox, Git worktrees, GitHub, issue watcher, PR modes | Employee tools done; repository sync, CI watch, project rules, code navigation and vendor CLI agents built, not connected | `aai-tools`, `aai-git`, `aai-toolkit`, `aai-reposync`, `aai-ciwatch`, `aai-projectkit`, `aai-codeindex`, `aai-extagent` |
| 9. Memory and communication | Six-level memory, retrieval, channels, inbox, notifications | Notifications and channels done; memory engine built; desktop toasts and Telegram built, not connected | `aai-memory`, `aai-comms`, `aai-notify`, `aai-ownerlink` |
| 10. Autonomous projects | CEO planning: objective to project to tasks to delegation to review | Done for CEO planning; main assistant and automations screens in progress | `aai-planner`, `aai-assistant`, `aai-automation` |
| 11. Bridge | Multi-computer execution, remote models, pairing | Engine built; not in the app | `aai-bridge` |
| 12. Real-world testing | Windows app automation and browser research with evidence | Engine built; research used by employee tools | `aai-wintest`, `aai-browser`, `aai-researchkit` |
| 13. Intelligence and learning | Outcome-measured improvement, skills, benchmarks | Lessons from reviews reach runs; 15 built-in skills; skill proposals built | `aai-skills`, `aai-analytics`, `aai-memory` |
| 14. Marketplace | Templates, skills, tools, packaging | Not started (package handling in `aai-skills`; company export in `aai-bundle`) | - |
| 15. Production readiness | Installer, updates, backups, migration, audits, users and roles | In progress: signed auto-update configured, no release yet; Backups screen uncommitted; budgets, undo and checkup built, not connected; installer unsigned by the owner's choice | `aai-backup`, `aai-security`, `aai-budget`, `aai-undo`, `aai-checkup`; [RELEASE.md](docs/development/RELEASE.md) |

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

The same list as "Left to finish v0.1.0" in [TASKLIST.md](TASKLIST.md):

1. Commit the working tree in tested batches and get CI green on `main`.
2. Connect the runtime hooks: budget gate, standing-approval check, scoped
   pause, undo snapshots, run reports, fallback chains, token saving.
3. Connect the commands that answer "not connected yet" and route the built
   screens (company wizard, model catalogue, hire from profile, repositories,
   the new Agents tab, token usage, Discord presence).
4. Publish the first release, v0.1.0, on GitHub so the updater has something
   to download.
5. Have native speakers review the seven translations.

Later: feed memory and task discussion into agent context (A-15), manager
delegation (P-02), the issue-to-fix-PR pipeline (D-07), Bridge in the app.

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
