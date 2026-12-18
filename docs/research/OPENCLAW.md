# OpenClaw: research and what to adopt

Checked 2026-12-18. Ideas only: no code, assets, icons or wording copied. Nothing was installed, run, signed up for or bought.

**Markers:** [P] = primary source (openclaw.ai, docs.openclaw.ai, github.com/openclaw/openclaw) read on the date above, through a fetch tool that returns a condensed rendering, so wording and numbers should be re-checked before quoting. [T] = third-party source only. [U] = unverified. [I] = my inference.

## 0. About openclaw.co.uk

- https://www.openclaw.co.uk/ returned only a page title ("OpenClaw - Personal AI Assistant") with no readable body (likely a script-rendered page) [P]. Who runs it is **unverified** [U]. Searches found no page hosted on that domain; the official project is at https://openclaw.ai and https://github.com/openclaw/openclaw. A UK community group ("OpenClaw UK", https://www.meetup.com/openclawuk/) says it is not affiliated with the project [T], and a UK trade mark application for OPENCLAW was published in March 2026 (https://www.ipo.gov.uk/t-tmj/tm-journals/2026-010/UK00004340581.html) [T]. Whether the .co.uk site belongs to either is **unverified** [U].
- The rest of this report is about the open-source OpenClaw project, as the brief instructs.

## 1. What it is and who it is for

| Aspect | Finding |
|---|---|
| Positioning | A free, open-source personal AI assistant that runs on your own computer (or a dedicated machine) and that you talk to through the chat apps you already use [P] https://openclaw.ai |
| Audience | Individuals, families, small businesses and teams; also a shared "multiplayer" setup that differs from the personal one only by configuration [P] https://docs.openclaw.ai/start/multiplayer |
| Shape | One **Gateway** (a local control plane for sessions, tools, events and channels), clients (web Control UI, CLI, TUI), messaging **channels**, and companion apps / **nodes** that add voice, camera, screen and device-local actions [P] https://docs.openclaw.ai/concepts/architecture |
| Platforms | Installer for macOS/Linux/WSL2 and Windows PowerShell, or npm; desktop apps for Windows, macOS, Linux; a mobile app that needs a running Gateway [P] |
| Licence / price | MIT. The site says there is no paid edition; model providers charge separately [P] https://openclaw.ai (checked 2026-12-18). An "Enterprise" menu link exists but its purpose is unclear [U] |
| Scale | About 396k GitHub stars, 83k forks, 5k+ open issues (as shown 2026-12-18) [P]. Formerly "Clawdbot"/"Moltbot", created by Peter Steinberger [T] |

**Difference from AmericanAI [I]:** OpenClaw is one assistant (or a few routed agents) per install, reached from your phone. It has no companies, hierarchy, task board, evidence-gated reviews or audit chain. Paperclip describes it as "the employee" to Paperclip's "company" (see COMPETITORS.md). It does better at reach (channels, phone) and at the depth of its operator tooling.

## 2. Core features and UX patterns

- **Channels:** Discord, iMessage, Slack, Teams, Telegram, WhatsApp, Signal, Google Chat and "20+ more" [P] https://docs.openclaw.ai/channels. Your phone becomes the main interface.
- **Pairing for unknown senders:** a DM from someone new gets a pairing code; the operator approves it from the CLI. DM modes are pairing / allowlist / open / disabled. Groups are allowlisted and gated on @mentions [P] https://docs.openclaw.ai/gateway/security
- **Onboarding wizard:** a fresh install starts onboarding, which provisions Node if needed, checks model access, creates the workspace, configures the Gateway and can install it as a daemon [P] https://docs.openclaw.ai/start/getting-started
- **Control UI / dashboard** in the browser, plus a TUI and chat slash commands (`/model`, `/status`, `/approve`, `/loop`) [P] https://docs.openclaw.ai/tools/slash-commands
- **Integrations** listed on the site: Gmail, GitHub, Obsidian, a browser, Spotify, Philips Hue [P] https://openclaw.ai/integrations

## 3. Agents and automation

- **Multi-agent routing:** per-agent entries (`agents.entries.*`) override the defaults for model, skills and permissions; channel bindings route conversations to agents [P] https://docs.openclaw.ai/concepts/models
- **Automations** (`openclaw automations`, alias `cron`): schedules, condition watchers, event triggers, and sessions that are main, current, isolated (fresh) or custom. Delivery modes include failure notifications and output language. The older "heartbeat" is being migrated into ordinary scheduled jobs [P] https://docs.openclaw.ai/automation/cron-jobs
- **Inbound webhooks:** `POST /hooks/wake`, `/hooks/agent`, and named mapped hooks; Gmail Pub/Sub triggers [P] (same page)
- **Sub-agent delegation guardrail** exists in tool policy; details not read [U]

## 4. Models and providers

Source: https://docs.openclaw.ai/concepts/models [P]
- `provider/model` refs; a **primary** plus an ordered **fallbacks** list, at default and per-agent level.
- **Auth-profile rotation within a provider (with cooldowns) before falling back to another model.**
- **An automatic fallback is temporary:** it is marked as automatic, the primary is retried periodically, and the fallback is cleared when the primary recovers.
- **No primary means no guessing:** turns stop and tell the user how to pick a model.
- **Scope of a model switch:** session, agent or global (`/model -s|-a|-g`), with session as the default.
- **Model allowlist policy** with wildcards (`openai/*`), replaceable per agent; aliases cannot redirect to another provider.
- Subscription sign-ins (ChatGPT/Codex OAuth, reuse of the Claude CLI login), billed separately from API keys; `refresh_failed` state when a token cannot renew.

## 5. Safety, permissions, sandboxing

- **Trust model:** one trust boundary per Gateway; explicitly *not* a hostile multi-tenant boundary. Mixed-trust users should get separate gateways and ideally separate OS users [P] https://docs.openclaw.ai/gateway/security
- **Inbound messages are untrusted input;** external content is wrapped to limit its influence [P]
- **Tools run on the host for the main session unless sandboxing is configured** (the default is not sandboxed) [P] README, https://docs.openclaw.ai/gateway/sandboxing
- **Exec approvals** [P] https://docs.openclaw.ai/tools/exec-approvals:
  - modes: deny, allowlist, ask (on miss / always), auto (a reviewer gives allow / deny-with-reason / ask a human), full;
  - `askFallback` (no approval UI reachable) defaults to **deny**;
  - "Allow always" binds to the exact argv **and working directory**; shell chains need every segment to match; grants can be listed, revoked, and **expire** after N days; permanent grants can be switched off;
  - approval cards in the Control UI, Discord and Slack; reaction shortcuts in Matrix; plain Return does not approve on macOS (only Cmd+Return).
- **`openclaw security audit`:** findings by check ID with severity, with auto-fix where supported; an exposure runbook (pre-flight and rollback) before binding beyond loopback; an incident-response guide (contain, rotate, audit, collect evidence) [P]
- **`openclaw policy`** to inspect and test the effective policy [P]
- **Telemetry:** a daily update check is on by default; feature statistics are opt-in [P] README

## 6. Skills and plugins

Source: https://docs.openclaw.ai/tools/skills [P]
- A skill is a folder with `SKILL.md` (frontmatter `name`, `description` under 160 characters, then a body).
- **Gating by requirements:** required binaries, environment variables, config paths and OS; ineligible skills are hidden. Installer specs let the UI install missing dependencies.
- Precedence from workspace through personal/managed down to bundled skills; per-agent allowlists *replace* the default list rather than merging with it.
- The skill catalogue in the prompt has a character budget: descriptions are shortened, then dropped, and dropped skills stay findable through a `skills_search` tool.
- `skills verify` checks a "trust envelope"; operators can set an install policy. Plugins (model harnesses, channels, tools) are built on a plugin SDK and shared via **ClawHub** (https://clawhub.ai).

## 7. What it does better than AmericanAI today

Compared with README.md, ROADMAP.md, docs/user-guide/ and `apps/desktop/src/app/nav.ts` (Communication and Bridge are still "planned"):
1. **Reach:** the owner can talk to and approve from a phone or chat app. AmericanAI is desktop-only; approvals only appear on Work > Reviews.
2. **Approval ergonomics:** we offer only Allow once and Deny. OpenClaw adds scoped, expiring "allow always" grants and an automated first-pass reviewer.
3. **Self-diagnosis:** a security audit with check IDs and auto-fixes. We have audit-chain verification but no configuration health check.
4. **Model failover in practice:** rotation across credentials within a provider, and temporary fallbacks that revert on their own, are live. Our app chat still uses one chosen account (ROADMAP phase 2/3).
5. **Skill eligibility:** skills declare what they need and are hidden when it is missing. (We already budget the skill catalogue: `crates/aai-skills/src/catalog.rs`.)
6. **Onboarding to first useful result** is a single guided flow (install, model check, workspace).

## 8. Ideas to adopt (prioritised)

| # | Idea | Why it helps our users | Where | Effort |
|---|---|---|---|---|
| 1 | **Scoped "Allow always" grants:** bound to tool + exact arguments + working folder + employee, with an expiry (default 30 days), listed and revocable in one place, and a company switch to forbid permanent grants | Cuts repeated approval fatigue without a blanket "full access"; keeps every grant visible and time-limited | `aai-security` (grant store, matching), Reviews screen (third button), Settings > Approvals list | M |
| 2 | **Temporary automatic fallback that reverts:** mark a failover as automatic, probe the primary periodically and switch back when it recovers; show "on fallback since..." on the employee and in Agents | Owners keep the model they chose; cost and quality don't drift without anyone noticing | `aai-router`, `aai-workforce`; Agents and AI Accounts screens | M |
| 3 | **Rotate accounts of the same provider before changing model** (with per-account cooldown) | Several subscriptions with the same provider are a common setup; staying on the same model keeps output consistent | `aai-router` fallback order, fallback-order editor | S-M |
| 4 | **Safety check (doctor):** a "Check my setup" page listing findings with an ID, severity, explanation and a one-click fix where safe (app lock off, untrusted MCP server approved for employees, Bridge exposed, company set to Full access, skills with unmet requirements, unverified audit chain) | Turns scattered safety settings into a to-do list; good for non-expert owners | new `aai-security::checkup` module; Settings > Safety check, and a Home card when there are findings | M |
| 5 | **Approval fallback = deny when no one is reachable,** stated in the UI, and the run says plainly that the request timed out and was denied | Unattended automations can never escalate on their own | `aai-security`, `aai-automation`; Automations run view | S |
| 6 | **Owner channel for approvals and reports** (start with one, e.g. Telegram or email), with pairing by one-time code, an allowlist of exactly one owner identity, and messages treated as untrusted input | Lets the owner unblock employees away from the desk; fills the planned Communication area | `aai-comms` (channel adapter), Communication screen (`nav.ts` "communication") | L |
| 7 | **Skill requirements and eligibility:** frontmatter declares needed programs, environment variables, OS and MCP servers; ineligible skills are greyed out with the reason and are not given to employees | Prevents employees from trying skills that cannot work; makes Skills screen self-explaining | `aai-skills` (manifest, check), Skills screen | S |
| 8 | **Scope of a model switch:** when the owner changes the model in chat or on an employee, ask "this conversation / this employee / everyone" (default: narrowest) | Avoids accidental global changes | AI Workspace, Employee page, `aai-router` overrides | S |
| 9 | **Approval key safety:** require Ctrl+Enter (or the A shortcut on a focused card) rather than plain Enter to approve; Escape dismisses | Stops approvals by accidental key presses | Reviews screen | S |
| 10 | **Exposure pre-flight for Bridge:** before a computer accepts remote work, show a checklist (paired peers, what they may run, rollback) and record it in the audit log | Bridge is our most exposed surface; a checklist before turning it on prevents the misconfiguration OpenClaw suffered | `aai-bridge`, Bridge screen when built | S |

## 9. Known security problems and criticisms (do not repeat)

- **Malicious skills in the public hub:** audits reported hundreds to over a thousand malicious ClawHub skills, one campaign distributing a macOS infostealer; counts vary by source [T] https://dev.to/tiamatenity/openclaw-skill-malware-audit-341-malicious-skills-infecting-clawhub-cfk, https://gbhackers.com/openclaw-supply-chain-risk/amp/. ClawHub later added pre-listing scanning [T]. OpenClaw's security policy excludes third-party ClawHub skills from its vulnerability scope [T] https://openclaw.ai/security.md. **Lesson:** our marketplace (phase 14) needs signing, review and quarantine before it opens, and skills must never carry executable install steps that run without approval.
- **Missing integrity check in package install** leading to RCE (advisory GHSA-3VVQ-Q2QC-7RMP) [T] https://dev.to/cverports/ghsa-3vvq-q2qc-7rmp-ghsa-3vvq-q2qc-7rmp-remote-code-execution-via-missing-integrity-check-in-f53. **Lesson:** verify hashes and signatures of every package and update.
- **CVEs:** a one-click RCE (CVE-2026-25253, reportedly CVSS 8.8, fixed January 2026) and command-injection flaws (CVE-2026-24763, CVE-2026-25157) [T]; mapping between sources is inconsistent [U]. https://adversa.ai/blog/openclaw-security-101-vulnerabilities-hardening-2026/
- **Exposed gateways:** reports of tens of thousands of internet-reachable instances, many without authentication [T, low-confidence numbers] https://www.scworld.com/brief/reports-shed-light-on-more-openclaw-vulnerabilities. Container images bind to an exposed interface by default [P]. **Lesson:** loopback only, no open inbound port, authentication always on.
- **Host execution by default:** tools run unsandboxed on the host unless configured otherwise [P]; reviewers advise running it away from sensitive data [T] https://www.tomsguide.com/ai/openclaw-is-the-viral-ai-assistant-that-lives-on-your-device-what-you-need-to-know, https://www.expertsure.com/uk/ai-tools/openclaw-review/
- **Cross-conversation messaging on by default** for agents with the message tool [P]. **Lesson:** an employee's outbound messages should be limited to its own company and channels.
- **Telemetry on by default** (daily update check) [P]. We stay opt-in.
- **`curl | bash` / `iwr | iex` install** [P]. We ship a signed installer instead (still unsigned today: see RELEASE.md).

## 10. Do NOT copy

- The "one trusted operator per gateway" trust model as a product boundary: AmericanAI has users, roles and companies, so isolation between companies must hold.
- Unsandboxed host execution as the default, and a "full" mode that skips prompts. Our default stays Ask first.
- An open, unreviewed public skill/plugin hub.
- Any install path that pipes a remote script into a shell.
- The lobster branding, names (Claw, ClawHub), mascot, wording or UI.
- Breadth of 20+ channels: one owner channel done safely is worth more than many done loosely.
- Phrases like "uses a computer so you don't have to": our product promise is evidence and control, not unattended autonomy.
