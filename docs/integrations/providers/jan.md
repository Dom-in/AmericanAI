# Jan

All facts below were checked on 2026-12-18 against the sources listed at the
end. A bracketed tag such as [S2] names the source. "Not documented" means
the official docs we read do not say; nothing has been filled in from memory.

## Summary

Jan is an open-source (Apache 2.0 [S4]) desktop chat application built on
llama.cpp (and MLX on Apple Silicon) with a built-in **Local API Server**
that exposes OpenAI-compatible endpoints at `http://127.0.0.1:1337/v1`
[S1], [S2], [S4]. The server is started from Jan's settings and serves a
model the user has downloaded or imported into Jan [S1]. Jan is **not** in
AmericanAI's catalogue today; it would be added as an OpenAI-compatible local
kind.

## Authentication (none / optional API key)

- **Optional API key.** If set, "requests must include it in the
  `Authorization: Bearer YOUR_API_KEY` header"; leaving it empty disables
  authentication [S1].
- Missing or incorrect keys return **401** [S1].
- The Anthropic-compatible `/v1/messages` uses `x-api-key` [S2].

## Base URL and endpoints (default port, chat, streaming, models list, embeddings)

| Item | Value | Source |
|------|-------|--------|
| Default host | `127.0.0.1` ("only accessible from your own computer") | [S1] |
| Default port | `1337`; does not fall back to another port if busy | [S1], [S3] |
| URL prefix | `/v1` by default; can be set to `/` | [S1] |
| Base URL | `http://127.0.0.1:1337/v1` | [S1] |
| Chat | `POST /v1/chat/completions` ("Supports streaming, tool calling, and multi-turn conversations") | [S2] |
| Streaming | Supported on chat completions; wire format not separately documented | [S2] |
| Models list | `GET /v1/models` ("models that are loaded or available in Jan") | [S2] |
| Anthropic | `POST /v1/messages` | [S2] |
| Responses | `/v1/responses` "coming soon" (not available) | [S2] |
| Embeddings | Not documented | [S2] |

## OpenAI compatibility (full / partial / none, and the differences)

**Partial.** Only chat completions and the models list are documented on the
OpenAI side [S2]. Request parameters, `stream_options`, `response_format`,
`tool_choice`, usage reporting and error body format are not documented.
CORS is on by default and a "trusted hosts" list restricts which hostnames
may call the server [S1].

## Model discovery (list endpoint and its fields: context length, quantization, capabilities such as tools/vision; how to tell which models are loaded vs merely installed)

- `GET /v1/models` returns `{"object": "list", "data": [{"id": ..., "object": "model"}]}`;
  the example shows no other fields [S2].
- Context length, quantization, tools and vision flags: **not documented** in
  the API response.
- Loaded vs installed: the endpoint lists models "that are loaded or
  available" [S2] without a documented field telling them apart. Jan "uses an
  already-loaded model if one is running" and otherwise loads the configured
  default model when the server starts [S1].

## Capabilities (streaming, tools, vision, JSON/structured output, reasoning, embeddings)

| Capability | Support | Source |
|------------|---------|--------|
| Streaming | Yes | [S2] |
| Tools | Yes (stated, no parameter detail) | [S2] |
| Vision | Not documented for the API | — |
| JSON / structured output | Not documented | — |
| Reasoning | Not documented for the API | — |
| Embeddings | Not documented | — |

## Pricing and free tier (local: no per-token charge; note hardware cost and licence considerations)

No per-token charge for local models. Jan is Apache 2.0 [S4]. Jan can also
route to remote providers configured in the app, but those "do not replace
the local-model startup requirement" of the API server [S1]; whether a
remote-provider model can be reached through the local API (and so incur
that provider's charges) is not documented.

## Rate limits and usage info (token counts in responses; health endpoints)

- Usage fields in responses: not documented.
- No rate limits documented.
- No health endpoint documented; the app shows a "Server Status" indicator
  [S1].
- Slow model loads time out after 600 seconds by default
  ("jan-llama-worker did not report a port within ...") [S3].

## Status page (a health or version endpoint for detecting whether it's running)

None documented. Detect with `GET /v1/models`.

## SDK

No dedicated SDK; the API reference uses OpenAI SDK examples with base URL
`http://127.0.0.1:1337/v1` [S2].

## Integration notes for AmericanAI (auto-detection on default ports without scanning the network; only loopback by default; which adapter to use; the FailureClass mapping for "not running", "model not loaded" and "out of memory")

- **Catalogue:** add a `Jan` kind: `OpenAiChat`, default
  `http://127.0.0.1:1337/v1`, `requires_api_key: false` (the key is optional),
  `local: true`. Port 1337 is not shared with any other runtime in this set.
- **Detection:** `GET http://127.0.0.1:1337/v1/models`. A 200 with
  `object: "list"` → reachable. A **401** means a server is listening with a
  key set [S1]: show "Jan (or another server) needs an API key" rather than
  "not found". There is no fingerprint field that proves the server is Jan;
  label it "OpenAI-compatible server on Jan's port" until the user confirms.
- **Loopback only:** default host is `127.0.0.1` [S1].
- **Adapter:** OpenAI-compatible. Discovery yields ids only, so capabilities
  stay unknown until the owner sets overrides. Treat `usage` as possibly
  absent.

| Situation | What Jan returns | Current classification | Recommended |
|-----------|-----------------|------------------------|-------------|
| Not running / server stopped | TCP connection refused | `Network` → `Transient` | `AccountUnavailable` with a re-probe before reuse |
| Model not loaded / not started | API behaviour not documented; the app shows a model error banner and logs the cause [S3] | depends on status | 404 → `ModelIncompatible` (current) is appropriate if returned |
| Out of memory | Log strings `failed to allocate ... buffer`, `out of memory`, `cudaMalloc` [S3]; HTTP status not documented | 5xx → `Transient` | `ModelIncompatible` when the body mentions memory; heuristic |
| Context exceeded | Log text `request (N tokens) exceeds the available context size (M)` [S3] | 400 → `Fatal` (no needle matches "context size") | Add "context size" to `from_http` needles → `ContextTooLong` |
| Key missing/wrong | **401** [S1] | `Auth` → `AccountUnavailable` | Keep |

**Sources**

All checked 2026-12-18.

- [S1] <https://docs.jan.ai/desktop/api-server> (redirected from <https://www.jan.ai/docs/desktop/api-server>)
- [S2] <https://docs.jan.ai/desktop/api-preference>
- [S3] <https://docs.jan.ai/desktop/troubleshooting>
- [S4] <https://github.com/janhq/jan/blob/main/README.md> (sections "Features" and "License")
