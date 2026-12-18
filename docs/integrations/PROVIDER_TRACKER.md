# Provider integration tracker

One row per provider, aggregator or local runtime. The status words mean:

| Status | Meaning |
|---|---|
| Not started | Nothing done yet. |
| Researching | Official documentation is being read; findings go to `providers/<name>.md`. |
| In development | Adapter or catalogue entry is being written. |
| Testing | Code exists; contract tests or a live check are not finished. |
| Completed | Committed, contract-tested, and checked against the provider's real API with a real key or a real local install. |
| Blocked | Cannot be done now; the reason is in the Notes column. |

"In app today" means the provider already appears in `crates/aai-gateway/src/catalog.rs` (descriptors in `catalog/`).
That alone is not "Completed": most entries use the generic OpenAI-compatible adapter and have not been checked against each provider's live API.

Last updated: 2026-12-18. Research is finished for every row (linked in Notes); "Not started" refers to building the adapter.

## Major providers

| Provider | In app today | Status | Notes |
|---|---|---|---|
| OpenAI | yes | Not started | [research](providers/openai.md) |
| Anthropic Claude | yes (native adapter) | Not started | [research](providers/anthropic.md) |
| Google Gemini | yes | Not started | [research](providers/gemini.md) |
| Microsoft Azure AI Foundry / Azure OpenAI | yes (catalogue + profile) | Testing | Per-resource URLs and deployments. [research](providers/azure-ai-foundry.md) |
| xAI Grok | yes | Not started | [research](providers/xai.md) |
| DeepSeek | yes | Not started | [research](providers/deepseek.md) |
| Mistral AI | yes | Not started | [research](providers/mistral.md) |
| Cohere | yes | Not started | [research](providers/cohere.md) |
| AI21 Labs | yes (catalogue + profile) | Testing | [research](providers/ai21.md) |
| Amazon Bedrock | yes (catalogue + native adapter) | Testing | Bedrock API keys via the native Converse adapter; AWS request signing not yet. [research](providers/amazon-bedrock.md) |
| IBM watsonx | listed, not connectable | In development | [research](providers/ibm-watsonx-ai.md) Adapter needs IAM token exchange and project id. |
| NVIDIA NIM | yes (catalogue + profile) | Testing | [research](providers/nvidia-nim.md) |
| Groq | yes | Not started | [research](providers/groq.md) |
| Cerebras | yes (catalogue + profile) | Testing | [research](providers/cerebras.md) |
| Together AI | yes | Not started | [research](providers/together-ai.md) |
| Fireworks AI | yes | Not started | [research](providers/fireworks-ai.md) |
| DeepInfra | yes (catalogue + profile) | Testing | [research](providers/deepinfra.md) |
| Novita AI | yes (catalogue + profile) | Testing | [research](providers/novita.md) |
| SambaNova | yes (catalogue + profile) | Testing | [research](providers/sambanova.md) |
| Hyperbolic | yes (catalogue + profile) | Testing | [research](providers/hyperbolic.md) |
| SiliconFlow | yes (catalogue + profile) | Testing | [research](providers/siliconflow.md) |
| Lepton AI | no | Blocked | Defunct as an inference API: now NVIDIA DGX Cloud Lepton, a GPU marketplace. Self-deployed endpoints can use Custom. [research](providers/lepton.md) |
| 01.AI (Yi) | no | Blocked | Service closed: models endpoint returns 410 `model_service_closed` (checked 2026-12-18). [research](providers/01ai.md) |
| Baidu Qianfan | yes (catalogue + profile) | Testing | [research](providers/baidu-qianfan.md) |
| Alibaba Cloud Model Studio | yes (catalogue + profile) | Testing | [research](providers/alibaba-model-studio.md) |
| Tencent Hunyuan | yes (catalogue + profile) | Testing | [research](providers/tencent-hunyuan.md) |
| Z.ai / GLM | yes (catalogue + profile) | Testing | [research](providers/zai-zhipu.md) |
| Moonshot AI / Kimi | yes (catalogue + profile) | Testing | [research](providers/moonshot-kimi.md) |
| MiniMax | yes (catalogue + profile) | Testing | [research](providers/minimax.md) |
| AI/ML API | yes (catalogue + profile) | Testing | [research](providers/aimlapi.md) |
| Perplexity | yes | Not started | Current base is deprecated Sonar; move to `https://api.perplexity.ai/orchestrator/v1`. [research](providers/perplexity.md) |

## Aggregators

| Service | In app today | Status | Notes |
|---|---|---|---|
| OpenRouter | yes | Not started | [research](providers/openrouter.md) |
| Hugging Face Inference Providers | yes | Not started | [research](providers/huggingface.md) |
| Vercel AI Gateway | yes (catalogue + profile) | Testing | [research](providers/vercel-ai-gateway.md) |
| LiteLLM (self-hosted proxy) | yes (catalogue + profile) | Testing | [research](providers/litellm.md) |
| Cloudflare Workers AI | yes (catalogue + profile) | Testing | Account-specific URLs. [research](providers/cloudflare-workers-ai.md) |
| Replicate | no | Not started | Not chat-compatible; needs its own adapter. Low priority. [research](providers/replicate.md) |
| Baseten | yes (catalogue + profile) | Testing | [research](providers/baseten.md) |

## Local runtimes

| Runtime | In app today | Status | Notes |
|---|---|---|---|
| Ollama | yes (native adapter for model management) | Not started | [research](providers/ollama.md) |
| LM Studio | yes | Not started | [research](providers/lm-studio.md) |
| llama.cpp (llama-server) | yes | Not started | [research](providers/llama-cpp.md) |
| Jan | yes (catalogue + profile) | Testing | [research](providers/jan.md) |
| vLLM | yes | Not started | [research](providers/vllm.md) |
| LocalAI | yes | Not started | [research](providers/localai.md) |
| GPT4All | yes (catalogue + profile) | Testing | No streaming or tools; project looks inactive. Low priority. [research](providers/gpt4all.md) |

## Shared systems

| System | Status | Notes |
|---|---|---|
| Model catalogue (`aai-models`): discovery sync, capabilities, prices, free tiers, search, favourites, manual models | In development | |
| Fallback across accounts and providers, circuit breakers, local last resort (`aai-router`) | In development | |
| Failure types (rate limit, no credits, usage limit, auth, outage, model gone, network, server error) | In development | Builds on `aai_gateway::FailureClass`. |
| Provider management screen (accounts, tests, priorities, fallback order, spending caps, per-model limits) | Not started | Waits for the catalogue and router work. |
| Budget caps (`aai-budget`) | In development | |
| Secure keys (Windows Credential Manager, delete, never logged) | Completed | Existing `aai-gateway` secrets store in Windows Credential Manager; the database holds only references. |

## Known gateway bugs found by research

Details are in each provider's file under `providers/`. Items marked **Fixed** name the test that proves the fix (gateway core, 2026-12-18); provider-specific codes are in `crates/aai-gateway/src/profiles/<slug>.rs`.

| # | Provider | Problem | Fix |
|---|---|---|---|
| GW-1 | Vercel AI Gateway | `openai_compat::parse_model` reads `pricing.input/output` as USD per million; Vercel sends USD per token, so prices would be stored a million times too low. | Per-provider price unit. **Fixed:** generic parser converts through the profile `PRICE`; tests `the_profile_price_unit_wins_over_field_names`, `discovery_uses_the_profile_price_unit`. |
| GW-2 | Hugging Face | Context window, prices and tool support sit under `providers[]` in `/v1/models` and are not read. The listing needs no token, so it does not prove the key works. | Hugging Face models parser; key test through a call that needs auth. **Key test:** 1-token chat (billed, needs consent). Fixed: `a_public_model_list_does_not_prove_the_key`, `public_model_lists_are_not_key_tests`. Parser: Hugging Face profile. |
| GW-3 | LiteLLM | Budget refusal (HTTP 422, `budget_exceeded`) maps to InvalidRequest. | Map to QuotaExhausted. **Fixed:** generic `budget_exceeded` → QuotaExhausted; test `a_429_mentioning_quota_is_a_rate_limit`. |
| GW-4 | Cloudflare Workers AI | Daily free allocation used up (429, code 3036) is retried as a rate limit; code 5007 "No such model" becomes Fatal. | QuotaExhausted until 00:00 UTC; ModelNotFound. |
| GW-5 | OpenRouter | Errors inside a 200 response or stream are always mapped as HTTP 500; the daily cap on `:free` models is a 429 that back-off will not fix. | Use `error.code`; treat the free daily cap as quota until reset. **Fixed:** body errors use `error.code` as the status and go through the profile; tests `an_error_inside_a_200_is_classified_by_its_code`, `error_chunks_are_classified_by_code`. Free daily cap: OpenRouter profile. |
| GW-6 | Baseten (any stream) | A stream can end without `[DONE]` or an error event. | Check that an early end of stream counts as a failure. **Fixed:** a stream without its final event ends with an error; test `a_stream_that_stops_without_done_is_a_failure`. |
| GW-7 | Baidu Qianfan | Prices are CNY per 1K tokens; `parse_model` assumes USD per token, so 0.004 becomes $4,000 per million. "Model not found" arrives as HTTP 401 and would disable the account. | Per-provider price unit and currency; per-provider error mapping. **Price fixed:** CNY kept out of USD fields, recorded in `details.listed_price`; test `non_usd_prices_are_kept_out_of_usd_fields`. 401 mapping: Qianfan profile. |
| GW-8 | Alibaba Model Studio | A per-minute limit returns 429 "You exceeded your current quota"; the 429+"quota" rule takes the account offline for a one-minute limit. | Provider-specific 429 mapping. **Fixed (generic):** 429 + "quota" is a rate limit; test `a_429_mentioning_quota_is_a_rate_limit`. |
| GW-9 | Z.ai | Error 1113 "Insufficient balance" arrives as HTTP 429 and would be retried as a rate limit. | Map business code 1113 to QuotaExhausted. |
| GW-10 | Tencent Hunyuan | Model-not-found (400004) is HTTP 400 and becomes Fatal; `error.code` may be a string or a number. | Accept both; map to ModelIncompatible. |
| GW-11 | Kimi, Z.ai, Qianfan | Their "prompt too long" wording does not match the context-length keywords, so it becomes Fatal. | Add their phrases; prefer codes where documented. **Fixed:** phrases added; test `more_context_length_phrases`. |
| GW-12 | MiniMax | Errors come in `base_resp.status_code`, possibly with HTTP 200. | Check `base_resp` on every response. **Fixed:** `base_resp` checked on every response and stream chunk; tests `base_resp_errors_fail_the_stream`, `body_errors_use_their_code`. |
| GW-13 | Z.ai, Alibaba | No documented models list, but model discovery is also the connection test. | Manual models plus a separate connection test. **Fixed:** manual discovery + separate `test_connection`; test `kinds_without_a_model_list_say_so_without_penalty`. |

Design consequence: error classification and price units cannot be shared rules. Each provider needs its own error map and price unit/currency, with the OpenAI-compatible adapter as the base.

## Plans the app must not use

Some providers sell "coding" or personal plans whose terms limit them to named tools or forbid app backends. The app does not offer them as accounts:
GLM Coding Plan (Z.ai), Qianfan Token Plan 个人版 (Baidu). MiniMax's subscription key is unconfirmed, so it is not offered until its terms are checked.

## Signing in with a subscription (from `MUST_SUPPORT.md`)

AmericanAI never offers its own login for a vendor and never reads, copies or stores a vendor's tokens. Where the vendor allows it, the owner signs in to the vendor's own app, and AmericanAI hands that app whole tasks.

| Product | Subscription sign-in | How the app uses it |
|---|---|---|
| Claude | Allowed through the unmodified Claude Code CLI | `claude -p` per task. One run at a time per subscription unless the owner raises it. |
| Antigravity | Allowed through the unmodified `agy` CLI | `agy -p` or ACP per task, never as a per-turn model proxy |
| Gemini | Not available: Gemini CLI's Google sign-in ended on 2026-06-18 | API key only (AI Studio keys have a free tier, and Google may use free-tier content) |
| Freebuff | Not allowed: a person must start and stay present in each session | "Open in Freebuff" opens a visible terminal the owner drives |
| DeepSeek | None: the chat-app login is not an API key | API key |
| Mistral | Pro and Team plans include a monthly API allowance | API key from the plan. Signing in to the Vibe CLI is unclear (ask vendor) |
| Muse Spark | Unclear (ask vendor) | Meta Model API key only |

### Local runtimes (from `providers/LOCAL_DETECTION.md` and the runtime pages)

| # | Runtime | Problem | Fix |
|---|---|---|---|
| GW-14 | llama.cpp | Default port is now 9931; the catalogue uses 8080, which LocalAI also uses, so the two cannot be told apart. | Probe 9931 and 8080; identify by response. |
| GW-15 | All local | A local server that is switched off is classed Transient and retried. | Loopback connection refused → AccountUnavailable, re-check before reuse. **Fixed:** test `switched_off_local_server_is_unavailable_and_rechecked`. |
| GW-16 | All local | Out-of-memory arrives as 500 and is retried. | Heuristic: memory wording → ModelIncompatible (labelled heuristic). |
| GW-17 | llama.cpp | "exceeds the available context size" is not recognised as context too long. | Add "context size". **Fixed:** "context size"; test `more_context_length_phrases`. |
| GW-18 | Ollama | Paid cloud models in `/api/tags` (with `remote_model`) are priced as free; 402 when cloud credit runs out. | Mark remote models as priced-unknown; map 402 to QuotaExhausted. |
| GW-19 | LocalAI | `Retry-After` on 503 is dropped. | Keep Retry-After for 503 too. **Fixed:** 503 with Retry-After keeps it; test `retry_after_on_503_is_kept`. |
| GW-20 | GPT4All | Rejects streaming, tools, response_format and images with 400; project looks inactive. | If added: non-streaming, text-only. Low priority. **Fixed:** GPT4All kind, text-only, streams answered without streaming; tests `text_only_servers_answer_streams_without_streaming`, `text_only_servers_refuse_tools_images_and_schemas`. |
| GW-21 | LM Studio, llama.cpp, LocalAI | Discovery ignores their context and capability fields. | Use the richer endpoints named in each page. |

### Major providers

| # | Provider | Problem | Fix |
|---|---|---|---|
| GW-22 | Anthropic | **Urgent.** Claude 4.7 and later return 400 for a non-default `temperature`, `top_p` or `top_k`; `anthropic.rs` forwards `req.temperature`. | Omit sampling parameters for models that reject them (from the models endpoint, not a hardcoded list). **Fixed:** documented version rule (no capability flag exists) plus one retry without sampling on a 400 naming it; tests `claude_4_7_never_gets_sampling_parameters`, `a_rejected_sampling_parameter_is_retried_once_without_it`, `documented_rule`. |
| GW-23 | Anthropic | Monthly tier spend cap (429 `enforced_spend_limit_reached`, no retry-after) is retried as a rate limit; the owner's own limit (400 "reached your specified API usage limits") becomes Fatal. | Both → QuotaExhausted. **Fixed:** generic codes and Anthropic profile; test `a_429_mentioning_quota_is_a_rate_limit`. |
| GW-24 | Gemini, Azure | Any 429 mentioning "quota" becomes QuotaExhausted, but their ordinary per-minute limits say "quota". | Use Gemini's codes (`rate_limit_exceeded` vs `quota_exceeded`); Azure per-minute → RateLimited. **Generic part fixed (`a_429_mentioning_quota_is_a_rate_limit`); provider codes in the Gemini and Azure profiles.:** |
| GW-25 | OpenAI, Mistral, Gemini | `*_spend_limit_exceeded`, Mistral free mode (429 with limit 0, or 402 code 2314), Gemini billing disabled (400 `failed_precondition`) are retried or Fatal. | → QuotaExhausted / AccountUnavailable. |
| GW-26 | DeepSeek, xAI | Docs now show `https://api.deepseek.com` (no `/v1`) and `https://api.grok.com`; the catalogue uses older addresses. | Live-check both before changing. **Checked 2026-12-18 without a key:** both old addresses answer 401, so defaults are unchanged (PROVIDERS.md "Addresses checked without a key"). |
| GW-27 | Cohere | Connection test uses model discovery, but the compatibility API has no models list. | Native `api.cohere.com/v1/models` (returns `models`). **Fixed:** Cohere discovery and key test use the native list (Cohere profile parses it); used only on the default address, test `fixed_test_urls_are_not_used_on_a_custom_address`. |
| GW-28 | Azure | `model` must be the user's deployment name. | User-supplied base URL and deployment names. **Fixed:** Azure kind with a user base URL and manual deployment names. |

### Cloud hosts

| # | Provider | Problem | Fix |
|---|---|---|---|
| GW-29 | Groq | Spend limit (400 `blocked_api_access`) is Fatal; 498 (flex tier at capacity) is Fatal. | QuotaExhausted; Transient. |
| GW-30 | Fireworks | 412 (account suspended) is Fatal; `max_tokens` is silently truncated by default. | AccountUnavailable; send `context_length_exceeded_behavior: "error"`. |
| GW-31 | Amazon Bedrock | Status codes are not enough: 400 `ServiceQuotaExceededException`, 404 `FTUFormNotFilled`. | Native adapter that reads the AWS error type. |
| GW-32 | NVIDIA hosted | 202 "result pending" responses are not handled; polling URL undocumented. | Treat as unsupported until documented. **Fixed:** test `result_pending_is_unsupported`. |
| GW-33 | Together | Catalogue uses `api.together.xyz`; docs use `https://api.together.ai/v1`. | Live-check, then update. **Checked 2026-12-18:** api.together.xyz still answers 401; default unchanged. |
| GW-34 | Self-hosted NIM, vLLM | Both default to `localhost:8000`. | Tell apart with NIM's `/v1/metadata`. |

### Smaller hosts

| # | Provider | Problem | Fix |
|---|---|---|---|
| GW-35 | Perplexity | Base URL reaches Sonar `/chat/completions`, whose support ended 2026-09-27; 402 can mean "needs a higher tier" and 403 "model not allowed". | Orchestrator base; 402/403 → ModelIncompatible. **Base fixed:** default is `https://api.perplexity.ai/orchestrator/v1` (same host). 402/403: Perplexity profile. |
| GW-36 | SambaNova | 429 `insufficient_quota` is a rate limit, not exhaustion; 400 `model_not_found`, 410 `model_deprecated` are Fatal; 503 `model_no_serving_capacity` is retried though it won't help. Unknown request fields return 400. | Provider error map; send only documented fields. |
| GW-37 | SiliconFlow | Unknown model is 400 with code 20012. Discovery should filter `sub_type=chat`. | Provider error map. |
| GW-38 | Novita, Hyperbolic, AI/ML API | Out of balance is 403, classed as Auth, so the health message says "fix your key" instead of "add credit". AI/ML API's 403 "Usage policy restriction" is a per-request block. | Provider error map. |
| GW-39 | All | HTTP 410 is Fatal. | → ModelIncompatible (model retired). **Fixed:** test `gone_is_model_incompatible`. |
| GW-40 | AI/ML API | Models endpoint needs no key (not a connection test) and returns 1,500+ non-chat models. | Authenticated test call; filter to chat. **Fixed:** key test `GET /v2/billing`, discovery filtered to chat; test `public_model_lists_are_not_key_tests`. |
| GW-41 | Novita | Price unit of `*_price_per_m` is not stated. | Leave price unknown until confirmed. **Fixed:** Unknown unit stores no price; test `unknown_unit_stores_no_price`. |
