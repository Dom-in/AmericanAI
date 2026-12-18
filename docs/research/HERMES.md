# Hermes Agent (hermesagent.com): research and what to adopt

Checked 2026-12-18. Scope: the product at https://hermesagent.com and its open-source
repository `NousResearch/hermes-agent` (the old docs host
`hermes-agent.nousresearch.com/docs` redirects to `hermesagent.com/docs`, so we treat
hermesagent.com as the official site).

## How to read this report

- **[P]** = from a primary source (hermesagent.com pages, its docs or the GitHub README) on the date above.
- **[T]** = third-party source only; not confirmed.
- **[I]** = my inference.
- Pages were read through a fetch tool that returns a condensed rendering. Exact wording, numbers
  and defaults should be re-checked before quoting. Some long pages were only partly read
  (Kanban: first ~100k of ~134k characters).
- **Not done:** nothing was installed, run, signed up for or bought. No code, assets or wording were copied;
  everything below is paraphrase and ideas.

## 1. What it is and who it's for

| Aspect | Finding |
|---|---|
| Positioning | A single persistent, "self-improving" personal agent from Nous Research with a built-in learning loop: it writes its own memory and skills and improves them with use. [P] https://github.com/NousResearch/hermes-agent |
| Surfaces | Terminal UI (CLI), desktop app, hosted always-on web agent, iOS/Android, plus a messaging gateway. One memory shared across them. [P] https://hermesagent.com/ |
| Users | Individuals (casual to technical); developers running it on servers over SSH; small teams via named agents and a shared board. [P]/[I] |
| Licence | MIT. Forks must not reuse Nous's Google OAuth client id. [P] GitHub README |
| Pricing (as stated 2026-12-18) | Free $0 (pay as you go, free models only); Plus $20/mo; Super $100/mo (5x Plus usage); Ultra $200/mo (10x Plus). Paid plans include hosted tools and one cloud agent; credits can be topped up. Self-hosting is free with any provider. [P] https://hermesagent.com/ |

## 2. Core features and UX patterns

| Feature | What it does | Source |
|---|---|---|
| Memory | Two small, hard-capped files: agent notes (~2,200 chars) and a user profile (~1,375 chars). Agent edits them with add/patch/remove; over the cap is an error, forcing it to merge or prune. Loaded once per session as a frozen snapshot (keeps the prompt cache). Entries scanned for injection/exfiltration and invisible Unicode. Optional write approval (`pending` / `approve`). A "journey" view shows what was learned and lets the user edit or delete it. | [P] /docs/user-guide/features/memory |
| Background review ("nudges") | After turns, a background pass (can use a cheaper model, token-capped) decides whether to save memory or create/update a skill; a small "memory updated" notice is shown. | [P] same page |
| Session search | All sessions in SQLite with FTS5; returns real messages, not summaries; separate from always-in-context memory. | [P] same page, README |
| Skills | `SKILL.md` folders (agentskills.io format), progressive disclosure (list, view, one reference file). Agent creates skills itself after a multi-step workflow, after recovering from errors, or after being corrected; `/learn` turns a folder/URL/book into a knowledge-base skill. Prefers small patch edits over rewrites. Advisory linter (warns on log-like content, oversized bodies). Conditional activation by platform or by which tools are available/missing. Optional write approval with diff, approve, reject. | [P] /docs/user-guide/features/skills |
| Skill hub | Installs from several registries; every install scanned (exfiltration, injection, destructive commands, supply-chain); trust levels; a "dangerous" verdict cannot be forced. Repo-local skills load only after explicit trust. | [P] same page |
| Curator | Background upkeep of agent-created skills only: per-skill view/use/patch counters; stale after N days unused, archived later (never deleted, restorable); optional LLM consolidation into umbrella skills with a snapshot first; pin (no archive/delete) and lock (agent cannot edit). Writes a run report; dry-run; ledger with single-entry rollback. | [P] /docs/user-guide/features/curator |
| Scheduling (cron) | Natural-language schedules ("weekdays at 9am"), skills attached to a job, per-job model pin, delivery to any channel; exact-match silent marker means "nothing to report"; failure streak triggers a review nudge; repeated identical errors alert once then on a cooldown, with acknowledge; cheap pre-run script can skip waking the model; no-model script jobs; cron runs cannot create cron jobs. | [P] /docs/user-guide/features/cron |
| Messaging gateway | One process serves Telegram, Discord, Slack, WhatsApp, Signal, email and CLI; voice memos transcribed; continuity across platforms. Unknown senders get a one-time pairing code (expiry, rate limit, lockout). | [P] README, /docs/user-guide/security |
| Delegation and Kanban | Isolated subagents for parallel work; plus a SQLite Kanban for named agents: Triage, Todo, Ready, Running, Blocked, Review, Done, Archived. Dispatcher claims atomically, reclaims crashed workers, circuit-breaks after repeated failures. Task comments are the inter-agent protocol, read in full at run start. Completion records a summary plus structured metadata (files changed, verification). Review can route back to the implementer. | [P] /docs/user-guide/features/kanban |
| Checkpoints / rollback | Opt-in. Before file writes and destructive commands, snapshot the folder into one shared hidden git store (project `.git` untouched, deduplicated, capped). List, diff, restore all or one file; restore keeps the user's later hand-edits by default and snapshots first so it is undoable. | [P] /docs/user-guide/checkpoints-and-rollback |
| Profiles | Several independent agents on one machine, each with config, memory and sessions; a whole agent can be packaged as a git repo others install. | [P] /docs/llms.txt (pages not read in full) |
| Models/providers | Nous Portal (300+ models, plus a tool gateway for search, image, TTS, browsing), OpenRouter, OpenAI, custom endpoints; switch with one command; subagent model set separately. | [P] README |
| Sandboxing | Terminal backends: local, Docker, SSH, Modal, Daytona, Vercel Sandbox, plus plugins (Singularity). Docker drops capabilities, no-new-privileges, PID limits. | [P] README, security page |
| Safety | Approval modes: manual, "smart" (an auxiliary LLM auto-approves low risk, auto-denies obvious danger, escalates the rest; default) and off. Hardline blocklist no mode can bypass; user deny rules; YOLO mode per session. Unattended contexts (cron, webhooks) deny by default. "Always" approvals go to an allowlist; a command suggests allowlist entries from history but applies nothing without explicit confirm. Protected paths for file tools; MCP subprocesses get a minimal env. Docs say plainly that deny rules are not a sandbox. | [P] /docs/user-guide/security |
| Migration | Imports settings, memories and skills from OpenClaw, Claude Code, Codex CLI and Cursor. | [P] README |
| Self-evolution (separate repo) | `hermes-agent-self-evolution` optimises skills, prompts and tool descriptions with DSPy/GEPA (text mutation, not weight training). | [T] search-result listing; repo not read |

## 3. What Hermes does better than AmericanAI today

Our side is taken from README.md, ROADMAP.md, docs/user-guide/, `apps/desktop/src/app/nav.ts`
and `crates/aai-workforce/src/learning.rs` (plus a quick look at `aai-skills` and `aai-memory`).

1. **Skills are learned, not only installed.** Our learning loop (`learning.rs`) turns owner reviews into
   capped, weighted *lessons* per employee and injects them as a fenced, untrusted block. Good and safer,
   but lessons are short reminders; nothing turns a repeatedly successful procedure into a reusable,
   shareable **skill**. `aai-skills` only handles packages arriving from outside (fetch, scan, review). [I]
2. **Skill hygiene over time.** We record skill usage (`aai-skills` `record_usage`, `last_used_at`) but have
   no stale/archive/pin/lock lifecycle or usage view on the Skills screen. [I]
3. **Owner can see and edit "what the agent learned"** in one place (journey view, pending memory writes).
   Our lessons exist in memory but the user guide shows no per-employee lessons screen. [I, unverified in UI code]
4. **Undo of agent file changes** (checkpoints with diff and per-file restore). We have per-company Git
   worktrees and push/PR held for approval, but no one-click "roll back what this run changed". [I]
5. **Reach outside the desktop:** chat-app gateway, mobile apps, hosted always-on agent. We are Windows-only
   and Communication is still "planned" in `nav.ts`. [P]/[I]
6. **Scheduler robustness signals:** failure streaks, deduplicated incidents with acknowledge, cheap
   pre-run gates, per-job model pin. Our Automations have silent-ending routines and held steps, but the
   guide does not mention streaks, incident dedupe or pre-run gates. [I]
7. **Execution backends:** Docker/SSH/cloud sandboxes. Our Development area (sandboxed workspaces) is planned. [P]
8. **Importers** from other agent tools lower switching cost. We have none. [I]

Where we are ahead (keep it): multi-employee companies with hierarchy, CEO planning with owner approval,
evidence-gated completion against acceptance criteria, provider failover with handover reports,
hash-chained audit log, human-only approvals, persistent emergency stop, and lessons that employees
cannot write about themselves.

## 4. Ideas to adopt (prioritised)

| # | Idea | Why it helps our users | Where in our code | Effort |
|---|---|---|---|---|
| 1 | **Skill proposals from reviewed work.** When a task is accepted with all criteria verified and the run took several steps (or after a send-back that was then fixed), draft a `SKILL.md` (when to use, procedure, pitfalls, verification) as a *proposal*. It enters `aai-skills` as `PendingReview` with a diff; the owner approves and chooses which employees/departments get it. Employees never install their own skills. | Turns one employee's hard-won procedure into company know-how; the owner stays the gate. Extends our lessons loop from "reminders" to "procedures". | `aai-workforce/src/learning.rs` (trigger, alongside `LessonRecorder`), `aai-skills` (new local-origin package source), Skills screen + Reviews ("Proposed skills") | M |
| 2 | **"What they learned" panel per employee.** List lessons and approved skills with source task, weight, merge count; edit, delete, pin; show first-pass acceptance trend from `review_stats`. Optional company setting: lessons wait for owner approval before they count. | Makes learning visible and correctable; builds trust that the loop helps (the stats already exist). | `features/organisation/EmployeePage.tsx`, `aai-app` view over `aai-memory` lessons and `LessonRecorder::review_stats` | S |
| 3 | **Skill lifecycle (curator, deterministic first).** Usage counters on the Skills screen; mark stale after N days unused, archive later (restorable, never deleted); pin and lock; a dry-run report. LLM-merge of overlapping skills only as an opt-in proposal that goes through review. | Keeps employee context small and relevant as skills accumulate. | `aai-skills` (store already tracks usage), Skills screen, a starter in Automations to run it weekly | S-M |
| 4 | **Undo an employee's file changes.** Before file writes and destructive shell steps, snapshot the company workspace into a shadow git store outside it; task/run page shows "Changes by this run" with diff, restore all or one file, keeping the owner's later edits by default; restore is itself undoable. Record restores in the audit log. | A safety net that makes "Full access" autonomy less scary; cheap recovery from a bad run. | `aai-toolkit` (pre-write hook), `aai-git`, run/task detail in Agents or Tasks | M |
| 5 | **Automation health signals.** Failure streak per automation with a "needs a look" badge after 3; identical errors grouped into one incident with acknowledge and reminder cooldown; optional cheap pre-check step that can end a run before any model call; per-automation model pin. | Owners notice broken routines without being spammed; saves tokens on routines with nothing to do. | `aai-automation`, Automations screen | S-M |
| 6 | **Task comments read at run start + structured completion summary.** Every run gets the task's discussion thread (fenced as untrusted) and ends with a summary plus files changed and verification done, stored on the task. Add a Triage column for rough ideas the CEO can split. | Retries and handovers stop repeating mistakes the owner already commented on; reviews get faster. Matches ROADMAP near-term item 5. | `aai-workforce` run preparer (next to `LearningPreparer`), `aai-tasks`, Task Board | S |
| 7 | **Allowlist suggestions from approval history.** After the owner chose "Allow once" for the same narrow action several times, suggest a scoped standing permission for that employee (exact tool + argument pattern), shown as a proposal on Reviews; applied only on explicit confirm and audited. Plus owner deny rules and a fixed hardline blocklist that no policy can lift. | Fewer repetitive approvals without giving up human control. | `aai-security`, `aai-tools` gatekeeper, Reviews screen | M |
| 8 | **Remote approvals via a chat app (later).** A Communication adapter (e.g. Telegram) that only delivers notifications and Allow once/Deny for the owner, paired by one-time code like Bridge; no free-form command execution from chat at first. | Owner can unblock employees away from the PC. | `aai-comms` (new channel adapter), Communication area, `aai-security` for pairing | L |
| 9 | **Importers.** Import `SKILL.md` folders and memory/instruction files from other agent tools as skill packages that go through the normal scan and review. | Easier switching for users who already have skills elsewhere. | `aai-skills` ingest, Skills screen | S |
| 10 | **Frozen-per-run context blocks.** Keep lessons/skill catalog fixed for a run's lifetime and append changes as a note, to keep provider prompt caches warm. (Check how `LearningPreparer` replacement on each activation interacts with caching.) | Lower cost on long runs. | `aai-workforce` preparers | S |

## 5. Deliberately do NOT copy

- **LLM "smart" approval** that lets a model auto-approve actions. Our rule is that model output can request,
  never authorise; approvals stay human-only. (A model may *explain* risk on a card; it may not decide.)
- **YOLO / approvals-off modes.** Conflicts with our safety model and audit story.
- **Agents writing their own persistent memory or skills unreviewed.** Our refusal to let an employee record
  lessons about its own work is a strength; skill proposals (idea 1) must stay owner-approved.
- **Selling model access / hosted credits** or bundling a model portal. We bring the user's own accounts.
- **Trajectory collection for model training.** Not our product; privacy risk for owners' business data.
- **Unvetted community skill hubs** as a default source. Any future Marketplace keeps our
  scan, content-hash approval and permission ceiling.
- **Free-form remote command execution from chat apps.** If we add a gateway, start with notify and approve only.
- **Tiny global memory files.** Their 2k-char cap suits one personal agent; we have per-employee, per-company
  scoped memory and should keep it, borrowing only the idea of hard caps that force consolidation.

## Sources

- https://hermesagent.com/ (product, pricing, licence)
- https://github.com/NousResearch/hermes-agent (README)
- https://hermesagent.com/docs and https://hermesagent.com/docs/llms.txt (docs index)
- https://hermesagent.com/docs/user-guide/features/memory
- https://hermesagent.com/docs/user-guide/features/skills
- https://hermesagent.com/docs/user-guide/features/curator
- https://hermesagent.com/docs/user-guide/features/cron
- https://hermesagent.com/docs/user-guide/features/kanban (partly read)
- https://hermesagent.com/docs/user-guide/checkpoints-and-rollback
- https://hermesagent.com/docs/user-guide/security
- Search-result listing only (not read): `NousResearch/hermes-agent-self-evolution`
