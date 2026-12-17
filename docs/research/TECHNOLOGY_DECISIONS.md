# Technology decisions (ADR-style)

Research snapshot, versions and facts checked **2026-12-17** (crates.io API, GitHub repository metadata, official docs; URLs per record). "Unverified" means not confirmed from a primary source today. "Spike" means a short proof-of-concept is required before committing.

## Index

| # | Decision | Status | Sanity check |
|---|---|---|---|
| 01 | Rust workspace of small crates | Made | OK |
| 02 | Tauri 2 + React + TypeScript + Vite | Made | OK — Tauri 3 is still alpha |
| 03 | tokio | Made | OK |
| 04 | SQLite via sqlx 0.9, embedded migrations, WAL, UUIDv7 TEXT ids | Made | OK, with three cautions |
| 05 | Provider-neutral message model, thin protocol adapters | Made | OK — **add Responses and ACP adapters to the plan** |
| 06 | Credentials in Windows Credential Manager via `keyring` 3.6 | Made | **Amber — v4 is current; plan migration to `keyring-core` + store crate** |
| 07 | In-process event bus (tokio broadcast) + durable append-only log | Made | OK **only if log-first**; broadcast is lossy |
| 08 | Persistent task queue in SQLite, lazy event-driven activation | Made | OK — independently validated by Paperclip |
| 09 | Tri-state capabilities; pricing only provider-reported or user-entered | Made | OK — evidence supports it |
| 10 | Vector / semantic memory store | Open | Recommend: vectors in SQLite, `sqlite-vec` as derived index behind a trait |
| 11 | Keyword search | Open | Recommend: SQLite FTS5 now, tantivy later if needed |
| 12 | Embeddings source | Open | Recommend: local by default, provider opt-in |
| 13 | MCP client as tool-extension mechanism | Open | Recommend: yes, `rmcp`, isolated in one crate |
| 14 | Tool sandboxing on Windows | Open | Recommend: tiered; MXC where available |
| 15 | Browser automation | Open | Recommend: Playwright MCP as managed sidecar behind a trait |
| 16 | Windows UI automation + screenshots | Open | Recommend: `uiautomation` + `windows-capture` |
| 17 | Bridge transport, discovery, NAT traversal, auth | Open | Recommend: iroh, explicit pairing, leased tasks |
| 18 | Skill / package format | Open | Recommend: Agent Skills unchanged + signed manifest |
| 19 | Workflow engine | Open | Recommend: build on the task DAG |
| 20 | Installer, auto-update, code signing | Open | Recommend: NSIS per-user, Tauri updater, Azure Artifact Signing |

---

# Part A — Decisions already made

## ADR-01 Rust workspace of small crates

- **Context.** Desktop app now, headless Bridge worker later; long-lived codebase.
- **Options.** Single crate; workspace of small crates (current: `aai-core`, `-storage`, `-gateway`, `-router`, `-org`, `-tasks`, `-runtime`, `-app`); polyglot with Python/Node sidecars.
- **Decision.** Workspace of small crates.
- **Sanity check.** Supported. The surveyed Rust agents (Open Interpreter/Codex, goose) are multi-crate workspaces, and goose explicitly ships reusable Rust components so the runtime can run in native apps, servers or WebAssembly hosts. The products that need Node/Python/Docker (Paperclip, OpenHands, Dify) pay for it in installation friction on Windows.
- **Consequences.** Crate boundaries are the seams for later swaps: recommend new crates `aai-memory` (ADR-10–12), `aai-mcp` (ADR-13), `aai-sandbox` (ADR-14), `aai-bridge` (ADR-17), each exposing a trait so the back end can change.
- **Revisit when.** Clean build times exceed tolerable CI limits, or a required capability exists only as a Python/Node library with no protocol boundary.
- **Sources.** https://github.com/openinterpreter/openinterpreter · https://github.com/block/goose

## ADR-02 Tauri 2 (stable) + React + TypeScript + Vite

- **Context.** Windows-first desktop UI with a Rust core.
- **Options.** Tauri 2; Tauri 3; Electron; native (WinUI/egui/Slint).
- **Decision.** Tauri 2 stable.
- **Sanity check.** Correct. crates.io: `tauri` max stable **2.13.1**, newest **3.0.0-alpha.7** (2026-12-13). Tauri 3 releases are all alphas with ongoing breaking changes (for example `dynamic-acl` removed from defaults, `RemoteUrlPattern` removed, a new CEF runtime depending on a beta `winit`); no beta, RC or stable date published.
- **Consequences.** WebView2 dependency on Windows (see ADR-20). Updater docs note `createUpdaterArtifacts: "v1Compatible"` will be removed in v3 — use the v2 artefact format from the start. Keep IPC commands thin so a v3 migration touches only `apps/desktop`.
- **Revisit when.** Tauri 3 reaches RC, or the optional CEF runtime solves a concrete WebView2 problem we have.
- **Sources.** https://crates.io/crates/tauri · https://github.com/tauri-apps/tauri/releases · https://v2.tauri.app/plugin/updater/

## ADR-03 tokio

- **Decision.** tokio (workspace pins 1.54; crates.io stable 1.54.2).
- **Sanity check.** Correct and effectively forced: sqlx recommends tokio and states async-std is no longer maintained; iroh, tonic, reqwest and rmcp are tokio-based.
- **Consequences.** UI Automation (COM) and screen capture are blocking, thread-affine APIs: run them on dedicated threads, not on the async pool (ADR-16).
- **Revisit when.** Not expected.
- **Sources.** https://crates.io/crates/tokio · https://github.com/launchbadge/sqlx (README)

## ADR-04 SQLite via sqlx 0.9, embedded migrations, WAL, UUIDv7 TEXT ids; PostgreSQL later

- **Options.** sqlx; rusqlite (0.44.0); an ORM; embedded Postgres (as Paperclip does).
- **Decision.** sqlx 0.9 (lockfile 0.9.1 = current), `migrate!`, WAL, UUIDv7 stored as TEXT.
- **Sanity check.** Sound. Cautions:
  1. **Repository move.** GitHub now redirects `launchbadge/sqlx` to `transact-rs/sqlx`; crates.io still lists the old URL and the README does not explain the move. Governance implications are **unverified** — watch the next release notes.
  2. **Extensions.** `sqlite-vec` (ADR-10) and FTS5 (ADR-11) must work with sqlx's bundled, statically linked SQLite. sqlx's README documents `sqlite` (bundled) and `sqlite-unbundled` but says nothing about extension loading. **Spike required**: register `sqlite3_vec_init` via `sqlite3_auto_extension` against the same `libsqlite3-sys` (lockfile 0.40.0) and confirm FTS5 is compiled in.
  3. **Single writer.** SQLite has one writer at a time. Use a dedicated writer pool of size 1 plus a read pool, `busy_timeout`, and short transactions; model calls must never be awaited inside a write transaction. (Engineering guidance, not a research finding.)
- **Consequences.** Portable SQL only where Postgres parity matters; FTS5 and vec0 tables are SQLite-specific and must sit behind the `aai-memory` traits (Postgres equivalents: `tsvector`, pgvector). UUIDv7 TEXT sorts chronologically and maps to Postgres `uuid`. An append-only event log needs a retention/compaction plan from the start (LangGraph's docs give the same warning for checkpoints).
- **Revisit when.** Multi-user server mode starts; or the extension spike fails (then use `rusqlite` for the memory database only).
- **Sources.** https://crates.io/crates/sqlx · https://github.com/launchbadge/sqlx (README, redirect observed) · https://docs.langchain.com/oss/python/langgraph/persistence

## ADR-05 Provider-neutral message model with thin protocol adapters (no LiteLLM, no Python sidecar)

- **Options.** Embed LiteLLM (Python sidecar or proxy); depend on OpenRouter; a Rust multi-provider crate (`genai` 0.7.7, `rig-core` 0.47.2); own neutral model with adapters for OpenAI-compatible, Anthropic Messages and Ollama native.
- **Decision.** Own neutral model and adapters.
- **Sanity check.** Supported.
  - LiteLLM is Python, its proxy stack includes Postgres and Redis, `litellm/enterprise/` is under a separate commercial licence, and its centrally maintained price map conflicts with ADR-09.
  - Local servers now speak the same protocols we adapt: llama.cpp server and LM Studio expose OpenAI-compatible **and** Anthropic Messages-compatible endpoints; LocalAI exposes both formats; Ollama exposes OpenAI-compatible endpoints.
  - "Compatible" is partial — Ollama's OpenAI layer lacks `tool_choice` and image URLs — which justifies both the native Ollama adapter and tri-state capabilities.
- **Gaps to add (not contradictions).**
  1. **OpenAI Responses protocol.** Ollama (`/v1/responses`, non-stateful), llama.cpp server and LM Studio all implement it. Plan a Responses adapter; never rely on server-side conversation state (`previous_response_id`), which would violate provider-independent identity.
  2. **Harness adapter via ACP.** Consumer subscriptions may not be routed through third-party apps (see RESEARCH.md, legal risks). The compliant way to let a user use a subscription is to drive the vendor's **unmodified CLI** signed in by the user. OpenHands, goose, Open Interpreter and Open WebUI use the Agent Client Protocol for this; Paperclip uses per-harness adapters. Treat "external harness" as a distinct adapter kind with coarser capabilities (no token-level cost, tool calls opaque).
  3. Record the **actual model returned** on every call; gateways substitute models (OpenRouter bills at the price of whichever model served).
- **Consequences.** We own streaming, tool-call and error normalisation per protocol; three to four adapters is manageable and each is small.
- **Revisit when.** Adapter maintenance exceeds roughly one release in three, or a Rust crate reaches stable 1.x with the same neutrality guarantees.
- **Sources.** https://github.com/BerriAI/litellm (README, LICENSE) · https://docs.ollama.com/api/openai-compatibility · https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md · https://lmstudio.ai/docs/developer · https://openrouter.ai/docs/guides/routing/model-fallbacks · https://agentclientprotocol.com/overview/introduction · https://code.claude.com/docs/en/legal-and-compliance

## ADR-06 Credentials in Windows Credential Manager via `keyring` (3.6 pinned), never in the database

- **Decision.** As stated; lockfile has `keyring` 3.6.3.
- **Sanity check — amber.**
  - crates.io: `keyring` stable is **4.2.0** (2026-08-29). The project README says the library/API moved into **`keyring-core`** (1.1.0) and each credential store is a separate crate (Windows: **`windows-native-keyring-store`** 1.1.0). The `keyring` crate itself is now "a simple wrapper", and the maintainers advise production apps to depend on `keyring-core` plus the specific store crates.
  - Whether the 3.x line still receives fixes is **unverified** (README does not say).
  - Pinning 3.6 is acceptable today, but it is the superseded line. The principle (secrets outside the DB) is right; the dependency choice should move.
- **Recommendation.** Put a `SecretStore` trait in `aai-core`, implement it on 3.6 now, and schedule migration to `keyring-core` + `windows-native-keyring-store` (Windows-only, smaller dependency tree than the wrapper).
- **Consequences / cautions.** (a) Windows Credential Manager limits the size of a generic credential blob (commonly cited as 2,560 bytes — **unverified today**); MCP OAuth token sets and Bridge key material may exceed it, so store one credential per secret and keep large tokens split or DPAPI-encrypted in a file with only the key in Credential Manager. (b) Credential Manager entries are readable by any process running as the same user; it protects against disk theft and DB leaks, not against local malware — say so in the security documentation. (c) MCP's 2026-07-28 revision requires clients to key persisted OAuth credentials by issuer.
- **Revisit when.** Before the first public release, or when adding MCP OAuth.
- **Sources.** https://crates.io/crates/keyring · https://github.com/open-source-cooperative/keyring-rs (README) · https://crates.io/crates/keyring-core · https://crates.io/crates/windows-native-keyring-store · https://modelcontextprotocol.io/specification/2026-07-28/changelog.md

## ADR-07 In-process event bus (tokio broadcast) + durable append-only event log

- **Decision.** As stated.
- **Sanity check.** Sound with one firm rule. tokio's `broadcast` channel is bounded and a slow receiver loses messages (`RecvError::Lagged`) — standard tokio semantics, **not re-fetched today** (https://docs.rs/tokio/latest/tokio/sync/broadcast/). Therefore: **write to the log first, then publish**; the bus is only a wake-up hint; every subscriber that matters must be able to catch up from the log by sequence number. Anything that must not be missed (task state changes, approvals, budget stops) is driven from the log or queue, never from the bus alone.
- **Evidence from the field.** Paperclip logs mutating actions, heartbeat state changes, cost events and approvals as durable activity; LangGraph and MAF checkpoint each step; mini-swe-agent's linear history is the trajectory. All treat the durable record as the source of truth.
- **Consequences.** The log doubles as audit trail, replay source for evaluation (ADR-19, measured improvement) and Bridge sync stream. Needs monotonic sequence per company, retention policy, and payload size limits (store large artefacts by content hash outside the row).
- **Revisit when.** A second process needs the events (Bridge worker): then the log, not the bus, is the interface.

## ADR-08 Persistent task queue in SQLite with lazy, event-driven agent activation

- **Decision.** No always-on agent processes; employees are activated by queue events.
- **Sanity check.** Strongly supported. Paperclip independently arrived at the same design: agents wake for assigned work, follow-ups or schedules via a **DB-backed queue with coalescing, budget checks, workspace resolution, secret injection, skill loading and adapter invocation**; "a mention alone does not wake an agent"; **atomic checkout with a single assignee and execution locks**; bounded recovery that escalates to humans.
- **Additions recommended.** Lease + heartbeat + expiry on claimed tasks (required anyway for the Bridge); wake coalescing; budget check before activation; maximum attempts and a dead-letter state visible in the UI; idempotency key per tool call so a resumed run does not repeat side effects.
- **Consequences.** Idle cost is zero; the app can exit and resume (important because the Windows updater terminates the app, ADR-20).
- **Revisit when.** Throughput needs exceed a single SQLite writer.
- **Sources.** https://github.com/paperclipai/paperclip (README) · `apalis` 1.4.0 exists as a Rust job-queue crate if we ever want to stop maintaining our own (https://crates.io/crates/apalis).

## ADR-09 Tri-state model capabilities; pricing only from provider-reported or user-entered data

- **Decision.** As stated.
- **Sanity check.** Supported. Capabilities genuinely vary between endpoints claiming the same protocol (Ollama: no `tool_choice`, base64 images only). Discovery sources exist: llama.cpp `/v1/models` reports input/output modalities and `/props` reports chat-template capabilities. On pricing, OpenRouter bills at the price of the model that actually served a request, and free variants can fall back to paid ones — a static price table would be wrong in exactly the cases that matter.
- **Consequences.** UI must show "unknown" honestly and let the user run a probe. Cost reports need a provenance column (`provider_reported` / `user_entered` / `unknown`). Paperclip's README concedes budget enforcement lags recorded spend; ours will too — reserve an estimated amount before a call and reconcile after.
- **Revisit when.** A provider-neutral, machine-readable, provider-published price feed exists.
- **Sources.** https://docs.ollama.com/api/openai-compatibility · https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md · https://openrouter.ai/docs/guides/routing/model-fallbacks

---

# Part B — Open decisions with recommendations

## ADR-10 Vector / semantic memory store

- **Context.** Employee memory needs semantic recall inside a desktop app, no server, same backup/transaction story as the rest of the data. Expected scale per company: thousands to low hundreds of thousands of items (estimate).
- **Options.**

| Option | Version (2026-12-17) | Licence | For | Against |
|---|---|---|---|---|
| `sqlite-vec` | 0.1.9 stable; 0.1.10-alpha.4 | MIT/Apache-2.0 | Same DB file and transactions; float/int8/binary vectors; metadata, partition-key and auxiliary columns | **Pre-v1, "expect breaking changes"**; stable is KNN scan only — ANN (rescore, DiskANN; IVF experimental) exists only in alphas; project resumed in March 2026 "after a long hiatus"; last push 2026-05-18; sqlx integration unproven |
| LanceDB | 0.42.1 | Apache-2.0 | Embedded, Rust core, vector + full-text + hybrid, versioned tables; AnythingLLM's default | Second storage engine (separate files, no shared transactions); heavy dependency tree (**unverified**, not measured) |
| Qdrant Edge | `qdrant-edge` 0.9.0 | Apache-2.0 | In-process, on-device BM25 and embeddings, snapshot sync to a server | **Beta**, API may change; very low adoption on crates.io |
| USearch | 2.26.6 | Apache-2.0 | Fast single-purpose index; quantised storage; predicate filtering | Index only (no storage/metadata); README says deletions are not yet supported in the C ABI; C++ dependency |
| Plain BLOB column + in-process scan | — | — | Zero dependencies; always correct | Linear time |

- **Recommendation.** Make the **embedding rows in ordinary SQLite tables the source of truth** (BLOB vector, model id, dimension, scope, source event id) and treat any index as derived and rebuildable. Define `VectorIndex` in `aai-memory` with two implementations: (1) exact scan in Rust over a scope-filtered candidate set — ship this first; (2) `sqlite-vec` `vec0` tables partitioned by company/employee once the sqlx spike (ADR-04) passes. Do not adopt the ANN alphas.
- **Consequences.** Search is always pre-filtered by scope, which keeps exact scan viable for a long time. Changing the index never risks data. No shared transactions problem.
- **Revisit when.** A single scope exceeds ~200k vectors or p95 recall latency exceeds ~150 ms on target hardware (thresholds are estimates to be replaced by measurement); or `sqlite-vec` ships stable ANN; then evaluate LanceDB against it.
- **Sources.** https://github.com/asg017/sqlite-vec (README, releases) · https://crates.io/crates/sqlite-vec · https://github.com/lancedb/lancedb · https://qdrant.tech/documentation/edge/ · https://github.com/unum-cloud/USearch · https://github.com/Mintplex-Labs/anything-llm

## ADR-11 Keyword search

- **Options.** SQLite FTS5 (BM25, same DB, external-content tables kept in sync by triggers); tantivy 0.27.0 (MIT; BM25 "the same as Lucene", configurable tokenisers, stemming for 17 languages, incremental indexing); LanceDB/Qdrant Edge built-in full-text.
- **Recommendation.** **FTS5** now. Hermes Agent uses FTS5 for session search; Mem0 and Graphiti both pair BM25 with vectors, so a keyword leg is not optional. Fuse FTS5 and vector results with reciprocal rank fusion in `aai-memory`. Keep a `KeywordIndex` trait so tantivy can replace it.
- **Consequences.** One file, one backup, transactional with the data. FTS5's default tokeniser is weak for CJK and for code identifiers; use the trigram tokeniser for code/ids if needed. FTS5 availability in sqlx's bundled build is part of the ADR-04 spike.
- **Revisit when.** Users need CJK-quality tokenisation, faceting or index sizes where FTS5 write amplification hurts — move to tantivy (index directory beside the DB, rebuilt from rows).
- **Sources.** https://github.com/quickwit-oss/tantivy · https://crates.io/crates/tantivy · https://github.com/NousResearch/hermes-agent · https://github.com/mem0ai/mem0 · https://github.com/getzep/graphiti

## ADR-12 Embeddings source (local vs provider)

- **Options.**
  1. Local in-process: `fastembed` 8.0.0 (Apache-2.0, ONNX Runtime via `ort`, which has **no stable 2.0 — newest is 2.0.0-rc.15**); `model2vec-rs` 0.6.1 (static embeddings, much lighter; licence shown as non-standard on crates.io — **unverified**); `candle-core` 0.11.1.
  2. Local endpoint the user already runs: Ollama and llama.cpp both expose OpenAI-compatible `/v1/embeddings`; LM Studio lists embeddings.
  3. Provider API embeddings.
- **Recommendation.** An `Embedder` trait with this default order: (a) a local endpoint if one is configured; (b) otherwise a small bundled-on-first-use local model via `fastembed`; (c) provider embeddings **only by explicit opt-in per company**, because it sends memory content to a third party and ties recall to a paid service. Store `embedder_id` and `dimension` on every vector; never compare vectors from different embedders; re-embedding is a background task with a budget.
- **Consequences.** Works offline and at zero marginal cost by default; adds an ONNX Runtime DLL and a model download (size to be measured in the spike). AnythingLLM ships exactly this pattern (native embedder + LanceDB by default).
- **Revisit when.** `ort` reaches stable; or measured recall quality with the small model is inadequate for non-English users (then offer a multilingual model choice).
- **Sources.** https://crates.io/crates/fastembed · https://crates.io/crates/ort · https://crates.io/crates/model2vec-rs · https://docs.ollama.com/api/openai-compatibility · https://github.com/Mintplex-Labs/anything-llm

## ADR-13 MCP client support as the tool-extension mechanism

- **Context.** Nearly every surveyed project consumes MCP servers. The protocol's current revision, **2026-07-28**, is a major change from 2025-11-25: stateless requests (no `initialize` handshake, no `Mcp-Session-Id`), mandatory `server/discover`, `subscriptions/listen` replacing the GET stream, multi-round-trip `input_required` results replacing server-initiated requests, **Roots, Sampling and Logging deprecated**, HTTP+SSE transport deprecated, OAuth Dynamic Client Registration deprecated in favour of Client ID Metadata Documents, Tasks moved to an extension. Deprecated features stay for at least twelve months.
- **Options.** Proprietary plugin API; MCP only; MCP plus built-in tools.
- **Recommendation.** **Yes — MCP is the extension mechanism**, with a small set of first-party built-in tools. Use the official Rust SDK `rmcp` (3.16.0, Apache-2.0, released 2026-12-17) inside a single `aai-mcp` crate. Support stdio and Streamable HTTP; target 2026-07-28 and fall back to 2025-11-25 using `server/discover` as the probe. Do **not** implement Sampling or Roots. Map `input_required`/elicitation onto the approval inbox.
- **Security requirements (from the spec and READMEs).** Tool descriptions and annotations are untrusted unless the server is trusted; explicit consent before invoking tools; per-employee, per-tool policy (allowed / ask / off, as Paperclip's tool gateway does); every stdio server runs inside the ADR-14 containment with its own permission profile; tool results are untrusted input to the model (prompt-injection surface); return tools in deterministic order (spec SHOULD) for prompt-cache hits; lazily expose tools per task to save context (AnythingLLM claims large token savings from selective loading; Playwright's README makes the same point about MCP schemas).
- **Consequences.** Instant access to the existing server ecosystem, including Playwright MCP (ADR-15). Exposure to protocol churn, contained in one crate.
- **Revisit when.** The 2025-11-25 fallback can be dropped (after the deprecation window), or the Tasks extension stabilises enough to map long-running MCP operations onto our task queue.
- **Sources.** https://modelcontextprotocol.io/specification/latest · https://modelcontextprotocol.io/specification/2026-07-28/changelog.md · https://crates.io/crates/rmcp · https://github.com/microsoft/playwright-mcp

## ADR-14 Tool sandboxing on Windows

- **Context.** Employees run shell commands, scripts from skills, and MCP servers on the user's machine. Must work on Windows 11 Home as well as Pro.
- **Options (verified properties).**

| Mechanism | What it gives | Limits |
|---|---|---|
| Job Objects | Group a process tree; kill-on-close; CPU, memory, working-set, UI restrictions; accounting; nestable since Windows 8 | **No file or network access control** — not a sandbox alone |
| Restricted token + ACLs | Run as a reduced-privilege token with ACL-based write boundaries (Codex "unelevated" mode) | Weaker network isolation; no denied-read paths (per Codex docs) |
| Dedicated low-privilege users + firewall rules | Stronger file/network separation (Codex "elevated" mode) | Needs administrator setup; blocked on some managed devices |
| AppContainer | File/registry, network (internet/intranet/server), process, window, credential and device isolation with capability grants | Many ordinary CLI tools misbehave inside it; integration effort. Rust: `rappct` 0.13.3 (small crate, last updated 2025-10) or the `windows` crate directly |
| **Microsoft Execution Containers (MXC)** | Policy-driven (JSON) containment: file read/write/deny, inbound/outbound network incl. loopback, UI access. Back ends: process container (AppContainer), session container (separate account, desktop, clipboard, input), WSL container, micro-VM (experimental). Announced GA on Windows 11; open-source repo `microsoft/mxc`. Codex recommends it and needs no admin setup, extra accounts or firewall rules | Needs Windows 11 24H2 build 26100.9278 / 25H2 build 26200.9278 or later (per Codex docs); Home-edition support, licence and Rust SDK availability **unverified**; under MXC detached child processes stop when the foreground command exits |
| Windows Sandbox | Disposable hypervisor-isolated Windows desktop; `.wsb` config; network on by default | **Not on Home edition**; **one instance at a time**; nothing persists; host software absent |
| WSL 2 / Docker | Strong Linux isolation; what OpenHands uses on Windows | Not installed by default; Linux only — cannot test Windows applications |
| Hyper-V VMs | Strongest | Pro/Enterprise only; heavy |

- **Recommendation — tiered, with honest labelling.**
  - **Tier 0 (always):** every child process in a Job Object with kill-on-close and limits; per-task working directory; environment scrubbed of secrets; approval policy for anything outside the task's permission profile. Label: "supervised, not isolated".
  - **Tier 1 (default where available):** MXC process container driven from the task's permission profile; fall back to our own restricted-token + ACL implementation on older builds. Label: "contained".
  - **Tier 2 (opt-in):** WSL 2/Docker for Linux toolchains; MXC session container or Windows Sandbox for disposable real-application testing (ADR-16).
  - Model the design on Codex: *permission profile* (paths, network) separate from *approval policy*.
- **Consequences.** A `Containment` trait in `aai-sandbox`; capability detection at start-up; the UI shows which tier a run actually used; evidence records include the tier. **Spike:** call MXC from Rust (SDK or CLI), confirm Home support and licence.
- **Revisit when.** MXC micro-VM leaves experimental; Intune policy for MXC ships (enterprise customers); or the spike shows MXC is unusable from Rust.
- **Sources.** https://learn.chatgpt.com/docs/windows/windows-sandbox · https://blogs.windows.com/windowsdeveloper/2026/10/07/microsoft-execution-containers-policy-driven-containment-for-ai-agents/ · https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects · https://learn.microsoft.com/en-us/windows/win32/secauthz/appcontainer-isolation · https://learn.microsoft.com/en-us/windows/security/application-security/application-isolation/windows-sandbox/ · https://crates.io/crates/rappct · https://crates.io/crates/win32job

## ADR-15 Browser automation

- **Options.**

| Option | For | Against |
|---|---|---|
| Playwright MCP (v0.0.87) as managed sidecar | Maintained by Microsoft; accessibility-snapshot tool surface models already know; persistent or `--isolated` profile; can attach to a running browser (`--extension`, `--cdp-endpoint`); free once ADR-13 exists; Apache-2.0 | Requires Node.js 20+; large snapshots cost context; "not a security boundary" |
| `playwright-rs` 0.22.0 | Rust API over the official Playwright server; bundles its own Node runtime | Pre-1.0; ~130 MB driver; still Node underneath |
| `chromiumoxide` 0.9.1 (pure-Rust CDP) | No Node; small; can drive the Edge already on every Windows 11 machine | Last release 2026-02-25, last push 2026-04; we would own waiting, selectors, snapshots, evidence capture |
| Browser Use approach (model writes Python against raw CDP) | Flexible | Python REPL in the loop; "stealth" positioning |

- **Recommendation.** Phase 1: **Playwright MCP as an optional managed sidecar** behind a `BrowserTool` trait, with a pinned version and a Node runtime provisioned on demand into app data (OpenClaw's installer does the same). Default to a **dedicated automation profile**; `--isolated` for test runs; attaching to the user's real profile only by explicit per-site opt-in. Use Playwright itself (traces, screenshots, video) for web *testing* tasks because those artefacts are ready-made evidence. Phase 2, only if the Node dependency proves a real adoption barrier: a CDP-direct implementation exposing the same snapshot/ref tool surface.
- **Consequences.** No bespoke browser code initially. Browser content is untrusted input; credentials typed into pages by an agent need the "ask" policy. Automating authenticated third-party sites carries terms-of-service risk (RESEARCH.md).
- **Revisit when.** More than a small fraction of users fail browser setup; or Playwright ships an official non-Node driver.
- **Sources.** https://github.com/microsoft/playwright-mcp · https://github.com/padamson/playwright-rust · https://crates.io/crates/chromiumoxide · https://github.com/browser-use/browser-use · https://github.com/openclaw/openclaw

## ADR-16 Windows UI automation and screenshot stack

- **Options.**

| Need | Option | Version | Notes |
|---|---|---|---|
| Accessibility tree, control patterns, events | `uiautomation` | 0.26.0 (2026-12-12), Apache-2.0 | Wrapper over Windows UI Automation: tree walker, matcher with timeouts, patterns, typed controls, focus/property events, `send_keys`, optional screenshot/clipboard/process features |
| Same, lower level | `windows` crate | 0.101.0 | Raw COM; more code, full control |
| Synthetic input | `enigo` | 0.6.1 (last release 2025-08) | Cross-platform; unnecessary if Windows-only |
| Window/monitor capture, recording | `windows-capture` | 2.0.1, MIT | Windows Graphics Capture (plus DXGI Desktop Duplication since 2.0.1); cursor and border settings; hardware-accelerated encoder |
| Screenshots | `xcap` | 0.10.x, Apache-2.0 | Cross-platform; DXGI default, optional WGC; screen recording, window recording "to be developed" |

- **Recommendation.** `uiautomation` for perception and action, **preferring UIA patterns (Invoke, Value, Toggle, Selection) over synthetic mouse/keyboard**; synthetic input only as a fallback through `uiautomation`'s input feature or `SendInput` via the `windows` crate (skip `enigo`). `windows-capture` for per-window screenshots and short recordings as evidence (skip `xcap`). Run all UIA/COM work on a dedicated STA-style worker thread and expose an async façade.
- **Consequences.** Works for Win32, WPF, WinForms, WinUI and most Electron/Chromium apps that expose accessibility; custom-drawn apps and games need a vision fallback (screenshot + coordinates), which should be a separate, clearly less reliable tool. Driving the user's live desktop steals focus and input — for unattended real-application testing use an **isolated session** (MXC session container: separate account, desktop, clipboard and input; or Windows Sandbox on Pro), tied to ADR-14. UI automation of elevated windows requires matching integrity level; do not run AmericanAI elevated.
- **Revisit when.** Microsoft ships an official agent-facing UI automation API or MCP server for Windows (**not checked today**).
- **Sources.** https://github.com/leexgone/uiautomation-rs · https://crates.io/crates/uiautomation · https://github.com/NiiightmareXD/windows-capture · https://github.com/nashaofu/xcap · https://crates.io/crates/enigo · https://crates.io/crates/windows

## ADR-17 Bridge transport, discovery, NAT traversal and authentication

- **Context.** User-owned machines (desktop, laptop, home server) cooperate on one company's work without a vendor cloud. Every surveyed product is hub-and-spoke and leans on the user's VPN.
- **Options.**

| Option | Version | For | Against |
|---|---|---|---|
| **iroh** | 1.7.0 (2026-12-10), MIT/Apache-2.0 | Dial by public key (`EndpointId`); hole punching with relay fallback; QUIC streams and datagrams; relayed traffic end-to-end encrypted; docs say roughly 9 in 10 network conditions allow a direct path; DNS/pkarr address lookup; relay is open source and self-hostable | Public n0 relays are free but rate-limited, no guarantees, "not for production" — we must run or buy relays; younger ecosystem |
| rust-libp2p | 0.57.1, MIT | Mature, many protocols (DHT, gossip, relay, hole punching) | Much larger surface than needed; more configuration (**assessment, not verified today**) |
| quinn (raw QUIC) | 0.11.12 | Minimal, stable | No discovery or NAT traversal — we would rebuild iroh |
| tonic gRPC + mTLS | 0.14.11 (now under `grpc/grpc-rust`; master "preparing breaking changes") | Simple request/response; fine on a LAN or to a server with a public address | Needs reachable addresses; certificate management; upstream in transition |
| WireGuard / Tailscale overlay | — | Reachability solved by a tool the user may already run (Paperclip offers `--bind tailnet`) | Third-party install and account; not embeddable as-is (**details unverified**) |

- **Recommendation.**
  - **Transport and identity:** iroh. Each installation has an Ed25519 key; the `EndpointId` is the machine identity. One ALPN per Bridge protocol version; length-delimited messages on bidirectional QUIC streams (plain serde framing; gRPC not needed).
  - **Discovery:** explicit pairing first — machine A shows a ticket/short code (or QR), machine B enters it, **both sides confirm** (OpenClaw's pairing approval is the precedent). LAN discovery via mDNS as a convenience later (`mdns-sd` 0.23.0; iroh's own local discovery is **unverified today**). Never auto-trust discovered peers.
  - **NAT traversal:** iroh hole punching; ship with a configurable relay list; operate our own relay(s) for production and document self-hosting; LAN-only mode must work with relays disabled.
  - **Authentication and authorisation:** transport authenticates the key; authorisation is ours — a per-peer grant table (which companies, which task types, which tools, spend ceiling), revocable. Task envelopes are signed and idempotent; results carry evidence hashes.
  - **Semantics:** leased tasks from ADR-08 (claim, heartbeat, expiry, result). Use A2A 1.0 task-state names (`SUBMITTED`, `WORKING`, `INPUT_REQUIRED`, `AUTH_REQUIRED`, `COMPLETED`, `FAILED`, `CANCELED`, `REJECTED`) so an A2A gateway can be added later with the `a2a-lf` crate (0.4.3).
  - **Data model:** one authoritative SQLite database per company on one machine; other machines are workers. No multi-master replication.
- **Consequences.** A relay service to operate (cost, abuse handling). Secrets never cross the Bridge by default — a worker uses its own provider credentials or receives a scoped, short-lived grant. Model spend on a remote machine must be reported back with provenance.
- **Revisit when.** Users need a company to stay available while the authoritative machine is off (then design a hosted or always-on "headquarters" node, not peer replication); or iroh relay economics are unacceptable (then offer tailnet + tonic as an alternative transport behind the same trait).
- **Sources.** https://github.com/n0-computer/iroh · https://docs.iroh.computer/concepts/relays · https://crates.io/crates/iroh · https://crates.io/crates/libp2p · https://crates.io/crates/quinn · https://github.com/grpc/grpc-rust · https://a2a-protocol.org/latest/specification/ · https://crates.io/crates/a2a-lf · https://github.com/paperclipai/paperclip · https://github.com/openclaw/openclaw

## ADR-18 Skill / package format for the marketplace

- **Context.** Agent Skills (`SKILL.md`) is supported by most surveyed agents; MCP's latest revision adds a "Skills over MCP" extension. The spec repository is Apache-2.0.
- **Options.** Proprietary format; Agent Skills unchanged; Agent Skills plus an AmericanAI manifest.
- **Recommendation.** **Adopt Agent Skills exactly** for the skill itself — directory named as `name` (≤ 64 chars, lowercase letters/digits/hyphens, no leading/trailing/double hyphens), `description` ≤ 1,024 chars, optional `license`, `compatibility`, `metadata` (string map), `scripts/`, `references/`, `assets/`; `SKILL.md` under ~500 lines with progressive disclosure. Validate with the reference `skills-ref` rules. A marketplace **package** is an archive containing one or more skills plus a separate manifest (`americanai.package.toml`): package id and semver, publisher, content hashes, signature, required tools / MCP servers (name, transport, version range), requested permission profile (paths, network), and evaluation cases. Put nothing AmericanAI-specific in `SKILL.md` beyond namespaced `metadata` keys, so skills remain portable both ways.
- **Rules.** Treat `allowed-tools` as advisory (the spec marks it experimental) — our own policy decides. Scripts in skills are code execution: run only under ADR-14 containment and only after the user approves the package's permission request. Skills are untrusted text that enters the prompt: show provenance and diff on update; keep version history and rollback (Paperclip's Skill Studio does this). Imported third-party skills keep their own `license`.
- **Consequences.** Users can install skills written for other agents on day one; our packages degrade gracefully elsewhere. Evaluation cases in the manifest feed the measured-improvement loop.
- **Revisit when.** Skills-over-MCP becomes the dominant distribution path, or the spec standardises versioning/signing.
- **Sources.** https://agentskills.io/specification · https://github.com/agentskills/agentskills · https://modelcontextprotocol.io/specification/latest · https://github.com/paperclipai/paperclip

## ADR-19 Workflow engine: build on the task DAG or adopt

- **Options.**

| Option | Facts | Fit |
|---|---|---|
| Temporal | Server v1.33.0 (MIT) = frontend, history, matching and worker services plus persistence and visibility stores; Rust SDK `temporalio-sdk` 1.4.0 talks to that gRPC service | A separate multi-service server on every desktop — no |
| Restate | Server v1.8.2 under **Business Source License 1.1** (not open source; change to Apache-2.0 four years after each release; additional use grant excludes offering a public Restate platform service); separate server process; README lists macOS/Linux binaries only; Rust SDK 0.14.0 (MIT) | Licence, extra process and Windows gap — no |
| LangGraph / MAF style | Checkpoint per step, interrupts, time travel | Right ideas, wrong language/runtime |
| Build on the SQLite task DAG + event log | Already decided in ADR-07/08 | Yes |

- **Recommendation.** **Build**, borrowing four durable-execution ideas: (1) **journalled steps** — each tool call or model call result is appended with an idempotency key, and a resumed run replays the journal instead of repeating side effects (Restate/Temporal); (2) **checkpoint after every step** with the ability to fork from an earlier one for evaluation (LangGraph/MAF "time travel"); (3) **durable timers and suspended states** for schedules and approvals; (4) **leases with heartbeats and bounded recovery that escalates to a human** (Paperclip). Keep workflow definitions as data (task templates), not a code DSL.
- **Consequences.** We own correctness of resume logic; stateless tool invocations (mini-swe-agent's design) keep that tractable. Non-idempotent external actions (emails, payments, posts) need an explicit "may have happened" state after a crash rather than blind retry.
- **Revisit when.** A hosted multi-tenant AmericanAI service is built — Temporal becomes reasonable there; Restate only after legal review of the BSL grant.
- **Sources.** https://docs.temporal.io/temporal-service · https://crates.io/crates/temporalio-sdk · https://github.com/restatedev/restate (README, LICENSE) · https://crates.io/crates/restate-sdk

## ADR-20 Installer, auto-update and code signing

- **Options and facts.**
  - **Installer format.** Tauri builds NSIS (`-setup.exe`) and MSI (WiX v3). NSIS supports `currentUser` (default; `%LOCALAPPDATA%`, no admin), `perMachine`, or `both`. MSI builds only on Windows and need the VBScript optional feature.
  - **WebView2.** Modes: `downloadBootstrapper` (default, +0 MB, needs internet), `embedBootstrapper` (+~1.8 MB), `offlineInstaller` (+~127 MB), `fixedVersion` (+~180 MB).
  - **Updater.** `tauri-plugin-updater` 2.14.1. **Signature verification is mandatory and cannot be disabled**; losing the private key means existing installs can never be updated. Static JSON manifest or dynamic server; on Windows the NSIS/MSI installers are the update artefacts; install modes `passive` (default), `basicUi`, `quiet`; **the app exits automatically when the install step runs** (`on_before_exit` hook available).
  - **Code signing.** Unsigned apps trigger SmartScreen; **Windows 11 Smart App Control blocks unknown unsigned apps outright**. Since 2024 EV certificates no longer give instant SmartScreen reputation — EV and OV build reputation the same way. Tauri supports Azure Key Vault and **Azure Artifact Signing (formerly Trusted Signing)** through `signCommand`. Artifact Signing is a managed service with HSM-held keys and Basic/Premium SKUs; eligibility rules and pricing were **not verified today**.
- **Recommendation.** NSIS, **per-user install** (no admin prompt, updater works in `passive` mode); `embedBootstrapper` for WebView2; Tauri updater with a static manifest on our own HTTPS origin; updater private key generated offline, stored in an HSM-backed secret store with a documented, tested backup; code signing via Azure Artifact Signing in CI (fall back to an OV certificate if eligibility fails); sign every release with the same identity to accumulate reputation. Add an MSI only when enterprise deployment is requested. Before installing an update: stop accepting new task claims, let running steps reach a checkpoint or mark them resumable (ADR-08/19), then let the installer exit the app. Offer stable/beta channels through separate manifests.
- **Consequences.** Two independent signing keys to protect (updater key and code-signing identity). Updates interrupt running employees — acceptable only because tasks are durable. Per-user install means a machine with several Windows accounts has several installations and databases.
- **Revisit when.** Enterprise customers need per-machine MSI/Intune deployment; or Tauri 3 changes the updater artefact format.
- **Sources.** https://v2.tauri.app/plugin/updater/ · https://v2.tauri.app/distribute/windows-installer/ · https://v2.tauri.app/distribute/sign/windows/ · https://learn.microsoft.com/en-us/azure/artifact-signing/overview · https://crates.io/crates/tauri-plugin-updater

---

## Spikes required before committing

| Spike | Unblocks | Pass criterion |
|---|---|---|
| sqlx bundled SQLite + `sqlite-vec` registration + FTS5 | ADR-04, 10, 11 | `vec0` and FTS5 tables created and queried through an sqlx pool in a test |
| MXC from Rust on Windows 11 Home and Pro | ADR-14 | Run a command with a write-restricted, network-denied policy; record failure modes; confirm licence |
| `fastembed` on Windows x64/ARM64 | ADR-12 | Installer size delta and cold-start time measured |
| `uiautomation` + `windows-capture` on a dedicated thread | ADR-16 | Drive Notepad and a WPF/WinUI sample end to end with captured evidence |
| iroh two-machine echo across NATs with self-hosted relay | ADR-17 | Direct path established; relay fallback works; relay-disabled LAN mode works |
| `keyring-core` + `windows-native-keyring-store` | ADR-06 | Read entries written by `keyring` 3.6; measure blob-size limit |
