# Competitor and prior-art review

Status: research snapshot. All facts were checked on **2026-12-17** against the source URLs listed per project (GitHub repository metadata, README, LICENSE files, official docs). Anything marked **unverified** was not confirmed from a primary source today and must not be relied on without a further check.

Licence shorthand used below:

| Class | Meaning for AmericanAI (proprietary, distributed desktop app) |
|---|---|
| Permissive (MIT, Apache-2.0, BSD) | Code may be copied/adapted and shipped, keeping copyright and licence notices (Apache-2.0 also needs NOTICE handling and a statement of changes). Trademarks are never granted. |
| Source-available / "fair-code" / branding-restricted | Read for ideas only. Do not copy code, do not bundle, do not link. Running it as a separate user-installed service that AmericanAI talks to over its public API is acceptable. |
| Proprietary | Integrate only through published interfaces; never redistribute. |

Ideas, architectures and protocols are not copyrightable; code, text, prompts and assets are. "Reuse" below always means code-level reuse.

## Summary table

| Project | Current form (2026-12-17) | Licence | Code reuse permitted? | Most useful idea for AmericanAI |
|---|---|---|---|---|
| Anton (MindsDB) | Python CLI agent, tag v2.26.12.14.1 | MIT | Yes (Python, little direct value) | Lessons-from-failures loop; shows the gap: no measurement |
| OpenHands | "Agent Canvas" control centre + Agent Server + Python/TS SDK | MIT (root LICENSE) | Yes | Agent Server per sandbox; harness-agnostic via ACP |
| Open Interpreter | Rust rewrite, fork of OpenAI Codex | Apache-2.0 | Yes (Rust) | Native OS sandbox + approvals; harness switching |
| Aider | Python terminal pair programmer, last tag v0.86.0 | Apache-2.0 | Yes | Repo map; lint/test loop after every edit; git as undo |
| Continue | **Read-only, no longer maintained**; final 2.0.0 | Apache-2.0 | Yes | Cautionary: IDE-extension agents consolidated |
| AutoGen | **Archived**; successor is Microsoft Agent Framework | MIT code / CC-BY-4.0 docs | Yes | Layered core/chat split; do not build on it |
| Microsoft Agent Framework | Python + .NET (Go separate), python-1.28.0 | MIT | Yes (not Rust) | Graph workflows with checkpoint, HITL, time travel |
| LangGraph | Python/JS, 1.3.4 | MIT | Yes (not Rust) | Checkpointer + thread model; store for long-term memory |
| CrewAI | Python, 1.15.52 | MIT | Yes (not Rust) | Crews (autonomy) inside Flows (control) |
| Open WebUI | Svelte + Python, v0.14.1 | Open WebUI License (branding clause) | **No** | Feature breadth benchmark for chat UX |
| Dify | Python + TS, 1.21.0 | Dify Open Source License (modified Apache-2.0) | **No** (treat as restricted) | Workflow canvas with human-review pause |
| n8n | TypeScript, n8n@3.6.6 | Sustainable Use License 1.0 + Enterprise | **No** | Trigger/node catalogue; integration breadth |
| LiteLLM | Python SDK + proxy, v1.114.0 | MIT except `litellm/enterprise/` | Yes outside enterprise dir | Fallback/budget/virtual-key feature set |
| AnythingLLM | Node + React desktop/Docker, v1.21.0 | MIT | Yes (JS) | Desktop-first, LanceDB + native embedder defaults |
| Letta (MemGPT) | Moved to `letta-code` (TS harness); V1 server retired | Apache-2.0 (`letta` repo); `letta-code` unverified | Verify per repo | Memory blocks; git-tracked memory; sleep-time reflection |
| SWE-agent / mini-swe-agent | Maintainers recommend mini; v2.4.6 | MIT | Yes | Minimal loop: bash only, linear history, stateless actions |
| Browser Use | Python, 1.0.12; raw CDP + Python REPL | MIT | Yes | Drive real Chrome via CDP; accessibility-ID fast mode |
| Playwright / Playwright MCP | v1.66.0 / v0.0.87 | Apache-2.0 | Yes | Accessibility-snapshot tool surface; CLI + skills |
| Paperclip | Node + React + Postgres control plane, v2026.1214.0 | MIT | Yes (TS) | **Closest competitor**: org chart, budgets, heartbeats |
| MetaGPT | Python, last tag v0.8.1; repo quiet since 2026-01 | MIT | Yes | SOP = role pipeline producing typed artefacts |
| ChatDev | 2.0 "DevAll" zero-code platform, v2.2.0 | Apache-2.0 | Yes | Left the "virtual company" framing behind |

---

## 1. Anton (mindsdb/anton)

- **What it does.** Python CLI agent from MindsDB with on-disk "self-improvement" memory.
- **Architecture.** Markdown/JSONL memory (`profile.md`, `rules.md`, `lessons.md`, topics, per-turn episodes) written by a memorise tool; a consolidator replays sessions after errors or long runs; a "cerebellum" extracts lessons from failed cells; skills are `SKILL.md` procedures saved manually (`/skill save`), automatic extraction only planned.
- **Useful.** Separation of profile / rules / lessons / episodes; failure-triggered consolidation rather than continuous summarisation.
- **Limitations.** Lesson de-duplication is substring matching; no evaluation showing the agent measurably improves; telemetry on by default.
- **Improve / AmericanAI equivalent.** Store lessons as rows with provenance (task id, evidence id, model), de-duplicate by embedding + keyword, and attach each lesson to a before/after metric on a held-out task set so it can be retired if it does not help.
- **Licence.** MIT. Reuse allowed; Python, so only prompt/structure ideas are practical.
- **Sources (checked 2026-12-17).** https://github.com/mindsdb/anton (README summarised in the research brief; repository metadata re-checked: MIT, latest tag v2.26.12.14.1).

## 2. OpenHands

- **What it does.** Coding-agent platform. The main repository README now describes **Agent Canvas**, a self-hosted "developer control centre" for coding agents and automations.
- **Architecture.** Canvas (frontend) connects to one or more **Agent Servers** (REST/WebSocket API, one host:port each) that may run on a laptop, a VM or OpenHands Cloud; an **Automation Server** runs agents on schedules or events. With `OH_CONVERSATION_RUNTIME=docker` each conversation gets its own container with its own Agent Server; without it the agent has full host filesystem access (the README warns about this). The Python SDK (separate `software-agent-sdk` repo) owns agents, tools, conversations, workspaces and events. Canvas can drive other harnesses (Claude Code, Codex, Gemini CLI, Pi, OpenCode, "any ACP-compatible agent").
- **Useful.** (a) Agent Server as the unit of remote execution — the same shape as an AmericanAI Bridge worker. (b) Harness-agnostic control plane through the Agent Client Protocol. (c) Honest sandbox scoping: "isolates conversation execution only".
- **Problems solved.** Running many coding agents, locally or remotely, behind one UI; scheduled/event automations.
- **Limitations.** Coding-centric; isolation depends on Docker (WSL 2 on Windows); no organisational model, budgets or cross-session employee identity in the README.
- **AmericanAI equivalent.** A Bridge worker exposing a narrow, versioned task API; one sandbox per task run; ACP adapter so an employee can be backed by an external harness.
- **Licence.** MIT (root LICENSE, "Copyright © 2025 OpenHands contributors"). The fetched LICENSE names no differently-licensed directory; whether an `enterprise/` directory with separate terms still exists is **unverified**. SDK: MIT.
- **Sources.** https://github.com/OpenHands/OpenHands (README, LICENSE; note `All-Hands-AI/OpenHands` now redirects here) · https://github.com/OpenHands/software-agent-sdk (README; states SWE-bench score 77.6 without methodology on the page).

## 3. Open Interpreter

- **What it does.** Now "the new Rust version of Open Interpreter, based on Codex" — a terminal coding agent forked from OpenAI's Codex CLI. The original Python project continues as a community fork (`endolith/open-interpreter`).
- **Architecture.** Codex-style TUI; `/harness` switches between agent harnesses (native, claude-code, kimi-code, qwen-code, swe-agent); commands run inside **native sandboxing on macOS, Linux and Windows** with a separate approvals policy; supports MCP, skills, hooks, permissions, `AGENTS.md`, `.agents/skills`; runs as an ACP agent (`interpreter acp`); any OpenAI-compatible provider via Chat Completions.
- **Useful.** Proof that a Rust agent with OS-native sandboxing on Windows is practical; Apache-2.0 Rust code that can be studied or adapted (sandbox, approvals, exec protocol).
- **Limitations.** Single-user coding agent; no persistence of identity beyond sessions; inherits Codex design choices.
- **AmericanAI equivalent.** Reuse the *shape*: permission profile (read paths, write paths, network) separate from approval policy; see TECHNOLOGY_DECISIONS ADR-14.
- **Licence.** Apache-2.0. Reuse permitted with NOTICE/attribution; check upstream Codex licence headers in any file copied.
- **Sources.** https://github.com/openinterpreter/openinterpreter (README; `openinterpreter/open-interpreter` redirects here).

## 4. Aider

- **What it does.** Terminal AI pair programmer that edits files in a git repository.
- **Architecture.** Builds a **map of the whole codebase** to fit large projects into context; applies edits, **auto-commits with descriptive messages** so normal git tools diff/undo AI changes; **lints and tests after each change** and feeds failures back; supports images, web pages, voice, IDE comment triggers. Edit formats and architect/editor split are not described in the README (**unverified today**).
- **Useful.** Repo map as cheap structural context; git commit per change as the undo/audit primitive; lint/test loop as built-in evidence.
- **Limitations.** Single agent, single repo, no sandbox. Activity has slowed: last tag v0.86.0, repository last pushed 2026-05-22; README still recommends 2025-era models.
- **AmericanAI equivalent.** Every code-changing task runs in a git worktree; each tool-applied change is a commit referenced from the task's evidence record; test/lint output is stored as evidence.
- **Licence.** Apache-2.0. Reuse permitted (Python).
- **Sources.** https://github.com/Aider-AI/aider (README, repository metadata).

## 5. Continue

- **What it was.** Coding agent as CLI, VS Code extension and JetBrains plugin.
- **Current state.** README states the repository is "no longer actively maintained and is read-only for all users"; 2.0.0 was the final release (removed telemetry and authentication). The code "may still serve as a foundation for others".
- **Lesson.** The IDE-assistant layer commoditised; a product whose value is the integration surface alone is fragile. Do not depend on Continue's config format or hub.
- **Licence.** Apache-2.0. Code may be reused; it will receive no fixes.
- **Sources.** https://github.com/continuedev/continue (README, repository metadata).

## 6. AutoGen and Microsoft Agent Framework (MAF)

- **AutoGen.** Repository is **archived**: "Project archived and no longer maintained… Microsoft is not providing bug fixes, security fixes, new features, or support"; "New users should start with Microsoft Agent Framework". Architecture was layered: Core (message passing, event-driven agents, local and distributed runtimes), AgentChat (opinionated group chats), Extensions, Studio. Licence: MIT for code, CC-BY-4.0 for docs. The community fork AG2 (`ag2ai/ag2`, Apache-2.0, v1.4.3) is active.
- **MAF.** "Enterprise-ready successor"; Python and .NET with consistent APIs (Go SDK in a separate repo). Agents across providers, declarative YAML agents, Agent Skills support, middleware pipeline, **graph-based workflows** (sequential, concurrent, hand-off, group) with **checkpointing, streaming, human-in-the-loop and time travel**, A2A samples, OpenTelemetry, a separate Durable Agent extension. Licence: MIT (repository metadata).
- **Useful.** Workflow = typed graph with checkpoints and a pause-for-human primitive; middleware as the place for policy and cost accounting; OpenTelemetry conventions.
- **Limitations.** Library, not a product; no Rust; Azure/Foundry-leaning hosting; no persistent employee or org model.
- **AmericanAI equivalent.** Checkpoint after every step into the event log; approvals as first-class suspended states; a middleware chain in `aai-gateway` for budget, redaction and logging.
- **Sources.** https://github.com/microsoft/autogen (README, archived flag) · https://github.com/microsoft/agent-framework (README, metadata) · https://github.com/ag2ai/ag2 (metadata only).

## 7. LangGraph

- **What it does.** Low-level orchestration framework for long-running, stateful agents (Python and JS); usable without LangChain.
- **Architecture.** Graph execution inspired by Pregel/Beam; **durable execution** (resume after failure); **human-in-the-loop** inspection and modification of state; **checkpointers** persist thread state (`InMemorySaver`, `SqliteSaver` for development, `PostgresSaver` for production) keyed by `thread_id`; **stores** hold cross-thread long-term memory. Docs note checkpoints accumulate and need pruning. LangSmith / LangSmith Deployment are separate commercial products.
- **Useful.** The thread + checkpoint + store split maps cleanly to task-run state vs employee memory. The pruning warning applies to any append-only log.
- **Limitations.** Library; you build identity, budgets, UI and governance yourself; production story leans on the commercial platform.
- **AmericanAI equivalent.** Task run = thread; event log entries = checkpoints; employee memory = store. Retention policy designed from day one.
- **Licence.** MIT. Reuse permitted (not Rust).
- **Sources.** https://github.com/langchain-ai/langgraph (README) · https://docs.langchain.com/oss/python/langgraph/persistence

## 8. CrewAI

- **What it does.** Python multi-agent framework.
- **Architecture.** **Crews**: role/goal/backstory agents that collaborate and delegate; processes are sequential or **hierarchical (an automatically assigned manager agent plans, delegates and validates)**. **Flows**: event-driven control (`@start`, `@listen`, `@router`) that can call Crews as steps. Memory, knowledge, skills, checkpointing, human input, MCP and A2A listed. Commercial "AMP" suite adds deployment, tracing, governance.
- **Useful.** The explicit split between deterministic control (Flow) and autonomous collaboration (Crew); manager-validates-result pattern.
- **Limitations.** Roles are prompt text, not persistent identities with history or accountability; telemetry is on by default (disable with `OTEL_SDK_DISABLED=true`; README says prompts and outputs are not collected unless `share_crew` is set).
- **AmericanAI equivalent.** Task DAG = Flow; an employee's work on a task = bounded autonomous loop; manager review = a required evidence-check step, not a prompt convention.
- **Licence.** MIT. Reuse permitted (not Rust).
- **Sources.** https://github.com/crewAIInc/crewAI (README).

## 9. Open WebUI

- **What it does.** Self-hosted AI chat platform (Ollama, OpenAI-compatible APIs, ACP agents); Docker, pip, and a desktop app.
- **Architecture.** Svelte frontend, Python backend (repository languages; internal structure **unverified** beyond that). Features per docs: knowledge/RAG, tools and MCP/OpenAPI tool servers, functions (pipes, filters, actions), memory, roles/groups/SSO, code execution and "Open Terminal", channels, notes, automations.
- **Useful.** A benchmark for chat-surface completeness; functions-as-filters is a simple extension model.
- **Limitations.** Server-style app; chat-centric; no task accountability.
- **Licence — restricted.** "Open WebUI License": BSD-3-style terms **plus clause 4**, which prohibits "altering, removing, obscuring, or replacing any 'Open WebUI' branding" unless (i) end users total ≤ 50 in any rolling 30-day period, (ii) written permission, or (iii) an enterprise licence. Earlier code remains under earlier terms per LICENSE_HISTORY (MIT before commit `a76068d…`, BSD-3 before commit `60d84a3…`). Contributors sign a CLA.
- **What we may do.** Learn from features. **Do not copy code or UI assets** from current versions: any derived product would have to keep Open WebUI branding. Pre-relicensing commits are technically BSD/MIT but mixing them in is not worth the provenance risk.
- **Sources.** https://github.com/open-webui/open-webui (README, LICENSE, LICENSE_HISTORY) · https://docs.openwebui.com/features/

## 10. Dify

- **What it does.** Visual builder for AI agents and workflows, published as web apps or APIs.
- **Architecture.** Workflow canvas (schedule, webhook, **pause for human review**), agents with skills / MCP servers / custom APIs that "run commands and work with files in a sandbox", RAG pipeline, marketplace, run logs and tracing integrations. Deployed with Docker Compose; minimum 2 cores / 4 GiB. Internal services (database, queue, vector store, plugin daemon) are **unverified today** — not named in the README.
- **Useful.** Human-review node; publish-as-API; marketplace packaging.
- **Limitations.** Multi-container server product; not a desktop app; app-builder rather than persistent workforce.
- **Licence — restricted.** "Dify Open Source License" = Apache-2.0 **with additional conditions**: (1a) no operating a **multi-tenant** environment from the source without written authorisation (tenant = workspace); (1b) when using Dify's frontend, the **logo and copyright must not be removed or modified**; contributors accept that the producer may tighten or loosen the licence. The LICENSE also notes a design ("appearance") patent on the interaction design.
- **What we may do.** Backend code is nominally Apache-2.0 with the multi-tenant restriction; AmericanAI plans multi-company and later multi-user operation, which sits uncomfortably close to 1a. **Treat as do-not-copy**; do not imitate the canvas look closely.
- **Sources.** https://github.com/langgenius/dify (README, LICENSE).

## 11. n8n

- **What it does.** "Fair-code" workflow automation with AI agent capabilities; visual canvas plus code; 1,500+ integrations and 9,000+ templates (README figures).
- **Architecture.** Node-based workflows with JS/Python code steps and custom nodes; AI features documented under an "AI & LangChain" guide. Trigger and queue internals **unverified today**.
- **Useful.** Integration breadth and the trigger model (schedule, webhook, app event) as the reference for what "automations" users expect.
- **Limitations.** Workflows are static graphs; agents are nodes, not accountable workers.
- **Licence — restricted.** **Sustainable Use License 1.0** for most code; files with `.ee.` in the name or `.ee` in a directory name need an n8n Enterprise License. Limits: use/modify "only for your own internal business purposes or for non-commercial or personal use"; distribute "only if you do so free of charge for non-commercial purposes". Only the main branch is licensed.
- **What we may do.** **No code reuse, no bundling, no redistribution** in a commercial product. Acceptable: call a user's own n8n instance via its webhooks/API or an MCP server as an optional integration.
- **Sources.** https://github.com/n8n-io/n8n (README, LICENSE.md).

## 12. LiteLLM

- **What it does.** Python SDK and proxy ("AI Gateway") presenting 100+ providers in OpenAI format.
- **Architecture.** SDK `Router` for retries, fallbacks, load balancing; proxy adds virtual keys, per-project budgets and spend tracking, guardrails, admin UI, an MCP gateway and A2A invocation. README claims "8ms P95 latency at 1k RPS" (no setup given on the page). Deployment stacks include Postgres and Redis.
- **Useful.** The *feature list* is the checklist for `aai-router`: ordered fallbacks, cooldowns, per-key budgets, spend attribution.
- **Limitations for us.** Python runtime (sidecar on a Windows desktop); proxy wants a database; OpenAI-format normalisation loses provider-specific features; its price tables are maintained centrally, which conflicts with AmericanAI's rule that pricing comes only from provider-reported or user-entered data.
- **AmericanAI equivalent.** Already decided: provider-neutral message model with thin protocol adapters. Allow a user's LiteLLM/OpenRouter endpoint as just another OpenAI-compatible provider.
- **Licence.** MIT for everything outside `litellm/enterprise/`, which is under a separate commercial licence. Reuse of the MIT part is permitted; never copy from the enterprise directory.
- **Sources.** https://github.com/BerriAI/litellm (README, LICENSE).

## 13. AnythingLLM

- **What it does.** All-in-one private chat-with-documents app with agents; desktop app (Mac/Windows/Linux) and Docker.
- **Architecture.** Monorepo: Vite + React frontend, Node/Express server (LLM and vector DB management), Node/Express document collector. **LanceDB is the default vector database; a native embedder is the default embedder.** Multi-user, roles and the embed widget are Docker-only. Agents, a no-code agent builder, cron-scheduled tasks, MCP compatibility; "Intelligent Skill Selection" claims up to 80% fewer tokens per query (vendor claim).
- **Useful.** Evidence that embedded LanceDB + local embeddings works as a zero-setup desktop default; lazy tool/skill selection to save context.
- **Limitations.** Workspace = document silo, not an organisation; anonymous telemetry to PostHog on by default (`DISABLE_TELEMETRY=true` to disable).
- **Licence.** MIT. Reuse permitted (JavaScript).
- **Sources.** https://github.com/Mintplex-Labs/anything-llm (README).

## 14. Letta (formerly MemGPT)

- **What it is now.** The `letta` repository says the current source lives in `letta-ai/letta-code`; its archive branch "contains the retired Letta V1 API server". **Letta Code** is a "stateful agent harness" (npm `@letta-ai/letta-code`) with CLI, app server (`letta server`), browser/mobile chat, and Slack/Telegram/Discord channels; Letta Cloud syncs memory and identity across machines. First launch can proceed locally or signed in; remote computers and secrets require sign-in.
- **Memory architecture.** **Memory blocks**: labelled, size-limited sections of the context window with a description that tells the agent how to use them; always in context; agent-editable through tools; can be read-only; **shareable between agents**. In Letta Code all context including blocks is **tracked in git ("MemFS")** and can sync to a GitHub repository; skills at global, project and agent scope; **sleep-time "dreaming" and reflection** (`/sleeptime`, `/dream`, `/reflect`; automatic client-side dreaming is off by default on native Windows).
- **Useful.** Blocks with descriptions and limits; shared blocks as a company-wide memory primitive; version-controlled memory (diff, blame, revert); reflection as a background job.
- **Limitations.** Whole-value replacement of blocks means concurrent writers can overwrite each other (documented); best experience tied to Letta Cloud; no evidence on the pages read that reflection measurably improves outcomes.
- **AmericanAI equivalent.** Memory blocks as rows (label, description, limit, value, version) with optimistic concurrency and full history in the event log; company-, team- and employee-scoped blocks; reflection as a queued task with budget.
- **Licence.** `letta-ai/letta`: Apache-2.0 (repository metadata). `letta-ai/letta-code`: **unverified** (README does not state it).
- **Sources.** https://github.com/letta-ai/letta (README) · https://github.com/letta-ai/letta-code (README) · https://docs.letta.com/guides/agents/memory-blocks

## 15. SWE-agent and mini-swe-agent

- **What they do.** Research agents that resolve GitHub issues. SWE-agent's README: "Our general recommendation is to use mini-SWE-agent instead of SWE-agent going forward."
- **mini-swe-agent architecture.** Agent class of about 100 lines of Python; **bash is the only tool** and the model's tool-calling interface is not used; **linear history** (trajectory equals what the model saw); **stateless actions** via `subprocess.run` rather than a persistent shell, which simplifies sandboxing. Environments: local, Docker/Podman, Singularity, Bubblewrap and others. README claims ">74% on SWE-bench Verified".
- **Useful.** Strong evidence that scaffolding complexity buys little with current models; a trajectory format that is directly replayable and auditable.
- **Limitations.** Benchmark-oriented; Linux shell assumptions; no memory, approvals or UI.
- **AmericanAI equivalent.** Keep the core loop small and inspectable; one append-only transcript per task run; prefer stateless tool invocations so a run can resume after restart.
- **Licence.** MIT (both; repository metadata).
- **Sources.** https://github.com/SWE-agent/SWE-agent (README) · https://github.com/SWE-agent/mini-swe-agent (README).

## 16. Browser Use

- **What it does.** Python library letting an LLM control a real browser; now positioned as "stealth browser infrastructure for AI agents" with a paid cloud.
- **Architecture.** The model writes Python cells executed in a persistent REPL with helper functions and **raw Chrome DevTools Protocol** calls (the README does not mention Playwright); an "ultrafast" mode acts on accessibility-tree element IDs; screenshots feed a judge step. `Browser('chrome')` attaches to the user's running Chrome with their logins once remote debugging is enabled; a profile can be copied or kept separate. `browser-use --mcp` exposes a single `browser_exec` tool.
- **Useful.** CDP-direct is sufficient (no Playwright layer); accessibility IDs as the cheap action space; explicit profile modes.
- **Limitations / risks.** README warns the local debugging port has **no authentication**; "stealth" positioning invites terms-of-service problems; telemetry on by default (`ANONYMIZED_TELEMETRY=false`).
- **AmericanAI equivalent.** Dedicated automation profile by default; attaching to the user's own profile only by explicit opt-in per site; never market evasion features.
- **Licence.** MIT. Reuse permitted (Python).
- **Sources.** https://github.com/browser-use/browser-use (README).

## 17. Playwright and Playwright MCP

- **What they do.** Playwright: cross-browser automation and testing (v1.66.0). Playwright MCP (v0.0.87): MCP server exposing Playwright to LLMs.
- **Architecture.** Uses "Playwright's accessibility tree, not pixel-based input": `browser_snapshot` returns structured elements with references; actions target refs; screenshots and coordinate tools are opt-in (`--caps vision`). Requires Node.js 20+. Default is a **persistent per-workspace profile**; `--isolated` keeps state in memory; `--extension` attaches to a running Chrome/Edge; `--cdp-endpoint` attaches over CDP. Transports: stdio (default) or HTTP via `--port`. The README states Playwright MCP "is not a security boundary" and recommends **CLI + skills** over MCP for coding agents on token-efficiency grounds.
- **Useful.** A stable, model-familiar tool surface; persistent vs isolated profile switch; traces/screenshots as test evidence.
- **Limitations.** Node runtime dependency; large accessibility trees consume context.
- **Rust options.** `playwright-rs` 0.22.0 (Apache-2.0) is a JSON-RPC client for the official Playwright server and bundles a ~130 MB driver with its own Node runtime; pre-1.0. `chromiumoxide` 0.9.1 (MIT/Apache-2.0) is pure-Rust CDP, last released 2026-02-25.
- **Licence.** Apache-2.0 (both Microsoft repos, repository metadata). Reuse and bundling permitted with notices.
- **Sources.** https://github.com/microsoft/playwright (metadata) · https://github.com/microsoft/playwright-mcp (README) · https://github.com/padamson/playwright-rust (README) · https://crates.io/crates/chromiumoxide

---

## "AI company" products and simulations

### Paperclip — verified to exist; the closest competitor

- **What it does.** Open-source, self-hosted "orchestration for teams of AI agents": "If OpenClaw is an *employee*, Paperclip is the *company*." Node.js server + React UI; embedded PostgreSQL locally, external Postgres in production.
- **Architecture.** A control plane with: identity and access; **org chart** (roles, titles, reporting lines, job descriptions, permissions, budgets; humans and agents in one chart); **ticket-based work** linked to company → project → goal ancestry, with blocker dependencies, **atomic checkout with a single assignee and execution locks**; **heartbeat execution** — agents wake for assigned work, follow-ups or schedules through a **DB-backed queue with coalescing, budget checks, workspace resolution, secret injection, skill loading and adapter invocation** ("a mention alone does not wake an agent"); **budgets** at company/agent/project/goal/issue/provider/model scope with warning thresholds and hard stops (README concedes enforcement lags recorded spend); **governance**: review/approval stages that gate completion, hire approvals, revisioned config with rollback, tool gateway actions set to Allowed / Ask first / Off; durable activity log; **multi-company** with scoped access; plugins as out-of-process, capability-gated workers; company export/import packages.
- **How agents run.** Bring your own: adapters to Claude Code, Codex, OpenClaw, Cursor, Gemini CLI, OpenCode, Pi, Hermes, Copilot and others, or custom process/HTTP adapters. Paperclip "is not an agent framework". Subscription sign-in works by driving the vendor's own CLI on the host.
- **Roadmap (README).** Shipped includes agent reviews/approvals, "enforced outcomes", "agent evals", MCP tool gateway, skill version history. **In progress: memory/knowledge**, cloud deployments. **Planned: automatic organisational learning, self-organisation, desktop app.**
- **Limitations.** Does not own the agent runtime, model routing or memory, so identity and memory live in whichever harness is adapted; server-style install (Node 24.11+, pnpm, Postgres); no Windows-native UI automation; telemetry on by default (`PAPERCLIP_TELEMETRY_DISABLED=1`).
- **Implication.** The org-chart + budget + approval + heartbeat concept is **not** unoccupied. AmericanAI's defensible differences are narrower than assumed: owning the runtime (provider-independent identity and memory), evidence as a typed gate rather than a review stage, measured improvement, Windows-native desktop and real-application testing, and the peer-to-peer Bridge. See ARCHITECTURE_COMPARISON §11.
- **Licence.** MIT (© 2026 Paperclip Labs, Inc.). Code may be reused (TypeScript); the design is well documented and worth reading in full.
- **Sources.** https://github.com/paperclipai/paperclip (README, metadata: latest tag v2026.1214.0).

### MetaGPT

- Multi-agent framework modelling a software company (`Code = SOP(Team)`): product manager, architect, project manager, engineer roles producing structured artefacts along a standard operating procedure. Latest tag v0.8.1; repository last pushed 2026-01-21; README news stops in March 2025 and points to the commercial MGX product. Useful idea: **typed artefact hand-offs between roles** instead of free chat. MIT.
- Source: https://github.com/FoundationAgents/MetaGPT

### ChatDev

- ChatDev 1.0 was the "virtual software company" (CEO, CTO, programmer in seminars); it now lives on a maintenance branch. **ChatDev 2.0 ("DevAll")** is a zero-code multi-agent platform: YAML workflows, FastAPI backend, Vue 3 console with a workflow canvas. The authors generalised away from the company metaphor to configurable workflows. Apache-2.0 (repository metadata).
- Source: https://github.com/OpenBMB/ChatDev

---

## Important projects not on the original list

| Project | Why it matters | Licence | Source (checked 2026-12-17) |
|---|---|---|---|
| OpenClaw | Local personal-assistant agent with a Gateway control plane, messaging channels, plugin/skill hub, companion "nodes"; pairing approval for unknown senders; tools run on the host unless sandboxing is configured; daily update check sends version/platform/approximate location by default | MIT | https://github.com/openclaw/openclaw |
| Hermes Agent (Nous Research) | Claims "the only agent with a built-in learning loop": auto-created skills, self-nudged memory, FTS5 session search with LLM summarisation, user modelling. **README offers no evaluation evidence.** Native Windows install; agentskills.io compatible | MIT | https://github.com/NousResearch/hermes-agent |
| goose | General agent (desktop + CLI) built on Rust components ("oi-kit", alpha); extensions via MCP; integrates as an ACP subprocess; part of the Agentic AI Foundation at the Linux Foundation | Apache-2.0 | https://github.com/block/goose |
| Agent Client Protocol (ACP) | JSON-RPC over stdio between a client and a coding agent subprocess; reuses MCP JSON types. Supported by OpenHands Canvas, Open Interpreter, goose and Open WebUI per their READMEs | (spec licence unverified) | https://agentclientprotocol.com/overview/introduction |
| Microsoft Execution Containers (MXC) | Windows 11 policy-driven containment for agent workloads; see TECHNOLOGY_DECISIONS ADR-14 | unverified | https://blogs.windows.com/windowsdeveloper/2026/10/07/microsoft-execution-containers-policy-driven-containment-for-ai-agents/ |

Survey pages: `best-of-ai/best-of-ai` is a directory of commercial AI tools by category (leaderboard entries include Claude Code, Codex, OpenClaw, OpenCode); the first 100,000 characters were read and nothing architecture-relevant beyond the above was found. `github.com/topics/ai-applications` and `github.com/topics/ai-productivity-tools` list mostly small or unrelated repositories (largest: Budibase, promptflow); nothing to add.

Sources: https://github.com/best-of-ai/best-of-ai · https://github.com/topics/ai-applications · https://github.com/topics/ai-productivity-tools

---

## Protocols, memory systems, routing and local inference (brief)

| Item | Current state | Licence | Note for AmericanAI | Source |
|---|---|---|---|---|
| MCP | Revision **2026-07-28**: stateless (no `initialize` handshake, no `Mcp-Session-Id`), `server/discover`, `subscriptions/listen`, multi-round-trip requests replace server-initiated requests; **Roots, Sampling and Logging deprecated**; Tasks, Skills-over-MCP and MCP Apps are extensions; 12-month deprecation policy | repo licence not asserted by GitHub (**unverified**) | Target this revision, fall back to 2025-11-25. Official Rust SDK `rmcp` 3.16.0 (Apache-2.0) | https://modelcontextprotocol.io/specification/latest · https://modelcontextprotocol.io/specification/2026-07-28/changelog.md · https://crates.io/crates/rmcp |
| A2A | Spec **1.0.0**; bindings JSON-RPC, gRPC, HTTP+JSON; AgentCard, Task (states SUBMITTED, WORKING, INPUT_REQUIRED, AUTH_REQUIRED, COMPLETED, FAILED, CANCELED, REJECTED), Message, Part, Artifact; SSE streaming, webhook push; Linux Foundation / AAIF; Rust SDK `a2a-lf` 0.4.3 | Apache-2.0 | Use its task state vocabulary for the Bridge | https://github.com/a2aproject/A2A · https://a2a-protocol.org/latest/specification/ |
| Agent Skills | `SKILL.md` with YAML front matter (`name` ≤ 64 chars lowercase-hyphen matching directory; `description` ≤ 1024; optional `license`, `compatibility`, `metadata`, experimental `allowed-tools`), optional `scripts/`, `references/`, `assets/`; progressive disclosure | Apache-2.0 (spec repo) | Adopt unchanged | https://agentskills.io/specification · https://github.com/agentskills/agentskills |
| Mem0 | April 2026 algorithm: single-pass **ADD-only** extraction (one LLM call, no UPDATE/DELETE), parallel semantic + BM25 + entity retrieval fused. Published scores (LoCoMo 92.5, LongMemEval 94.4) are for the managed platform "with proprietary optimisations"; needs an LLM and embedder | Apache-2.0 | Append-only facts + hybrid retrieval; treat scores as vendor claims | https://github.com/mem0ai/mem0 |
| Graphiti / Zep | Temporal knowledge graph; facts carry validity windows and are **invalidated, not deleted**; every fact links to source episodes; hybrid semantic + BM25 + graph retrieval; needs a graph DB (Neo4j, FalkorDB, Neptune, an embedded option) and LLM structured output; small models cause ingestion failures. Zep is the commercial product | Apache-2.0 (metadata) | Copy the validity-window + provenance model into SQLite rows; do not adopt a graph DB | https://github.com/getzep/graphiti |
| OpenRouter | `models` array fallbacks triggered by any error; billed at the price of the model that served; `:free` variants limited to 20 req/min and 50/day (1,000/day after ≥ 10 credits purchased) | proprietary service | Treat as one OpenAI-compatible provider; always record the returned `model` | https://openrouter.ai/docs/guides/routing/model-fallbacks · https://openrouter.ai/docs/api-reference/limits |
| RouteLLM | Strong/weak router with a cost threshold; trained on GPT-4-1106 vs Mixtral-8x7B preference data; claims up to 85% cost reduction at 95% GPT-4 quality on MT-Bench; **last pushed 2024-08-10** | Apache-2.0 | Idea only (learned router calibrated on own data); stale | https://github.com/lm-sys/RouteLLM |
| Ollama | v0.40.23; native `/api`, OpenAI-compatible `/v1/chat/completions`, `/v1/responses` (non-stateful), `/v1/embeddings`, `/v1/models`; **no `tool_choice`; images base64 only**; local use "always unlimited"; cloud models are pay-per-token | MIT | Native adapter for discovery is justified | https://github.com/ollama/ollama · https://docs.ollama.com/api/openai-compatibility · https://ollama.com/pricing |
| llama.cpp server | OpenAI-compatible chat, responses, embeddings, rerank; **Anthropic Messages-compatible** endpoint; router mode for multiple models; `/props` and `/v1/models` expose modalities and chat-template capabilities | MIT | Works through existing adapters; capability probing available | https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md |
| LM Studio | OpenAI-compatible, Anthropic-compatible and native REST APIs; headless daemon `llmster`; **proprietary** app licensed for "personal and/or internal business purposes"; no redistribution | proprietary | Connect to it; never bundle | https://lmstudio.ai/docs/developer · https://lmstudio.ai/app-terms |
| LocalAI | v5.2.0; OpenAI- and Anthropic-format APIs; 80+ backends; experimental Windows installer | MIT (name/logo reserved) | Another OpenAI-compatible endpoint | https://github.com/mudler/LocalAI |
| vLLM | v0.35.0; server-class GPU inference; Windows support **unverified** (install page does not mention Windows) | Apache-2.0 | Remote endpoint only | https://docs.vllm.ai/en/latest/getting_started/installation/index.html |
