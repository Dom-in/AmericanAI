# LocalAI

All facts below were checked on 2026-12-18 against the sources listed at the
end. A bracketed tag such as [S2] names the source. "Not documented" means
the official docs we read do not say; nothing has been filled in from memory.

## Summary

LocalAI is an MIT-licensed [S10] self-hosted server with OpenAI-compatible,
Anthropic-compatible and Open Responses APIs, plus many LocalAI-specific
endpoints (gallery, configuration, monitoring) [S1], [S2]. It runs models
through pluggable backends (llama.cpp, vLLM, MLX and others) [S5]. It runs
natively on Windows 10/11 amd64, where the llama.cpp backend is currently the
only native backend [S7]. Catalogue entry: OpenAI-compatible at
`http://localhost:8080/v1`.

## Authentication (none / optional API key)

- **None by default.** "If you configure neither authentication mode, the
  authentication middleware does not restrict requests." [S3]
- **Optional legacy API keys:** `LOCALAI_API_KEY` (comma-separated list) or
  `--api-key`. Clients send `Authorization: Bearer <key>`, `x-api-key`,
  `xi-api-key`, or a `token` cookie [S3]. Legacy keys grant full admin access.
- **Optional user accounts** (roles, OAuth/OIDC, per-user keys) [S3].
- With any auth on, the API is private by default, but these stay public:
  `GET /.well-known/localai.json`, `/api/instructions`, Swagger, and the
  health checks `GET /healthz` and `GET /readyz` [S3]. `GET /version`
  **requires** credentials [S2].

## Base URL and endpoints (default port, chat, streaming, models list, embeddings)

| Item | Value | Source |
|------|-------|--------|
| Default bind | `:8080` (`--address`, `LOCALAI_ADDRESS`) — **all interfaces** | [S6], [S7] |
| Base URL | `http://localhost:8080/v1` | [S2], [S8] |
| Chat | `POST /v1/chat/completions` | [S2] |
| Streaming | `stream: true`; an error before the first chunk is an HTTP error, after that it is reported inside the stream | [S8] |
| Models list | `GET /v1/models` | [S8] |
| Models with capabilities | `GET /v1/models/capabilities` (LocalAI extension) | [S2] |
| Embeddings | `POST /v1/embeddings` | [S4] |
| Anthropic | `POST /v1/messages` | [S4], [S8] |
| Discovery | `GET /.well-known/localai.json` (public) | [S2] |
| Health | `GET /healthz`, `GET /readyz` (public) | [S3] |
| Loaded models | `GET /system` (admin route) | [S9] |

## OpenAI compatibility (full / partial / none, and the differences)

**Broad, backend-dependent.**

- Errors use the OpenAI shape `{"error": {"code", "message", "type", "param"}}`
  on OpenAI routes [S4]. With `LOCALAI_OPAQUE_ERRORS=true` every error body is
  empty [S4].
- Tool calling uses the OpenAI request shape on every supported backend;
  LocalAI extracts tool calls from model output (llama.cpp, vLLM, MLX)
  [S5]. `tool_choice: "auto"` is shown in the examples [S5].
- Reasoning is returned in `reasoning_content` (streamed as
  `delta.reasoning_content`) [S5].
- JSON mode works "out of the box on llama.cpp-compatible models";
  `response_format` `json_object` and `json_schema` are handled [S5]. A
  non-OpenAI `grammar` (BNF) parameter is supported on llama.cpp [S11].
- Many backend failures surface as a generic HTTP **500**; "the real cause is
  in the LocalAI server log" [S12].

## Model discovery (list endpoint and its fields: context length, quantization, capabilities such as tools/vision; how to tell which models are loaded vs merely installed)

- `GET /v1/models` lists the models available (installed/configured) [S8].
  Its fields beyond the OpenAI list shape are not documented.
- `GET /v1/models/capabilities` returns the same models with
  `capabilities` (e.g. `chat`, `vision`, `transcript`, `embeddings`, plus
  modifiers `tools` and `thinking`), `input_modalities`, `output_modalities`,
  optional `description`, and `context_size` (model setting, else default
  setting, else 4096) [S2].
- Quantization: not in the list responses; `POST /api/models/vram-estimate`
  and config endpoints describe weights and memory (admin when auth is on)
  [S2].
- **Loaded vs installed:** `GET /system` returns `loaded_models[]` (`id`,
  `backend`, process memory, optional `size_vram`, `context_size` under
  memory-fit details) [S9]. It is an administrator route, so it needs
  credentials when auth is on [S9]. Installed-but-not-loaded = in
  `/v1/models`, absent from `/system` `loaded_models`.

## Capabilities (streaming, tools, vision, JSON/structured output, reasoning, embeddings)

| Capability | Support | Source |
|------------|---------|--------|
| Streaming | Yes | [S8] |
| Tools | Yes (llama.cpp, vLLM, MLX backends); `tools` in `/v1/models/capabilities` | [S5], [S2] |
| Vision | Yes with vision models (OpenAI vision API) | [S13] |
| JSON / structured output | Yes (`response_format`, `grammar`) | [S5], [S11] |
| Reasoning | Yes (`reasoning_content`; `thinking` capability) | [S5], [S2] |
| Embeddings | Yes (`/v1/embeddings`) | [S4] |

## Pricing and free tier (local: no per-token charge; note hardware cost and licence considerations)

No per-token charge. MIT licence; the LocalAI name and logo are excluded
from it [S10]. LocalAI has optional per-user usage and "cost tracking"
features [S2], which are its own accounting, not a vendor bill. Model
licences vary.

## Rate limits and usage info (token counts in responses; health endpoints)

- OpenAI `usage` in responses is not separately documented; LocalAI tracks
  per-user token usage when user auth is on [S2].
- **429** with `Retry-After` when a model's `MaxConcurrent` limit or the
  process-wide backend ceiling is reached [S12].
- **503** with `Retry-After` during a model-load failure cooldown (starts at
  10 s, doubles to 5 min) and while a model is cold-loading [S4], [S12].
- `GET /readyz` answers 503 while shutting down [S6].

## Status page (a health or version endpoint for detecting whether it's running)

`GET /readyz` and `GET /healthz` (public even with auth) [S3]. For
identification, `GET /.well-known/localai.json` (public) returns `version`,
`endpoints` and `capabilities` [S2].

## SDK

No dedicated client SDK; examples use curl and OpenAI-compatible clients
[S5], [S8].

## Integration notes for AmericanAI (auto-detection on default ports without scanning the network; only loopback by default; which adapter to use; the FailureClass mapping for "not running", "model not loaded" and "out of memory")

- **Detection:** `GET http://127.0.0.1:8080/.well-known/localai.json`; a JSON
  object with `version` and `endpoints` identifies LocalAI and also separates
  it from llama.cpp on the shared port 8080. Then `GET /readyz`.
  `/v1/models` may return 401 if auth is on: report "needs API key".
- **Loopback:** AmericanAI connects only to `127.0.0.1`. Warn the user that
  LocalAI itself listens on **all interfaces** with no key by default; the
  docs recommend `--address 127.0.0.1:8080 --api-key ...` [S7].
- **Adapter:** OpenAI-compatible. For discovery, `/v1/models/capabilities`
  gives tools/vision/thinking/embeddings and context size; `parse_model`
  reads none of these today (it only guesses embeddings from "embed" in the
  id). Send the key with the Bearer header the adapter already uses.
- **Retry-After:** LocalAI sends `Retry-After` on 503 [S4]. `from_http`
  only keeps `retry_after` for 429 and 529; for 503 it is dropped. Passing it
  through would let the router wait the advised time.

| Situation | What LocalAI returns | Current classification | Recommended |
|-----------|---------------------|------------------------|-------------|
| Not running | TCP connection refused | `Network` → `Transient` | `AccountUnavailable` with a re-probe of `/readyz` |
| Model not installed | **404** "Model or resource does not exist" [S4] | `ModelNotFound` → `ModelIncompatible` | Keep |
| Model not loaded | Loaded on demand; **503** + `Retry-After` while cold-loading [S4] | `Server` → `Transient` | Keep, and honour `Retry-After` |
| Model failed to load | **503** + `Retry-After` (cooldown) [S12]; or 500 `could not load model` / `grpc service not ready` [S12] | `Transient` | `ModelIncompatible` after a repeated load failure; it will not fix itself |
| Out of memory | **503** `no node has enough free memory for model ...` (scheduler) [S12]; VRAM OOM in the backend log, usually a 500 to the client [S12] | `Transient` | `ModelIncompatible` when the body mentions memory; heuristic |
| Busy | **429** + `Retry-After` [S12] | `RateLimited` → `Transient` | Keep |

**Sources**

All checked 2026-12-18. Markdown sources live in
<https://github.com/mudler/LocalAI/tree/master/docs/content>.

- [S1] <https://localai.io/docs/api/> (`docs/content/api/_index.md`)
- [S2] <https://localai.io/docs/api/api-discovery/>
- [S3] <https://localai.io/docs/administration/authentication/>
- [S4] <https://localai.io/docs/api/api-errors/>
- [S5] <https://localai.io/docs/api/openai-functions/> (`docs/content/api/openai-functions.md`)
- [S6] <https://localai.io/docs/reference/cli-reference/>
- [S7] <https://localai.io/docs/start/install/windows/>
- [S8] <https://github.com/mudler/LocalAI/blob/master/docs/content/models/capabilities/text/text-generation.md>
- [S9] <https://localai.io/docs/reference/system-info/>
- [S10] <https://github.com/mudler/LocalAI/blob/master/README.md> (section "License")
- [S11] <https://github.com/mudler/LocalAI/blob/master/docs/content/models/capabilities/text/constrained_grammars.md>
- [S12] <https://localai.io/docs/reference/runtime-errors/>
- [S13] <https://github.com/mudler/LocalAI/blob/master/docs/content/models/capabilities/vision/gpt-vision.md>
