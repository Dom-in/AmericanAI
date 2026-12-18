# AppuBot (appu.bot): research and what to adopt

Checked 2026-12-18. Scope: the public site https://appu.bot/ (home, /faq, /teams, /bots,
/compare, /releases, /news/talk-to-your-bots, /guides/let-ai-use-your-mac-safely) and the
public repository https://github.com/sarthakguptadev/AppuBot. Nothing was installed, signed
up for or run. Ideas only: no code, assets, icons or wording are taken.

**Markers:** [P] stated on a primary source above on the date checked. [I] my inference.
[U] could not verify. Pages were read through a fetch tool that returns a condensed
rendering, so numbers and wording should be re-checked before quoting externally.

---

## 1. What it is and who it is for

| Aspect | Finding |
|---|---|
| Positioning | "AI teammates you can give real work to": you describe a job in a sentence and a bot does it in your browser and desktop apps (Gmail, Slack, Notion and so on). [P] https://appu.bot/ |
| Audience | Individuals and small teams handing routine office work to AI: sales, marketing, finance, support, ops, founders, HR, legal, research. Not specifically software building. [P] https://appu.bot/teams |
| How agents run | Wraps existing agent CLIs over the Agent Client Protocol (Claude Code, Codex, GitHub Copilot, Cursor, Grok, OpenCode), signed in with the user's own subscription. Local models via Ollama / LM Studio, no key. [P] GitHub README, home |
| Platforms | macOS 14+, Windows 10 2004+ (x64/Arm), Linux AppImage/.deb (X11), web app, iPhone and Android apps. [P] home |
| Tech | Electron + TypeScript/React, Swift macOS helper, Node 22, pnpm/Turborepo. [P] README layout; exact language split did not render [U] |
| Licence | Desktop app Apache-2.0; name, logo, icon, phone apps and Cloud excluded. [P] /faq, README |
| Maturity | 144 stars, 22 forks, 16 open issues, 615 commits; several releases per day in Dec 2026. [P] GitHub, /releases. Small but fast-moving. [I] |

## 2. Core features and UX patterns

- **Bots with a Job, Instructions, agent + model, enabled apps, channel and routines.** Creation path: create bot, write job, pick agent and model, enable only the apps it needs, connect a channel, ask for a routine, allow it on the card. [P] https://appu.bot/bots
- **Job directory:** grid of ready-made bots (Accounting, Inbox manager, Recruiter, QA tester, Chief of staff...), each card a name plus one sentence; bots ship "with their instructions and routines". 18 bots, 22 skills, "1,949 apps" claimed. [P] /bots, home
- **Chief of staff bot:** summarises other bots' activity and proposes new bots or instruction changes, which you approve. [P] /bots
- **Teach a task:** you do a job once while the app watches; it saves the steps as a skill and repeats them. [P] /faq, /compare
- **One main chat per bot, work split into parallel threads;** sidebar shows each chat's activity, unread state and "waiting on you". [P] /releases 2026.1207.1, 2026.1201.3
- **All computers view:** one sidebar listing bots on every machine (local and cloud) with live status. [P] /releases 2026.1208.1, 2026.1207.2
- **Dec 13 release** added Workflows, Dashboard, Library, Planning, Marketplace and Usage pages, chat tabs with back/forward. Details of those pages not published. [P] /releases 2026.1213.1; contents [U]
- **Model picker:** each model shows its own effort levels; older models folded under "Show more"; search across model names. [P] /releases 2026.1202.1
- **Messaging channels:** Telegram, WhatsApp, Slack, Discord, iMessage; only accounts you approve with a code shown on your computer may talk to a bot. [P] /faq, home
- **Voice:** in-chat voice with interruption; tray "Talk to" call card; global push-to-talk (Ctrl+Alt+Space on Windows); dictation; local speech models selectable. [P] https://appu.bot/news/talk-to-your-bots
- **Computer use:** bot clicks and types inside an app's window, mostly without taking your mouse; each click shows a small pointer with the bot's face; a per-bot switch. [P] /faq, safety guide
- **Right-click menus everywhere; drag to reorder bots, order synced.** [P] /releases 2026.1208.2, 2026.1207.2

## 3. Agents, models, safety, pricing

**Agents and automation.** Bots are persistent, each with memory, skills and instructions you can read and edit. Routines run on schedules (hourly, weekdays, custom, e.g. a 9:00 inbox digest). No hierarchy, departments, acceptance criteria or evidence-gated completion are described. [P] /faq, README; absence [I]

**Models and providers.** Uses the AI plan you already pay for: Claude, ChatGPT/Codex, Grok, Cursor, Copilot, Google AI; agent list also names Gemini, Goose, Amp, Qwen, Mistral. **Backup models** set globally or per bot: when the main model hits its limit, is signed out or stops responding, the next backup answers, and the bot **returns to its main model once it works again**. [P] home, /faq

**Safety and permissions.** Four per-bot levels: Ask, Edits, Auto, Full access. On Ask a pending question waits as long as needed. "A few destructive commands, like wiping a disk, are refused at every level." Approval prompt offers Allow once / Always allow / Reject (from screenshot alt text). Every system action on the computer appears in an access log. Watch live and stop at any time. [P] /faq, README. No undo, tamper-evidence or global emergency stop described. [U]

**Pricing (as stated 2026-12-18).** Desktop app free, no account, card or key. Cloud plans with a hosted Linux desktop and included Claude usage: Starter $19/mo (1 user, $10 Claude), Pro $49/mo (2 users, $24 Claude), Ultra $109/mo (5 users, $54 Claude); 3-day trial for $1; yearly = 2 months free; USD plus tax; >5 users or self-hosting by contact. [P] home, /faq. Note: release 2026.1214.1 says "Billing drops team plans" while /teams still describes shared plans; which is current is [U].

**Privacy.** Local: data stays on the machine except what goes to the AI provider plus anonymous usage counts. Cloud: chats encrypted device-to-cloud, but AppuBot and its host have technical access. [P] /faq

## 4. What AppuBot does better than AmericanAI today

Compared against README.md, ROADMAP.md, docs/user-guide/ and apps/desktop/src/app/nav.ts:

1. **Uses subscriptions people already pay for.** Our guide states plainly that we need API keys and do not use chat subscriptions (docs/user-guide/accounts-and-models.md). AppuBot's whole cost story rests on this.
2. **Return-to-primary after failover, configurable per worker in one place.** We fail over well (handover reports), but per-employee "backups" and automatic return to the main model are not a visible user setting. [I]
3. **"Always allow" on an approval.** Our Reviews offer Allow once / Deny only, so a repeated safe action keeps interrupting the owner.
4. **Attention signals.** Per-chat "waiting on you" and unread state in the sidebar; we have a notification bell and Reviews, but no per-employee/per-thread waiting badge in navigation. [I]
5. **A self-improvement role.** The chief-of-staff bot proposes new bots and instruction changes for approval; our learning is lessons from reviews, and outcome-driven learning is "not started" (ROADMAP phase 13).
6. **Learning by demonstration** (Teach a task). We have skills as packages but no way to turn something done once into a skill.
7. **Reach outside the desktop:** phone, messaging channels, voice. Communication is "planned" in nav.ts and Bridge is engine-only.
8. **Template catalogue presented as jobs.** Clear, browsable "a bot for every job" cards; our company templates exist but the Marketplace is planned.

Where we are ahead [I]: org hierarchy and delegation, CEO planning with approval, acceptance criteria with evidence, handover reports with idempotent tools, tamper-evident audit log, global emergency stop, credential storage in Windows Credential Manager, software building and testing focus.

## 5. Ideas to adopt (prioritised)

| # | Idea | Why it helps our users | Where | Effort |
|---|---|---|---|---|
| 1 | **"Always allow" as a scoped standing grant** on a held action: same tool + same argument pattern + this employee (or company), with expiry, listed and revocable on the employee page, never offered for critical actions, every use audited. | Cuts approval fatigue without weakening the "model cannot authorise" rule; the owner stays in charge of the scope. | `aai-security` (grant store), `aai-tools` gatekeeper, Reviews + EmployeePage | M |
| 2 | **Hard-refused actions at every autonomy level** (disk wipe, format, deleting the data folder, credential export), shown as a fixed list in Approvals and safety. Verify what `aai-toolkit` shell already blocks first [U]. | Makes "Full access" safe to offer; a clear promise the owner can read. | `aai-tools` / `aai-toolkit` shell policy; docs/user-guide/approvals-and-safety.md | S |
| 3 | **Per-employee backup models with automatic return to the primary** once its account recovers, shown on EmployeePage and in the Resources fallback preview. | Owners see and control which model each employee falls back to; quality returns to normal by itself after a limit resets. | `aai-router` (employee model policy, recovery hook), `aai-app/src/work.rs`, EmployeePage, Resources | M |
| 4 | **"Waiting on you" and unread badges** per employee, task and assistant thread in the rail/context list and on the Agents screen, with a single count in the title bar. | The owner sees where they are the bottleneck without opening Reviews. | `aai-app/src/views.rs`, AppShell.tsx, nav context list, Agents page | S |
| 5 | **Chief-of-staff proposals:** a role (or the main assistant) that periodically reads activity, reviews and reports and proposes hires, instruction edits or new automations as drafts the owner approves, same flow as CEO planning. | Turns our audit/review data into improvements; fills phase 13 without autonomous self-modification. | `aai-assistant` + `aai-planner` (draft/approve), `aai-automation` schedule, Planning or assistant screen | M |
| 6 | **"Save this run as a skill"** from a completed, approved task: draft a `SKILL.md` from the transcript, tools used and review lessons; owner edits and approves before it can be granted. A demonstration recorder via `aai-wintest` could come later. | Lets good work be repeated reliably; a practical version of Teach a task suited to software work. | `aai-skills`, `aai-runtime` transcript export, Tasks/Reviews action, Skills page | M (recorder: L) |
| 7 | **Subscription-backed coding agents as a provider type:** run Claude Code / Codex / Copilot CLIs (ACP where available) as an employee's "worker", under our gatekeeper and worktrees. Check each vendor's terms before shipping; keep API keys as the default. | Large cost saving for owners who already pay for plans; closes AppuBot's main advantage. | `aai-gateway` (new adapter), `aai-runtime`, AI Accounts screen | L |
| 8 | **Jobs-style template gallery:** company and employee templates as cards with one sentence, the roster and the automations they include, before Marketplace ships. | Faster first success; shows what a company is for. | CompaniesPage template picker, `aai-org` templates | S |
| 9 | **Model picker detail:** per-model effort/reasoning levels, older models under "Show more", search over model ids and aliases. | Less noise as the registry grows; correct options per model. | Workspace and EmployeePage model pickers, AI Models | S |
| 10 | **Remote approvals over a paired channel** (Telegram first, or Bridge phone later), access only for accounts paired with a one-time code shown on the PC; approvals and stop only, no new work. | Owner can unblock or stop a company while away from the desk. | `aai-comms`, `aai-bridge` pairing, Settings | L |

Order rationale [I]: 1 to 4 build directly on shipped Reviews, router and views code; 5 and 6 use built engines; 7 and 10 need new external surface and terms review.

## 6. Do NOT copy

- **Hosted cloud computers with bundled AI credit.** It makes the vendor a data custodian ("AppuBot and its host have technical access") and turns us into a reseller; conflicts with our local-first, keys-in-Credential-Manager promise.
- **A "Full access" level with no exception list or global stop.** Only adopt autonomy levels together with idea 2 and our existing emergency stop and audit log.
- **Unscoped "Always allow".** A blanket per-tool allow would let model output steer into broad authority; scope it as in idea 1.
- **Reusing consumer chat subscriptions without checking provider terms.** Some subscriptions forbid automated or third-party use; our guide currently says we do not do this, and that should change only per vendor after review.
- **Headline catalogue counts** ("1,949 apps") that come from third-party connectors we have not vetted; list only MCP servers the owner has approved.
- **Removing Home and making every bot a chat** (release 2026.1207.1). Our product is companies and tasks with evidence; chat-first would hide the review gate.
- **Ship-several-times-a-day churn**, including billing changes contradicted by other pages (/teams vs 2026.1214.1). Keep our tested, phase-gated releases.
- **Voice and mobile apps now.** Useful, but far from our core (building and testing software); revisit after Communication and Bridge ship.
- **Their name, bot-face pointer, icons or copy.** Excluded from their licence and not ours to use.
