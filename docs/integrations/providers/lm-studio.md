# LM Studio

All facts below were checked on 2026-12-18 against the sources listed at the
end. A bracketed tag such as [S3] names the source. "Not documented" means
the official docs we read do not say; nothing has been filled in from memory.

## Summary

LM Studio is a closed-source desktop application (Windows, macOS, Linux) for
downloading and running local models with llama.cpp (GGUF) or, on Apple
Silicon, MLX [S1]. It includes a local server with OpenAI-compatible
endpoints under `/v1`, Anthropic-compatible endpoints, and a native REST API
under `/api/v1` (released with LM Studio 0.4.0) [S2], [S3]. The server must be
switched on (Developer tab, "Start server", or `lms server start`) [S4].
AmericanAI's catalogue entry uses the OpenAI-compatible adapter at
`http://localhost:1234/v1`.

## Authentication (none / optional API key)

- **None by default.** "By default, LM Studio does not require authentication
  for API requests." [S5]
- **Optional API token** (LM Studio 0.4.0 or newer), switched on in Developer
  page > Server Settings. The documented example sends
  `Authorization: Bearer $LM_API_TOKEN` [S5]. The status code returned for a
  missing or wrong token is not documented.

## Base URL and endpoints (default port, chat, streaming, models list, embeddings)

| Item | Value | Source |
|------|-------|--------|
| Port | Examples use `1234`; `lms server start` without `--port` "uses the last used port" | [S3], [S6] |
| Bind | `127.0.0.1` by default; `--bind 0.0.0.0` or `LMS_SERVER_HOST` exposes it | [S6] |
| OpenAI-compatible base | `http://localhost:1234/v1` | [S3] |
| Chat | `POST /v1/chat/completions` | [S3] |
| Other OpenAI routes | `POST /v1/responses`, `POST /v1/completions`, `POST /v1/embeddings`, `POST /v1/decisions` | [S3] |
| Streaming | `stream: true` on chat completions; tool calls arrive in chunks | [S7], [S8] |
| Models list (OpenAI) | `GET /v1/models` | [S9] |
| Models list (native) | `GET /api/v1/models` | [S10] |
| Native load / unload | `POST /api/v1/models/load`, `POST /api/v1/models/unload` | [S2] |
| Native chat | `POST /api/v1/chat` | [S2] |
| Legacy native (v0) | `GET /api/v0/models`, `GET /api/v0/models/{model}`, `POST /api/v0/chat/completions`, `POST /api/v0/completions`, `POST /api/v0/embeddings` | [S11] |

## OpenAI compatibility (full / partial / none, and the differences)

**Partial.** Documented chat-completion parameters: `model, top_p, top_k,
messages, temperature, max_tokens, stream, stop, presence_penalty,
frequency_penalty, logit_bias, repeat_penalty, seed` [S7]. Differences and
gaps:

- `top_k` and `repeat_penalty` are LM Studio extensions [S7].
- `stream_options` / `include_usage`, `tool_choice`, `n`, and the error body
  format are not documented [S7], [S8].
- Structured output follows OpenAI's `response_format` with a `json_schema`
  field; "Not all models are capable of structured output, particularly LLMs
  below 7B parameters" [S12]. `json_object` is not mentioned.
- Models without native tool support get "default tool use support" through a
  custom system prompt; "Results will vary by model" [S8].
- `GET /v1/models` "may include all downloaded models when Just-In-Time
  loading is enabled" [S9], so it does not tell loaded from installed.

## Model discovery (list endpoint and its fields: context length, quantization, capabilities such as tools/vision; how to tell which models are loaded vs merely installed)

Use the native `GET /api/v1/models` [S10]. Each entry in `models[]` has:

- `type`: `"llm" | "embedding" | "decision"`
- `loaded_instances`: "List of currently loaded instances of this model"
  (each with `id` and `config`). **Empty array = installed but not loaded.**
- `max_context_length`: maximum supported context in tokens (may be `null`
  for decision models)
- `quantization`: object with `name` and `bits_per_weight`, or `null`
- `size_bytes`
- `capabilities` (absent for embedding and decision models): `vision`,
  `trained_for_tool_use`, optional `reasoning` (`allowed_options`, `default`)

The v0 API reports a `state` field (example `"not-loaded"`) plus
`max_context_length`, `quantization`, `type`, `arch`, `compatibility_type`
[S11]. The OpenAI `GET /v1/models` response fields are not documented [S9].

## Capabilities (streaming, tools, vision, JSON/structured output, reasoning, embeddings)

| Capability | Support | Source |
|------------|---------|--------|
| Streaming | Yes | [S7], [S8] |
| Tools | Yes; native for supported templates, prompt-based fallback otherwise; `trained_for_tool_use` flag per model | [S8], [S10] |
| Vision | Yes, per model (`capabilities.vision`); chat completions accept "text and images" | [S3], [S10] |
| JSON / structured output | `response_format` with `json_schema` (llama.cpp grammar for GGUF, Outlines for MLX) | [S12] |
| Reasoning | Per model (`capabilities.reasoning`) | [S10] |
| Embeddings | Yes (`/v1/embeddings`, `type: "embedding"` models) | [S3], [S10] |

## Pricing and free tier (local: no per-token charge; note hardware cost and licence considerations)

- No per-token charge. Hardware guidance for Windows: AVX2 CPU required on
  x64, 16 GB RAM and 4 GB dedicated VRAM recommended [S13].
- LM Studio is proprietary software under its desktop app terms [S14]. LM
  Studio announced in July 2025 that it is free for use at work as well as at
  home [S15]. Model weights carry their own licences [S1].

## Rate limits and usage info (token counts in responses; health endpoints)

- v0 native responses include `usage` (`prompt_tokens`, `completion_tokens`,
  `total_tokens`) and `stats` (`tokens_per_second`, `time_to_first_token`,
  `generation_time`, `stop_reason`) [S11].
- Usage on `/v1/chat/completions` is not documented [S7]; the adapter must
  tolerate its absence (it already records absent usage as absent).
- No rate limits are documented.
- No HTTP health endpoint is documented; the CLI has `lms server status` [S6].

## Status page (a health or version endpoint for detecting whether it's running)

No documented health or version endpoint. Detect by `GET /api/v1/models`
(native; the `models[]` shape with `loaded_instances` fingerprints LM
Studio) and fall back to `GET /v1/models`.

## SDK

Official `lmstudio-python` and `lmstudio-js` SDKs: [S16], [S17]. Any OpenAI
SDK works against `/v1` [S3].

## Integration notes for AmericanAI (auto-detection on default ports without scanning the network; only loopback by default; which adapter to use; the FailureClass mapping for "not running", "model not loaded" and "out of memory")

- **Detection:** `GET http://127.0.0.1:1234/api/v1/models`. A `models` array
  whose entries have `loaded_instances` identifies LM Studio (0.4.0+). If that
  path 404s, try `GET /v1/models` (older versions). An HTTP 401/403 means a
  server is there with auth on: report "needs API token", do not retry with
  guesses. Port 1234 is only the documented example; LM Studio reuses the last
  port, so offer manual entry.
- **Loopback only:** the default bind is `127.0.0.1` [S6].
- **Adapter:** OpenAI-compatible (`Protocol::OpenAiChat`) for chat. For
  discovery, prefer `/api/v1/models` over `/v1/models`: it gives context
  length, quantization, vision and tool flags, and loaded state, none of which
  `parse_model` can get from `/v1/models` today. Accept an optional bearer
  token (the catalogue says `requires_api_key: false`, which stays correct as
  the default).
- **JIT loading:** on by default; the first request to a model loads it;
  JIT-loaded models have a 60-minute idle TTL; Auto-Evict (on by default)
  keeps at most one JIT-loaded model in memory [S18]. Switching models between
  agents can therefore unload the previous one.

| Situation | What LM Studio returns | Current classification | Recommended |
|-----------|-----------------------|------------------------|-------------|
| Not running / server switched off | TCP connection refused | `Network` → `Transient` | `AccountUnavailable` with a re-probe before reuse |
| Model not loaded | With JIT on (default), loaded automatically [S18]. With JIT off: status not documented | n/a / depends | If a 404 comes back, `ModelIncompatible` (current behaviour) is right |
| Unknown model | Not documented | 404 would map to `ModelIncompatible` | Keep |
| Out of memory | Not documented for the server API | 5xx → `Transient` | `ModelIncompatible` when the body mentions memory; treat as heuristic |
| Token missing/invalid | Status not documented | 401/403 → `AccountUnavailable` | Keep |

**Sources**

All checked 2026-12-18.

- [S1] <https://lmstudio.ai/llms.txt> (LM Studio docs index: "About LM Studio", offline operation)
- [S2] <https://lmstudio.ai/docs/developer/rest>
- [S3] <https://lmstudio.ai/docs/developer/openai-compat>
- [S4] <https://lmstudio.ai/docs/developer/core/server>
- [S5] <https://lmstudio.ai/docs/developer/core/authentication>
- [S6] <https://lmstudio.ai/docs/cli/serve/server-start>
- [S7] <https://lmstudio.ai/docs/developer/openai-compat/chat-completions>
- [S8] <https://lmstudio.ai/docs/developer/openai-compat/tools>
- [S9] <https://lmstudio.ai/docs/developer/openai-compat/models>
- [S10] <https://lmstudio.ai/docs/developer/rest/list>
- [S11] <https://lmstudio.ai/docs/developer/rest/endpoints>
- [S12] <https://lmstudio.ai/docs/developer/openai-compat/structured-output>
- [S13] <https://lmstudio.ai/docs/app/system-requirements>
- [S14] <https://lmstudio.ai/app-terms>
- [S15] <https://lmstudio.ai/blog/free-for-work>
- [S16] <https://lmstudio.ai/docs/python>
- [S17] <https://lmstudio.ai/docs/typescript>
- [S18] <https://lmstudio.ai/docs/developer/core/ttl-and-auto-evict>
