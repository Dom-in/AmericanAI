# Safe auto-detection of local model servers

Design for finding local AI runtimes on the user's own machine. Facts about
each runtime (ports, paths, response shapes) come from the per-runtime pages
in this folder, which cite official sources checked 2026-12-18. This page
describes a design; the code today
([crates/aai-app/src/local.rs](../../../crates/aai-app/src/local.rs),
`AppCore::probe_all_local`) already follows several of these rules, and the
differences are listed at the end.

## Rules

1. **Loopback only.** Probe the literal addresses `127.0.0.1` (and,
   optionally, `[::1]`). Do not resolve the name `localhost`: a hosts-file
   entry could point it elsewhere. Never probe LAN ranges, the machine's
   other interfaces, or any host the user did not type.
2. **Fixed list, no scanning.** Probe only the ports in the table below. No
   port ranges, no "nearby" ports, no retries on other ports.
3. **Short timeouts.** Connect timeout 300 ms, whole request 1500 ms, all
   probes in parallel, so the whole pass finishes in about 1.5 s. A refused
   connection on loopback returns immediately; the timeout only matters for a
   hung process.
4. **Read-only GET requests.** Never POST during detection. No load, unload,
   pull, download, delete or chat call. The chosen GET endpoints are
   documented as side-effect free; llama.cpp states that `/health`, `/props`,
   `/models` and `/metrics` do not wake a sleeping server
   ([llama-cpp.md](llama-cpp.md)).
5. **Never execute anything.** Do not start `ollama`, `lms`, `llama`,
   `llama-server`, `local-ai`, `vllm`, Jan or GPT4All; do not run their CLIs
   (`lms server status`, `llama service status`); do not read process lists,
   registry keys, install folders, or service sockets (llama.cpp's service
   socket grants the whole router API without a key).
6. **Never install anything.** Detection never downloads a runtime, a model,
   or a backend. LocalAI and llama.cpp can download on request; detection
   must not make such requests.
7. **No proxy, no redirects.** Build the probe client with `no_proxy()` and
   a redirect policy of "none": a redirect could send the request off the
   machine.
8. **No credentials.** Do not send stored API keys to a port just because it
   answered: the process on that port may not be the one the key belongs to.
   A 401/403 is reported as "a server is here and wants a key"; the user then
   adds the account and enters the key.
9. **Treat answers as untrusted.** Cap the body (e.g. 1 MiB), require
   `application/json` that parses, and accept only the expected shape. Do not
   render HTML, follow links, or log bodies verbatim.
10. **On demand only.** Run when the user opens the Local AI screen or
    presses "Detect". No background polling loop. After an account exists,
    health checks for that one account are part of normal failover.
11. **Fingerprint before labelling.** Ports 8000 and 8080 are used by many
    unrelated development servers, and 8080 is shared by LocalAI and
    llama.cpp. A port is labelled with a runtime only when its fingerprint
    matches; otherwise "an OpenAI-compatible server" or "an unknown server".
12. **Report, do not act.** Detection returns findings. Adding an account is
    a separate, user-confirmed step (as `probe_local` already does).

## Default ports and probes

| Runtime | Port(s) | First probe (GET) | Fingerprint (what proves it) | Then (models) |
|---------|---------|-------------------|------------------------------|---------------|
| Ollama | 11434 | `/api/version` | JSON with `version` string | `/api/tags` (installed), `/api/ps` (loaded) |
| LM Studio | 1234 | `/api/v1/models` | JSON `models[]` with `loaded_instances` | same response; fall back to `/v1/models` on 404 |
| llama.cpp | **9931** (current default), 8080 (Docker examples, older setups) | `/health` | `{"status":"ok"}`, or 503 with `"type":"unavailable_error"` | `/props` (`build_info`, `model_path`), `/v1/models`; `/models` in router mode |
| LocalAI | 8080 | `/.well-known/localai.json` | JSON with `version` and `endpoints` (public even with auth) | `/readyz`, then `/v1/models` or `/v1/models/capabilities` |
| vLLM | 8000 | `/version` | JSON version info, and `/v1/models` entries with `max_model_len` | `/health`, `/v1/models` |
| Jan | 1337 | `/v1/models` | `object: "list"`; no unique field, so label tentatively | same response; 401 = key set |
| GPT4All | 4891 | `/v1/models` | entries with `owned_by: "humanity"` | same response |

On port 8080, send both the LocalAI and llama.cpp probes; whichever
fingerprint matches wins. If neither matches but `/v1/models` returns an
OpenAI list, show "OpenAI-compatible server on port 8080".

## Outcomes shown to the user

| Probe result | Meaning | Shown as |
|--------------|---------|----------|
| Connection refused | Nothing listening | "Not running" |
| Timeout | Something is listening but not answering | "Not responding" |
| Fingerprint match, 200 | Runtime found | "<Runtime> found, N models (M loaded)" |
| 503 with llama.cpp loading body | Starting up | "<Runtime> is loading a model" |
| 401 / 403 | Auth on | "Found a server that needs an API key" |
| 200 without a matching fingerprint | Unknown server | "Unknown server on port P" (offer Custom) |
| Non-JSON body | Not a model server | not shown |

## Runtimes that bind beyond loopback by default

Detection only connects to loopback, but the user should know when a runtime
they run is reachable from the network:

- **LocalAI** binds `:8080` on all interfaces with no key by default; its
  docs recommend `--address 127.0.0.1:8080 --api-key ...`.
- **vLLM** lists no default host, and `--api-key` does not protect
  `/health`, `/metrics`, `/invocations` and other routes.

Ollama, LM Studio, llama.cpp, Jan and GPT4All bind `127.0.0.1` by default.
See the per-runtime pages for sources.

## Differences from the current code

`local.rs` today already probes concurrently, uses `no_proxy()`, never
POSTs, creates nothing, and reports `shares_default_url_with`. To match this
design:

- Probe `127.0.0.1` rather than the catalogue's `localhost` URLs.
- Shorten timeouts (now 1500 ms connect, 4000 ms total).
- Disable redirects and cap the body size.
- Add fingerprint probes instead of treating any model list as proof
  (currently LocalAI and llama.cpp both probe `localhost:8080/v1/models` and
  cannot tell each other apart).
- Add llama.cpp's port 9931, and Jan (1337) and GPT4All (4891) if those kinds
  are added to the catalogue.
- Report 401/403 as "needs a key" rather than a generic HTTP error.
