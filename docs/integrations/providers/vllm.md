# vLLM

All facts below were checked on 2026-12-18 against the sources listed at the
end. A bracketed tag such as [S2] names the source. "Not documented" means
the official docs we read do not say; nothing has been filled in from memory.

## Summary

vLLM is a high-throughput inference engine (Apache 2.0 [S9]) whose
`vllm serve` command starts an OpenAI-compatible HTTP server [S1], [S3]. It is
aimed at GPU servers: **"vLLM does not support Windows natively"**; on
Windows it runs under WSL or community forks [S8]. For AmericanAI's Windows
users it will typically be reached on a WSL instance or another machine, so
it is the runtime in this set least likely to answer on the user's own
loopback. Catalogue entry: OpenAI-compatible at `http://localhost:8000/v1`.

## Authentication (none / optional API key)

- **None by default; optional key** via `--api-key` or `VLLM_API_KEY`
  ("If provided, the server will require one of these keys to be presented in
  the header") [S3]. The documented client example passes the key as the
  OpenAI `api_key` (Bearer) [S1].
- The key protects only paths under `/v1`, `/v2`, `/inference` and
  `/cohere`. `/health`, `/version`, `/ping`, `/metrics`, `/load`,
  `/tokenize`, `/invocations` and others are **unauthenticated** even with a
  key [S2].

## Base URL and endpoints (default port, chat, streaming, models list, embeddings)

| Item | Value | Source |
|------|-------|--------|
| Default port | `8000` | [S3] |
| Default host | No default listed ("Host name") | [S3] |
| Base URL | `http://localhost:8000/v1` | [S1] |
| Chat | `POST /v1/chat/completions` | [S1] |
| Other generation | `/v1/completions`, `/v1/chat/completions/batch`, `/v1/responses` | [S1] |
| Streaming | OpenAI-style `stream`; usage details in `usage` objects | [S1] |
| Models list | `GET /v1/models` | [S2], [S4] |
| Embeddings | `POST /v1/embeddings` (embedding models only) | [S1] |
| Anthropic | `/v1/messages`, `/v1/messages/count_tokens` | [S4] |
| Health | `GET /health` ("checks that the API server and engine processes are alive") | [S4] |
| Version | `GET /version` | [S4] |

## OpenAI compatibility (full / partial / none, and the differences)

**Broad, with documented differences** [S1]:

- Chat Completions only for models with a chat template; `user` is ignored.
- Unknown model → **HTTP 404** `NotFoundError`.
- Extra parameters (e.g. `top_k`, `structured_outputs`) go in the request
  body / OpenAI `extra_body`.
- By default the server applies the model repo's `generation_config.json`,
  which can change default sampling values (`--generation-config vllm`
  disables this).
- Tool calling needs server flags: `--enable-auto-tool-choice` plus
  `--tool-call-parser <name>`; `tool_choice` supports `auto`, `required`,
  `none` and named functions; without a parser, `required` and named choices
  return HTTP 400 [S5].
- Reasoning needs `--reasoning-parser`; the field is now **`reasoning`**
  ("`reasoning` used to be called `reasoning_content`") [S6].
- Structured output via `response_format` `json_schema` [S7].

## Model discovery (list endpoint and its fields: context length, quantization, capabilities such as tools/vision; how to tell which models are loaded vs merely installed)

- `GET /v1/models` lists the served model(s). In the server source each
  entry is built with `id` (served model name), `max_model_len`, `root`
  (model path) and `permission`; LoRA adapters appear with `parent` [S10]
  (source code, not prose docs).
- `max_model_len` is the model context length (prompt plus output), derived
  from the model config unless `--max-model-len` is set [S3].
- Quantization, tools, vision: **not reported** by `/v1/models`.
- Loaded vs installed: a vLLM server serves only the model(s) it was started
  with, so every listed model is loaded. There is no "installed but not
  loaded" state.

## Capabilities (streaming, tools, vision, JSON/structured output, reasoning, embeddings)

| Capability | Support | Source |
|------------|---------|--------|
| Streaming | Yes | [S1] |
| Tools | Yes, if started with `--enable-auto-tool-choice` and `--tool-call-parser` | [S5] |
| Vision | Yes for multimodal models (multimodal inputs feature) | [S11] |
| JSON / structured output | Yes (`response_format` json_schema; `structured_outputs` extra) | [S7], [S1] |
| Reasoning | Yes with `--reasoning-parser`; field `reasoning` | [S6] |
| Embeddings | Yes for embedding (pooling) models | [S1] |

## Pricing and free tier (local: no per-token charge; note hardware cost and licence considerations)

No per-token charge. vLLM targets Linux GPU machines [S8]; on a Windows
desktop it needs WSL. Apache 2.0 licence [S9]; model weights have their own
licences.

## Rate limits and usage info (token counts in responses; health endpoints)

- Responses carry OpenAI `usage`; with `--enable-prompt-tokens-details`,
  `usage.prompt_tokens_details` includes cached tokens; with
  `--reasoning-parser`, `usage.completion_tokens_details.reasoning_tokens`
  [S1].
- No built-in rate limits documented; `/load` and `/metrics` expose server
  load [S2].
- `/health`, `/health_generate`, `/ping`, `/version` are unauthenticated [S2].

## Status page (a health or version endpoint for detecting whether it's running)

`GET /version` (version information) and `GET /health` [S2], [S4]. Both are
reachable without the API key [S2].

## SDK

No separate client SDK; the docs use the official OpenAI Python client
against `http://localhost:8000/v1` [S1].

## Integration notes for AmericanAI (auto-detection on default ports without scanning the network; only loopback by default; which adapter to use; the FailureClass mapping for "not running", "model not loaded" and "out of memory")

- **Detection:** `GET http://127.0.0.1:8000/version`; then `GET /health`.
  Port 8000 is a very common development-server port, so a 200 alone is not
  proof: require the `/version` JSON and a `/v1/models` list whose entries
  have `max_model_len`. If `/v1/models` returns 401, the server has a key.
- **Loopback only:** the docs list no default host [S3]; AmericanAI should
  probe only `127.0.0.1`. A WSL-hosted vLLM is usually reachable on
  `localhost` from Windows, but that depends on the user's WSL networking
  setup (not covered by vLLM docs), so offer manual entry.
- **Security note for users:** because many vLLM endpoints ignore
  `--api-key` [S2], advise binding `--host 127.0.0.1` on a shared network.
- **Adapter:** OpenAI-compatible. `parse_model` already reads
  `max_model_len`. Tools should be capability "unknown" unless the owner
  confirms the server flags. The adapter does not read reasoning text today;
  if that is added, read `reasoning` for vLLM (with `reasoning_content` as a
  fallback for older servers, and as the field llama.cpp and LocalAI use).

| Situation | What vLLM returns | Current classification | Recommended |
|-----------|------------------|------------------------|-------------|
| Not running | TCP connection refused | `Network` → `Transient` | `AccountUnavailable` with a re-probe of `/health` |
| Starting up / engine dead | `/health` checks engine liveness [S4]; exact status codes not documented | 5xx → `Transient` | Keep |
| Model not served | **404** `NotFoundError` [S1] | `ModelNotFound` → `ModelIncompatible` | Keep |
| Out of memory | Not documented as an HTTP error (vLLM allocates memory at startup) | 5xx → `Transient` | `ModelIncompatible` only if the body says so; otherwise keep |
| Tool choice without parser | **400** [S5] | `InvalidRequest` → `Fatal` | `ModelIncompatible` (another account/model may support tools) when the body mentions tool parsing |

**Sources**

All checked 2026-12-18.

- [S1] <https://docs.vllm.ai/en/latest/serving/online_serving/openai_compatible_server/> (Markdown: <https://github.com/vllm-project/vllm/blob/main/docs/serving/online_serving/openai_compatible_server.md>)
- [S2] <https://docs.vllm.ai/en/latest/usage/security/> (section "API Key Authentication Limitations")
- [S3] <https://docs.vllm.ai/en/latest/cli/serve/>
- [S4] <https://docs.vllm.ai/en/latest/serving/online_serving/>
- [S5] <https://docs.vllm.ai/en/latest/features/tool_calling/>
- [S6] <https://docs.vllm.ai/en/latest/features/reasoning_outputs/>
- [S7] <https://docs.vllm.ai/en/latest/features/structured_outputs/>
- [S8] <https://docs.vllm.ai/en/latest/getting_started/installation/gpu/>
- [S9] <https://github.com/vllm-project/vllm/blob/main/LICENSE>
- [S10] <https://github.com/vllm-project/vllm/blob/main/vllm/entrypoints/openai/models/serving.py> (official source code)
- [S11] <https://github.com/vllm-project/vllm/blob/main/docs/features/multimodal_inputs.md>
