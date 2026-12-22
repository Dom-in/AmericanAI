# Ollama

All facts below were checked on 2026-12-18 against the sources listed at the
end. A bracketed tag such as [S3] names the source. "Not documented" means
the official docs we read do not say; nothing has been filled in from memory.

## Summary

Ollama is a local model server (MIT licence [S12]) that runs GGUF models and
exposes a native API under `/api`, an OpenAI-compatible API under `/v1`, and
an Anthropic-compatible Messages API [S1]. It can also proxy "cloud" models
hosted by ollama.com once the user signs in, through the same local server
[S2]. AmericanAI already has a dedicated adapter
(`crates/aai-gateway/src/providers/ollama.rs`): native `/api/tags` and
`/api/show` for discovery, native `/api/chat` for chat (since v0.1.5; see
"Context window").

## Authentication (none / optional API key)

- **None for the local server.** "The local API at `http://localhost:11434`
  does not require authentication." [S2]
- The OpenAI client "requires an API key value, but Ollama ignores it" [S3].
- An API key (`Authorization: Bearer`) is required only for direct cloud
  access at `https://ollama.com/api` and `https://ollama.com/v1` [S2]. Cloud
  models used through the local server rely on `ollama signin`, not a key
  sent by the client [S2].

## Base URL and endpoints (default port, chat, streaming, models list, embeddings)

| Item | Value | Source |
|------|-------|--------|
| Default bind | `127.0.0.1:11434`; changed with `OLLAMA_HOST` | [S7] |
| Native base | `http://localhost:11434/api` | [S1] |
| OpenAI-compatible base | `http://localhost:11434/v1` | [S1] |
| Chat (native) | `POST /api/chat` | [S1] |
| Chat (OpenAI) | `POST /v1/chat/completions` | [S3] |
| Responses (OpenAI) | `POST /v1/responses` | [S3] |
| Streaming (native) | NDJSON (`application/x-ndjson`); final chunk has `done: true` | [S5] |
| Streaming (OpenAI / Anthropic) | Server-sent events (`text/event-stream`) | [S5] |
| Models list (native) | `GET /api/tags` (installed models) | [S8] |
| Loaded models | `GET /api/ps` (models in memory) | [S9] |
| Model details | `POST /api/show` | [S10] |
| Models list (OpenAI) | `GET /v1/models`, `GET /v1/models/{model}` | [S3] |
| Embeddings (OpenAI) | `POST /v1/embeddings` | [S3] |
| Version | `GET /api/version` | [S11] |

## OpenAI compatibility (full / partial / none, and the differences)

**Partial.** "Ollama supports a subset of the OpenAI API." [S3] For
`/v1/chat/completions` [S3]:

- Supported: streaming, JSON mode, vision, tools, `response_format`,
  `stream_options.include_usage`, `seed`, `stop`, `temperature`, `top_p`,
  `max_tokens`, `max_completion_tokens`, `reasoning_effort` / `reasoning.effort`.
- Not supported: `tool_choice`, `logit_bias`, `user`, `n`, logprobs.
- Images: base64 supported; image URLs **not** supported.
- `/v1/models`: `created` is the last-modified time; `owned_by` is the Ollama
  username, default `"library"`. No context length or capabilities are
  returned there.
- Errors from `/v1` are structured (`error.message`, `error.type`), but errors
  raised by the local cloud proxy before compatibility handling can be a bare
  `{"error": "..."}` string; "Handle both formats in your client." [S4]

## Model discovery (list endpoint and its fields: context length, quantization, capabilities such as tools/vision; how to tell which models are loaded vs merely installed)

- **Installed:** `GET /api/tags` returns `models[]` with `name`, `model`,
  `modified_at`, `size` (bytes on disk), `digest`, and `details` (`format`,
  `family`, `families`, `parameter_size`, `quantization_level`). Cloud entries
  also carry `remote_model` and `remote_host` [S8].
- **Loaded:** `GET /api/ps` lists "models currently loaded into memory" with
  `size`, `size_vram`, `expires_at` and `context_length` (the context the
  running instance was loaded with) [S9]. Installed-but-not-loaded = present in
  `/api/tags`, absent from `/api/ps`.
- **Capabilities and trained context:** `POST /api/show` returns
  `capabilities` (e.g. `completion`, `thinking`, `vision`; the adapter also
  reads `tools` and `embedding`), `thinking` (allowed values and default),
  `details.quantization_level`, and `model_info` with
  `<arch>.context_length` (trained maximum) [S10].
- Default runtime context is **4096 tokens** unless `OLLAMA_CONTEXT_LENGTH`
  or `num_ctx` is set [S7]. The `/api/show` context length is therefore an
  upper bound, not what a request will actually get.

## Capabilities (streaming, tools, vision, JSON/structured output, reasoning, embeddings)

| Capability | Support | Source |
|------------|---------|--------|
| Streaming | Yes (NDJSON native, SSE on `/v1`) | [S5], [S3] |
| Tools | Yes, per model (`tools` in `/api/show` capabilities); no `tool_choice` on `/v1` | [S3], [S13] |
| Vision | Yes, per model; base64 only on `/v1` | [S3] |
| JSON / structured output | JSON mode and `response_format` on `/v1`; native `format` accepts `"json"` or a JSON schema | [S3], [S14] |
| Reasoning | Yes, per model (`thinking` capability; `reasoning_effort` on `/v1`) | [S3], [S10] |
| Embeddings | Yes (`/v1/embeddings`) | [S3] |

## Pricing and free tier (local: no per-token charge; note hardware cost and licence considerations)

- Local models: no per-token charge. Cost is the user's hardware and
  electricity.
- **Cloud models through the local server are not free:** the error list
  includes `402 Payment Required` ("model requires paid usage, required usage
  credits are depleted") [S4], and `/api/tags` can list remote models
  (`remote_model`, `remote_host`) [S8]. AmericanAI's adapter currently prices
  every `/api/tags` entry at zero; entries with `remote_model` set should not
  be priced as local.
- Ollama itself is MIT-licensed [S12]. Each model has its own licence,
  returned in `license` / `licenses` by `/api/show` [S10].

## Rate limits and usage info (token counts in responses; health endpoints)

- Native responses carry `prompt_eval_count` (input tokens),
  `prompt_eval_cached_count`, `eval_count` (output tokens) and nanosecond
  durations; when streaming they are in the final `done: true` chunk [S6].
- `/v1/chat/completions` supports `stream_options.include_usage` [S3].
- No per-key rate limits locally. When the request queue is full the server
  returns **503**; queue size is `OLLAMA_MAX_QUEUE` (default 512) [S4], [S7].
- A cancelled request can return the nonstandard status **499** [S4].

## Status page (a health or version endpoint for detecting whether it's running)

No hosted status page applies to a local server. Detection endpoint:
`GET /api/version` returns `{"version": "<x.y.z>"}` [S11].

## SDK

Official Python and JavaScript libraries are linked from the API
introduction [S1]: <https://github.com/ollama/ollama-python>,
<https://github.com/ollama/ollama-js>. Any OpenAI SDK works against `/v1` [S3].
AmericanAI needs neither: it uses its own Rust adapter.

## Integration notes for AmericanAI (auto-detection on default ports without scanning the network; only loopback by default; which adapter to use; the FailureClass mapping for "not running", "model not loaded" and "out of memory")

- **Detection:** `GET http://127.0.0.1:11434/api/version`; a JSON body with a
  `version` string identifies Ollama. Then `GET /api/tags` for models and
  `GET /api/ps` for which are loaded. See [LOCAL_DETECTION.md](LOCAL_DETECTION.md).
- **Loopback only:** Ollama binds `127.0.0.1` by default [S7]; probe only
  that address. A user who set `OLLAMA_HOST=0.0.0.0` can still enter a remote
  URL by hand.
- **Adapter:** keep `Protocol::Ollama` (existing `OllamaProvider`). Gaps worth
  closing: show loaded state from `/api/ps`; do not price `remote_model`
  entries as local.
- **Model loading:** Ollama loads a model on first request and keeps it for
  5 minutes by default (`keep_alive`, `OLLAMA_KEEP_ALIVE`) [S7]. If memory is
  short while other models are loaded, new requests are queued until older
  models unload [S7].

| Situation | What Ollama returns | Current classification in `aai-gateway` | Recommended |
|-----------|--------------------|------------------------------------------|-------------|
| Not running | TCP connection refused (no HTTP) | `Network` → `Transient` | `AccountUnavailable` for a loopback account, with a re-probe of `/api/version` before reuse; backing off and retrying a stopped local server wastes the request |
| Model not installed / unknown | **404** "model doesn't exist" [S4] | `ModelNotFound` → `ModelIncompatible` | Keep |
| Model not loaded | Loaded automatically on request [S7]; no error | n/a | n/a (expect first-token latency) |
| Queue full | **503** [S4] | `Server` → `Transient` | Keep |
| Out of memory | Not documented as a distinct status. Generic errors are `500` with `{"error": "..."}` [S4]; mid-stream errors arrive as an `{"error": ...}` line on a 200 stream [S4] | `Server` → `Transient` | `ModelIncompatible` when the body mentions memory (a smaller model may fit; retrying the same one will not). Text match is a heuristic: the exact message is not documented |
| Cloud model without credit | **402** [S4] | `QuotaExhausted` → `AccountUnavailable` | Keep |
| Tools sent to a model without them | **400** `"<model>" does not support tools` (capability check before the model loads) [S15] | `Unsupported` (`no_tool_support`) → `ModelIncompatible` | Keep. Before 2026-12-22 it was `InvalidRequest` → `Fatal`, which failed the work instead of trying another model |
| Tool call the model wrote cannot be read | **500** with the parser's error, e.g. `XML syntax error on line 1: ...` (Qwen 3.5 / Qwen3-Coder) or `failed to parse JSON: ...` (Qwen 3); only when tools were sent, without tools the text goes back as content [S15] | `Unsupported` (`tool_call_unreadable`) → `ModelIncompatible` | Heuristic text match (see "Tool use errors"). Not counted against the account's health; the same model is asked again a few times, then the work waits with this reason |

### Tool use errors

Small local models (for example 4B) often write tool calls that are not valid
JSON or XML. Ollama's model-specific parsers then fail the request with HTTP
500 and the parser's own message, but only when the request carried tools; a
chat without tools gets the same text back as content [S15]. This is why such
a model chats normally but fails in work, which always sends tools. The
messages are not documented, so the adapter matches `tool call`, `failed to
parse json`, `empty function name` and `xml syntax error` in a 5xx body.

### Context window

Ollama loads a model with its default runtime context (4096 tokens [S7];
newer versions pick 4k/32k/256k from the graphics memory, `OLLAMA_CONTEXT_LENGTH`
in `envconfig/config.go` [S15]) and cuts a longer prompt without an error.
`/v1` takes no `num_ctx` [S3] (its request builds options only from `stop`,
`max_tokens`, `temperature`, `seed`, the penalties and `top_p`,
`openai/openai.go` [S15]), so the adapter uses the native `POST /api/chat`
[S16] and sends `options.num_ctx` with every request, chat and work alike.

- The window is fixed per model, so Ollama does not reload the model between
  requests (a different `num_ctx` reloads it [S7]).
- Default: 16384 tokens (`DEFAULT_CONTEXT`), or the trained maximum from
  `/api/show` if that is smaller. The router plans with the same number
  (`Gateway::models` gives every Ollama model the window it is sent in, also
  models found by an earlier version), so a longer prompt is shortened by our
  own context manager, not cut by Ollama.
- The owner can raise or lower it: **AI Models → the model → Edit details →
  Context window (tokens)**. It is capped by the trained maximum (kept in the model's
  details as `context_length`). A larger window needs more memory; if the
  model no longer fits, Ollama answers with a memory error.
- The native request keeps what `/v1` sent: tools (arguments as an object,
  tool results with `tool_name`), images (base64), `format` for a JSON schema,
  `think` for the effort level, `num_predict` and `temperature` in `options`.
  Thinking text is not part of the answer. Streams are NDJSON; an
  `{"error": ...}` line is classified like an HTTP error, and a stream that
  ends before `"done": true` fails.

**Sources**

All checked 2026-12-18.

- [S1] <https://docs.ollama.com/api>
- [S2] <https://docs.ollama.com/api/authentication>
- [S3] <https://docs.ollama.com/api/openai-compatibility>
- [S4] <https://docs.ollama.com/api/errors>
- [S5] <https://docs.ollama.com/api/errors> (section "Streaming errors")
- [S6] <https://docs.ollama.com/api/usage>
- [S7] <https://docs.ollama.com/faq>
- [S8] <https://docs.ollama.com/api/tags>
- [S9] <https://docs.ollama.com/api/ps>
- [S10] <https://docs.ollama.com/api-reference/show-model-details>
- [S11] <https://docs.ollama.com/api-reference/get-version>
- [S12] <https://github.com/ollama/ollama/blob/main/LICENSE>
- [S13] <https://docs.ollama.com/capabilities/tool-calling>
- [S14] <https://docs.ollama.com/capabilities/structured-outputs>
- [S15] Ollama source, checked 2026-12-22: `server/routes.go` (`ChatHandler`,
  `scheduleError`), `server/images.go` (`CheckCapabilities`),
  `model/parsers/qwen3.go`, `model/parsers/qwen3coder.go`, `middleware/openai.go`
  at <https://github.com/ollama/ollama>; for the context window also
  `api/types.go` (`ChatRequest`, `Message`, `ToolCall`, `ChatResponse`),
  `openai/openai.go` and `envconfig/config.go`
- [S16] <https://docs.ollama.com/api/chat>
