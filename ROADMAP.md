# AmericanAI Roadmap

Phases are ordered by dependency, not by the order features were requested.
Each phase ends in something that can be run and tested. Detailed tasks and
their real status are in [TASKLIST.md](TASKLIST.md).

The guiding rule for sequencing: **AmericanAI owns the employee; a model is a
replaceable worker.** Everything that makes that true (gateway, router,
runtime with handovers) comes before features that depend on agents doing
long-running work.

| Phase | Deliverable | State |
|-------|-------------|-------|
| 1. Foundation | Workspace, core primitives, storage, event log, emergency stop | Done |
| 2. Provider infrastructure | Gateway, accounts, discovery, streaming, health, usage | Done |
| 3. Model routing | Selection, failover, context fitting, measured performance | Built, integration pending |
| 4. Agent runtime | Persistent runs, checkpoints, handover protocol, idempotent tools, recovery | Core done, integration pending |
| 5. AI companies | Companies, departments, employees, hierarchy, recruitment, templates | Built, integration pending |
| 6. Work management | Projects, tasks, dependencies, scheduler, evidence-gated completion, comments, timelines | Engine built, UI pending |
| 7. Workforce control centre | The ten tabs: Overview, Task Board, Tasklist, Agents, Departments, Projects, Activity, Reviews, Reports, AI Resources | Not started |
| 8. Tools and development | Tool registry, sandboxed workspaces, Git worktrees, GitHub, issue watcher, PR modes | Crates in progress |
| 9. Memory and communication | Six-level memory, retrieval, channels, inbox, notifications | Crates in progress |
| 10. Autonomous projects | CEO planning: objective to project to tasks to delegation to review | Not started |
| 11. Bridge | Multi-computer execution, remote models, pairing | Not started |
| 12. Real-world testing | Windows and browser automation, test evidence | Not started |
| 13. Intelligence and learning | Outcome-measured improvement, skills, benchmarks | Not started |
| 14. Marketplace | Templates, skills, tools, packaging | Not started |
| 15. Production readiness | Installer, updates, backups, migration, audits | Not started |

"Built" means the crate exists with passing tests. A phase is "Done" only when
it is integrated into the application and exercised end to end.

## Near-term order of work

1. Integrate router, organisation, tasks and runtime in `aai-app`: an employee
   is assigned a task, runs on a routed model, survives a model switch, and
   the task records evidence.
2. End-to-end failover tests through the real router and gateway with mock
   providers (the scenarios in section 12 of the owner's brief).
3. Desktop: companies, employees, task board, agent profiles, AI resources.
4. Integrate tools, memory, communication and Git as their crates land.
5. CEO planning loop.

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
