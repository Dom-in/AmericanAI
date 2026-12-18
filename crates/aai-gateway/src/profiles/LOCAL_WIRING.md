# Wiring `local_detect` into `aai-app/src/local.rs`

`profiles/local_detect.rs` implements
[LOCAL_DETECTION.md](../../../../docs/integrations/providers/LOCAL_DETECTION.md).
`aai-app/src/local.rs` (owned by the aai-app agent) should switch to it as
follows. Nothing here changes `local.rs` by itself.

1. **Detect on request only.** Replace the body of `probe_all_local` with
   `local_detect::detect(&LoopbackClient::new()?)`. Call it only from the
   Local AI screen or a "Detect" button, never from a timer (rule 10).
2. **Drop the per-kind `localhost` probe for detection.** `detect` probes
   `127.0.0.1` on the fixed port list (`local_detect::PLAN`), with 300 ms /
   1500 ms timeouts, no proxy, no redirects, a 1 MiB body cap and no keys.
   Keep `probe_local(kind, Some(url))` for a URL the user typed; it can reuse
   `LoopbackClient`'s settings but must keep accepting non-loopback URLs the
   user entered.
3. **Map findings to the UI** ("Outcomes shown to the user"):
   `NotRunning` → "Not running"; `NotResponding` → "Not responding";
   `Found { runtime, tentative }` → "<Runtime> found, N models (M loaded)"
   (`tentative` → "OpenAI-compatible server on <Runtime>'s port", e.g. Jan);
   `Loading` → "<Runtime> is loading a model"; `NeedsKey` → "Found a server
   that needs an API key"; `OpenAiCompatible` / `Unknown` → offer Custom;
   `NotAModelServer` → hide.
4. **Runtime → ProviderKind.** Ollama, LM Studio, llama.cpp, LocalAI and vLLM
   map to existing kinds. Jan, GPT4All and NIM need catalogue kinds first
   (catalogue owner); until then show them with "Add as Custom
   (OpenAI-compatible)". `shares_default_url_with` is no longer needed for
   detected servers: 8080 and 8000 are fingerprinted (GW-14, GW-34).
5. **Use `Finding::base_url`** as the suggested account URL (Ollama without
   `/v1`, others with it). Adding the account stays a separate,
   user-confirmed step (rule 12). llama.cpp's catalogue default should move
   to port 9931 (llama-cpp.md "Catalogue fix"); that is a catalogue edit.
6. **Gateway dispatch.** When the core owner adds `profile_for`, map the
   local kinds to `profiles::{ollama, lm_studio, llama_cpp, jan, vllm,
   localai, gpt4all}`. LM Studio discovery should call `/api/v1/models`
   and LocalAI `/v1/models/capabilities` so their `parse_models` can read
   loaded state, context and capabilities (GW-21). GPT4All needs the gateway
   to use non-streaming `chat` (GW-20); its `parse_models` marks streaming
   `No` so the router can see it.
