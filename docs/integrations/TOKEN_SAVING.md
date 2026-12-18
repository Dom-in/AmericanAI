# Token saving: caching, counting, output caps, CLIs and local runtimes

The owner's main goal is to **keep token usage low for every provider and
vendor agent AmericanAI supports, free ones included**. This page collects the
official levers each vendor offers, then ranks the techniques AmericanAI itself
should apply in every provider adapter and agent runtime.

Research date: 2026-12-18. Facts come from official vendor docs, all **checked
2026-12-18**. Anything the docs did not state, or that was read only from a
search-result summary rather than the page itself, is marked **unconfirmed**.
A paid tier is never called free: "Batch", "Flex", "Priority" and "Fast" are
**paid** tiers on every provider below, even when discounted.

Related pages: [MUST_SUPPORT.md](MUST_SUPPORT.md) (the seven required
products), [PROVIDER_TRACKER.md](PROVIDER_TRACKER.md), and the per-provider
pages in [providers/](providers/).

Redirects seen today: `ai.google.dev/gemini-api/docs/*` now 301s to
`aistudio.google.com/docs/*`; `platform.moonshot.ai` 301s to `platform.kimi.ai`;
`docs.x.ai` 301s to `docs.grok.com`; Codex docs on `developers.openai.com`
redirect to `learn.chatgpt.com`; Meta's developer docs live at `dev.meta.ai`.

---

## 1. Per-provider table

"Read price" is the cached-input price as a fraction of the normal input price.
"Hit field" is where a response reports cached tokens; the adapter should map
each one to a single internal `cached_input_tokens` counter.

| Provider | Caching | How to enable | Write / read price | Min prefix | Hit field | Counting | Thinking / output control |
|---|---|---|---|---|---|---|---|
| **Anthropic** | Explicit (opt-in) | Top-level `cache_control:{type:"ephemeral"}` (automatic, puts the breakpoint on the last cacheable block) or `cache_control` on up to 4 blocks. TTL 5 min (refreshed free on each read) or `ttl:"1h"`; longer TTLs before shorter; each breakpoint looks back 20 blocks [A1] | Write 1.25x (5m), 2x (1h). Read 0.1x most models; 0.05x Opus 5.5 / Sonnet 5.5; 0.025x Fable/Mythos 5.1–5.2 [A1] | 512 (Opus 5.5, Opus 5, Sonnet 5.5, Haiku 5.5, Fable/Mythos 5–5.2); 1,024 (Opus 4.8, Sonnet 5, Sonnet 4.6); 2,048 (Opus 4.7); 4,096 (Opus 4.6, 4.5, Haiku 4.5). Shorter prompts are silently not cached [A1] | `cache_read_input_tokens`, `cache_creation_input_tokens` (+ `cache_creation.ephemeral_5m/1h_input_tokens`). `input_tokens` is only the part after the last breakpoint [A1] | `POST /v1/messages/count_tokens`; do not use tiktoken [A2] | `max_tokens` (up to 128K on current models; stream large values) [A3]. `thinking:{type:"adaptive"}`; `budget_tokens` returns 400 on current models. `output_config.effort` low/medium/high/xhigh/max, default high (medium on Opus 5.5 and Haiku 5.5) [A4][A5]. Opus 5.5 cannot turn thinking off; Sonnet 5.5 can with `{type:"between_tools"}` [A4]. No verbosity field |
| **Amazon Bedrock** (Claude) | Explicit (opt-in) | Converse `cachePoint:{type:"default"}`; InvokeModel `cache_control`; up to 4 checkpoints on system, messages, tools. Top-level automatic `cache_control` on Haiku 4.5, Sonnet 4.6, Opus 4.7–5.5, Sonnet 5/5.5, Haiku 5.5 (Converse: via `additionalModelRequestFields`). TTL 5 min or 1 h [B1] | Separate write/read rates; exact multipliers **unconfirmed** [B2] | Same as Anthropic except Opus 4.7 = 4,096 on Bedrock [B1] | `cacheReadInputTokens`, `cacheWriteInputTokens`, `cacheDetails` [B1] | `CountTokens` API, free of charge; some cross-Region-only Claude models need the `bedrock-mantle` `count_tokens` route [B3] | Anthropic fields pass through in the native body; Bedrock-specific defaults **unconfirmed** |
| **Bedrock** (others) | GPT-5.6+: `prompt_cache_breakpoint`, 30-min TTL, writes 1.25x. Nova: implicit + `cachePoint`, 5-min TTL [B1] | | | | `cached_tokens` / `cache_write_tokens` (GPT) [B1] | | |
| **Azure OpenAI / Foundry** | Automatic, on by default | GPT-5.6+: `prompt_cache_breakpoint:{mode:"explicit"}`, `prompt_cache_options.mode` implicit/explicit, up to 4 writes, `ttl` 30m (default) or 12h. Older: `prompt_cache_key`, `prompt_cache_retention` in_memory/24h [C1] | Reads discounted on Standard (exact rate **unconfirmed**). Writes free before GPT-5.6; charged from GPT-5.6 [C1] | 1,024 (first 1,024 identical); hits in 128-token steps up to GPT-5.5 [C1] | `usage.prompt_tokens_details.cached_tokens` (+ `cache_write_tokens` GPT-5.6+) [C1] | No official endpoint found; `/v1/responses/input_tokens` reportedly 404 on Azure (**unconfirmed**). Use a tokenizer or usage | `max_completion_tokens` / `max_output_tokens` include reasoning. `reasoning_effort` none…max (model-dependent; default medium on gpt-6-sol/luna, 6.1-sol). `verbosity` low/medium/high [C2] |
| **OpenAI** | Automatic, on by default | Optional `prompt_cache_key` (routing hint). Earlier models: `prompt_cache_retention` in_memory/24h. GPT-5.6+: `prompt_cache_options.ttl` 30m (default) or 12h [D1] | Up to 95% off. GPT-5.6+: read 0.1x (0.05x some models), write 1.25x (30m) / 2.5x (12h). Earlier models: no write charge [D1] | 1,024 (GPT-5.6+); GPT-5.5 breakpoints every 2,048; earlier varies [D1] | `usage.input_tokens_details.cached_tokens` (Responses), `prompt_tokens_details.cached_tokens` (Chat); multiple of 128 on earlier models [D1] | `POST /v1/responses/input_tokens`; tiktoken only for plain text [D2] | Chat `max_completion_tokens` (`max_tokens` deprecated); Responses `max_output_tokens` includes reasoning. `reasoning_effort` none/minimal/low/medium/high/xhigh/max, default medium. `verbosity` low/medium/high, default medium [D3][D4] |
| **xAI (Grok)** | Automatic | Header `x-grok-conv-id` (Chat) or `prompt_cache_key` (Responses) for sticky routing [E1] | "Substantially lower" than input; ratio per model on pricing page (**unconfirmed**) [E2] | **unconfirmed** | `prompt_tokens_details.cached_tokens` / `input_tokens_details.cached_tokens` [E2] | `POST /v1/tokenize-text` [E3] | `max_output_tokens` caps visible output only (excludes reasoning), default 128,000. `reasoning.effort` per model [E4] |
| **Groq** | Automatic, no fee; only gpt-oss-20b, gpt-oss-120b, gpt-oss-safeguard-20b [F1] | Nothing to set | Read 0.5x [F1] | 128–1,024 by model [F1] | `prompt_tokens_details.cached_tokens` [F1]; cached tokens don't count toward rate limits [F2] | No endpoint found (**unconfirmed**) | `max_completion_tokens` default 1024. `reasoning_format` parsed/raw/hidden; `include_reasoning`; `reasoning_effort` per model [F3] |
| **Fireworks AI** | Automatic, all models | `x-session-affinity` header or `prompt_cache_key`/`user` field [G1] | Serverless read default 0.5x, varies by model [G1] | **unconfirmed** | `usage.prompt_tokens_details.cached_tokens`; dedicated adds `fireworks-cached-prompt-tokens` header [G1][G2] | No tokenize endpoint found; Anthropic-compat `count_tokens` returns 404 [G3] | `max_tokens` (alias `max_completion_tokens`). Default `context_length_exceeded_behavior: truncate` silently lowers `max_tokens`; set `error` [G2]. `reasoning_effort` incl. `none`; default per model [G2] |
| **Together AI** | Automatic | Optional `prompt_cache_key`; ~1 h best-effort [H1] | Only models with a cached price, e.g. Kimi K3 $0.30 vs $3.00/M (search summary, **unconfirmed**); no write charge [H1] | Not published [H1] | `usage.prompt_tokens_details.cached_tokens` or top-level `usage.cached_tokens` (check both) [H1] | No endpoint found (**unconfirmed**) | `max_tokens` shared with reasoning; `reasoning_effort` per model (Kimi K3 defaults to max) [H2] (search summary, **unconfirmed**) |
| **OpenRouter** | Pass-through of upstream caching | Automatic for OpenAI, Grok, Moonshot, Groq, DeepSeek, Z.AI, Gemini implicit. `cache_control` breakpoints for Anthropic, Qwen, Gemini explicit. Sticky routing to the same upstream for 60 min idle; pin with `session_id` / `x-session-id`; bypassed by manual `provider.order` [I1] | Upstream multipliers, e.g. Anthropic 1.25x/0.1x, DeepSeek 1x/0.1x, Grok 0/0.25x, Gemini implicit 0/0.25x, Qwen 1.25x/0.1x, Groq 0/0.5x [I1] | Upstream's | `cached_tokens`, `cache_write_tokens`, `cache_discount`; cancelled streams usually get no discount [I1]. Usage returned on every response [I2] | Native tokenizer counts via generation stats (`native_tokens_prompt`, `_cached`, `_reasoning`) [I3] | `reasoning.effort` max…none (none = off), or `reasoning.max_tokens` (not both). `exclude` hides reasoning but it is still billed [I4] |
| **Gemini API** | Implicit (2.5+) automatic, no storage fee; explicit `cachedContents` (Gemini 3 and 2.5 only; **Gemini 4 is implicit-only**) [J1] | Explicit: `POST /v1beta/cachedContents` with `ttl`, then `cachedContent: name` [J1] | Read: 0.05x Gemini 4; 0.1x 3.8/3.6 Flash; 3.1 Pro Preview 0.1x (0.2x Flex/Batch). Gemini 4 writes 1.25x from 2027-01-12. Explicit storage $0.50–$4.50 per M tokens per hour [J1][J2] | 4,096 (Gemini 4, 3.8 Flash, 3.6 Flash, 3.1 Pro Preview); 2,048 (2.5) [J1] | `usageMetadata.cachedContentTokenCount`; `usage.total_cached_tokens` (Interactions) [J1] | `models.countTokens` (input only); cost/limits **unconfirmed** [J3] | `thinking_level`; defaults: Gemini 4 Neon/Hydrogen high, Carbon medium, 3.8/3.6 Flash medium, 3.5/3.1 Flash-Lite minimal, 3.1 Pro high. No full off on Gemini 4 (`minimal` not supported there). Thinking counts toward `max_output_tokens` [J4]. `thinkingBudget` not on current page (**unconfirmed**) |
| **DeepSeek** | Automatic disk cache, best-effort; cleared in hours to days [K1] | Nothing to set | deepseek-flash hit $0.006 vs miss $0.3/M (0.02x); v4-pro $0.044 vs $1.32 (0.033x). Off-peak half price [K2] | **unconfirmed** (64-token unit not stated today) [K1] | `prompt_cache_hit_tokens`, `prompt_cache_miss_tokens` [K1] | Offline tokenizer zip; no endpoint [K3] | Thinking **on by default** (effort high). `thinking:{type:"disabled"}`; `reasoning_effort` low/high/max [K4] |
| **Mistral** | Automatic; `prompt_cache_key` recommended [L1] | `prompt_cache_key` | Read 0.1x on most models [L1] | 64-token blocks; under 64 tokens never hits [L1] | `usage.prompt_tokens_details.cached_tokens` [L1] | Local `mistral-common` tokenizer [L2]; a Responses "Count Input Tokens" call exists, path **unconfirmed** [L3] | `max_tokens`; `reasoning_effort` none…max; Large 4 default high [L3][L4] |
| **Alibaba / Qwen** | Implicit (always on) or explicit (not both in one request) [M1] | Explicit: `cache_control:{type:"ephemeral"}`, up to 4 markers, TTL 5 min (refreshed on hit) [M1] | Implicit: write 1x, read ~0.2x. Explicit: write ~1.25x, read ~0.1x [M1] | 1,024 [M1] | `prompt_tokens_details.cached_tokens`, `cache_creation_input_tokens` (Anthropic-compat: `cache_read_input_tokens`) [M1] | No official endpoint found; use `usage` (**unconfirmed**) | `max_completion_tokens` (includes thinking; `max_tokens` being deprecated). `enable_thinking` default per model; `thinking_budget` default = model max (131072 on qwen4-max); `reasoning_effort` default high/xhigh [M2] |
| **Moonshot Kimi** | Automatic | `prompt_cache_key`; `prompt_cache_options.ttl` 5m (default) or 1h [N1] | kimi-k3.1-pro: input $2.00, write $2.00 (5m) / $4.00 (1h), hit $0.20 (0.1x) [N2] | One block; size **unconfirmed** [N2] | `prompt_tokens_details.cached_tokens`, `.cache_write_tokens` [N2] | `POST /v1/tokenizers/estimate-token-count` [N3] | `max_completion_tokens` default 131072 on K3. K3 always thinks; `reasoning_effort` low/high/max, **default max** [N1] |
| **Z.ai GLM** | Automatic [O1] | Nothing to set | Guide says ~50%, price table shows ~0.19–0.2x (GLM-5.4 $1.4 vs $0.26) — conflicting; treat as **unconfirmed** [O1][O2] | **unconfirmed** | `prompt_tokens_details.cached_tokens` [O1] | `POST /api/paas/v4/tokenizer` (lists glm-4.6 only) [O3] | `max_tokens` ≤131072. `thinking.type` enabled by default; GLM-5.4/5.3/5.3-Flash cannot disable. `reasoning_effort` default **max** on GLM-5.2+ [O4] |
| **Meta Model API (Muse Spark)** | Automatic prefix caching [P1] | Optional `prompt_cache_key`; Responses `prompt_cache_retention` in_memory/24h ("a hint") [P1] | $1.25 input, $0.15 cached (0.12x), $4.25 output per M; write price not stated [P2] | Not stated | `input_tokens_details.cached_tokens` / `prompt_tokens_details.cached_tokens` [P1] | `POST /v1/responses/input_tokens` and `/v1/messages/count_tokens`, not billed; counts include Meta's hidden system prompt [P1] | `max_completion_tokens` model-dependent. `reasoning_effort` minimal…max, **default high**, `none` returns 400; no token budget [P3][P4] |

### Batch, flex and other discounted tiers (all paid)

| Provider | Tier | Discount | Notes |
|---|---|---|---|
| Anthropic | Message Batches | 50% | `POST /v1/messages/batches` [A6] |
| Bedrock | Batch | 50% on select models | Caching does **not** apply in batch [B1][B2] |
| Bedrock | Flex service tier | 50% | Priority is a 75% premium; per-model support **unconfirmed** [B2][B4] |
| Azure | Global Batch | 50% | 24 h target [C3]; no Flex found (**unconfirmed**) |
| OpenAI | Batch | 50% | 24 h window [D5] |
| OpenAI | Flex | Batch rates | Can 429 `flex_unavailable`; being wound down (not on GPT-6.2 Astra/Sol) [D6] |
| xAI | Batch | 20% (search summary, **unconfirmed**) | [E5] |
| Groq | Batch | 50% | Does not stack with cache discount [F4] |
| Groq | Flex | None (same price, higher limits) | Paid customers only [F5] |
| Fireworks | Batch | 50% (search summary, **unconfirmed**) | [G4] |
| Together | Batch | 50% on selected (audio) models only | Other models at standard rates [H3] |
| Gemini | Batch | 50% | 24 h target [J5] |
| Gemini | Flex | 50% | Preview, pre-emptible; paid-only status **unconfirmed** [J6] |
| DeepSeek | Off-peak hours | 50% | Not a tier; automatic outside 01–04 and 06–10 UTC Mon–Fri [K2]. No batch found |
| Mistral | Batch | 50% | [L5] |
| Alibaba | Batch | 50% | 24–336 h; Singapore/Beijing only [M3] |
| Kimi | Batch | 40% (billed at 60%) | k3.1-pro, k3 [N2] |
| Meta | — | None found | [P2] |

### Free options (as the docs state them)

- **Gemini API** free tier exists on some models (3.8 Flash, 3.6 Flash, 3.5/3.1
  Flash-Lite, 3 Flash Preview, 2.5 Flash-Lite); **3.1 Pro Preview has none**;
  free-tier content is used to improve Google products [J2].
- **OpenRouter `:free` models**: 20 req/min and 50 req/day with under 10
  credits ever purchased; 1000 req/day after a credit purchase [I5]. The higher
  limit therefore depends on having paid once.
- **Z.ai**: GLM-4.7-Flash, GLM-4.5-Flash, GLM-4.6V-Flash listed as "Free" [O2].
- **Groq** caching is free of extra fees, but Groq inference itself is billed
  per its plan; Flex is for paid customers only [F1][F5].
- Local runtimes (section 3) cost no tokens, only hardware.

---

## 2. Vendor coding CLIs

These are run headless as external runtimes (see MUST_SUPPORT.md). Each tool
schema, MCP server, memory file and skill is prompt input on every turn, so
the runtime launcher should pass the narrowest set for each task.

### Claude Code (`claude -p`) [Q1][Q2][Q3]

- **Output:** `--output-format json|stream-json`; json has `total_cost_usd`
  and a per-model breakdown; check `is_error`. `--json-schema` for structured
  output.
- **Caps:** `--max-turns N` (print mode; unlimited by default);
  `--max-budget-usd` (subagents count; can overshoot).
- **Tools:** `--tools "Read,Edit,Bash"` limits built-in tools (`""` = none).
  `--disallowedTools` with a bare name removes it from context; `"mcp__*"`
  removes all MCP tools. `--allowedTools` only pre-approves, it does **not**
  restrict.
- **MCP:** `--strict-mcp-config --mcp-config file.json` loads only the given
  servers. `ENABLE_TOOL_SEARCH` (default on) defers MCP tool schemas;
  `MAX_MCP_OUTPUT_TOKENS` default 25000.
- **Bare mode:** `--bare` (= `CLAUDE_CODE_SIMPLE=1`) skips hooks, skills,
  subagents, MCP, auto memory, CLAUDE.md and system reminders. Largest single
  saving, **but it needs an API key and cannot use the subscription login**.
  For subscription users, use instead: `CLAUDE_CODE_DISABLE_CLAUDE_MDS=1`,
  `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1`, `--setting-sources`,
  `--disable-slash-commands`.
- **Cache:** `--exclude-dynamic-system-prompt-sections` improves prompt-cache
  reuse across machines.
- **Models:** `--model`, `--fallback-model a,b`, `CLAUDE_CODE_SUBAGENT_MODEL`
  (e.g. haiku), per-subagent models via `--agents`.
- **Thinking/output:** `--effort` or `CLAUDE_CODE_EFFORT_LEVEL`;
  `MAX_THINKING_TOKENS` (0 disables, except on Opus/Sonnet/Haiku 5.5 and
  Fable); `CLAUDE_CODE_MAX_OUTPUT_TOKENS`.
- **Compaction:** `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` (lower compacts earlier),
  `DISABLE_AUTO_COMPACT`, `DISABLE_COMPACT`.
- **Tool output:** `BASH_MAX_OUTPUT_LENGTH` (default 30000);
  `--no-session-persistence`.

### Google Antigravity (`agy -p`) [R1][R2][R3]

- `--output-format json|stream-json`; json reports `num_turns` and `usage`
  (input, output, thinking, cache_read, total). `--json-schema`.
- `--model <slug>` (no fallback on unknown slug), `--effort low…max`,
  `--agent`; `orchestrator` setting picks planner/executor models.
- Tools: only permission settings (`permissions.allow/ask/deny`,
  `--mode`); no per-run tool or MCP allow list (**unconfirmed**).
  `--disable-slash-commands`; `--settings` inline JSON per session.
- Only run limit is `--print-timeout`; no max-turns. Compaction, rules-file
  control and thinking budget: **unconfirmed** (only `/compact`,
  `/thinking on|off` commands).

### Gemini CLI [S1][S2][S3]

- Now for paid API keys, Vertex and organisations only (see MUST_SUPPORT.md).
- `-p`, `-o json|stream-json`; `-m flash|flash-lite|…`.
- `model.maxSessionTurns` (default unlimited); `model.compressionThreshold`
  (default 0.5); `model.summarizeToolOutput` with `tokenBudget` (shell only).
- `tools.core` allow list, `tools.exclude`; `mcp.allowed`/`mcp.excluded` or
  `--allowed-mcp-server-names`; `-e` limits extensions;
  `skills.enabled/disabled`.
- Memory: `context.fileName`, `context.discoveryMaxDirs` (default 200).
- Thinking via `thinkingConfig.thinkingBudget`/`thinkingLevel` overrides.
- Token caching works with API key or Vertex auth only, not OAuth [S3].

### Mistral Vibe (`vibe -p`) [T1][T2]

- `--output json|streaming`. Caps: `--max-turns`, `--max-tokens` (includes
  subagents), `--max-price` (estimate), `--time-limit`.
- `--enabled-tools` / `--disabled-tools` (globs, `re:`); `enabled_skills`,
  `enabled_agents`; `enable_mcp=false`, per-server `disabled_tools`;
  `enable_subagents`, `max_subagents`.
- `--model`, `--thinking LEVEL`, `max_output_tokens`,
  `agent_max_output_tokens`.
- `auto_compact_threshold`, `compaction_model` (cheaper model for summaries),
  `compaction_max_output_tokens`.
- `--system-prompt-file` replaces Vibe's own instructions. AGENTS.md loading
  control **unconfirmed**.

### Meta Muse Code (`muse exec --json`) [U1][U2]

- `--max-model-steps` caps the run; `--model`; `--reasoning-effort none…ultra`
  (default high; default model muse-spark-1.2).
- `run.toolset` is an exact tool allow list; `mcp_servers.<id>.enabled`;
  `MUSE_ENABLE_WEB_TOOLS=0`, `MUSE_WEB_SEARCH_MODE=off`.
- Custom agents set their own model, effort and tools.
- Instruction-file off switch, compaction and memory off switch:
  **unconfirmed**.

### OpenAI Codex CLI (`codex exec --json`) [V1][V2]

- `--output-schema`, `-o` last message to file, `--ephemeral`,
  `--ignore-user-config`, `--ignore-rules`, `-c key=value`.
- `model_reasoning_effort`, `plan_mode_reasoning_effort`,
  `model_reasoning_summary=none`, `model_verbosity=low`.
- `project_doc_max_bytes` (0 skipping AGENTS.md is **unconfirmed**);
  `skills.include_instructions=false`, `skills.max_context_tokens`,
  `memories.use_memories=false`.
- `model_auto_compact_token_limit`, `tool_output_token_limit`;
  `mcp_servers.<id>.enabled/enabled_tools/disabled_tools`;
  `web_search="disabled"`.
- `agents.default_subagent_model`, `agents.default_subagent_reasoning_effort`.
- Token budgets: `features.rollout_budget.limit_tokens`,
  `goals.max_goal_token_budget`; no max-turns key found.

### Freebuff

No headless mode and its terms forbid unattended use (MUST_SUPPORT.md), so
AmericanAI has no token controls to apply.

---

## 3. Local runtimes

Local tokens cost no money, but context size drives memory use and speed,
and prompt-cache reuse avoids re-processing the shared prefix.

| Runtime | Context setting (default) | Prefix / KV reuse | KV memory | Counting | Cached-token report |
|---|---|---|---|---|---|
| **Ollama** | `options.num_ctx` per request or `OLLAMA_CONTEXT_LENGTH`. Default by VRAM: <24 GiB 4k, 24–48 GiB 32k, ≥48 GiB 256k [W1] (the FAQ still says 4096 — pages disagree [W2]). Parallel slots multiply memory [W2] | Documented only for the MLX engine: `OLLAMA_KV_CACHE_POLICY`, disk cache with `OLLAMA_KV_CACHE_DISK_TTL` (24 h) [W2]. Regular engine: **unconfirmed**. `keep_alive` default 5 min [W2] | `OLLAMA_KV_CACHE_TYPE` f16 (default) / q8_0 / q4_0, with flash attention [W2] | No endpoint (**unconfirmed**) | `prompt_eval_cached_count` [W3] |
| **LM Studio** | `lms load --context-length` [X1] or `context_length` on REST load [X2]; default **unconfirmed** | **unconfirmed** | SDK `llamaKCacheQuantizationType` / `llamaVCacheQuantizationType` (V needs flash attention) [X3] | SDK `tokenize()` / `countTokens()`; no REST endpoint [X4] | **unconfirmed** |
| **llama.cpp server** | `-c/--ctx-size`, default 0 = from model [Y1] | `cache_prompt` on by default; `--cache-reuse N` off by default (chunk reuse via KV shifting); `--cache-ram` 8192 MiB; `--slot-save-path` to save/restore slots [Y1] | `-ctk`/`-ctv` default f16; q8_0, q4_0, etc. [Y1] | `POST /tokenize`; also `/v1/messages/count_tokens` (see providers/llama-cpp.md) [Y1] | `timings.cache_n` [Y1] |
| **vLLM** | `--max-model-len` from model config; `auto`/-1 = largest that fits [Z1] | Automatic prefix caching on by default in current versions (off in V0); `--no-enable-prefix-caching` [Z2][Z3] | `--kv-cache-dtype` auto, fp8 variants, nvfp4 [Z1] | `/tokenize`, `/detokenize` [Z4] | `usage.prompt_tokens_details.cached_tokens` with `--enable-prompt-tokens-details` (off by default); Responses reports it without the flag [Z5] (flag details from search summaries, partly **unconfirmed**) |

Practical defaults for AmericanAI's local adapters: set the context size
explicitly per model (Ollama's small default silently truncates long agent
prompts), keep the model loaded between agent turns (`keep_alive`, LM Studio
TTL) so the KV cache survives, and keep the prompt prefix stable so
`cache_prompt` / prefix caching can reuse it.

---

## 4. App-wide techniques, ranked by expected saving

Savings are AmericanAI's own estimates for agent workloads, not vendor
figures, and are **unconfirmed** until measured with the usage fields above.

1. **Stable prompt prefix ordering for cache hits** (largest: input is most of
   an agent's tokens, and cached reads cost 0.02x–0.5x of input depending on
   the provider, table above). Order every request as: tool schemas → system
   prompt and role → stable project context → conversation history → newest
   turn. Never put timestamps, random IDs or per-request data before the
   history. Anthropic caches in the order tools, system, messages, and a change
   anywhere invalidates everything after it [A1]. Per provider:
   - Anthropic, Bedrock Claude, Qwen explicit, Gemini explicit: place
     breakpoints (Anthropic: automatic top-level `cache_control`, or one on
     the system block and one on the last message) [A1][B1][M1].
   - OpenAI, Azure, xAI, Fireworks, Together, Mistral, Kimi, Meta: send a
     stable `prompt_cache_key` (or `x-grok-conv-id`, `x-session-affinity`) per
     employee task so requests land on the same cache [D1][E1][G1][H1][L1][N1][P1].
   - OpenRouter: send `session_id` and do not set `provider.order` unless
     needed, or sticky routing is bypassed [I1].
   - Respect minimums: below 512–4,096 tokens (by model) nothing is cached.
   - Record `cached_input_tokens` per call so the Analytics page shows the hit
     rate per provider.
2. **Output and thinking caps** (large on reasoning models: several defaults
   are the most expensive setting — Kimi K3 `max`, GLM-5.2+ `max`, DeepSeek
   thinking on, Muse Spark `high` [N1][O4][K4][P3]). Set `max_tokens` /
   `max_completion_tokens` per task type, and pick the lowest effort that
   passes the task: `effort`/`reasoning_effort` low for routine edits,
   `thinking:{type:"disabled"}` where allowed (DeepSeek, Kimi K2.6, Qwen
   `enable_thinking=false`), `verbosity: low` on OpenAI/Azure. Remember
   that reasoning counts toward the output cap on OpenAI, Azure, Gemini,
   Qwen, OpenRouter and Meta, so a cap that is too low can return empty
   answers; xAI's `max_output_tokens` excludes reasoning [D4][C2][J4][M2][I4][P3][E4].
3. **Tool-schema trimming per task.** Send only the tools the step needs.
   Each schema is input on every turn and part of the cached prefix, so keep
   the trimmed set stable within a task (changing tools breaks the cache [A1]).
   For CLIs use `--tools`/`--disallowedTools`/`--strict-mcp-config`
   (Claude Code), `tools.core`/`mcp.allowed` (Gemini CLI),
   `--enabled-tools`/`enable_mcp=false` (Vibe), `run.toolset` (Muse),
   `mcp_servers.*.enabled_tools` (Codex) [Q1][S1][T2][U2][V2].
4. **History compaction that keeps task state.** When history passes a
   threshold, replace old turns with a summary that keeps, verbatim: the task
   goal, decisions and why, every tool call name with its arguments and a
   short result, file paths touched, open TODOs and errors. Never drop the
   current plan or unresolved tool results. Compact at a stable point and
   keep the summary as part of the prefix so the next call caches it. Use a
   cheaper model for the summary where allowed (Vibe `compaction_model` [T2]).
   CLIs: `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` [Q3], `model.compressionThreshold`
   [S1], `auto_compact_threshold` [T2], `model_auto_compact_token_limit` [V2].
5. **Code-index retrieval instead of whole files.** Give agents a symbol and
   path index and let them fetch line ranges, rather than reading whole files.
   Keep the index summary stable so it sits in the cached prefix.
6. **Tool-output truncation with a "fetch more" handle.** Cap each tool
   result (head and tail, plus a byte/line count and an ID such as
   `output#42 lines 200-400`) and give the agent a `fetch_more(id, range)`
   tool. Mirrors Claude Code's `BASH_MAX_OUTPUT_LENGTH` and
   `MAX_MCP_OUTPUT_TOKENS` [Q3] and Codex `tool_output_token_limit` [V2].
7. **De-duplicating repeated reads.** Keep a per-task map of file path →
   content hash → turn. If an agent re-reads an unchanged file, return
   "unchanged since turn N" instead of the content; on change, send a diff.
8. **On-demand skill loading.** Put only each skill's one-line description in
   the prompt and load the full instructions when the agent picks it (the
   same idea as Claude Code's deferred tool search [Q3] and Codex
   `skills.include_instructions=false` [V2]). Combine with the planned
   "AmericasM Expert" skill: load the large docs file only by section, never
   whole.
9. **Routing simple steps to cheaper models, within eligibility rules.** Let
   the boss route classification, summaries, compaction and simple edits to
   the cheapest eligible model (e.g. Haiku-class, Flash-Lite, deepseek-flash,
   or a local model), following the main plan's per-position rules and each
   vendor's terms (MUST_SUPPORT.md). CLIs: `CLAUDE_CODE_SUBAGENT_MODEL` [Q3],
   `agents.default_subagent_model` [V2], per-agent models in Vibe and Muse
   [T2][U2]. Also use paid Batch/Flex tiers (table above) for work that can
   wait, and DeepSeek off-peak hours [K2]; label these as paid in the UI.
10. **Counting before sending.** Use each provider's count endpoint (or local
    tokenizer) to check large prompts against the context window and the
    owner's budget before the call, instead of discovering overflows by error
    or silent truncation (Fireworks truncates `max_tokens` by default [G2]).

---

## Sources (all checked 2026-12-18)

- [A1] https://platform.claude.com/docs/en/build-with-claude/prompt-caching.md
- [A2] https://platform.claude.com/docs/en/build-with-claude/token-counting.md (via Anthropic's claude-api skill reference)
- [A3] https://platform.claude.com/docs/en/about-claude/models/overview (via claude-api skill; `max_tokens` caps also in `GET /v1/models`)
- [A4] https://platform.claude.com/docs/en/build-with-claude/adaptive-thinking.md (via claude-api skill)
- [A5] https://platform.claude.com/docs/en/build-with-claude/effort.md (via claude-api skill)
- [A6] https://platform.claude.com/docs/en/build-with-claude/batch-processing.md (via claude-api skill)
- [B1] https://docs.aws.amazon.com/bedrock/latest/userguide/prompt-caching.html
- [B2] https://aws.amazon.com/bedrock/pricing/
- [B3] https://docs.aws.amazon.com/bedrock/latest/userguide/count-tokens.html
- [B4] https://docs.aws.amazon.com/bedrock/latest/userguide/service-tiers-inference.html
- [C1] https://learn.microsoft.com/en-us/azure/ai-foundry/openai/how-to/prompt-caching
- [C2] https://learn.microsoft.com/en-us/azure/ai-foundry/openai/how-to/reasoning
- [C3] https://learn.microsoft.com/en-us/azure/ai-foundry/openai/how-to/batch
- [D1] https://developers.openai.com/api/docs/guides/prompt-caching
- [D2] https://developers.openai.com/api/docs/guides/token-counting
- [D3] https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
- [D4] https://developers.openai.com/api/docs/guides/reasoning
- [D5] https://developers.openai.com/api/docs/guides/batch
- [D6] https://developers.openai.com/api/docs/guides/flex-processing
- [E1] https://docs.x.ai/developers/advanced-api-usage/prompt-caching
- [E2] https://docs.grok.com/developers/advanced-api-usage/prompt-caching/usage-and-pricing
- [E3] https://docs.x.ai/developers/rest-api-reference/inference/other
- [E4] https://docs.grok.com/developers/rest-api-reference/inference/responses
- [E5] https://docs.grok.com/developers/pricing (search summary)
- [F1] https://console.groq.com/docs/prompt-caching
- [F2] https://console.groq.com/docs/rate-limits
- [F3] https://console.groq.com/docs/reasoning
- [F4] https://console.groq.com/docs/batch
- [F5] https://console.groq.com/docs/flex-processing
- [G1] https://docs.fireworks.ai/guides/prompt-caching
- [G2] https://docs.fireworks.ai/api-reference/post-chatcompletions
- [G3] https://docs.fireworks.ai/tools-sdks/anthropic-compatibility
- [G4] https://docs.fireworks.ai/guides/batch-inference (search summary)
- [H1] https://docs.together.ai/docs/inference/chat/prompt-caching
- [H2] https://docs.together.ai/docs/inference/chat/reasoning (search summary)
- [H3] https://docs.together.ai/docs/batch-inference
- [I1] https://openrouter.ai/docs/features/prompt-caching
- [I2] https://openrouter.ai/docs/use-cases/usage-accounting
- [I3] https://openrouter.ai/docs/api-reference/get-a-generation
- [I4] https://openrouter.ai/docs/use-cases/reasoning-tokens
- [I5] https://openrouter.ai/docs/api-reference/limits
- [J1] https://aistudio.google.com/docs/caching
- [J2] https://aistudio.google.com/docs/pricing
- [J3] https://aistudio.google.com/docs/tokens
- [J4] https://aistudio.google.com/docs/thinking
- [J5] https://aistudio.google.com/docs/batch-api
- [J6] https://aistudio.google.com/docs/flex-inference
- [K1] https://api-docs.deepseek.com/guides/kv_cache
- [K2] https://api-docs.deepseek.com/quick_start/pricing
- [K3] https://api-docs.deepseek.com/quick_start/token_usage
- [K4] https://api-docs.deepseek.com/guides/thinking_mode
- [L1] https://docs.mistral.ai/inference/conversations/advanced/prompt-caching
- [L2] https://docs.mistral.ai/resources/release-notes/2024-04-17-mistral-common-tokenizers-release
- [L3] https://docs.mistral.ai/api/endpoint/chat
- [L4] https://docs.mistral.ai/capabilities/reasoning
- [L5] https://docs.mistral.ai/capabilities/batch
- [M1] https://www.alibabacloud.com/help/en/model-studio/context-cache
- [M2] https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions
- [M3] https://www.alibabacloud.com/help/en/model-studio/batch-interfaces-compatible-with-openai
- [N1] https://platform.kimi.ai/docs/api/chat.md
- [N2] https://platform.kimi.ai/docs/guide/use-context-caching-feature-of-kimi-api and https://platform.kimi.ai/docs/pricing/chat-k3
- [N3] https://platform.kimi.ai/docs/api/estimate
- [O1] https://docs.z.ai/guides/capabilities/cache
- [O2] https://docs.z.ai/guides/overview/pricing
- [O3] https://docs.z.ai/api-reference/tools/tokenizer
- [O4] https://docs.z.ai/api-reference/llm/chat-completion and https://docs.z.ai/guides/capabilities/thinking
- [P1] https://dev.meta.ai/docs/prompt-caching
- [P2] https://dev.meta.ai/docs/pricing-rate-limits
- [P3] https://dev.meta.ai/docs/reasoning
- [P4] https://dev.meta.ai/docs/protocols/chat-completions
- [Q1] https://code.claude.com/docs/en/cli-reference
- [Q2] https://code.claude.com/docs/en/headless
- [Q3] https://code.claude.com/docs/en/env-vars
- [R1] https://antigravity.google/docs/cli/headless.md
- [R2] https://antigravity.google/docs/cli/reference
- [R3] https://antigravity.google/docs/cli/settings
- [S1] https://geminicli.com/docs/reference/configuration/
- [S2] https://geminicli.com/docs/cli/cli-reference/
- [S3] https://geminicli.com/docs/cli/token-caching/
- [T1] https://docs.mistral.ai/vibe/code/cli/work-with-cli
- [T2] https://docs.mistral.ai/vibe/code/cli/configuration-reference
- [U1] https://dev.meta.ai/docs/muse-code/extending
- [U2] https://dev.meta.ai/docs/muse-code/configuration
- [V1] https://learn.chatgpt.com/docs/cli/reference.md
- [V2] https://learn.chatgpt.com/docs/config-file/config-reference
- [W1] https://docs.ollama.com/context-length
- [W2] https://docs.ollama.com/faq
- [W3] https://docs.ollama.com/api/usage
- [X1] https://lmstudio.ai/docs/cli/load
- [X2] https://lmstudio.ai/docs/developer/rest/load
- [X3] https://lmstudio.ai/docs/typescript/api-reference/llm-load-model-config
- [X4] https://lmstudio.ai/docs/typescript/tokenization
- [Y1] https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md
- [Z1] https://docs.vllm.ai/en/latest/configuration/engine_args.html
- [Z2] https://docs.vllm.ai/en/latest/api/vllm/config/cache/
- [Z3] https://docs.vllm.ai/en/latest/features/automatic_prefix_caching.html
- [Z4] https://docs.vllm.ai/en/latest/serving/online_serving/
- [Z5] https://docs.vllm.ai/en/latest/serving/online_serving/openai_compatible_server/
