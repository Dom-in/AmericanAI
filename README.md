<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/banner-dark.svg">
  <img src="docs/assets/readme/banner-light.svg" width="100%">
</picture>

<img alt="Platform: Windows. Rust 1.100.1, edition 2024. Desktop: Tauri 2 + React 19. Status: early development. Public repository." src="docs/assets/readme/badges.svg" width="896">

AmericanAI is a Windows desktop app where you own and run companies staffed by
persistent AI employees: a CEO, managers and specialists with names, roles,
skills, tools and a reporting line. They plan work, delegate it, write and test
software, and hand it to you for review. They run on whatever mix of AI
accounts and local models you connect, and a run that hits a usage limit hands
over to another model instead of starting again.

> **Status:** early development, no release yet. A lot of the engine is in the
> desktop app; some is engine-only or in progress. The [status table](#status)
> below says which is which.

**Contents:** [Highlights](#highlights) ·
[Around the app](#around-the-app) ·
[How work flows](#how-work-flows) ·
[Never lose work](#never-lose-work) ·
[Safety model](#safety-model) ·
[AI providers](#ai-providers) ·
[Architecture](#architecture) ·
[Status](#status) ·
[Quick start](#quick-start-for-developers) ·
[Documentation](#documentation)

## Highlights

| | |
|---|---|
| **Companies, not chats** | Create a company from a template (it hires a staffed organisation in one step) or start blank. Org chart, departments, hiring, suspending, retiring. |
| **Work with a definition of done** | Tasks have acceptance criteria, dependencies and an owner. A task with criteria cannot be completed without evidence for each one. |
| **The CEO plans, you approve** | State an objective; the company's CEO drafts a project with milestones and tasks from the real roster. Nothing is created until you approve. |
| **Models are replaceable** | The router picks an account and model per request, falls back on failure, and fits context to a smaller window when it has to. |
| **You hold the keys** | Tool permissions, approvals and the emergency stop are ordinary code outside the model. Approvals, reviews and the emergency stop are recorded in a hash-chained audit log you can verify. |
| **Your data stays local** | One SQLite database in your data folder. API keys live in Windows Credential Manager and cannot be read back by the UI. |
| **Eight languages** | English, Polish, Swedish, German, Spanish, French, Ukrainian and Portuguese (Brazil), chosen in Settings or on first run. The translations are machine-made and not yet reviewed by native speakers. |

## Around the app

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/extra/feature-tour-dark.svg">
  <img alt="Illustration of twelve app areas: Home, Main assistant, AI Workspace, Companies, Employees, Planning, Task Board, Reviews, Automations, Resources overview, Skills and Audit Log, each with a one-line caption" src="docs/assets/readme/extra/feature-tour-light.svg" width="100%">
</picture>

The left rail groups every screen into hubs: Home, Company, Work, Chat,
AI Resources, Build, Knowledge, Insight and Settings. **Ctrl+K** opens the
command palette to jump to any screen by name. The picture is an illustration,
not a screenshot, and it includes screens that are still in progress (Main
assistant, Automations, Resources overview, Skills; see [Status](#status)).
Areas marked planned in the app have no screen yet.

### Who works for you

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/extra/team-map-dark.svg">
  <img alt="Illustrative org chart: you, the main assistant, two companies, each with a CEO, directors and employees, marked working, waiting on you or paused" src="docs/assets/readme/extra/team-map-light.svg" width="100%">
</picture>

You talk to one **main assistant**; it hands work to the right company and
reports back. Inside a company the **CEO** plans, **directors** lead
departments and **employees** do the tasks. Each person is persistent: role,
memory and task history stay with them when their model or account changes.
The **Employees** screen shows the org chart. Names in the picture are examples.

## How work flows

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/workflow-dark.svg">
  <img alt="How work flows: you, main assistant, CEO plans, tasks, employee run, tools, review gate, done" src="docs/assets/readme/workflow-light.svg" width="100%">
</picture>

1. **You** state an objective, ask a question or create a task.
2. The **main assistant** works out what you want and routes it to a company
   (in progress; today you create tasks or ask the CEO from **Planning**).
3. The company's **CEO** drafts a plan: a project, milestones, and tasks with
   acceptance criteria and proposed owners. You approve, revise or reject it.
4. **Tasks** go to employees. The scheduler suggests owners; the board shows
   where everything is.
5. An **employee run** works the task step by step on a model the router
   chooses, with its progress checkpointed after every step.
6. **Tools** (files, shell, git, web research, memory, messages, MCP) pass a
   gatekeeper. Anything above the employee's authority waits on **Reviews**
   until you choose **Allow once** or **Deny**.
7. At the **review gate** you check each acceptance criterion against the
   evidence, then complete the task or send it back with feedback.
8. When done, **lessons** from your review are kept for that employee (engine
   committed; the app wiring is in progress).

The user guide walks through this on screen:
[Getting started](docs/user-guide/getting-started.md),
[Tasks and reviews](docs/user-guide/tasks-and-reviews.md),
[Planning](docs/user-guide/planning.md).

## Never lose work

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/handover-dark.svg">
  <img alt="A run hits a usage limit, a handover report is saved, and another account and model continue the same task" src="docs/assets/readme/handover-light.svg" width="100%">
</picture>

AmericanAI owns the employee's work; a model is a replaceable worker. A run's
transcript, progress notes, tool records and handovers are stored in a
provider-neutral format, so moving work from one provider to another is a
re-encode, not a restart.

- The gateway **classifies** every failure (rate limit, exhausted quota, auth,
  outage, context too long) and puts the account on cooldown.
- Before a replacement is chosen, the runtime saves a **handover report**:
  objective, work done, files changed, decisions, pending operations, and
  operations whose outcome is unknown, which must be verified before any retry.
- The router picks the **next account and model** from your fallback order
  (set on the Resources overview, in progress) and the employee's model policy, and fits the context to the new window.
- If nothing can serve the run, it **waits** and resumes when an account
  recovers. Finished tool calls are never repeated, and interrupted runs are
  recovered from their checkpoints at start-up.

This is tested end to end with scripted providers
([crates/aai-workforce/tests/failover.rs](crates/aai-workforce/tests/failover.rs),
[crates/aai-runtime/tests/switching.rs](crates/aai-runtime/tests/switching.rs)),
not against live provider services. Details:
[docs/architecture/FAILOVER.md](docs/architecture/FAILOVER.md),
[docs/agents/HANDOVER.md](docs/agents/HANDOVER.md).

## Safety model

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/extra/safety-layers-dark.svg">
  <img alt="Safety layers around the AI model: untrusted-content fences, tool permissions enforced outside the model, human approvals and the emergency stop; alongside them, secrets in Windows Credential Manager and a hash-chained audit log" src="docs/assets/readme/extra/safety-layers-light.svg" width="100%">
</picture>

| Control | What it does |
|---|---|
| **Permissions outside the model** | Every tool call is checked for tool, permission, argument schema and the company's approval policy in `aai-tools` before it runs. Critical actions always need a person. |
| **Approvals** | A held call shows exactly what will run and where. **Allow once** runs it once with those arguments; a later request asks again. Only a signed-in person can approve; employees and the system are refused. |
| **Emergency stop** | **Stop** in the title bar (Ctrl+Shift+E) halts chat, runs and tools at once (reaching automations is in progress). It is saved and stays on after a restart until you release it. |
| **Audit trail** | Approvals, reviews, planning decisions and stop/release are recorded in a hash-chained audit log you can verify on the **Audit Log** screen. Tool calls have their own audit table; the general event log is best-effort and not tamper-evident. |
| **Untrusted-content fences** | File contents, web pages, repository text and MCP results reach the model inside fences that the content cannot close or imitate. Fencing does not stop a model reading injected instructions, which is why the gatekeeper above is the real defence. |
| **Workspace sandbox** | File tools are limited to the company's workspace folder, with a guard for sensitive paths. Push and pull requests are high risk, so they are held for approval unless the company's policy is set to allow within limits. |
| **Secrets** | Provider keys go to Windows Credential Manager, never to the database, logs or the model. |

Nothing here has had an external security review. Each rule, how far it holds
today and its known gaps: [SECURITY.md](SECURITY.md) and
[docs/architecture/SECURITY_MODEL.md](docs/architecture/SECURITY_MODEL.md).
For the owner's view: [Approvals and safety](docs/user-guide/approvals-and-safety.md).

## AI providers

AmericanAI comes with no AI of its own. It uses the accounts you connect, and
several accounts per provider are allowed.

| Kind | Providers | How you connect |
|---|---|---|
| Cloud APIs | Anthropic, OpenAI, Google Gemini, xAI, DeepSeek, Mistral, Together, Fireworks, Groq, Perplexity, Cohere, Hugging Face; in the working tree also Amazon Bedrock, Azure AI Foundry, IBM watsonx, NVIDIA NIM, AI21, Cerebras, DeepInfra, Novita, SambaNova, Hyperbolic, SiliconFlow, Baidu Qianfan, Alibaba Model Studio, Tencent Hunyuan, Z.ai, Moonshot, MiniMax, Baseten | Your own **API key** for that provider |
| Gateways | OpenRouter; in the working tree also AI/ML API, Vercel AI Gateway, LiteLLM, Cloudflare Workers AI | Your key for the gateway |
| Local servers | Ollama, LM Studio, llama.cpp, LocalAI, vLLM; in the working tree also Jan, GPT4All and a self-hosted NVIDIA NIM | At their default local addresses; no key. Requests stay on your machine unless you point the account at another host |
| Other | Any OpenAI-compatible endpoint; an offline Mock provider for trying the app | Base URL (and key if the endpoint needs one) |

That is 20 provider kinds committed and 45 in the working tree (being
committed now).

- **API keys, not chat subscriptions.** A consumer chat subscription is not API
  access unless the provider says so in writing (Mistral's Pro and Team plans
  include a monthly API allowance used through an API key). The app never
  handles a vendor's login, tokens or session cookies itself: where the vendor
  allows it (Claude Code, Antigravity), you sign in to the vendor's own app and
  AmericanAI hands that app whole tasks.
  API usage is billed by the provider under your own agreement with them.
  OAuth sign-in is planned only where a provider officially supports it.
- **Wire formats:** OpenAI Chat Completions and Anthropic Messages, with
  streaming and tool calls. Ollama chat goes through its OpenAI-compatible
  endpoint; its native API is used to list, pull and delete models.
- **Models are discovered live** from each account where the provider lists
  them; otherwise you add model ids by hand. Nothing is a built-in
  ranking; what a provider does not report is shown as unknown, and unknown
  prices are never shown as zero.
- **Limits you set:** per-account priority and a monthly spending limit that
  the router respects. Usage and cost come from recorded requests.

More: [Accounts and models](docs/user-guide/accounts-and-models.md),
[docs/integrations/PROVIDERS.md](docs/integrations/PROVIDERS.md).

## Architecture

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/architecture-dark.svg">
  <img alt="Architecture: desktop app, aai-app composition root, orchestration crates, domain crates grouped by models, agents, company and work, tools and platform, on aai-core and aai-storage" src="docs/assets/readme/architecture-light.svg" width="100%">
</picture>

- **`apps/desktop`**: Tauri 2 + React + TypeScript. The Rust side is a thin
  command layer; a command parses arguments, calls one `AppCore` method and
  maps the error. No shell, filesystem or HTTP plugins are installed; the
  only plugin is the updater (uncommitted).
- **`aai-app`**: the composition root. It builds every service once and gives
  chat, runs and tools (and, in progress, automations) one shared
  emergency-stop flag.
- **Most domain crates** depend only on `aai-core`, `aai-storage` and, where
  needed, `aai-gateway`'s neutral model types. A few build on others (for
  example `aai-runtime` on `aai-tools`, `aai-org` on `aai-security`), and
  `aai-workforce`, `aai-toolkit` and `aai-assistant` connect domains.
  [ARCHITECTURE.md](ARCHITECTURE.md) has the exact rule.
- **State** is one SQLite database (WAL) with embedded migrations and a durable
  event log. The UI does not poll: the backend pushes events and each screen
  refreshes only what an event changed.

Read next: [ARCHITECTURE.md](ARCHITECTURE.md) (crate map and dependency rule),
[docs/architecture/OVERVIEW.md](docs/architecture/OVERVIEW.md) (one task end to end),
[docs/architecture/INDEX.md](docs/architecture/INDEX.md) (every document).

## Status

As of 2026-12-18. Four levels:
**In the app** (committed, usable from the desktop app), **Engine** (committed
with tests, no screen yet), **In progress** (being built, not merged yet),
**Planned** (no code).

| Area | State | Notes |
|---|---|---|
| Accounts, models, local AI, usage and cost | In the app | 20 provider kinds committed, 45 in the working tree; keys in Credential Manager |
| Chat (AI Workspace) through the router | In the app | Falls back to another account when one is limited |
| Companies, departments, employees, org chart | In the app | Templates, hiring, suspend, retire, change manager |
| Tasks, task board, agents and run transcripts | In the app | Start and stop work, scheduler suggestions |
| Reviews and tool approvals | In the app | Allow once / Deny, criteria-by-criteria review |
| Projects and CEO planning | In the app | Nothing created until you approve |
| Analytics, activity, audit log, emergency stop | In the app | Audit chain verification |
| Failover and handover for employee runs | In the app (engine-tested) | Tested with scripted providers only |
| Employee toolkit: git worktrees, web research, memory, messages | Engine | Wired into the workforce; no Repositories or Development screen |
| Bridge (multi-computer), Windows UI testing | Engine | Pairing, encrypted transport, leases; UI Automation |
| Main assistant | Engine (screen in progress) | Engine committed with tests; screen and commands in progress |
| Automations, MCP servers, skills, reports, backups, search, onboarding, resources overview | In progress | The screens work in a build of the working tree; not committed yet |
| App lock, lessons, team map, Today panel | In progress | Being built |
| Eight languages | In progress | Machine translations; review by native speakers still to do |
| Budgets, standing approvals, undo, scoped pause, model catalogue, staffing and fallback chains, job profiles, repository sync, CI watch, vendor app sign-in, Telegram, Discord presence, token saving | In progress | Built with tests, not connected to the app yet. The pause buttons show but do not hold work yet |
| Auto-update | In progress | Signed updates from GitHub releases are configured; they start working with the first published release (none yet) |
| Code signing | Not planned for now | Installers are unsigned, so Windows shows an "unknown publisher" warning |
| Communication, Bridge Network, Repositories, Development, Testing, Knowledge Base, Marketplace screens | Planned | Shown as planned in the navigation |
| Provider OAuth | Planned | Only where a provider officially supports it |

Phases and order of work: [ROADMAP.md](ROADMAP.md). Item-level tracking:
[TASKLIST.md](TASKLIST.md).

## Quick start (for developers)

Requirements: Windows (developed on Windows 11), Rust **1.100.1** MSVC (pinned in
[rust-toolchain.toml](rust-toolchain.toml), with rustfmt and clippy; rustup
installs it on first use), Visual Studio Build Tools (linker), Node and
**pnpm**, WebView2 (included in Windows 11), git.

```powershell
# every check: rustfmt, clippy, Rust tests, desktop typecheck, tests, token lint
powershell -ExecutionPolicy Bypass -File scripts\check.ps1
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -Quick   # without clippy

# run the desktop app with hot reload
cd apps\desktop
pnpm install
pnpm tauri dev
```

- No API keys are needed to build or run the tests. The first build downloads
  crates and npm packages; after that the tests run offline.
- To try the app without spending anything, add the built-in **Mock** account
  on **AI Accounts**.
- `AMERICANAI_DATA_DIR=<folder>` keeps experiments away from your real data
  (default `%APPDATA%\com.americanai.desktop`).
- The Tauri command layer (`apps/desktop/src-tauri`) is outside the Cargo
  workspace; run `cargo test` there separately.
- A debug build is large (several GB of `target/`); check free disk space.

Setup details: [docs/development/SETUP.md](docs/development/SETUP.md) ·
testing: [docs/development/TESTING.md](docs/development/TESTING.md) ·
installer: [docs/development/RELEASE.md](docs/development/RELEASE.md) ·
desktop internals: [apps/desktop/README.md](apps/desktop/README.md).

## Documentation

| For | Read |
|---|---|
| Using the app | [User guide](docs/user-guide/index.md): [getting started](docs/user-guide/getting-started.md), [companies and employees](docs/user-guide/companies-and-employees.md), [approvals and safety](docs/user-guide/approvals-and-safety.md), [troubleshooting](docs/user-guide/troubleshooting.md) |
| How it is built | [ARCHITECTURE.md](ARCHITECTURE.md), [docs/architecture/](docs/architecture/INDEX.md), [docs/agents/](docs/agents/), [docs/integrations/](docs/integrations/), [docs/bridge/OVERVIEW.md](docs/bridge/OVERVIEW.md) |
| Security | [SECURITY.md](SECURITY.md), [docs/architecture/SECURITY_MODEL.md](docs/architecture/SECURITY_MODEL.md) |
| Contributing | [CONTRIBUTING.md](CONTRIBUTING.md), [docs/development/CONVENTIONS.md](docs/development/CONVENTIONS.md) |
| Plans and history | [ROADMAP.md](ROADMAP.md), [TASKLIST.md](TASKLIST.md), [CHANGELOG.md](CHANGELOG.md) |
| Design | [docs/design/UI_DIRECTION.md](docs/design/UI_DIRECTION.md) |

`tools/progress-monitor/Start-ProgressMonitor.cmd` opens a small always-on-top
window that shows what is being built and what remains.
`python tools/check-deps.py` checks every crate's dependencies against the
crate classes in [ARCHITECTURE.md](ARCHITECTURE.md#dependency-rule).

## Licence

Proprietary (`license = "Proprietary"` in [Cargo.toml](Cargo.toml)). The
repository is public, but the code is not open source: all rights reserved by
the owner. There is no separate
LICENSE file. Report security issues
directly to the repository owner (see [SECURITY.md](SECURITY.md)).

The diagrams in this README are original SVG files in
[docs/assets/readme/](docs/assets/readme/). AmericanAI is not affiliated with
any AI provider named here.
