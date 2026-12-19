# Wiring aai-context

`aai-context` is a domain crate of pure functions over the gateway's neutral
types. It makes no provider, model or storage calls. This note is for the
owners of `aai-runtime` (which builds each request) and `aai-gateway` (which
encodes it).

## Status (v0.1.1)

Wired: `aai-runtime` has a `RequestShaper` hook (`Engine::with_shaper`);
`aai-app` implements it in `src/context_shaping.rs` (policy from the
`context.policy` setting): cargo/git output filters (`cmdout`,
`policy.filter_commands`) before output truncation + `tools_fetch_output`,
compaction with `DigestSummariser`, repeat-result notes through
`ReadTracker`, `select_tools` + `tools_more`, `plan_cache`, and output caps
(`step_caps`: a request that offers tools gets at least the `ToolStep` cap,
8192, so tool-call arguments are not cut; an explicit `max_tokens` wins).
The runtime sends the progress notes as one trailing user message
(`aai_runtime::trailing_progress`), not in the system prompt, so the system
prompt and history stay a stable cache prefix; the shaper puts cache marks
before that message. A reply that stops at `max_tokens` with tool calls has
none of them run (they get an error result asking for the call again). The
gateway owns `CacheCapability` / `BreakpointAt` (re-exported here), takes
`ChatRequest::cache_breakpoints`, encodes Anthropic `cache_control` and
Bedrock Converse `cachePoint` (documented models only), and reports
`Usage::cache_read_tokens` / `cache_write_tokens` (stored in `model_usage`,
migration 0059). Not wired yet: real model output limits in the runtime
(caps use the policy table and the context window only), thinking budgets
(no gateway parameter), a cheap-model summariser, and the savings report
(step 8).

## Where the policy comes from

1. Store a `ContextPolicy` (serde, every field defaulted) as an app setting,
   plus optional `PolicyOverride` JSON per company and per employee.
2. At run start: `let policy = base.resolve(company.as_ref(), employee.as_ref());`
3. Keep one `ReadTracker` and one `SavingsReport` per run (both serde, so
   they can live in the run's checkpoint).

## Per step, in `aai-runtime` (`context::build_request` and `engine.rs`)

In this order, each guarded by its policy flag:

1. **Counter.** `HeuristicCounter` by default. If the provider has a real
   tokenizer or count endpoint, wrap the already-fetched answers in
   `PluggedCounter::new(|text: &str| -> Option<u32> { ... })`.
2. **Tools** (`policy.trim_tools`). Build `ToolEntry` values from the
   employee's allowed tools (groups from the organisation tool ids; mark the
   runtime's `record_progress` and `report_blocker` as `always: true`).
   Build `ToolNeeds` from the task's declared groups and the run's recent
   tool calls. `select_tools(&entries, &needs, policy.max_tools)`; send
   `selection.send` plus `selection.more_tool` if present.
   When the model calls `tools_more` (`MORE_TOOL_NAME`), answer with a short
   tool result, push `resolve_more_request(&entries, &args)` into
   `needs.requested` and rebuild the tool list on the next step. It never
   grants a tool the employee was not already allowed.
3. **Tool outputs** (`policy.truncate_outputs`). When a tool result is
   recorded, keep the full content in the run store as today, and put
   `truncate_output(tool_name, call_id, &content, &policy.output_limits).text`
   in the message (with `policy.filter_commands`,
   `shape_tool_output(tool_name, &args, call_id, &content, &limits).text`,
   which first filters cargo/git output; its note points the model at the
   unfiltered output, offset 0). Add a runtime tool `tools_fetch_output` (`FETCH_TOOL_NAME`,
   arguments `id`, `offset`, optional `max_bytes`) that loads the stored
   output and returns `fetch_slice(&id, &stored, offset, max_bytes).text`. That
   text is already fenced as untrusted data with a paging note after the
   fence; send it as is (do not fence it again, never send `.raw`).
4. **Reads** (`policy.dedupe_reads`). For the file-read tool, call
   `tracker.record(path, range, &bytes, turn)`; on `Unchanged` send
   `outcome.note(path)` instead of the content. Call `tracker.invalidate(path)`
   after any write/patch/delete of that path, and `tracker.forget_before(t)`
   (or `clear()`) after compaction removes the turns notes point to.
5. **History** (`policy.compact_history`). Wrap the transcript as `Entry`
   values: the task statement as `EntryKind::Task`, acceptance criteria as
   `Acceptance`, recorded decisions as `Decision`, anything else to keep as
   `Pinned`, the rest `Turn`. Then
   `plan_compaction(&entries, &policy.compaction(model.context_window), &counter)`.
   If it returns a plan, summarise `plan.summarise` with a cheap model
   (async, your code; `TaskKind::Summarise` caps) or `DigestSummariser`, then
   `apply_compaction(&entries, &plan, &text)`. Persist `compacted.archived`
   if it is not already in the run store: the transcript itself is never
   deleted. The sync `compact(..)` helper does all three with a sync
   `Summariser`.
6. **Caps** (`policy.cap_outputs`). `suggest_caps(kind, &policy.output_caps,
   &model_info, Some(counter.count_request(&req).tokens))` and set
   `req.max_tokens`; pass `thinking_tokens` to the gateway where it has a
   reasoning parameter. An explicit `max_tokens` set by the caller wins.
7. **Cache order** (`policy.prompt_cache`). Last, so it sees the final
   parts: `plan_cache(&CacheInput { system, tools, pinned, history }, cap,
   &counter)`. Build the `ChatRequest` from `plan.system`, `plan.tools` and
   `plan.messages`, and hand `plan.breakpoints` to the gateway.
8. **Savings.** For each technique that changed something, count before and
   after with the same counter and call
   `report.record(Technique::X, before, after, both_counts_exact)`.
   The UI shows `report.by_technique()` as "about N tokens (estimated)"
   unless `report.exact`. Never show a figure not produced this way.

## In `aai-gateway`

- Add a `CacheCapability` (or an equivalent field) to each provider's
  descriptor: Anthropic `ExplicitBreakpoints { max_breakpoints: 4, min_tokens:
  <the provider's documented minimum for the model> }`; OpenAI-compatible
  providers that cache automatically `AutomaticPrefix { .. }`; the rest
  `None`. Take the values from provider documentation, not guesses.
- Accept the breakpoints alongside `ChatRequest` (a new optional field or a
  side parameter) and encode them: for Anthropic, `cache_control:
  {"type": "ephemeral"}` on the last block of the system prompt
  (`BreakpointAt::System`), on the last tool (`Tools`), and on the last
  content block of `messages[index]` (`Message { index }`). Anthropic puts
  tools before system on the wire; both are static, so a `Tools` breakpoint
  becomes the last tool and still closes the whole static prefix.
- Read cached-token counts from usage where the provider reports them, so
  the savings report can later show measured cache hits next to estimates.

## Tool names

`tools_more` and `tools_fetch_output` use underscores because OpenAI- and
Anthropic-style APIs accept only `[A-Za-z0-9_-]` in tool names. Their
organisation ids are `tools.more` and `tools.fetch_output`; both should be
granted to every tool-capable employee, since they only reach tools and
outputs the employee already has.
