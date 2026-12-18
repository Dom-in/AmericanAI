# llama.cpp (llama-server)

All facts below were checked on 2026-12-18 against the `llama-server` README
on the `master` branch [S1] unless another source is named. "Not documented"
means the README does not say; nothing has been filled in from memory.

## Summary

`llama-server` is the HTTP server shipped with llama.cpp (MIT licence [S2]).
It serves GGUF models with OpenAI-compatible chat completions, responses and
embeddings routes, an Anthropic Messages-compatible route, and its own native
routes (`/completion`, `/props`, `/slots`, `/metrics`) [S1]. It runs either
with one model (`-m`, `-hf`) or in **router mode** (started without a model),
where it loads and unloads models on demand [S1]. A `llama serve` / `llama
service` daemon mode shares one host and port across several models [S1].

**Important for AmericanAI:** the README now gives the default port as
**9931** (`--port PORT ... (default: 9931)`; "listens on `127.0.0.1:9931`")
[S1]. The catalogue entry uses `http://localhost:8080/v1`. The README's Docker
examples still pass `--port 8080` explicitly [S1], so 8080 remains common,
but it is no longer the documented default.

## Authentication (none / optional API key)

- **None by default** (`--api-key` default: none) [S1].
- **Optional:** `--api-key KEY` (comma-separated list allowed, env
  `LLAMA_API_KEY`) or `--api-key-file FNAME` [S1]. Example requests send
  `Authorization: Bearer ...`; an invalid key returns
  `{"error": {"code": 401, "message": "Invalid API Key", "type": "authentication_error"}}` [S1].
- `GET /health` is public even with a key set [S1].
- In service mode, anyone who can open the service UNIX socket can use the
  whole router API without a key [S1].

## Base URL and endpoints (default port, chat, streaming, models list, embeddings)

| Item | Value |
|------|-------|
| Default bind | `127.0.0.1:9931` (`--host`, `--port`, env `LLAMA_ARG_HOST`, `LLAMA_ARG_PORT`) |
| OpenAI-compatible base | `http://localhost:9931/v1` |
| Chat | `POST /v1/chat/completions` (sync and SSE streaming) |
| Responses | `POST /v1/responses` |
| Legacy completions | `POST /v1/completions` |
| Models list | `GET /v1/models` (direct server: always one entry) |
| Router models list | `GET /models` (all cached models with `status`) |
| Router load / unload | `POST /models/load`, `POST /models/unload` |
| Embeddings | `POST /v1/embeddings` (OpenAI); `POST /embeddings` (non-OpenAI) |
| Anthropic | `POST /v1/messages`, `POST /v1/messages/count_tokens` |
| Health | `GET /health` (also `/v1/health`) |
| Server properties | `GET /props` |
| Metrics | `GET /metrics` (Prometheus) |

All from [S1].

## OpenAI compatibility (full / partial / none, and the differences)

**Partial, broad.** "While no strong claims of compatibility with OpenAI API
spec is being made, in our experience it suffices to support many apps." [S1]
Differences:

- `response_format` accepts `json_object`, a bare `json_schema` with a
  `schema` key, and the OpenAI wrapper form
  `{"type": "json_schema", "json_schema": {...}}` [S1].
- Tool calling requires starting the server with `--jinja` (and may need a
  `--chat-template-file` override) [S1].
- Reasoning is returned in `reasoning_content` (DeepSeek-style);
  `reasoning_format`, `reasoning_effort` and `chat_template_kwargs` are
  extensions [S1].
- Image input via `image_url` accepts a remote URL, base64, or a `file://`
  path (with `--media-path`) [S1].
- `/v1/models` `id` is the model file path unless `--alias` is given [S1].
- Responses include a non-standard `timings` object as well as `usage` [S1].

## Model discovery (list endpoint and its fields: context length, quantization, capabilities such as tools/vision; how to tell which models are loaded vs merely installed)

- **Single-model server:** `GET /v1/models` returns exactly one entry with
  `id`, `architecture.input_modalities` (always `text`, plus e.g. `image`),
  `architecture.output_modalities`, and `meta` (`n_ctx_train`, `n_params`,
  `size`, `n_vocab`, `n_embd`, `vocab_type`); `meta` can be `null` while
  loading [S1]. The model is loaded if `/health` returns 200.
- **Runtime context:** `GET /props` gives
  `default_generation_settings.n_ctx`, `model_path`, `modalities`
  (e.g. `{"vision": false}`), `chat_template`, `chat_template_caps`,
  `build_info`, `is_sleeping`, `total_slots` [S1].
- **Quantization:** no dedicated field. It appears only in the model id or
  path (e.g. `...Q4_K_M.gguf`, `gemma-3-4b-it-GGUF:Q4_K_M`) [S1].
- **Tools:** no per-model tools flag; tool use depends on `--jinja` and the
  chat template [S1].
- **Router mode:** `GET /models` lists every cached model with
  `status.value` = `unloaded` | `loading` | `loaded` | `sleeping` |
  `downloading` | `incomplete`, plus `architecture` and, when measured,
  `memory` (`min`, `max`, `effective` per device) [S1]. **Loaded vs installed
  = `status.value`.** When a model is loaded, its `/v1/models` info is
  forwarded to the router's `/v1/models` [S1].

## Capabilities (streaming, tools, vision, JSON/structured output, reasoning, embeddings)

| Capability | Support |
|------------|---------|
| Streaming | Yes (SSE) |
| Tools | Yes with `--jinja`; `parallel_tool_calls` on some templates |
| Vision | Yes with a multimodal projector (`--mmproj`); "currently an experimental feature" |
| JSON / structured output | Yes (`response_format`, `--json-schema`) |
| Reasoning | Yes (`reasoning_content`, `reasoning_effort`, `reasoning_format`) |
| Embeddings | Yes (`/v1/embeddings`; `--embedding` restricts a server to embeddings) |

All from [S1].

## Pricing and free tier (local: no per-token charge; note hardware cost and licence considerations)

No per-token charge; cost is hardware and electricity. llama.cpp is MIT
licensed [S2]. GGUF models carry their own licences.

## Rate limits and usage info (token counts in responses; health endpoints)

- Chat responses include standard `usage` (`prompt_tokens`,
  `completion_tokens`, `total_tokens`, `prompt_tokens_details.cached_tokens`)
  and a `timings` object (`prompt_n`, `cache_n`, `predicted_n`, per-second
  rates) [S1].
- Token counting endpoints: `/v1/chat/completions/input_tokens`,
  `/v1/responses/input_tokens`, `/v1/messages/count_tokens` [S1].
- No rate limits; concurrency is bounded by slots (`--parallel`,
  `total_slots` in `/props`) [S1].
- `GET /health`: **200** `{"status": "ok"}` when ready; **503**
  `{"error": {"code": 503, "message": "Loading model", "type": "unavailable_error"}}`
  while loading [S1].
- `/health`, `/props`, `/models` and `/metrics` do not wake a sleeping server
  (`--sleep-idle-seconds`) [S1], so they are safe to poll.

## Status page (a health or version endpoint for detecting whether it's running)

`GET /health` (public, no key). For a version/fingerprint: `GET /props`
returns `build_info` (`b<build>-<commit>`) [S1]; it may require the API key
when one is set (not documented either way).

## SDK

No official client SDK for the server; the README uses the OpenAI Python
client with a placeholder key [S1].

## Integration notes for AmericanAI (auto-detection on default ports without scanning the network; only loopback by default; which adapter to use; the FailureClass mapping for "not running", "model not loaded" and "out of memory")

- **Catalogue fix:** change the default base URL to `http://localhost:9931/v1`
  (current documented default) and keep 8080 as a second probe because of
  the Docker examples and older setups. 8080 is also LocalAI's default, so an
  answer on 8080 must be fingerprinted (see
  [LOCAL_DETECTION.md](LOCAL_DETECTION.md)).
- **Detection:** `GET http://127.0.0.1:9931/health` (then 8080). Body
  `{"status":"ok"}` → ready; 503 with `"type": "unavailable_error"` → running
  but loading. Confirm with `GET /props` (has `build_info`, `model_path`).
- **Loopback only:** default bind is `127.0.0.1` [S1].
- **Adapter:** OpenAI-compatible (`Protocol::OpenAiChat`). Discovery could
  read `meta.n_ctx_train` and `architecture.input_modalities` from
  `/v1/models` (vision), and `/props` for runtime `n_ctx`. `parse_model`
  currently reads none of these. The adapter's `response_format` wrapper form
  is accepted [S1]. Tools only work if the user started the server with
  `--jinja`, so leave the tools capability as unknown unless the owner sets it.
- **Router mode:** requests must name a model ("You must specify a model even
  when only one is running") [S1].

| Situation | What llama-server returns | Current classification | Recommended |
|-----------|---------------------------|------------------------|-------------|
| Not running | TCP connection refused | `Network` → `Transient` | `AccountUnavailable` with a re-probe of `/health` before reuse |
| Model still loading | **503** `unavailable_error` "Loading model" [S1] | `Server` → `Transient` | Keep (retry after a short delay) |
| Model not loaded (router) | Autoloaded by default; `--no-models-autoload` changes that. The error for an unloaded model with autoload off is not documented [S1] | depends | `ModelIncompatible` if it is a 4xx |
| Load failed (router) | `status` `unloaded` with `failed: true` and `exit_code` in `GET /models` [S1] | n/a (not an HTTP error) | Surface to the owner; mark model unavailable |
| Out of memory | Not documented as an HTTP error. In router mode a model that does not fit "is loaded anyway and `--fit` in the instance decides" [S1] | 5xx → `Transient` | `ModelIncompatible` when the body or failed load indicates memory; heuristic |
| Context exceeded | Error type/text not documented in the README. Jan's docs (which bundle llama.cpp) quote the log text `request (N tokens) exceeds the available context size (M)` [S3] | 400 → `InvalidRequest` → `Fatal`: none of `from_http`'s needles ("context length", "context_length", "too many tokens", "prompt is too long", "maximum context") match "context size" | Add "context size" to the needles so it becomes `ContextTooLong` → `ModelIncompatible` |

**Sources**

All checked 2026-12-18.

- [S1] <https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md>
- [S2] <https://github.com/ggml-org/llama.cpp/blob/master/LICENSE>
- [S3] <https://docs.jan.ai/desktop/troubleshooting>
