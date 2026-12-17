# Architecture comparison by concern

Research snapshot, checked **2026-12-17**. Source URLs for every project are listed in [COMPETITORS.md](COMPETITORS.md); this document does not repeat them unless a claim is new. Items marked **unverified** were not confirmed from a primary source today.

## 1. Orchestration model

| Model | Projects | How it works | Strength | Weakness |
|---|---|---|---|---|
| Graph / workflow | LangGraph, Microsoft Agent Framework workflows, Dify, n8n, ChatDev 2.0, CrewAI Flows | Nodes and edges (or decorated event handlers) with explicit state; checkpoint per step | Predictable, resumable, inspectable | Rigid; someone must author the graph |
| Conversation | AutoGen AgentChat (archived), ChatDev 1.0 | Agents exchange chat turns until a termination condition | Easy to demo | Unbounded cost, weak accountability; both originators moved away from it |
| Role / hierarchy | CrewAI Crews (hierarchical process with manager agent), MetaGPT (SOP roles), Paperclip (org chart, reporting lines) | Work is delegated along roles; manager validates | Maps to how people reason about work | Roles are usually prompt text; hierarchy alone does not ensure quality |
| Single-loop agent | mini-swe-agent, Aider, Open Interpreter, Anton | One model, one transcript, tools until done | Simple, debuggable, strong benchmark results | No division of labour or persistence |
| Event-driven / lazy wake | Paperclip heartbeats, OpenHands Automation Server, CrewAI Flows, AutoGen Core | Agents are dormant; a queue wakes them on assignment, schedule or event | Cheap at rest, natural budget checkpoint | Needs durable queue and locking |

Observations:
- The two "chatting company" simulations both abandoned the pattern: ChatDev generalised to YAML workflows; AutoGen was archived in favour of a framework whose headline feature is graph workflows with checkpoints.
- CrewAI states the hybrid explicitly: Flows for control, Crews for autonomy.
- mini-swe-agent shows a ~100-line loop with bash only scoring ">74%" on SWE-bench Verified (README claim): scaffolding complexity is not where quality comes from.
- Paperclip's wake pipeline (DB-backed queue → coalescing → budget check → workspace → secrets → skills → adapter) and its rule that "a mention alone does not wake an agent" is the most complete public description of lazy activation.

**Implication for AmericanAI.** Keep the decided design: a persistent task DAG in SQLite (the "Flow") with lazy, event-driven activation; inside one task an employee runs a small single-loop agent (the "Crew of one"). Do not implement free-form agent-to-agent chat as an orchestration primitive; inter-employee communication should always be attached to a task or produce one. Copy Paperclip's wake pipeline order, including coalescing duplicate wake-ups and the budget check *before* any model call.

## 2. Agent identity and persistence

| Project | Identity | Where it lives | Survives model/provider change? |
|---|---|---|---|
| CrewAI, MetaGPT, MAF YAML agents | Role/goal/backstory or declarative definition | Code or config | Yes, but there is no accumulated history |
| Paperclip | Role, title, reporting line, job description, permissions, budget | Paperclip's Postgres; **session state and memory stay in the adapted harness** | Config yes; memory depends on the harness |
| Letta Code | Agent with memory blocks, skills, conversations | Local files tracked in git, or Letta Cloud | `/model` swaps models; persistence across swaps not stated explicitly |
| OpenClaw, Hermes | One assistant per install | Local state directory | Providers are pluggable |
| LangGraph | `thread_id` | Checkpointer | n/a (no agent identity concept) |

Nobody surveyed combines org-level identity (role, manager, permissions, budget) with harness-independent memory and track record in one store. Paperclip has the first half; Letta has the second.

**Implication for AmericanAI.** An employee is a database entity: stable UUIDv7, role, manager, permissions, budget, memory, skills, and a performance record derived from task evidence. The model is an attribute chosen per activation by the router. Nothing about identity may be stored in a provider-side object (assistant ids, provider threads, provider memory features). This is the main structural difference from Paperclip and should be protected in code review.

## 3. Memory

| Approach | Projects | Mechanism | Verified limitation |
|---|---|---|---|
| Files on disk | Anton, OpenClaw (**unverified**), skills everywhere | Markdown/JSONL written by a tool | Anton: substring de-duplication, no evaluation |
| In-context blocks | Letta | Labelled, size-limited, described blocks always in the prompt; shareable; agent-edited | Whole-value replacement; concurrent writes can overwrite |
| Version-controlled memory | Letta Code MemFS | All context tracked in git | — |
| Extracted facts + hybrid retrieval | Mem0 | One LLM call per update, ADD-only; semantic + BM25 + entity fusion | Scores published are for the managed platform |
| Temporal knowledge graph | Graphiti / Zep | Facts with validity windows, invalidated not deleted, linked to source episodes | Needs a graph DB and reliable structured output; small models fail ingestion |
| Thread checkpoints + store | LangGraph | Short-term per thread, long-term key-value store | Checkpoints accumulate; pruning required |
| Session search | Hermes | SQLite FTS5 over past sessions plus LLM summarisation | No evaluation offered |
| RAG over documents | AnythingLLM, Open WebUI, Dify | Chunk, embed, retrieve | Not agent memory |

Convergent findings: (1) both Mem0 and Graphiti moved to **never overwrite** — append or invalidate; (2) both use **hybrid** retrieval (vector + BM25 + a structural signal); (3) provenance back to the source episode is what makes memory auditable; (4) a small always-in-context core plus retrieved long-term memory is the common shape; (5) reflection/consolidation is run as a background job (Letta sleep-time, Anton consolidator).

**Implication for AmericanAI.** Four layers, all in SQLite: (a) *core blocks* per employee/team/company with description, limit and version; (b) *episodes* = the event log; (c) *facts/lessons* as append-only rows with `valid_from`, `invalidated_at`, source event ids, author employee and model; (d) *skills* as `SKILL.md` packages. Retrieval = FTS5 + vector, fused by reciprocal rank. No graph database. Consolidation is a budgeted task with its own evidence, not a hidden side effect.

## 4. Model abstraction, routing and fallback

| Project | Abstraction | Routing / fallback | Cost data |
|---|---|---|---|
| LiteLLM | Everything in OpenAI format; 100+ providers | Router: retries, fallbacks, load balancing; proxy budgets and virtual keys | Centrally maintained price map |
| OpenRouter | OpenAI-compatible service | `models` array; any error triggers fallback | Bills at the price of the model that served |
| RouteLLM | Strong/weak pair | Learned router with cost threshold | Research claims; stale since 2024-08 |
| mini-swe-agent | LiteLLM/OpenRouter/Portkey; no tool-calling API used | none | — |
| Open Interpreter (Rust) | OpenAI-compatible Chat Completions plus generated provider catalogue | manual `/model` | — |
| Paperclip | Delegated to harness adapters | Per-agent harness/model choice | Tracked per company/agent/project/goal/provider/model |

Protocol landscape verified today: local servers have converged on **three wire protocols** — OpenAI Chat Completions, OpenAI Responses, and Anthropic Messages. Ollama exposes Chat Completions and (non-stateful) Responses; llama.cpp server and LM Studio expose Chat Completions, Responses and an Anthropic Messages-compatible endpoint; LocalAI exposes OpenAI and Anthropic formats. Compatibility is partial: Ollama's OpenAI layer has no `tool_choice` and accepts images only as base64.

**Implication for AmericanAI.** The decided design (provider-neutral message model, thin adapters for OpenAI-compatible, Anthropic Messages and Ollama native) is sound and better suited to a Rust desktop app than embedding LiteLLM. Add: (1) the OpenAI **Responses** protocol as a planned fourth adapter; (2) tri-state capabilities are necessary, not just tidy — "OpenAI-compatible" endpoints differ on tool choice and image input, so capabilities must be probed or user-declared per endpoint, with llama.cpp's `/props` and `/v1/models` modalities as a discovery source; (3) always persist the `model` actually returned, because gateways substitute models and bill accordingly; (4) fallback chains must be explicit and budget-aware — a free model falling back to a paid one is a cost event requiring policy.

## 5. Tool execution and sandboxing

| Project | Execution | Isolation | Stated caveat |
|---|---|---|---|
| OpenHands | Agent Server per conversation | Docker container per conversation (WSL 2 on Windows) | Without it, "full filesystem access" |
| Open Interpreter (Rust) / Codex | Shell commands | **Native OS sandbox** on macOS, Linux, Windows; permission profile + approval policy | Windows: MXC recommended; legacy modes use dedicated users + firewall (admin) or restricted token + ACLs (weaker network isolation) |
| mini-swe-agent | Stateless `subprocess.run` | Docker, Podman, Bubblewrap, etc. | — |
| Dify | Agent commands/files in a sandbox service | Container | — |
| OpenClaw | Host by default | Optional sandbox | Treat inbound messages as untrusted |
| Playwright MCP | Browser | Profile isolation only | "Not a security boundary" |
| Browser Use | CDP on real Chrome | None | Debug port has no authentication |
| Paperclip | Delegated to harness; plugins out-of-process and capability-gated | Harness-dependent | — |
| MCP (spec) | Tool servers | None in protocol | Tool annotations "should be considered untrusted"; consent required |

On Windows specifically (see TECHNOLOGY_DECISIONS ADR-14): Job Objects group and limit processes but do not restrict file or network access; AppContainer gives file, network, process and window isolation; Windows Sandbox is a disposable VM, not on Home edition, one instance at a time; Microsoft Execution Containers (GA on Windows 11) wrap AppContainer, session, WSL and micro-VM back ends behind a JSON policy.

**Implication for AmericanAI.** Separate three things in the design: *permission profile* (what a task run may read, write and reach), *approval policy* (when a human is asked), and *containment back end* (how the profile is enforced on this machine). Ship honest labels in the UI: a run is "contained" only when a real boundary enforced it. Stateless tool invocations (mini-swe-agent) make containment and resumption simpler. Treat every MCP server, skill script and browser session as untrusted input sources (prompt injection) and as code execution.

## 6. Human-in-the-loop and approvals

| Project | Mechanism |
|---|---|
| LangGraph, MAF | Pause/inspect/modify state at a checkpoint; resume; time travel |
| Dify | Workflow step that pauses for human review |
| CrewAI | Human input on tasks |
| Codex / Open Interpreter | Approval policy separate from sandbox permissions |
| Paperclip | Review and approval stages gating completion; hire approvals; tool gateway Allowed / Ask first / Off; pause, reassign, stop; revisioned config with rollback |
| MCP 2026-07-28 | Elicitation via multi-round-trip `input_required` results |
| A2A 1.0 | Task states `INPUT_REQUIRED` and `AUTH_REQUIRED` |
| OpenClaw | Pairing approval for unknown senders |

The common primitive is a **durable suspended state** that survives restarts, not a blocking prompt.

**Implication for AmericanAI.** Approval is a task state stored in SQLite (`awaiting_approval` with the exact action payload hash), resumable after app restart or update. Use three-level tool policy per employee and tool (allowed / ask / off) as Paperclip does. Map MCP `input_required` and A2A `INPUT_REQUIRED` / `AUTH_REQUIRED` onto the same state so external tools and Bridge peers share one approval inbox. Approve the *specific* action (hash of arguments), not the tool in general, unless the user explicitly widens it.

## 7. Multi-machine and distributed execution

| Project | Approach |
|---|---|
| OpenHands | Canvas connects to multiple Agent Servers over REST/WebSocket on other hosts or cloud |
| Paperclip | Central server; `--bind lan` / `--bind tailnet` presets; cloud/sandbox agents |
| Letta Code | Letta Cloud holds state so agents run across machines; remote computers require sign-in |
| OpenClaw | Gateway plus companion "nodes" on other devices |
| LocalAI | Distributed mode using PostgreSQL and NATS |
| AutoGen Core (archived) | Distributed runtime |
| A2A | Opaque agents over HTTP with Agent Cards, tasks, streaming, push |
| Temporal / Restate | Central durable server, workers connect out |

Every surveyed product is **hub-and-spoke**: a server (self-hosted or vendor cloud) that other machines connect to, usually relying on the user's VPN/tailnet for reachability. None offers peer-to-peer cooperation between user-owned machines with NAT traversal and per-machine capability grants.

**Implication for AmericanAI.** The Bridge is a genuine gap, but also the riskiest feature. Design tasks, evidence and events as self-contained, signed, idempotent envelopes from the start so they can cross machines; use A2A's task-state vocabulary for the remote contract; keep the SQLite database authoritative on exactly one machine per company (single writer) and let other machines act as workers that lease tasks — do not attempt multi-master replication.

## 8. Evaluation and self-improvement

| Project | Claim | Evidence offered (on pages read) |
|---|---|---|
| Anton | Self-improvement through lessons and consolidation | None |
| Hermes Agent | "Only agent with a built-in learning loop"; skills "self-improve during use" | None |
| Letta Code | Agents "learn and improve over time"; dreaming/reflection | None |
| Mem0 | Benchmark scores for memory retrieval | Numbers for managed platform with proprietary optimisations |
| OpenHands SDK | SWE-bench 77.6 | Linked spreadsheet; methodology not on page |
| mini-swe-agent | >74% SWE-bench Verified | Benchmark, public trajectories |
| Paperclip | "Agent evals" and "enforced outcomes" shipped; Skill Studio tests skills with saved inputs; "automatic organisational learning" planned | Feature list only |
| RouteLLM | Up to 85% cost reduction | Paper, 2024 models |

Benchmarks measure a scaffold + model on a fixed public task set. No surveyed project shows that an individual deployed agent gets better at its *own* work over time, with a baseline.

**Implication for AmericanAI.** Make improvement a measured quantity: every task records outcome, evidence checks passed/failed, rework count, cost and latency, with the versions of prompt, skills and memory used. A lesson or skill change is an experiment: replay a fixed evaluation set of past tasks (or shadow-run) before and after, and keep the change only if the metric moves. Paperclip's Skill Studio (saved inputs, version history, restore) is the nearest prior art and worth matching. Never ship UI copy that says an employee "learned" something without a number behind it.

## 9. Extensibility and marketplace

| Mechanism | Adopted by |
|---|---|
| MCP servers (tools) | Nearly all: OpenHands, Open Interpreter, CrewAI, AnythingLLM, Dify, Open WebUI, Hermes, goose, LocalAI, Paperclip (gateway), LiteLLM (gateway), llama.cpp server |
| Agent Skills (`SKILL.md`) | Anton, Open Interpreter, Letta Code, Hermes, MAF, CrewAI, Dify, LocalAI, Paperclip, OpenHands (public skills marketplace) |
| ACP (agent as subprocess) | OpenHands Canvas, Open Interpreter, goose, Open WebUI |
| A2A | MAF, CrewAI, LiteLLM |
| Proprietary plugin APIs / hubs | Dify Marketplace, n8n nodes, Open WebUI functions, OpenClaw ClawHub, Paperclip plugins |

The ecosystem has standardised on **MCP for tools** and **SKILL.md for procedures**. MCP's 2026-07-28 revision is a significant break (stateless, handshake removed, sampling/roots/logging deprecated), with a 12-month deprecation window.

**Implication for AmericanAI.** Do not invent a plugin API. Tools = MCP servers; procedures = Agent Skills; external agents = ACP (local harness) and A2A (remote). The marketplace package is a signed bundle of skills plus declared MCP server dependencies and required permissions. Budget for MCP protocol churn: isolate it behind one crate.

## 10. Desktop versus server deployment

| Shape | Projects | Notes |
|---|---|---|
| Native desktop app | AnythingLLM, LM Studio, goose, Open WebUI desktop, OpenClaw apps | AnythingLLM gates multi-user to Docker; LM Studio is proprietary |
| CLI / TUI | Open Interpreter, Aider, Anton, mini-swe-agent, Letta Code, Hermes | Developer audience |
| Local server + browser UI | OpenHands Canvas, Paperclip, Open WebUI, Dify, n8n, LocalAI | Needs Node/Python/Docker and often Postgres |
| Library | LangGraph, CrewAI, MAF | You host it |
| Managed cloud | LangSmith Deployment, CrewAI AMP, Letta Cloud, Dify Cloud, Zep, Mem0 platform | State leaves the machine |

Windows is usually second-class: Docker sandboxes need WSL 2 (OpenHands); Letta's auto-reflection is off by default on native Windows; LocalAI's Windows installer is experimental; Restate lists no Windows binaries. Exceptions: Codex/Open Interpreter (native Windows sandbox) and Hermes (native install). Paperclip lists a desktop app only as planned.

**Implication for AmericanAI.** A single-installer, Windows-native app with embedded SQLite and no Docker/Node/Python prerequisite is a real differentiator. It also constrains choices: every dependency must be an in-process Rust crate or an optional, user-installed external service. Design the storage layer so the same code can later run headless as the Bridge worker.

## 11. Gaps that AmericanAI targets — honest assessment

| Target | Nearest prior art | Is the gap real? | What AmericanAI must do to own it |
|---|---|---|---|
| Persistent employees with org hierarchy and accountability | **Paperclip** (org chart, reporting lines, budgets, approvals, audit); CrewAI/MetaGPT roles | **Partly filled.** Paperclip covers hierarchy, budgets and audit. It does not own the agent, so "accountability" is at ticket level, not a per-employee record tied to memory and skills | Own the runtime; make the employee record (history, evidence pass rate, cost) first-class and visible |
| Provider-independent identity and memory | Letta (memory tied to its harness/cloud); Paperclip (memory "in progress") | **Real.** No project keeps identity + memory in a neutral local store usable by any model | Keep the neutral message model; forbid provider-side state; test by swapping an employee's model mid-project |
| Evidence-gated task completion | Paperclip "enforced outcomes" and review stages; Aider lint/test loop; mini-swe-agent benchmark harness | **Partly filled.** Review gates exist; typed, machine-checked evidence (test results, screenshots, diffs, artefact hashes) as a precondition of the `done` transition does not | Evidence schema + verifier per task type; `done` is impossible without passing checks or an explicit human override that is itself logged |
| Measured rather than claimed self-improvement | Paperclip agent evals/Skill Studio; benchmarks | **Real.** Anton, Hermes and Letta claim learning with no evidence on their pages | Evaluation harness and before/after metrics shipped before any "learning" feature |
| Windows-native real-application testing | Open Interpreter's QA skill (agent-browser, trycua); Playwright for web | **Real** for native Windows apps via UI Automation with recorded evidence | UIA-first automation, window capture, isolated session where available |
| Multi-machine Bridge | OpenHands multi-server, Paperclip tailnet bind, Letta Cloud, A2A | **Real** for peer-to-peer between user-owned machines without a vendor cloud | iroh-style dial-by-key transport, explicit pairing, leased tasks, signed envelopes |

Bottom line: the org-chart idea alone is no longer novel (Paperclip, MIT-licensed, has it and a large following). The combination of an owned, provider-neutral runtime with evidence gating, measurement, Windows-native testing and a peer-to-peer Bridge is not offered by any project surveyed.
