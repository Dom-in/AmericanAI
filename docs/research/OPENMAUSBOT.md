# OpenMausBot (SupaMaus): research and what to adopt

Checked 2026-12-18. Scope: the product page https://www.supamaus.com/products/openmausbot,
the SupaMaus pricing page, and the public repository `github.com/milind-soni/OpenMausBot`
(README and a few design notes under `docs/`). Ideas only: no code, assets, icons or
wording are taken.

## How to read this report

- **[P]** = read on a primary source (the SupaMaus site or the public repository) on the date above.
- **[I]** = my inference.
- **[U]** = could not verify.
- Pages were read through a fetch tool that returns a condensed rendering. Numbers
  should be re-checked before being quoted externally.
- **Not done:** the app was not downloaded, installed or run, and no account was
  created. UI descriptions come from the product page and design notes.

## 1. What it is and who it is for

| Aspect | Finding |
|---|---|
| Positioning | A chat app where "each contact is an AI agent": every bot has its own personality, model, computer and connected apps. Pitched as an open-source alternative to xAI's bot product. [P] https://www.supamaus.com/products/openmausbot |
| Core trick | Like OpenBot ([OPENBOT.md](OPENBOT.md)), it drives the vendors' own CLIs (`claude`, `codex`, and per the README Grok Build and ACP engines) on the user's existing subscriptions. A local harness server on 127.0.0.1 owns every agent process and normalises each provider's protocol into one event stream. [P] README |
| Audience | Individuals with AI subscriptions who want a team of assistants on their own machine; a company edition (private deployment, shared connectors, admin controls) on request. [P] |
| Platforms | Product page: Apple silicon Mac (.dmg). README: macOS, Windows x64 (installer not code-signed yet), Ubuntu 24.04 beta, Fedora community build. [P] The page and README disagree on scope; the README is newer [I]. |
| Licence | Apache-2.0, except an `enterprise/` folder under a source-available licence. [P] README |
| Vendor | SupaMaus, whose main products are an in-browser AI cursor/tour tool and a teams edition. [P] https://www.supamaus.com/pricing |
| Maturity | README rendering reported very large star/commit counts (tens of thousands of stars, ~17k commits). [U] these figures looked implausible for the fetch tool and were not cross-checked; release dates were not visible. |

## 2. Core features and UX patterns

| Feature | What it does | Source |
|---|---|---|
| Bots as contacts | Name, personality, model; message, pin, duplicate. Model switchable mid-conversation. | product page |
| Inline approval cards | Shell commands, edits and questions appear as Allow/Deny cards in the chat. Cards offer Allow once, Allow for this session, and (for MCP tools that send nothing) Always allow; saved grants are revocable per bot. | product page; `docs/approval-levels.md` |
| Approval levels per bot | Ask / Auto-accept edits / Approve for me (provider's own reviewer) / Full access / Custom. Set per bot, per thread, per department or team; changes show a receipt with Undo. | `docs/approval-levels.md` |
| Computer panel | Each bot has a desktop (cloud Linux, local VM, or the host) you can watch live or take over. | product page; README |
| Channels / rooms | Per-channel transcript, instructions, working folder, roster and responder rules. | README |
| Auto routing | A cheap "decision model" picks which bot answers an un-addressed message; below 0.6 confidence it falls back to the room's lead; any failure fails open (as if off). Replies show "Picked by ... NN%". Decision log stores no message text. | `docs/decision-model.md` |
| Team files | Markdown + YAML team definitions; sharing strips chats, memory, keys and addresses; installed connections stay off until approved, routines start paused. | README |
| Triggers | Schedules (once, weekdays, 5-1440 min interval; overlapping runs skipped), webhooks on a local receiver, app events. Trigger-created runs show a live card with Edit, Pause, Undo. | README |
| Proactive daily brief | Plain-code checks run before any AI; a check that finds nothing starts no AI turn; a failed read is never "nothing new"; exponential backoff (15 min to 4 h); max 24 AI runs/day; read-and-draft-only tool set. | `docs/proactive-routines.md` |
| Team incidents | Broken runs (early exit, 20-min stall, failed start, failed routine) are reported to a "Chief of Staff" bot who can retry or reassign, or tell the person; max two retries per thread, mute after five incidents/hour. | `docs/team-incidents.md` |
| Pause | Pause one bot, a department, or every bot (including future ones); stops new work, cancels running routine runs, keeps memory and settings; logged. | `docs/pausing-bots.md` |
| Usage caps | Daily/monthly dollar and token caps, server-wide and per bot. `stops: unattended` (default) blocks routines/webhooks/handoffs but still lets the person chat; amber at 80%, red with resume time at 100%. | `docs/usage-caps.md` |
| Sentinel | Opt-in, model-free health scanner run by the OS scheduler every 2 min; reads the data folder read-only, groups failures by normalised signature, stores no raw output. | `docs/sentinel.md` |
| Other | 500+ connected apps via Composio; voice (several TTS vendors, on-device dictation); stdio MCP server exposing a bounded control plane; headless CLI; phone access via pairing. | product page; README |

## 3. Agents, models, safety, pricing

- **Agents/automation:** bots are full CLI agent sessions; a Chief of Staff can delegate (`coordinate_bots`) and retry failed threads. Delegated threads inherit the parent conversation's approval level and can only be raised, never above what the person chose. [P]
- **Models/providers:** Claude and Codex models today (product page); README adds Grok Build, ACP engines, custom CLI binaries and OpenAI/Anthropic-compatible endpoints. "Open driver interface"; unknown drivers show as unavailable instead of crashing. [P] No cross-provider failover or handover is described. [I]
- **Safety:** "nothing risky runs silently" (page). Harness binds to 127.0.0.1. Secrets are write-only in the UI. Packaged desktop encrypts provider keys via the OS, but the README states some values stay plaintext in `config.json`, and CLI/server keys are plaintext (0600). An approval relayed by another bot, webhook or page counts as information, never approval. The MCP control plane excludes approval grants, deletion, credentials and settings. **New bots default to Full access** on personal installs (Ask on hosted company workspaces). [P]
- **Pricing (as stated, 2026-12-18):** app is "Free"; AI cost comes from your own subscriptions. "OpenMausBot Pro" is "coming next" with no price (waitlist): cloud computers, always-on routines while the Mac sleeps, phone access. The SupaMaus pricing page does not list OpenMausBot at all; its two plans are priced on a call. The README mentions paid Cloud plans and a "licensed monthly spend limit"; prices for those were not found. [P]/[U]

## 4. What it does better than AmericanAI today

Based on README.md, ROADMAP.md, docs/user-guide/ and `apps/desktop/src/app/nav.ts`.

1. **Graduated pause.** We have one global emergency stop; they also pause a single bot or a department without touching the rest. (`aai-org` has suspend/retire for employees, but that is HR status, not a reversible "hold work".)
2. **Spend/usage caps that act.** We show budgets (`aai-analytics/src/resources/spend.rs`, `companies.monthly_budget_usd`); I did not find code that stops unattended work at a cap. [U] enforcement in `aai-app`/`aai-workforce` not confirmed.
3. **Approval grant scopes.** We offer only Allow once / Deny. They add session-scoped and (for read-only tools) persistent grants, revocable per agent, which cuts approval fatigue.
4. **Failed-run triage.** Our runs wait or fail with checkpoints; they also route the failure to a manager bot with a bounded retry budget and a single "problems" inbox.
5. **Proactive checks without AI cost.** Plain-code pre-checks gate AI turns; we have "nothing to report" adopted from OpenBot but not the "check first, then wake a model" pattern.
6. **Routing transparency.** "Picked by X, 72%" on each reply; our main assistant delegates but the reason is not shown as a confidence line. [U] exact current UI of `/assistant` not inspected.
7. **Broad reach:** voice, 500+ app connectors, phone access, cross-platform. We are Windows-only and MCP-only by design.

## 5. Ideas to adopt (prioritised)

| # | Idea | Why it helps our owner | Where | Effort |
|---|---|---|---|---|
| 1 | **Pause per employee / department / company**, separate from the emergency stop: stop new work, let the current step finish, keep memory and queue, skip its automations (logged), scheduler skips it as an owner; resume where it left off. Audit both. | Fixing one misbehaving employee should not freeze the whole firm. | `aai-org` (status flag), `aai-workforce` dispatcher/worker, `aai-automation`; Employees, Departments, Companies screens; audit in `aai-security` | M |
| 2 | **Enforced usage caps** per company and per employee (dollars and tokens, day/month). Default mode blocks only unattended work (automations, delegations, background runs); the owner can still chat. Amber at 80%, red with "resumes at" time; one notification per cap per period. | Protects owners from a runaway overnight loop; tokens work even for subscription accounts with notional cost. | `aai-router`/`aai-workforce` pre-dispatch check, budgets from `aai-analytics`; Resources overview and Company settings | M |
| 3 | **Scoped approval grants:** add "Allow for this run" and, for read-only tools only, "Always allow for this employee", listed and revocable on the employee profile. Never for critical actions. | Fewer repeated cards on Reviews without weakening the gate. | `aai-tools` gatekeeper + `aai-security` grants table; Reviews screen, EmployeePage | M |
| 4 | **Incident routing to the manager:** when a run stalls, crashes or fails to start, give its manager (from the reporting line) a fenced report and two tools: retry from checkpoint or reassign with a corrected brief. Cap at two retries per task; escalate to the owner after; mute floods. One "Needs attention" list on Home. | Uses our org chart for what it is for; the owner sees fewer raw failures. | `aai-workforce` (run outcome hooks), `aai-comms` inbox, `aai-planner` for reassignment; Home, Activity | M/L |
| 5 | **Approval inheritance on delegation:** a task delegated by the CEO or main assistant never gets more autonomy than the requester's level; relayed "approved" messages from agents/webhooks/MCP are data, never approval. | Closes a privilege-escalation path in multi-level delegation. We already refuse non-human approvers; make inheritance explicit and tested. | `aai-tools` policy, `aai-assistant`, `aai-planner`; test in `aai-workforce/tests` | S |
| 6 | **Check-before-AI automations:** automation triggers may run a cheap code check (new commits, failing test, file changed, issue opened) and only start a model run when it finds something; failed checks back off exponentially and are shown, never treated as "nothing new"; daily cap on AI runs per automation. | Cuts cost and noise of schedules; honest failure reporting. | `aai-automation` triggers; Automations screen | M |
| 7 | **Routing receipt on delegation:** each delegated message from the main assistant shows "Sent to <company / employee> because ..." with a low-confidence fallback to asking the owner. | Owner trust and quick correction of misroutes. | `aai-assistant`; Main assistant screen | S |
| 8 | **Model-free health scanner:** a background job (in-app on a timer; optional Windows scheduled task) that groups failed tool calls, stalls, long queue waits and expensive runs by normalised signature into a Health list, storing references not raw output. | Finds systemic problems (a broken account, a flaky tool) before the owner does. | new module in `aai-analytics` reading `aai-storage`; Insight > Activity or a Health tab | M |
| 9 | **Safe template sharing defaults:** when exporting/importing company or employee templates, strip memory, transcripts, keys and Bridge addresses; imported MCP servers start unapproved and automations start paused. | Makes the planned Marketplace safe by default. | `aai-skills` packaging, `aai-org` templates; Marketplace (planned) | S |
| 10 | **Undo receipts for settings changes** (autonomy level, model policy): a one-line confirmation with Undo instead of a modal. | Faster, less fearful configuration. | desktop `components/` toast + `aai-app` command | S |

Suggested order: 5 and 1 (safety), 2, 3, then 4, 6, 7; 8 to 10 as capacity allows.

## 6. Deliberately NOT copy

- **Full access as the default autonomy.** Their personal default is the permissive mode; ours is Ask first and must stay so. The model must never authorise itself.
- **Plaintext secrets in config files** (their README admits this for several key types). Keep everything in Windows Credential Manager.
- **Provider-native permission modes as the safety layer** ("Approve for me" delegates to the vendor's own reviewer). Our gatekeeper is our code, outside any model; do not outsource it.
- **Letting agents drive the host desktop** as a default capability. Our `aai-wintest` app automation should stay task-scoped, evidence-producing and approval-gated.
- **500+ app connectors via a third-party broker** that queues events on the vendor's service. It breaks our local-first data story; MCP servers the owner approves are enough.
- **Chat-first "bots as contacts" UI.** Our product is companies with tasks, acceptance criteria and reviews; a contact list would dilute the definition of done.
- **Engine-specific features** (voice vendors, cloud desktops) that only work on one provider; they conflict with "a model is a replaceable worker".
- **Any wording, icons or avatars** from their product (Apache-2.0 code is still not to be copied per project rules).

## 7. Not verified

- Repository star/fork/commit counts and release dates.
- Prices of the Pro/Cloud plans and the "licensed monthly spend limit".
- Whether the Windows build has feature parity with macOS.
- Whether AmericanAI already enforces budgets anywhere (only the budget view was found).
- All UX claims are from documentation; nothing was run.
