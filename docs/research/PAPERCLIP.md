# Paperclip: competitor study

Checked 2026-12-18 from public pages only (no sign-up, no download, nothing run).
Ideas only: no code, assets, icons or wording are to be copied. Paperclip is
MIT-licensed, but we still take patterns, not text. Earlier notes on Paperclip
are in [COMPETITORS.md](COMPETITORS.md) and
[ARCHITECTURE_COMPARISON.md](ARCHITECTURE_COMPARISON.md); this file goes deeper
on cost control, governance and the "work stopped quietly" problem.

## 0. Which Paperclip?

The URL we were given, **paperclip.co**, is a **different product**: a consumer
app for buying and selling second-hand items with AI-written listings, AI
negotiation and an "AI Mirror" try-on (iOS App Store, "zero seller fees"). It
has nothing to do with AI companies and is not a competitor. Nothing in it is
relevant to AmericanAI. Source: https://paperclip.co/

The "run a company of AI agents" product is **Paperclip by Paperclip Labs**:
- Site: https://paperclip.ing (tagline: a team of agents for every person)
- Docs: https://docs.paperclip.ing
- Code: https://github.com/paperclipai/paperclip (MIT, copyright 2026 Paperclip Labs, Inc.)

The rest of this document is about that product.

## 1. What it is and who it is for

A self-hosted Node.js server with a React web UI that orchestrates teams of
existing coding/agent CLIs (Claude Code, Codex, Cursor, Gemini CLI, OpenClaw,
Hermes and more) as a "company". It is deliberately **not** an agent framework:
it does not run the model loop itself; adapters launch someone else's agent.
Under the hood it is a task manager with an org chart, budgets and approvals.

Audience (README "is right for you if"): people who juggle many agent sessions,
want agents working continuously but audited, want to cap costs, and want to
manage from a phone. Launched 2 March 2026; very large GitHub following
(third-party articles quote 50k+ stars by April 2026: *unverified*).
Sources: README (raw.githubusercontent.com/paperclipai/paperclip/HEAD/README.md),
https://betterstack.com/community/guides/ai/paperclip-multi-agent/

## 2. Core concepts

| Concept | What it is | Source |
|---|---|---|
| Company | Workspace for agents, tasks, goals, budgets; several per install, isolated | README |
| Org chart | Roles, titles, reporting lines for agents **and humans** | README |
| Goals | Every task/project links up to a company goal so the agent sees the "why" | README, paperclip.ing |
| Issues (tickets) | Parent/project/goal links, atomic **checkout** (409 if someone else owns it), blockers, comments, documents, attachments | docs routines page |
| Heartbeats | Wake-ups: timer, assignment/comment, on demand, routine. Timer is **off by default**; "a mention does not wake an agent" | docs.paperclip.ing/guides/projects-workflow/routines/ |
| Routines | Cron/webhook jobs that create or reopen an issue; concurrency policy (coalesce/skip/enqueue) and catch-up policy (skip missed / enqueue with cap) | same |
| Budgets | Org (monthly), agent (monthly), project (lifetime) caps; 80% warning, 100% hard stop | docs.paperclip.ing/guides/day-to-day/costs/ |
| Approvals | Hire agent, CEO strategy, budget override; approve / reject / request revision with comments | docs.paperclip.ing/guides/day-to-day/approvals/ |
| Execution policy | Runtime-enforced review stage then approval stage before an issue can be done | docs.paperclip.ing/guides/power/execution-policy |
| Task watchdog | An agent assigned beside a task tree that wakes only when all work has stopped and checks each "done/blocked" as a claim | docs.paperclip.ing/guides/projects-workflow/task-watchdogs/ |
| Team catalog | Installable, versioned team bundles; flags out-of-date teams | docs.paperclip.ing/guides/org/team-catalog |
| Export/import | Company setup as zip bundle; omits secret values | README |

## 3. UX patterns worth noting

- **Dashboard cards**: agent cards with live status, a Month Spend card against
  the company budget, a red banner when a budget is breached, a pending-approvals
  card. (Betterstack article; costs docs.)
- **Budget control plane** (Audit > Budgets): active incidents, policy cards per
  scope with status badge (Healthy / Warning / Hard stop / Paused), spend vs cap,
  remaining, editable cap. Incident actions: *Raise budget & resume*, *Keep paused*,
  *Dismiss warning*. (costs docs)
- **Approval cards**: type badge, "requested by", summary, inline approve/reject,
  details page with *Request revision* and a comment thread the agent reads on its
  next wake. Revision loop has no limit. (approvals docs)
- **New-issue dialog** with Reviewer / Approver pickers next to the assignee.
- **Silent-run indicator**: a run with no output for 5 min shows "suspicious",
  15 min "critical"; display only, never cancels. (watchdog docs)
- **Blocked Inbox**, **Decisions**, **Work Timeline**, **Command Palette**,
  company-wide search, mobile-ready UI (docs nav; *not inspected individually*).
- **CEO Chat / Agent Chat**: persistent chat with any agent that hands execution
  to linked tasks (README roadmap, marked shipped).
- **Test drive**: one command makes an isolated throwaway instance with a CEO.

## 4. How it handles...

**Agents, models, providers.** Through adapters (`claude_local`, `codex_local`,
`gemini_local`, `cursor`, `opencode_local`, `hermes_local`, `process`, `http`,
an OpenClaw gateway, plus installable external adapters). Each adapter launches
the runtime, passes company/task/wake context, captures results, session state
and usage, and implements an environment readiness test run before save and
before each run. Subscription sign-in works by driving the vendor's own CLI on
the host. One adapter per agent; no cross-provider failover of a running task is
described. (docs.paperclip.ing/reference/adapters/overview/)

**Cost control.** Covered in section 2. Notable details: running work counts
against the budget while it runs; a per-run **reservation** blocks new runs that
could overshoot; **unpriced usage blocks new work by default**; cost labels
*Estimated / Unpriced / Awaiting accounting*; subscription seats shown as a
monthly fee beside API spend but not counted against budgets; you cannot set a
cap below what is already spent; all actions audited. Docs admit the stop can lag
because enforcement relies on reported spend.

**Safety and approvals.** Human "board" approves hires and the CEO's strategy;
execution policy gates completion (self-review excluded; after 3 agent change
requests the review escalates to the responsible human, configurable 1 to 50);
connector actions per agent *Allowed / Ask first / Off*; secrets by reference
into authorised runs; config changes revisioned with rollback; pause/cancel at
agent or company level. **No dedicated emergency stop** is named; the nearest is
pausing an agent or company (paperclip.ing/product/governance/). Telemetry is on
by default (opt-out env vars).

**Persistence.** Embedded Postgres locally or your own Postgres; tasks, comments,
documents live in Paperclip; **agent session and memory stay in the adapted
harness** (memory/knowledge is still "in progress" on their roadmap); local or
S3 file storage; full-instance backups plus setup-only exports.

## 5. Pricing and licence (as stated, 2026-12-18)

MIT open source, self-hosted, no Paperclip account needed. No price list on
paperclip.ing; a cloud offering is behind a **waitlist**. A desktop app is listed
as *planned*. Install needs Node 24.11+, pnpm, and Python 3 plus the provider CLI
for subscription sign-in.

## 6. What Paperclip does better than AmericanAI today

Compared with our README, ROADMAP, `docs/user-guide/` and `apps/desktop/src/app/nav.ts`:

1. **Enforced budgets.** Ours: the company monthly budget "is recorded ... not
   capped by it in this build" (companies-and-employees.md); only per-account
   limits are enforced by the router. They enforce org, agent and project caps
   with warnings, incidents and resume actions.
2. **Detecting work that stopped quietly.** Watchdogs, silent-run levels and
   liveness recovery. We recover interrupted runs at start-up but have no
   "this run has produced nothing for 15 minutes" signal or a check that
   blocked/done claims are real (no stall/watchdog code found in
   `aai-runtime`, `aai-workforce` or `aai-app`).
3. **Reviewer and approver stages that can be agents.** We have a human review
   gate and a manager-as-reviewer contributor in `aai-tasks` (`results.rs`), but
   no configurable reviewer-then-approver pipeline with an escalation cap.
4. **Approval kinds beyond tool calls.** Hire approvals and "request revision"
   with a comment the agent reads. Our approvals are Allow once / Deny on tool
   calls plus the plan review in Planning.
5. **Breadth of agent runtimes.** Drives Claude Code, Codex, Cursor etc. Ours runs
   its own loop over API keys only (deliberate, see section 8).
6. **Shareable company setups** (export/import, versioned team catalog). Our
   Marketplace is planned only.
7. **Polish and ecosystem**: ~98 connectors, mobile UI, very large docs set.

## 7. Ideas to adopt (prioritised)

| # | Idea | Why it helps our users | Where | Effort |
|---|---|---|---|---|
| 1 | **Enforce company and employee monthly budgets**: 80% warning, 100% pause of that scope only, budget check before every model call, reservation for in-flight runs, never a cap below spent | Owners leave companies running; today a company budget is decorative. This is the first thing a cautious owner asks for | `aai-org` (add employee `monthly_budget_usd`), `aai-router` / `aai-workforce` dispatcher check, `aai-analytics` for spend; Companies and Employee screens | M |
| 2 | **Budget incidents with one-click resolution**: Raise & resume / Keep paused / Dismiss; banner on Home; entry in Reviews "waiting for you" | Turns a silent stop into a decision the owner can make in seconds; audited | `aai-app` (incident model + events), `features/home`, `features/reviews`, `aai-security` audit | M |
| 3 | **Unpriced usage blocks new spend by default** (switchable) | We already refuse to show unknown prices as zero; blocking keeps budgets honest for new or local-proxy models | `aai-router`, Resources overview, AI Models | S |
| 4 | **Quiet-run indicator**: per run, "no progress for N min" amber/red on Agents and Activity; display only, never cancels | Catches stuck runs (hung tool, provider stall) before the owner wonders why nothing happened | `aai-runtime` (last-progress timestamp), `aai-app/src/views.rs`, `features/agents` | S |
| 5 | **Task watchdog (opt-in per project/task tree)**: a manager employee wakes only when every leaf has stopped, checks each done/blocked as a claim against evidence, may reopen or add a follow-up task, cannot approve owner-only decisions, fingerprints state to avoid repeat reviews | Long projects stall silently; this pairs naturally with our evidence-gated completion | `aai-tasks` (watchdog field, stopped-tree detection), `aai-workforce` (wake), Projects screen | L |
| 6 | **Reviewer then approver stages on tasks**, reviewers can be employees, never the executor; after 3 employee change requests escalate to the owner | Lets managers review specialists' work so the owner only sees what matters; the cap stops agent ping-pong | `aai-tasks` (`results.rs` contributors, state machine), New-task dialog, Reviews | M |
| 7 | **"Request revision" on plans and hire proposals** with a comment the CEO reads on its next run, and a hire-approval type when an employee proposes a new hire | Our Planning already has revise; extending it to hires gives the CEO controlled growth of the org | `aai-planner`, `aai-org` (hiring), Reviews | M |
| 8 | **Strict wake rules for employees**: timer off by default, wake on assignment/comment/automation; mentions never wake; coalesce duplicate wakes; cooldown and max concurrent runs per employee | Idle employees cost nothing; matches the lazy-wake design already chosen in ARCHITECTURE_COMPARISON.md | `aai-workforce` worker/dispatcher, Employee settings | S |
| 9 | **Comment required per run**: every employee run on a task must leave a progress note; one retry then logged failure | The task thread always says what happened, which the Today panel and Activity can show | `aai-runtime` / `aai-workforce`, task detail | S |
| 10 | **Company export/import bundle** (org, roles, skills grants, automations; never secrets or local paths) with a review screen before import | Back up or share a setup, the first step to our planned Marketplace | `aai-org` + `aai-skills` packaging, `aai-backup`, Companies screen | L |

Suggested order: 1, 3, 4, 8, 9 (cheap, protect money and visibility), then 2, 6,
7, then 5 and 10.

## 8. Where AmericanAI is already ahead

- **Owns the employee.** Identity, transcript, memory and lessons live in our
  provider-neutral store; Paperclip leaves session and memory in each harness.
- **Mid-task failover and handover** across accounts and providers with a
  handover report; Paperclip binds one adapter per agent and describes only
  bounded retries.
- **Emergency stop** in the title bar (Ctrl+Shift+E) that halts chat, runs, tools
  and automations and survives restart. Paperclip names no global stop.
- **Per-call approvals with exact arguments** (Allow once), human-only approvers,
  and a **hash-chained, verifiable audit log**; Paperclip has an append-only log
  (*no tamper-evidence described*).
- **Evidence-gated completion** with acceptance criteria checked one by one.
- **Untrusted-content fences** and a workspace sandbox outside the model.
- **Native Windows desktop**, single SQLite file, keys in Credential Manager, no
  Node/Postgres/Python to install, no telemetry. Paperclip's desktop app is planned.
- **Local models first-class** (Ollama, LM Studio, llama.cpp, LocalAI, vLLM) and
  live model discovery; **Bridge** for peer-to-peer use of the owner's machines;
  Windows UI test automation.
- **Learning from reviews** shown as concrete, deletable lessons.

## 9. What we should deliberately NOT copy

- **Driving consumer subscriptions through vendor CLIs.** Our rule is API keys
  only, no subscription logins (README "AI providers"). Keep it.
- **Being only a control plane over other people's agents.** It gives up the
  failover, memory ownership and evidence model that differentiate us. An
  adapter for an external CLI could come later as *one tool*, not the runtime.
- **Telemetry on by default.** Stay off.
- **Server install (Node, pnpm, Postgres, LAN bind presets).** Stay a single
  desktop app; multi-machine stays the Bridge.
- **Timer heartbeats as the default activation.** Even they turn it off by
  default; we should never ship it on.
- **"Maximizer"-style higher-autonomy mode** (their planned roadmap item) before
  budgets, watchdogs and the reviewer pipeline above exist.
- **A long tail of ~98 connectors.** MCP servers plus a few first-party tools cover
  this without us maintaining integrations.
- Their names, page wording, four-pillar graphic, icons and screenshots.

## Unverified / gaps

- Star counts and launch date come from third-party articles.
- Blocked Inbox, Decisions, Work Timeline, Agent Chat and mobile pages were seen
  only in the docs navigation, not read.
- Lock expiry on task checkout and the default catch-up cap are not documented.
- Whether their audit log is tamper-evident is not stated.
