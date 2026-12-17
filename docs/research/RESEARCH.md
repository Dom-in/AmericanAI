# Research synthesis

Checked **2026-12-17**. Detail and per-project sources: [COMPETITORS.md](COMPETITORS.md), [ARCHITECTURE_COMPARISON.md](ARCHITECTURE_COMPARISON.md), [TECHNOLOGY_DECISIONS.md](TECHNOLOGY_DECISIONS.md). Statements marked **unverified** were not confirmed from a primary source today. This is not legal advice; licence and terms-of-service points need review by counsel before release.

## Key findings

1. **The "AI company" niche is occupied.** Paperclip (MIT, Node + React + Postgres) already ships an org chart with reporting lines, per-agent budgets with hard stops, approval gates, heartbeat-based lazy activation, multi-company isolation and an audit log, and has a very large following. It deliberately does *not* own the agent runtime: it adapts external harnesses (Claude Code, Codex, OpenClaw and others). Memory is "in progress"; organisational learning and a desktop app are "planned". AmericanAI's differentiation must therefore rest on the owned, provider-neutral runtime, evidence gating, measurement, Windows-native operation and the Bridge — not on the org chart.
2. **The landscape has consolidated sharply.** AutoGen is archived (successor: Microsoft Agent Framework). Continue is read-only and unmaintained. Open Interpreter is now a Rust fork of OpenAI Codex. Letta retired its V1 server and moved to a harness (`letta-code`). ChatDev dropped the virtual-company design for YAML workflows. SWE-agent's maintainers recommend the ~100-line mini-swe-agent. Aider and MetaGPT have slowed. GitHub Models was retired on 2026-07-30.
3. **Standards have settled:** MCP for tools, Agent Skills (`SKILL.md`) for procedures, ACP for driving a local agent harness, A2A 1.0 for remote agents. MCP's 2026-07-28 revision is a breaking redesign (stateless; Sampling, Roots and Logging deprecated).
4. **Nobody measures "self-improvement".** Anton, Hermes Agent and Letta Code all claim learning; none of the pages read offers before/after evidence. Mem0's benchmark numbers are for its managed platform "with proprietary optimisations".
5. **Windows now has a first-party agent sandbox.** Microsoft Execution Containers (announced GA on Windows 11) provide policy-driven containment over AppContainer, session, WSL and micro-VM back ends; OpenAI's Codex recommends it on Windows.
6. **Decisions already made hold up.** Tauri 3 is still alpha (3.0.0-alpha.7; stable is 2.13.1). sqlx 0.9.1 is current. Lazy activation from a DB-backed queue is exactly what Paperclip does. One amber item: `keyring` 3.6 is the superseded line (4.2.0 current, restructured around `keyring-core` + per-platform store crates).
7. **Licences are a real constraint.** n8n (Sustainable Use License), Dify (modified Apache-2.0 with multi-tenant and logo conditions), Open WebUI (branding clause), Restate (BSL 1.1) and LM Studio (proprietary) may be studied or integrated over their public interfaces, but not copied or bundled.

## Ten lessons for AmericanAI's design

| # | Lesson | Evidence |
|---|---|---|
| 1 | **Own the runtime; the org chart is table stakes.** Identity, memory and track record must live in AmericanAI's database, independent of any model or harness. | Paperclip has hierarchy, budgets and approvals but leaves session state and memory in whichever harness is adapted; Letta ties persistent memory to its own harness and cloud. No project combines both. |
| 2 | **Keep the agent loop small; put the engineering into state, evidence and policy.** | mini-swe-agent: bash only, linear history, stateless actions, ">74%" SWE-bench Verified (README); SWE-agent's authors recommend it over their larger system. |
| 3 | **Deterministic control outside, bounded autonomy inside.** Task DAG for control; a single-employee loop per task; no free-form agent chat as orchestration. | CrewAI's Flows-around-Crews split; ChatDev and AutoGen both abandoned conversation-driven orchestration; MAF's headline feature is checkpointed graph workflows. |
| 4 | **Lazy activation through a durable queue, with the budget check before the model call.** | Paperclip's wake pipeline: DB-backed queue, coalescing, budget check, workspace, secrets, skills, adapter; atomic single-assignee checkout; "a mention alone does not wake an agent". Its README also concedes budget stops lag recorded spend — reserve before calling. |
| 5 | **Memory must be append-only, provenance-linked and retrieved by hybrid search.** | Mem0's 2026 algorithm is ADD-only ("nothing is overwritten") with fused semantic + BM25 + entity retrieval; Graphiti invalidates facts with validity windows and links each to source episodes; Letta documents that whole-block replacement lets concurrent writers overwrite each other. |
| 6 | **Treat improvement as an experiment with a baseline, or do not claim it.** | Anton (substring de-duplication, no evaluation), Hermes ("only agent with a built-in learning loop", no evidence), Letta (no evidence). Paperclip's Skill Studio — saved inputs, version history, restore — is the nearest thing to a measured loop. |
| 7 | **Separate permission profile, approval policy and containment back end; label runs honestly.** | Codex's Windows design (profile vs approval; MXC, elevated and unelevated back ends with documented weaknesses); OpenHands states its Docker mode "isolates conversation execution only"; Playwright MCP "is not a security boundary"; Job Objects enforce limits but no file or network access control. |
| 8 | **Approvals are durable suspended states on specific actions, with a three-level tool policy.** | LangGraph/MAF pause-and-resume at checkpoints; Dify's human-review step; Paperclip's Allowed / Ask first / Off; MCP `input_required`; A2A `INPUT_REQUIRED` and `AUTH_REQUIRED`. |
| 9 | **Extend through standards, and isolate their churn.** MCP + Agent Skills + ACP + A2A instead of a private plugin API. | Nearly every surveyed project consumes MCP and SKILL.md; MCP 2026-07-28 removed the handshake and sessions and deprecated three features with a 12-month window; official Rust SDKs exist (`rmcp` 3.16.0, `a2a-lf` 0.4.3). |
| 10 | **"Compatible" is not "equivalent": probe capabilities and record what actually ran and what it cost.** | Ollama's OpenAI layer lacks `tool_choice` and image URLs; llama.cpp exposes modalities and template capabilities for discovery; OpenRouter falls back on any error and bills at the serving model's price, including free-to-paid fallbacks. |

## Main risks

### Technical

| Risk | Why it matters | Mitigation |
|---|---|---|
| Lossy event bus | tokio broadcast drops messages for slow receivers | Log first, publish second; subscribers catch up by sequence number (ADR-07) |
| SQLite single writer and extension loading through sqlx | Memory search depends on FTS5/`sqlite-vec` inside sqlx's bundled SQLite; unproven | Spike; embeddings stored in ordinary tables so any index is rebuildable (ADR-04, 10) |
| Immature dependencies | `sqlite-vec` pre-v1 with a past hiatus; `ort` has no stable 2.0; Qdrant Edge beta; `chromiumoxide` quiet since spring 2026; tonic moving under `grpc/grpc-rust` with breaking changes pending; sqlx repository moved organisations | Every such dependency behind a trait; pin versions; no ANN alphas |
| MCP protocol churn | Two incompatible revisions in the field | One `aai-mcp` crate; `server/discover` probing; skip deprecated features |
| Sandbox coverage | MXC needs recent Windows 11 builds; Windows Sandbox is absent on Home and single-instance | Tiered containment with truthful UI labels (ADR-14) |
| Updates kill running work | Tauri's Windows updater exits the app | Drain and checkpoint before install; resumable tasks (ADR-08, 19, 20) |
| Updater key loss | Signature checks cannot be disabled; a lost key strands every install | Offline generation, HSM-backed storage, tested backup |
| Bridge relays | iroh's public relays are rate-limited and "not for production" | Operate or buy relays; LAN-only mode; configurable relay list |
| Prompt injection | Web pages, MCP tool output, skills and inbound messages are untrusted text that can steer an employee | Treat as data; ask-policy for consequential actions; containment; provenance on every memory write |

### Legal and terms of service

| Risk | Evidence (checked 2026-12-17) | Position for AmericanAI |
|---|---|---|
| **Consumer subscriptions are not API access** | Anthropic: OAuth is "intended exclusively" for subscription purchasers using Claude Code and native Anthropic apps; "Anthropic does not permit third-party developers to offer Claude.ai login into their own applications, or to route requests through Free, Pro, Max, or Ultra plan credentials on behalf of their users", nor to "collect, store, or intermediate Claude.ai credentials or session tokens". Consumer Terms prohibit access "through automated or non-human means… Except when you are accessing our Services via an Anthropic API Key or where we otherwise explicitly permit it". OpenAI Terms of Use prohibit "Automatically or programmatically extract data or Output", sharing account credentials, and circumventing rate limits or protective measures | Provider access is by **API key only** (user's own key, billed to the user). Never implement vendor consumer OAuth, never scrape or automate chat web UIs, never store session tokens. The permitted route to a subscription is the end user signing in to the vendor's **unmodified CLI**, which AmericanAI may launch as an external harness (ACP adapter); Anthropic states that running Claude Code inside another product requires agreeing to its Commercial Terms, that the binary must not be modified or its sign-in methods restricted, and that we must not pay for, resell or intermediate usage — confirm with counsel before shipping this adapter. Do not use vendor names or logos in product or feature names |
| **Automating authenticated browser sessions** | Browser Use documents attaching to the user's logged-in Chrome and warns the debug port is unauthenticated; it markets "stealth". Site terms commonly forbid automated access (site-specific; **not surveyed**) | Dedicated automation profile by default; real-profile attachment only by explicit per-site opt-in with a warning; no anti-detection features; the user remains responsible for each site's terms; log every authenticated action |
| **Licence contamination** | n8n SUL 1.0: internal/non-commercial use, free-of-charge non-commercial distribution only. Dify: no multi-tenant operation, logo must stay with its frontend. Open WebUI: branding may not be removed above 50 users. Restate: BSL 1.1. LiteLLM: `enterprise/` directory separately licensed. LM Studio: proprietary, no redistribution | "Read, do not copy" list in CONTRIBUTING; dependency licence check in CI (`cargo-deny`) allowing MIT/Apache-2.0/BSD/ISC only; record provenance for any adapted code; treat AI-suggested code resembling these projects as tainted; integrate restricted products only over their public interfaces as user-installed services |
| **Trademarks and design** | Permissive licences grant no trademark rights (stated by AutoGen, LocalAI); Dify notes a design patent on its interaction design | Do not imitate logos, names or distinctive canvas designs |
| **Free-tier data use** | Google's free tier lists "Used to improve our products: Yes" | Surface data-use terms per provider in the UI; let companies forbid free tiers for sensitive work |
| **Marketplace liability** | Skills and MCP servers are third-party code and instructions | Signed packages, declared permissions, publisher identity, takedown process, per-package licence field |

### Product

| Risk | Evidence | Mitigation |
|---|---|---|
| **Runaway loops and cost** | Paperclip built budgets, hard stops, coalescing and bounded recovery precisely for this, and still notes enforcement lag; OpenRouter can silently move a request from a free to a paid model | Per-task, per-employee and per-company ceilings (tokens, cost, steps, wall-clock, attempts); reservation before each call; loop detectors (repeated identical tool calls, no new evidence in N steps); mandatory escalation to a human instead of indefinite retry; a global pause switch |
| **Positioning against Paperclip** | Same metaphor, MIT-licensed, far ahead on adoption | Lead with what it lacks: zero-prerequisite Windows install, owned memory and identity, typed evidence gates, measured improvement, native app testing, peer-to-peer Bridge |
| **Over-claiming** | Competitors claim learning without numbers | No "learns" or "improves" copy without a displayed metric and baseline |
| **Scope** | Sandbox + browser + UI automation + Bridge + marketplace is several products | Sequence: runtime, tasks, evidence and budgets first; MCP and skills second; containment and browser third; UI automation fourth; Bridge last |
| **Weak local models** | Graphiti warns small models cause ingestion failures; tool calling varies by endpoint | Capability probes; route structured-output work to capable models; degrade features explicitly rather than silently |

## Capabilities: adopt, adapt, avoid

**Adopt (as-is, in priority order)**
1. Budget ceilings with reservation, hard stops and wake coalescing before any autonomous feature ships.
2. Durable approvals as task states with allowed / ask / off tool policy.
3. Agent Skills format unchanged; MCP client via `rmcp` (stdio + Streamable HTTP, 2026-07-28 with 2025-11-25 fallback).
4. Stateless tool invocations and one linear, replayable transcript per task run.
5. Git worktree + commit-per-change + lint/test output as evidence for code tasks.
6. A2A task-state vocabulary for Bridge tasks.
7. Tauri updater with mandatory signatures; per-user NSIS installer; code signing from the first public build.

**Adapt (take the idea, implement our way)**
1. Paperclip's org model and wake pipeline — but with an owned runtime and per-employee performance record.
2. Letta's memory blocks (description, limit, shared scope) — as versioned rows with optimistic concurrency.
3. Mem0/Graphiti memory semantics (append-only, validity windows, provenance, hybrid retrieval) — in SQLite with FTS5 + vectors, no graph database.
4. Codex's permission-profile/approval split and tiered Windows containment — on MXC where available.
5. Playwright MCP's snapshot-and-reference tool surface — as a managed optional sidecar behind our own trait.
6. Durable-execution journalling and checkpoints (Temporal, Restate, LangGraph) — on our task DAG.
7. Paperclip's Skill Studio — extended into before/after evaluation that gates every lesson and skill change.
8. ACP harness adapters — so a user's own signed-in vendor CLI can staff an employee without AmericanAI touching subscription credentials.

**Avoid**
1. Conversation-driven multi-agent orchestration and "agents chatting" as a product feature.
2. Any consumer-subscription bridge: vendor OAuth in our app, web-UI automation of chat products, session-token storage.
3. Copying or bundling code from n8n, Dify, Open WebUI, Restate, LiteLLM `enterprise/`, or LM Studio.
4. A Python or Node runtime as a *required* dependency; a graph database; Temporal or Restate servers on the desktop.
5. Provider-side state (assistant ids, server-side conversation ids, provider memory) anywhere in identity or memory.
6. Static central price tables; undeclared model substitution.
7. "Stealth" browsing or anti-bot evasion.
8. Telemetry on by default (Anton, CrewAI, AnythingLLM, Browser Use, Paperclip and OpenClaw all default to some outbound reporting — opt-in is a cheap trust advantage).
9. Unmeasured "self-improving" claims.

## Free model access (only what was verified on 2026-12-17)

"Free" below never means a paid service. Limits and model line-ups change frequently; the app should link to the provider's page rather than hard-code them.

**A. Open-weight, self-hosted (no usage fee; the user supplies hardware)**

| Runtime | Verified | Source |
|---|---|---|
| Ollama | MIT. Pricing page: "Running models on your own hardware is always unlimited". Its *cloud* models are pay-per-token; the $0 plan includes no usage credits | https://ollama.com/pricing · https://github.com/ollama/ollama |
| llama.cpp server | MIT. OpenAI- and Anthropic-compatible endpoints | https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md |
| LocalAI | MIT (name and logo reserved). Runs without a GPU; Windows installer experimental | https://github.com/mudler/LocalAI |
| vLLM | Apache-2.0. Server GPUs; Windows support unverified | https://docs.vllm.ai/en/latest/getting_started/installation/index.html |
| LM Studio | **Proprietary** application licensed for "personal and/or internal business purposes"; terms note some features "may be offered for a fee". Users may connect it; AmericanAI must not bundle it | https://lmstudio.ai/app-terms |

Individual model weights carry their own licences, which were **not surveyed**.

**B. Free API tiers (rate-limited; conditions apply)**

| Provider | Verified | Source |
|---|---|---|
| Google Gemini API | A free tier exists with free input and output tokens for a subset of models (the pricing page listed, among others, Gemini 3.8 Flash, 3.6 Flash, 3.5 Flash-Lite, 3.1 Flash-Lite, 2.5 Flash-Lite and Gemini 4 Hydrogen; the top models such as Gemini 4 Carbon/Neon and 3.1 Pro Preview are "Not available" on it). **Free-tier content is used to improve Google's products.** Rate limits not captured | https://aistudio.google.com/docs/pricing |
| OpenRouter | Model variants ending `:free`: 20 requests/minute; 50 requests/day, or 1,000/day once at least 10 credits have ever been purchased. A fallback from a `:free` model to a paid one is billed at the paid rate | https://openrouter.ai/docs/api-reference/limits · https://openrouter.ai/docs/guides/routing/model-fallbacks |
| Groq | A Free tier exists (docs refer to "Free Plan Limits" and "Free tier rate limits and restrictions"). **Specific limits unverified** — the table could not be read | https://console.groq.com/docs/rate-limits · https://console.groq.com/docs/billing-faqs |

**C. Promotional credits (not a free tier)**

| Provider | Verified | Source |
|---|---|---|
| Cerebras | "Free Trial" of $5 in credits that expire 30 days after being granted; afterwards credits must be purchased | https://inference-docs.cerebras.ai/support/rate-limits |

**D. Checked and found *not* free**

| Service | Finding | Source |
|---|---|---|
| Mistral | "Free mode" has **no API usage**: requests fail with HTTP 402 until pay-as-you-go or a paid plan is enabled | https://docs.mistral.ai/deployment/laplateforme/tier/ |
| GitHub Models | "Fully retired" as of 2026-07-30 | https://docs.github.com/en/github-models/use-github-models/prototyping-with-ai-models |
| Ollama cloud models | Pay per token | https://ollama.com/pricing |

Not checked today (do not present as free without verification): Hugging Face Inference, Cloudflare Workers AI, NVIDIA build, Together, DeepSeek, xAI, any provider sign-up credits other than Cerebras.

**Implication.** The zero-cost default for a new user is a local runtime (Ollama or llama.cpp) discovered automatically. Free API tiers are suitable for trials only: low daily caps, model line-ups that change, and — for Google's free tier — data used for product improvement. The router must treat "free" as a per-endpoint, user-confirmed property with provenance, exactly like pricing (ADR-09).

## Source list for claims made only in this document

- Anthropic, Claude Code legal and compliance: https://code.claude.com/docs/en/legal-and-compliance
- Anthropic Consumer Terms of Service: https://www.anthropic.com/legal/consumer-terms
- OpenAI Terms of Use: https://openai.com/policies/row-terms-of-use/
- Paperclip: https://github.com/paperclipai/paperclip
- Microsoft Execution Containers: https://blogs.windows.com/windowsdeveloper/2026/10/07/microsoft-execution-containers-policy-driven-containment-for-ai-agents/
- Codex Windows sandbox: https://learn.chatgpt.com/docs/windows/windows-sandbox
- Tauri updater and signing: https://v2.tauri.app/plugin/updater/ · https://v2.tauri.app/distribute/sign/windows/
- iroh relays: https://docs.iroh.computer/concepts/relays

All checked 2026-12-17.
