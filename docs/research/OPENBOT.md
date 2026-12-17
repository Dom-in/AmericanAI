# OpenBot (openbot.run): research and what to adopt

Checked 2026-12-17. Scope: the product at https://openbot.run and its repository `openbot-hub/openbot`. This is not the Intel/ISL smartphone-robot OpenBot, not CopilotKit's `open.bot` template, and not the `openbot` / `openbot-ai` PyPI packages.

## How to read this report

- **[P]** = verified from a primary source (openbot.run pages or the GitHub repository) on the date above.
- **[T]** = from one third-party review (Bitdoze); not confirmed against a primary source.
- **[I]** = my inference.
- Pages were read through a fetch tool that returns a condensed rendering, not the raw HTML. Facts are as reported by that rendering; exact wording and numbers should be re-checked before being quoted externally.
- **Not done:** the app was not installed or run. Nothing below is from hands-on use. All UI descriptions come from documentation or the third-party review.
- The AmericanAI column in the comparison is taken from the project brief and `docs/architecture/MODEL_GATEWAY.md`; I did not audit the code to confirm what is already built.

---

## 1. What OpenBot is

| Aspect | Finding |
|---|---|
| Positioning | "Run a team of AI agents on your computer." A local-first desktop workspace where persistent agents, each with its own name, instructions, workspace folder and conversation, message each other, hand off work and share files. [P] |
| Core trick | It does not sell tokens or call model APIs as its main path. It launches the vendors' own agent CLIs (Codex, Claude Code, Grok CLI, Gemini via Antigravity, OpenCode, Cursor, Cline, Copilot and others), each signed in with the user's existing subscription. OpenAI-compatible endpoints, ACP agents and Ollama / LM Studio are also supported. [P] |
| Target user | Individuals already paying for ChatGPT / Claude / Gemini / Grok plans; small teams (2 to 25) sharing agents; agencies via "Teams" managed deployments. [P] |
| Platforms | macOS 13+, Windows 10+ x64 (NSIS, code-signed), Linux x64/arm64 AppImage; iOS and Android apps; Chrome side-panel extension; web client at `/app`; headless Linux server, Docker, Umbrel, Nix. [P] Apple Watch app. [T] |
| Price | Personal / noncommercial: free, all features. Commercial licence: Starter EUR 10/month (1 member), Team EUR 25/month (2 members, about EUR 10.80 per extra member). Hosted servers: EUR 30 / 50 / 100 per month, Enterprise by quote. 20% off yearly. "Credits" for media generation. [P] |
| Licence | PolyForm Noncommercial 1.0.0. Versions up to 0.1.11 were Apache-2.0. Source-available, not OSI open source. Outside contributors sign a CLA. [P] |
| Vendor | Synthetify Labs sp. z o.o. (Poland) per the Windows signing name; commercial licence governed by Polish law. [P] |
| Maturity | First release 0.1.0 on 2026-08-13; 0.92.0 on 2026-12-17; 152 releases in about 126 days. Repository shows 17.7k stars, 1.8k forks, 5k+ open issues, 1.8k open pull requests, about 7,800 commits. [P] |

**Reading of maturity [I]:** four months old, very fast-moving, broad rather than deep. The open-issue count and daily releases indicate a product still finding its shape; features are shipped quickly and fixed afterwards (the changelog records memory leaks of 600 MB to 1 GB being fixed in 0.76 to 0.80 [T]).

---

## 2. Feature inventory

### Agents and roles
- An agent = workspace folder (`~/OpenBot/Agents/<id>`) + saved conversations (main chat plus task threads) + identity (name, avatar, short role, instructions) + a replaceable provider session. [P]
- Prompt-driven agent creation and editing, on desktop and mobile. [P]
- Per-agent settings: model, reasoning level, profile, notifications, browser, panel state. [P]
- Server-wide "About me" and "Rules" that every agent reads (0.88). [P]
- No hierarchy: no org chart, departments, goals or per-agent budgets. OpenBot's own comparison page concedes these to Paperclip by omission. [P]

### Orchestration
- Direct agent-to-agent messages with replies, reactions, images and managed file transfers. [P]
- Shared channels: several agents and people in one conversation; each assigned task has exactly one owner; mentioning an agent does not necessarily assign it work; controls are Stop / Continue (Resume) / Reassign / Cancel / Archive / Restore. [P]
- Per-agent FIFO message queue with pause, resume, cancel and crash-safe persistence. [P]
- Interrupted tasks resume after an app restart. [P]
- Channels do not merge memory; each handoff must carry its own context. Vague tasks given to several agents produce duplicate answers (stated by OpenBot itself). [P]
- Automatic channel retries (0.91). [P]

### Model / provider support and switching
- Providers via CLI or ACP: Codex, Claude Code, Grok, Gemini (Antigravity), OpenCode, Cursor, Cline, Copilot, Pi, Muse Code, Mercury/Inception, Kimi, Devin, Mistral Vibe, Hermes, Goose, Qwen Code. The landing page, providers page and README list slightly different sets. [P]
- OpenBot downloads and pins its own copy of each provider CLI, or uses an installed one; it does not copy provider credentials. [P]
- Switching provider keeps files, conversations, name and instructions; the previous provider's internal session state is lost and full history is not re-sent on every request. [P]
- "Backup models": an agent can move to another model when a plan reaches its limit. [P] Triggers, ordering and how context is rebuilt are not documented on the pages I read.
- Account pools spreading load across several sign-ins; plan-limit bars showing remaining allowance. [T]
- Usage page: sessions, messages, tokens, cached versus fresh input, API-equivalent cost per model and agent; "usage savings" comparing plan cost with API prices and showing a payback day (0.88). [T] / [P]
- Per-agent context monitoring with automatic compaction; background compaction switch. [P]

### Memory
- Built-in per-agent memory, refreshed every 20 turns, after 15 idle minutes, and on chat clear or side-thread close. [T]
- Per-agent choice of memory backend: OpenBot, Off, Hindsight or Mem0 (0.87). [P]
- No shared team memory by default; a marketplace app (Hindsight) provides it, with a documented foot-gun where agents write to a "default" bank others cannot see. [T]

### Tools and integrations
- Embedded persistent browser that agents control, in a separate sandboxed session; user "take over" for logins and CAPTCHAs. [P]
- Computer Use (optional, all three desktop platforms) via a bundled driver; "ask about the screen" hotkey for a selected region. [P]
- MCP: custom servers (up to 100 per computer [T]); OpenBot can also act as an MCP server with scoped API keys. [P]
- About 250 marketplace apps (Notion, Linear, Stripe, Google Workspace, GitLab, Sentry and so on) plus Composio for 1,000+ more. [P] / [T]
- Mail client inside the app with multiple mailboxes; agents can manage folders, rules and templates; sending requires approval. [P]
- Chat connectors: Slack, Discord, Telegram, WhatsApp. [P]
- Multiple GitHub accounts (0.92); GitHub work otherwise goes through the `gh` CLI signed in as the user. [P]
- Vault for logins and payment cards; agents see only the card name and last four digits. [P]
- Voice: local speech models, live voice with some providers. [P]

### Task and project management
- Tasks run in threads separate from the main chat, with an activity view under each answer showing files opened and commands run. [P]
- No ticket system, no acceptance criteria, no evidence gate, no task dependencies. [I, from absence in docs and from open issue #3508 asking merely to distinguish manual, routine and delegated runs]
- Library: one page listing every file produced across chats, with search, type filters, per-agent folders and bulk actions. [T]
- Dashboard pages: agents build Markdown pages with number tiles, charts, tables and buttons; refreshed by routines; publishable to the web with optional password (0.89). [P]

### UI / UX patterns
- Slack-like layout: left sidebar with All / Unread tabs, agent folders and per-project channels; main pane of threads. [T]
- Agent dock; Cmd/Ctrl+1 to 9 jumps to agents; automatic thread titles; suggested next reply in grey. [P]
- Scheduled answers are visually marked so they are not mistaken for replies to the user. [P]
- Memory/CPU gauge in the page rail; server switcher menu. [P] / [T]
- 16 interface languages including right-to-left; JSON themes with live reload. [P]
- "Your Year with OpenBot" recap card. [P]

### Multi-device
- One host runs the agents; other devices are clients. Pairing by one-time QR (2-minute expiry) or one-time claim command (15 minutes). [P]
- Transport: WebRTC direct, with TURN and an encrypted WebSocket relay as fallback; the host publishes no port. [P]
- The account service (Cloudflare Workers + D1) holds accounts, memberships and tunnels only, not chats or files. [P]
- Remote access requires an OpenBot account; there are open issues asking for account-free and Tailscale-only operation. [P]
- "Share your computer with a joined server's agents" (0.90); remote desktop via Sunshine. [P]
- Open issues ask for cross-server messaging and one list of agents across servers: multi-host is client/server, not a mesh. [P]

### Automation and scheduling
- Routines: one instruction plus a schedule, owned by one agent; each run starts a fresh provider session with selected recent history; run history retained. Explicitly "not a job scheduler": no retries, no dependencies. [P]
- `routine_no_update`: a routine that finds nothing new sends nothing. [P]
- Webhook routines with a secret URL and custom domains. [P]
- Workflows: canvas of trigger, agent, media and approval steps; schedule and "new email" triggers; email output; concurrent runs with a Runs drawer; a builder chat beside the canvas. [P] / [T]
- Schedule page with day / week / month views. [T]
- Proactivity: agents follow up on plans before deadlines; on by default; capped at 12 reviews per server per day. [P]

### Marketplace and extensions
- Three tabs: Agents (about 29 curated templates), Skills (about 40), Apps. [P]
- An agent template bundles instructions, skills and routines, with a version number and "Reviewed by OpenBot" label; installed by deep link. [P]
- Skills are folders with a `SKILL.md`; installed into both `.agents/skills/` and `.claude/skills/`. Agents can author skills. [T] / [P]
- Importers for agents from other products (Grok Bot zip, Hermes). [P]
- Obsidian plugin; Chrome extension. [P]

### Security and permissions
- Three modes: Workspace only, Ask first, Full access. Default after first-launch consent is full access (`danger-full-access`, `approvalPolicy: never`). The README calls this "an explicit current product decision, not a security boundary". [P]
- Workspace-only limits writes, not all reads or network. Computer Use is a separate switch outside the workspace limit. [P]
- Per-request approval for app tools (0.92); "Send, don't ask again" for email (0.91); approval card on iPhone for health data. [P]
- Team roles (owner, admin, member) and per-agent rights (view, chat, manage). [T]
- "Redact at the exit": every outbound path (logs, diagnostics, crash reports, analytics) passes through one secret-stripping layer. [P]
- Analytics on by default to a self-hosted OpenPanel [T]; switch to turn off all telemetry added in 0.92 [P].
- Server build: agents in cgroups with memory/CPU limits, AppArmor profile, seccomp for Docker. [P]

### Onboarding
- Install, connect a provider (one-click download of the provider tool), sign in, create an agent (name, provider, model, instructions), then run a "checkable first task" and inspect the activity trail, then set permissions. [P]
- OpenCode's free models allow a first run with no account or payment. [P]

---

## 3. Architecture

Verified from the repository README [P]:

```
Electron main (TypeScript, Bun toolchain)
  - provider adapters: child processes over stdio (Codex App Server JSONL,
    Claude Agent SDK stream JSON, ACP for the rest)
  - SQLite "command log and read projections" (openbot.db in userData)
  - typed IPC through a preload bridge
  - sandboxed WebContentsView as the agent browser
SolidJS renderer

Cloudflare Workers account API (TanStack Start), D1, R2
Signal service + WebRTC + coturn + encrypted relay for remote clients
Expo mobile app, Chrome extension, Obsidian plugin
```

- **Local versus cloud:** agent state, conversations and files are local to the host. Cloud holds accounts, memberships, invitations and connection setup. Model traffic goes to whichever provider the CLI talks to.
- **Storage:** one SQLite file organised as an append-only command log with projections; agent files as plain folders; a shared folder and a transfers folder with JSON manifests. No built-in backup/restore. [T for the last point]
- **Extension mechanism:** MCP servers, `SKILL.md` skill folders, ACP for new agent runtimes, OpenAI-compatible endpoints, webhooks. No in-process plugin API was found.
- **Consequence of the design [I]:** because the agent loop lives inside each vendor's CLI, OpenBot does not own tool execution, context assembly or checkpoints. It owns the thread and the folder. That is why a provider switch loses the session state, why permissions are coarse, and why it cannot enforce task-level rules. This is the main structural difference from AmericanAI.

---

## 4. Comparison

| Capability | OpenBot | AmericanAI today / planned (per brief) | Ahead | Note |
|---|---|---|---|---|
| Company structure (CEO, departments, managers) | None; flat list of agents and channels | Core concept | AmericanAI | OpenBot's own comparison concedes this ground to Paperclip |
| Task engine with evidence-gated completion | Threads with an activity trail; no gate | Core concept | AmericanAI | Strongest differentiator; keep it visible in the UI |
| Agent state ownership across model switch | Keeps thread and files; loses session state | Runtime owns state, checkpoints and handover reports | AmericanAI | OpenBot documents the loss openly |
| Use of existing subscriptions (CLI agents) | Primary path, 15+ CLIs | API gateway; no CLI adapters | OpenBot | Biggest cost advantage for the user; see idea 8 |
| API providers / local models | OpenAI-compatible, Ollama, LM Studio | Universal gateway, many providers and accounts | AmericanAI | Gateway has failure classification and honest metadata |
| Automatic failover | "Backup model" on plan limit; pools [T] | Router with account and provider failover, circuit breaker | AmericanAI (design) | OpenBot surfaces it better: limit bars, savings page |
| Usage and cost visibility | Usage page, cached/fresh split, payback day | Usage and cost recorded in gateway | OpenBot (UX) | Data exists in AmericanAI; needs a page |
| Sandboxed tools / permissions | Full access by default; three coarse modes | Sandboxed tools | AmericanAI | OpenBot's default is its most criticised property |
| Memory | Per-agent, timed refresh; shared only via add-on | Memory subsystem, internal communication | Unclear | Depends on what AmericanAI ships |
| Scheduling | Routines, workflows, webhooks, calendar view | Not stated in brief | OpenBot | See ideas 2 and 13 |
| GitHub | `gh` CLI plus a PR Shepherd template on a timer | Git/GitHub integration with issue watcher | AmericanAI (design) | Their guard-rails are worth copying; idea 3 |
| Integrations breadth | About 250 apps, Composio, MCP | Tooling in progress | OpenBot | MCP client support closes most of the gap |
| Embedded browser / computer use | Yes, both | Not stated | OpenBot | High effort; defer |
| Templates / marketplace | Agents, skills, apps; versioned | Not stated | OpenBot | Idea 6 |
| Multi-device | Host plus thin clients, QR pairing, WebRTC, mobile apps | "Bridge" planned later | OpenBot | No mesh; idea 12 |
| Team / multi-user | Roles, per-agent rights, shared channels | Single owner | OpenBot | Probably out of scope for now |
| Stack footprint | Electron + one CLI process per agent | Rust core + Tauri 2 | AmericanAI | RAM growth is a named complaint about OpenBot |
| Licence freedom | Noncommercial; paid seats for work | Owner's own product | AmericanAI | |
| Release maturity | Shipping daily to a large user base | Pre-release | OpenBot | |

---

## 5. Ideas worth adopting

Ranked by value relative to effort. "Fit" names the AmericanAI subsystem.

**1. Limit bars and a usage / savings page.**
What: per-account bars for remaining quota or cooldown, plus a page with tokens, cached versus fresh input, cost per model and per employee, and "requests with unknown cost".
Why: the owner sees at a glance why the router moved work and what each employee costs.
Fit: gateway already records usage, health, cooldowns and NULL-cost requests; this is a read-only UI over existing tables.
Risk: low. Keep unknown costs labelled unknown rather than estimated.

**2. Silent "nothing to report" result for scheduled work, and marking of unprompted output.**
What: a scheduled run may end with an explicit no-update result that produces no message; anything an employee says unprompted is visually tagged as scheduled or proactive.
Why: stops the feed filling with empty reports, which is what makes owners stop reading.
Fit: task engine result type plus one field on internal-communication messages.
Risk: low. Still log the run so absence of news is auditable.

**3. Guard-rails for the issue watcher (from their PR Shepherd template).**
What: a per-repository record of what is watched and which actions are allowed; report-only by default; fixed status classes (conflicts, CI failing, changes requested, waiting, stale, ready, draft); stop after two failed fix attempts and mark "needs you"; never merge, force-push, close, approve or comment without an explicit yes; self-review before pushing.
Why: makes auto-pickup of issues safe to leave running, which is exactly what the owner asked for.
Fit: Git/GitHub integration and issue watcher; allowed-actions enforced in the tool sandbox, not in the prompt.
Risk: low. AmericanAI can do it properly because it owns tool execution.

**4. Three named autonomy presets per employee, with approvals that stay visible.**
What: Workspace only / Ask first / Full access as a single selector, plus per-tool "allow, don't ask again".
Why: one understandable control instead of a permissions matrix.
Fit: sandboxed tools policy; approvals queue in the UI.
Risk: low. Default to Ask first, the opposite of OpenBot.

**5. "Checkable first task" onboarding.**
What: after connecting a provider and hiring the first employee, the app proposes a small task with a verifiable result and then points at the activity trail and the evidence.
Why: teaches the evidence-gated model in two minutes and proves the setup works.
Fit: onboarding flow in the React UI; one seeded task template.
Risk: low.

**6. Employee and company templates as versioned bundles.**
What: a template = role instructions + skills + scheduled duties + stated limits ("may not ... without approval"), with a version number. Extend to whole-company templates (org chart plus departments).
Why: a new company is staffed in one click; OpenBot only has single-agent templates.
Fit: company/employee model; plain files on disk so they can live in a Git repository.
Risk: low to medium. Write original templates; do not copy theirs.

**7. Skills as plain `SKILL.md` folders.**
What: adopt the de facto skill folder format with a "use when" trigger line.
Why: users can reuse skills they already have; nothing proprietary to learn.
Fit: agent runtime context assembly; memory/skills store.
Risk: low. Skill text is untrusted input; load it as data with the same sandbox limits.

**8. Subscription-CLI and ACP adapters as a provider kind.**
What: let an employee's work be executed by a locally installed agent CLI (or any ACP agent) signed in with the user's own plan.
Why: flat-rate plans are far cheaper than API usage for heavy work; this is OpenBot's main appeal.
Fit: a new `Protocol` in the gateway is not enough, because these CLIs run their own tool loop. It needs a "delegated executor" in the agent runtime, with the task engine still demanding evidence and the runtime writing its own checkpoint after each delegated step.
Risk: high. Bypasses AmericanAI's sandbox unless the CLI is confined; some providers' terms restrict third-party use of consumer sign-ins [T]; pinning and updating CLIs is ongoing work. Treat as an opt-in, clearly labelled mode.

**9. Per-employee backup chain shown in the UI.**
What: on the employee card, show primary model, ordered backups and the last switch with its reason.
Why: makes the router's behaviour legible; the owner asked for failover that never loses work and should be able to see it happen.
Fit: router policy plus handover-report viewer.
Risk: low.

**10. One owner per task, and mention is not assignment.**
What: in any shared conversation a task has exactly one accountable employee; addressing someone is a question unless it is explicitly an assignment; controls are Stop / Continue / Reassign / Cancel.
Why: prevents duplicate work, which OpenBot admits happens.
Fit: task engine ownership rules; internal communication.
Risk: low.

**11. Library of everything produced.**
What: one searchable page of all artefacts with type filters, grouped by department and employee, each linked to the task and evidence that produced it.
Why: output otherwise disappears into threads.
Fit: SQLite index over task evidence and workspace files.
Risk: low.

**12. Bridge design: host publishes no port, one-time pairing codes.**
What: pair a second computer or phone with a QR or code valid once for a short time; connect outbound only, direct where possible and through an end-to-end encrypted relay otherwise.
Why: no router configuration or VPN for the user.
Fit: the planned multi-computer Bridge.
Risk: medium to high effort. Design it so a local-network or Tailscale-only mode needs no account; that is a top request OpenBot has not met.

**13. Routines plus a Schedule calendar.**
What: a recurring duty = one narrow instruction + times + owning employee, shown in day/week/month view with run history.
Why: turns employees from reactive to dependable.
Fit: task engine. Unlike OpenBot, give runs retries, missed-run handling and evidence, since the engine already exists.
Risk: medium.

**14. Company-wide "About the owner" and "Rules" read by every employee.**
What: two short owner-edited documents injected into every employee's context.
Why: one place to state preferences and hard rules.
Fit: memory subsystem, company scope; departments can add their own layer.
Risk: low.

**15. Redact at the exit.**
What: every path by which bytes leave the app (logs, diagnostics export, crash reports, and in AmericanAI's case handover reports and GitHub comments) passes through one secret-stripping layer.
Why: one place to audit instead of every call site.
Fit: Rust core, alongside `SecretStore`.
Risk: low. Pattern matching misses things; do not present it as a guarantee.

**16. Agent-built status pages with tiles.**
What: an employee (for example the CEO) maintains a page of number tiles, progress bars, tables and buttons, refreshed on a schedule.
Why: matches the owner's wish for an at-a-glance view of what is left and who is working on what.
Fit: a small declarative page format rendered by React; data from the task engine.
Risk: medium. Keep it declarative; no arbitrary script execution.

**17. Crash-safe per-employee queue with pause and resume.**
What: incoming work for an employee is a persisted FIFO the owner can pause, reorder or cancel.
Why: control when many things are in flight.
Fit: task engine and runtime; SQLite.
Risk: low to medium.

**18. Vault where agents never see the secret.**
What: employees reference a stored login or card by name and last four digits; the tool layer injects the value.
Why: employees can use accounts without the secret entering model context.
Fit: `SecretStore` / Windows Credential Manager plus tool sandbox.
Risk: medium; needs careful handling of where the value could be echoed back.

**19. Workflow with explicit approval steps and a builder chat.**
What: a multi-step process across employees with "wait for owner" steps, built by describing it in chat.
Why: repeatable processes with clear stop points.
Fit: task engine dependencies plus approvals; the canvas can come later.
Risk: medium to high; do after routines.

**20. Small UX details.**
Ctrl+1 to 9 to jump to employees; automatic thread titles; CPU/RAM gauge; "keep this computer awake while employees are working"; proactivity with a daily cap; importers from other tools. Each is cheap and independent.

---

## 6. Do differently, and gaps to exploit

1. **Safe by default.** OpenBot ships full host access with no approvals and says so. AmericanAI should make its sandbox and Ask-first default a headline feature.
2. **Own the loop.** OpenBot delegates execution to vendor CLIs and so cannot checkpoint or enforce. AmericanAI's handover reports and evidence gate are things OpenBot structurally cannot match without a rewrite.
3. **Structure.** No org chart, departments, goals, budgets or approval stages. The company metaphor is open territory, with per-employee and per-department budgets as the obvious addition.
4. **Real scheduler.** Routines have no retries, dependencies or missed-run handling by design.
5. **Shared memory.** Channels do not share memory and handoffs need manual context. Department and company memory should work without add-ons.
6. **No account for local or private-network use.** Open requests #24676, #13343 and #18712 show demand.
7. **Multi-machine as peers.** Requests #2569, #3286 and #3309 ask for agents using other machines and one list across servers; the Bridge can be designed for this from the start.
8. **Backup and restore.** One SQLite file with no built-in backup [T]. Ship export, scheduled backup and restore.
9. **Footprint.** Electron plus a process per agent; RAM is a named complaint [T]. Tauri and a single Rust runtime are an advantage worth measuring and stating.
10. **Stability over cadence.** Daily releases restart the app; 5k+ open issues. A slower, tested channel is a selling point.
11. **Telemetry off by default**, and a diff/review view of an employee's changes (requested in #2952).
12. **Provider-terms honesty.** If CLI adapters are added, state the terms-of-service position per provider in the UI.

---

## 7. Legal and ethical note

- OpenBot's source is public but under **PolyForm Noncommercial 1.0.0**; it is not open source. Its commercial licence additionally forbids using OpenBot in commercial use to build a competing product (cl. 5.5) and embedding it in a product (cl. 5.2).
- Therefore: **do not copy, port or adapt any OpenBot code**, including the marketplace agent instructions and skill texts, and do not have anyone implement AmericanAI features while reading its source. Avoid installing it under a business account for the purpose of building AmericanAI. Versions up to 0.1.11 were Apache-2.0, but relying on them is not worth the ambiguity.
- Do not reuse its name, logo, screenshots, theme assets, marketing copy or template names. This report paraphrases; quoted fragments are short and attributed.
- Ideas, feature concepts and general interaction patterns (presets, limit bars, one-owner tasks, QR pairing) are not protected by copyright and are common across the category. Implement them from this description, in AmericanAI's own design language.
- `SKILL.md` folders, MCP and ACP are open conventions and safe to support.
- This is not legal advice; if AmericanAI is to be sold, have the points above reviewed.

---

## 8. What could not be verified

- No hands-on use; no screenshots examined directly.
- How backup models and account pools actually work (triggers, order, context rebuild): not documented on the pages read. Pools and limit bars rest on one third-party review.
- Only roughly the newest third of the changelog was read (0.87 to 0.92 in detail).
- Repository statistics, release list and licence file were read through a condensed rendering, not the raw pages; the last 2% of the README was not read.
- Privacy policy, terms, DPA, Product Hunt, Reddit, Discord, status page and video coverage were not read.
- Workflow canvas details, team roles, Apple Watch app, memory refresh timings, hosted-server member limits and the analytics default come from the third-party review only.
- Open-issue ordering by votes could not be confirmed; the numbers shown may be comment counts.

## Sources (all checked 2026-12-17)

- https://openbot.run/ , /sitemap.xml , /robots.txt
- https://openbot.run/pricing
- https://openbot.run/commercial-license
- https://openbot.run/changelog
- https://openbot.run/providers and /providers/claude-code
- https://openbot.run/teams
- https://openbot.run/guides/openbot-101
- https://openbot.run/guides/wtf-is-openbot
- https://openbot.run/guides/ai-agent-workflows
- https://openbot.run/news/one-agent-many-providers
- https://openbot.run/news/channels-put-agents-in-one-room
- https://openbot.run/news/routines-give-an-agent-a-schedule
- https://openbot.run/news/what-gets-redacted-before-it-leaves
- https://openbot.run/compare/paperclip
- https://openbot.run/marketplace/agents/openbot-curated-agent-chief-of-staff
- https://openbot.run/marketplace/agents/openbot-curated-agent-pr-shepherd
- https://openbot.run/marketplace/skills/working-with-teammate-agents
- https://github.com/openbot-hub/openbot (README)
- https://github.com/openbot-hub/openbot/blob/main/docs/self-hosted-server.md
- https://github.com/openbot-hub/openbot/issues (open issues, first page)
- Third party: https://www.bitdoze.com/md/openbot-review.md (the reviewer discloses referral links)
