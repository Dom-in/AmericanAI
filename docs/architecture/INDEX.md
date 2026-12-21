# Documentation index

Every document under `docs/`, grouped by audience, with the status of what it
describes. This file stands in for a `docs/README.md`.

**Status of this index: current as of 2026-12-17, commit `738a415` plus the
uncommitted working tree.** The code was changing while these documents were
written (three commits landed during the day). Each document states the date
and what its author did and did not verify. None of the documents written on
this date is based on running the tests or the application; they are based on
reading the source and the tests.

## Status vocabulary

| Status | Meaning |
|--------|---------|
| Built and tested | Committed; tests exist and are named in the document |
| Built, not wired | As above, but the desktop application does not use it |
| In progress | Source not yet in git, changing; described as read on the date above |
| Planned | No code |

## What a user can actually do

As of v0.1.1 on `dev`, most of the app is connected: companies, tasks, runs,
reviews, budgets, undo and rewind, the Marketplace, the phone link and more.
The root [README](../../README.md) lists what a user can do today, and its
"Known limitations" section lists what is not connected yet. The status
columns in the tables below are from 2026-12-17 and lag the code; the
architecture documents were not revised for v0.1.1.

| Document | Covers |
|----------|--------|
| [User guide](../user-guide/index.md) | How to use the app, for the owner |
| [Getting started](../user-guide/getting-started.md) | First account, first company, first task |
| [Accounts and models](../user-guide/accounts-and-models.md) | API keys versus subscriptions; fallback order; limits |
| [Approvals and safety](../user-guide/approvals-and-safety.md) | Approvals, emergency stop, audit log, app lock |
| [Extensions](../user-guide/extensions.md) | MCP servers and skills |
| [Troubleshooting](../user-guide/troubleshooting.md) | Common errors and what to do |
| [Plain-language guide](../user/GETTING_STARTED.md) | Short owner's guide with "available now" and "coming soon" labels |
| [Companies and hiring](../user/companies-and-hiring.md), [Connecting AI](../user/connecting-ai.md), [Repositories](../user/repositories.md), [Safety and budgets](../user/safety-and-budgets.md), [Telegram and Discord](../user/telegram-and-discord.md) | The plain-language guide's topic pages |

## Architecture

| Document | Subject | Status of the subject |
|----------|---------|-----------------------|
| [OVERVIEW.md](OVERVIEW.md) | Crate map, dependency rule, one task end to end, where state lives | Mixed; see its table |
| [STORAGE.md](STORAGE.md) | SQLite, migrations, conventions | Built and tested |
| [EVENTS.md](EVENTS.md) | Event bus, every event kind with publisher and payload, inconsistencies | Built and tested; payloads inconsistent |
| [MODEL_GATEWAY.md](MODEL_GATEWAY.md) | Accounts, providers, registry, usage, health | Built and tested; used by the desktop |
| [ROUTER.md](ROUTER.md) | Model selection, fallback, context fitting, policies | Built, not wired |
| [AGENT_RUNTIME.md](AGENT_RUNTIME.md) | Persistent agent runs, checkpoints, recovery | Built, not wired |
| [TASKS.md](TASKS.md) | Projects, tasks, dependencies, evidence-gated completion | Built, not wired; extension in progress |
| [ORGANISATION.md](ORGANISATION.md) | Companies, departments, employees, recruitment | Built, not wired |
| [MEMORY.md](MEMORY.md) | Scoped memory, search, context assembly, the Knowledge Base | Built, wired |
| [COMMUNICATION.md](COMMUNICATION.md) | Channels, messages, inbox, notifications | Built, not wired |
| [WORKFORCE.md](WORKFORCE.md) | Model client over the router, dispatcher, organisation and tool adapters | Built, not wired |
| [FAILOVER.md](FAILOVER.md) | A provider limit followed through gateway, runtime and workforce | Built and tested with scripted providers; never against a live provider; not wired |
| [SECURITY_MODEL.md](SECURITY_MODEL.md) | The ten SECURITY.md rules checked against the code | Mixed; see its table |

`MODEL_GATEWAY.md` and `AGENT_RUNTIME.md` predate the other documents and
were not revised with them. Two details in them lag the code: the gateway's
"three consecutive failures open the circuit" applies to transient failures
other than rate limits (a rate limit sets a cooldown at once; see
[FAILOVER.md](FAILOVER.md)), and the runtime document's test list omits two
of the sixteen tests in `tests/switching.rs`
(`agent_can_report_a_blocker_and_stops`,
`recovery_ignores_runs_that_were_not_mid_execution`).

## Agents

| Document | Subject | Status of the subject |
|----------|---------|-----------------------|
| [EMPLOYEES.md](../agents/EMPLOYEES.md) | The employee record and how much of it reaches a run | Data model built and tested; partly connected |
| [MODEL_POLICY.md](../agents/MODEL_POLICY.md) | Account defaults, employee policy, what is honoured | Routing built and tested; employee bridge incomplete |
| [HANDOVER.md](../agents/HANDOVER.md) | The handover report and uncertain operations | Built, not wired |
| [TOOLS.md](../agents/TOOLS.md) | Tool registry, gatekeeper, built-in tools, the run adapter | Built and tested; no approval path; not wired |

## Integrations

| Document | Subject | Status of the subject |
|----------|---------|-----------------------|
| [PROVIDERS.md](../integrations/PROVIDERS.md) | Provider kinds, API keys versus subscriptions, local models, cost | Built and tested against loopback servers; used by the desktop |
| [GITHUB.md](../integrations/GITHUB.md) | `aai-git`: local git, worktrees, GitHub REST, issue watcher | Built and tested against stand-ins; not wired |
| [MCP.md](../integrations/MCP.md) | `aai-mcp`: MCP client | In progress |
| [SKILLS.md](../integrations/SKILLS.md) | `aai-skills`: skill packages | In progress |

## Bridge

| Document | Subject | Status of the subject |
|----------|---------|-----------------------|
| [OVERVIEW.md](../bridge/OVERVIEW.md) | `aai-bridge`: pairing, authentication, grants, leases | Built: using the AI models of another PC; two physical PCs not tested |

## Development

| Document | Subject |
|----------|---------|
| [SETUP.md](../development/SETUP.md) | Toolchain, build and test commands, data locations |
| [TESTING.md](../development/TESTING.md) | Test layout, kinds of test, counts, what is not covered |
| [CONVENTIONS.md](../development/CONVENTIONS.md) | Errors, crate boundaries, migrations, how to add a provider, a tool, an event kind |
| [SWARM.md](../development/SWARM.md) | How parallel agents work on this repository |

## Crates without a document

In progress, source not in git, read only at the level of their `lib.rs` on
2026-12-17. Line counts show size, not completeness. None is used by the
application.

| Crate | Stated purpose (from its own crate documentation) | Size seen |
|-------|---------------------------------------------------|-----------|
| `aai-automation` | Scheduling and automation engine on SQLite: cron schedules, event triggers, conditions, actions, webhooks | about 7,300 lines |
| `aai-wintest` | Testing a running Windows application through UI Automation: windows, input, capture, logs; tested against its own fixture application | about 9,500 lines |
| `aai-browser` | Web research: guarded fetching (SSRF checks, robots, rate limits), search through provider APIs, extraction, sessions with citable sources | about 5,700 lines |
| `aai-analytics` | Reports computed from recorded data, with anything unrecorded reported as unknown | about 9,300 lines |
| `aai-security` | Local users and roles, optional app lock, sessions, one authorisation table | about 5,900 lines |
| `aai-backup` | Backup archives (crate documentation was still `//! wip`; modules for archive reading and writing, encryption, manifest, verification) | about 6,000 lines |

The event kinds `workflow_triggered`, `workflow_completed` and
`workflow_failed` exist for the automation engine; nothing published them
when the event catalogue was compiled.

## Research

| Document | Subject |
|----------|---------|
| [FEATURE_GAPS.md](../research/FEATURE_GAPS.md) | User-demand feature gaps FG-01 to FG-15, with sources (added for v0.1.1) |
| [RUFLO.md](../research/RUFLO.md) | Study of ruflo and candidates RF-01 to RF-08 (added for v0.1.1) |
| [COMPETITORS.md](../research/COMPETITORS.md) | Similar agent apps compared |
| [TECHNOLOGY_DECISIONS.md](../research/TECHNOLOGY_DECISIONS.md) | Why each technology was chosen |
| [RESEARCH.md](../research/RESEARCH.md) | Earlier research notes |

## More integrations, development and translation documents

| Document | Subject |
|----------|---------|
| [MUST_SUPPORT.md](../integrations/MUST_SUPPORT.md) | Products the owner requires, and per-vendor sign-in terms |
| [PROVIDER_TRACKER.md](../integrations/PROVIDER_TRACKER.md) | Which subscriptions may be used, and how |
| [TOKEN_SAVING.md](../integrations/TOKEN_SAVING.md) | Token-saving options per provider |
| [DISCORD_PRESENCE.md](../integrations/DISCORD_PRESENCE.md) | Discord presence: what is shared and how to turn it off |
| [RELEASE.md](../development/RELEASE.md) | Building the installer, WebView2, updates, code signing |
| [INTEGRATION_PLAN.md](../development/INTEGRATION_PLAN.md) | Plan for wiring crates and screens into the app |
| [TOKEN_AUDIT.md](../development/TOKEN_AUDIT.md) | Where AmericanAI's own prompts spend tokens |
| [docs/i18n/README.md](../i18n/README.md) | Translation guide; also [GLOSSARY.md](../i18n/GLOSSARY.md) and [ERROR_CODES.md](../i18n/ERROR_CODES.md) |
| [UI_DIRECTION.md](../design/UI_DIRECTION.md) | UI direction brief |

## Other documentation in the repository

Not written or revised as part of this set:

| Location | Content |
|----------|---------|
| Root `README.md`, `ARCHITECTURE.md`, `ROADMAP.md`, `TASKLIST.md`, `SECURITY.md`, `CONTRIBUTING.md`, `CHANGELOG.md` | Project-level documents. Several statements in them lag the code; where they disagree with a document in this index, the document here was checked against source more recently |
| `docs/research/` | Technology decisions and research notes |
| `docs/design/` | UI direction |
| `apps/desktop/README.md` | The desktop application's own readme |

## Reading order

- To use the application: the three user-guide documents.
- To understand the system: [OVERVIEW.md](OVERVIEW.md), then
  [FAILOVER.md](FAILOVER.md), then the document for the crate you will touch.
- Before integrating two crates: [EVENTS.md](EVENTS.md),
  [../agents/TOOLS.md](../agents/TOOLS.md) and
  [../agents/MODEL_POLICY.md](../agents/MODEL_POLICY.md), which list the
  known mismatches.
- Before writing code: [../development/CONVENTIONS.md](../development/CONVENTIONS.md)
  and [../development/SWARM.md](../development/SWARM.md).
