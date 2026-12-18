# GPT4All

All facts below were checked on 2026-12-18 against the sources listed at the
end. A bracketed tag such as [S2] names the source. Where the prose docs are
silent, the official server source code [S2] was read and is cited as such.
"Not documented" means neither says; nothing has been filled in from memory.

## Summary

GPT4All is Nomic's MIT-licensed [S3] desktop chat application. It has an
optional **Local API Server** with a small OpenAI-compatible surface on
`http://localhost:4891/v1` [S1]. The server is minimal: **no streaming, no
tools, no `response_format`** (each is rejected with HTTP 400 by the server
code [S2]). Project activity has slowed: the latest GitHub release is
v3.10.0, published 2025-02-25, and the last push to the repository was
2025-05-27 [S4]. GPT4All is not in AmericanAI's catalogue today.

## Authentication (none / optional API key)

**None.** The docs describe no key [S1]. The server code checks no
`Authorization` header; it returns 401 only when the app's server setting is
off [S2].

## Base URL and endpoints (default port, chat, streaming, models list, embeddings)

| Item | Value | Source |
|------|-------|--------|
| Enable | Settings > Application > Advanced > "Enable Local API Server" | [S1] |
| Default port | `4891` ("API Server Port" setting) | [S1] |
| Bind | "only listens on localhost (127.0.0.1)", HTTP only | [S1] |
| Base URL | `http://localhost:4891/v1` | [S1] |
| Chat | `POST /v1/chat/completions` | [S1] |
| Completions | `POST /v1/completions` | [S1] |
| Models list | `GET /v1/models`, `GET /v1/models/<name>` | [S1] |
| Streaming | **Not supported** (`'stream' is not supported`) | [S2] |
| Embeddings | No endpoint | [S1], [S2] |

## OpenAI compatibility (full / partial / none, and the differences)

**Partial, narrow** (from the server code [S2]):

- Rejected with HTTP 400 and an OpenAI-style `invalid_request_error`:
  `stream: true`, `stream_options`, `stop`, `seed`, `frequency_penalty`,
  `presence_penalty`, `logit_bias`, `logprobs`, `response_format`, `tools`,
  `tool_choice`, `functions`, `function_call`.
- Message `content` must be a string, so content-part arrays (images) and
  assistant messages with `content: null` (tool calls) are not accepted.
- An unknown `model` name falls back to the app's default model instead of
  returning 404; a model that fails to load returns HTTP 500 with no body.
- Responses include LocalDocs `references` when LocalDocs is enabled in the
  UI (it cannot be enabled through the API) [S1].

## Model discovery (list endpoint and its fields: context length, quantization, capabilities such as tools/vision; how to tell which models are loaded vs merely installed)

- `GET /v1/models` returns installed models with `id`, `object`,
  `created: 0`, `owned_by: "humanity"`, `root`, `parent: null` and a
  placeholder `permissions` array [S2].
- Context length, quantization, capabilities: **not reported**.
- Loaded vs installed: not distinguishable; the server loads the requested
  model on each chat request ("this resets the context, regardless of
  whether this model is already loaded") [S2].

## Capabilities (streaming, tools, vision, JSON/structured output, reasoning, embeddings)

| Capability | Support | Source |
|------------|---------|--------|
| Streaming | No (400) | [S2] |
| Tools | No (400) | [S2] |
| Vision | No (content must be a string) | [S2] |
| JSON / structured output | No (`response_format` → 400) | [S2] |
| Reasoning | Not documented | — |
| Embeddings | No API endpoint | [S1], [S2] |

## Pricing and free tier (local: no per-token charge; note hardware cost and licence considerations)

No per-token charge. MIT licence [S3]. Model licences vary.

## Rate limits and usage info (token counts in responses; health endpoints)

- Responses include `usage` with `prompt_tokens` (and completion counts)
  [S2].
- No rate limits; requests are served by the single chat instance.
- No health endpoint.

## Status page (a health or version endpoint for detecting whether it's running)

None. Detect with `GET /v1/models`.

## SDK

No client SDK for the server. The `gpt4all` Python package runs models
in-process and is unrelated to this HTTP integration [S3].

## Integration notes for AmericanAI (auto-detection on default ports without scanning the network; only loopback by default; which adapter to use; the FailureClass mapping for "not running", "model not loaded" and "out of memory")

- **Detection:** `GET http://127.0.0.1:4891/v1/models`. Entries with
  `owned_by: "humanity"` fingerprint GPT4All [S2].
- **Loopback only:** GPT4All itself binds only `127.0.0.1` [S1], [S2].
- **Adapter:** the OpenAI-compatible adapter works **only for non-streaming,
  text-only, tool-free requests**. `chat_stream` will always fail with 400
  because the adapter sends `stream: true` and `stream_options`. If GPT4All is
  added, its descriptor must mark streaming, tools, vision and structured
  output as unsupported so the router never sends those requests, and the
  gateway must fall back to non-streaming `chat`. Given the inactive project,
  a reasonable choice is "Custom (OpenAI-compatible), non-streaming" rather
  than a first-class kind.

| Situation | What GPT4All returns | Current classification | Recommended |
|-----------|---------------------|------------------------|-------------|
| Not running / server disabled | TCP connection refused (app closed); **401** with no body when the server setting is off [S2] | `Network` → `Transient`; 401 → `AccountUnavailable` | `AccountUnavailable` for both |
| Model not installed | Falls back to the default model; no error [S2] | n/a | Validate the model id against `/v1/models` before sending |
| Model failed to load (incl. out of memory) | **500**, empty body [S2] | `Server` → `Transient` | `ModelIncompatible` (the cause cannot be read; retrying the same model rarely helps) |
| Streaming/tools requested | **400** `... is not supported` [S2] | `InvalidRequest` → `Fatal` | `ModelIncompatible` (another provider can serve it) |

**Sources**

All checked 2026-12-18.

- [S1] <https://docs.gpt4all.io/gpt4all_api_server/home.html>
- [S2] <https://github.com/nomic-ai/gpt4all/blob/main/gpt4all-chat/src/server.cpp> (official source code)
- [S3] <https://github.com/nomic-ai/gpt4all> (repository licence: MIT; README)
- [S4] <https://api.github.com/repos/nomic-ai/gpt4all> and <https://api.github.com/repos/nomic-ai/gpt4all/releases/latest> (repository metadata)
