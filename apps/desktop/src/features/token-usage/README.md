# Token use

Shows where tokens go, per company, employee, model and provider, over a chosen period (Today, 7, 30 or 90 days), for all companies or one. The owner's main goal is low token use, so this screen exists to show where tokens are spent and what to change.

The screen is not mounted anywhere yet. It never calls Tauri itself: everything goes through the `TokenUsageApi` prop. Until the adapter answers, only a loading state shows. There is no sample data.

## What it shows

- **Totals**: input, cached input (with the cache-hit rate), output (thinking included), thinking (with its share of output) and known cost. Where only some requests reported cached or thinking tokens, it says "reported by 20 of 42 requests".
- **Suggestions**, computed in `logic.ts` from the returned figures only (thresholds are in `RULES`):
  - an employee's prompts are rarely cached (cache-hit rate under 10%, at least 5 reporting requests and 20K input tokens);
  - thinking tokens are at least 50% of a model's cost (price known, every request priced), or at least 70% of its output when the price is unknown;
  - large tool outputs in a run or task (one output of 20K+ tokens, or tool outputs making up half or more of its input).
- **Breakdown** by company, employee, model or provider: requests, input, cached input and rate, output, thinking, cost. The company grouping is hidden when one company is chosen.
- **Top consumers**: runs and tasks by total tokens, with the largest tool output.
- **Estimated savings** by technique, from the context engine's `SavingsReport`, with an "estimate" badge, "(estimate)" column headings and a "~" before each figure. They are kept apart from the measured figures.

## Honesty rules

- Only usage the adapter returns is shown. No usage in the period gives an empty state, not a zero chart.
- Unknown prices show as "price unknown" and are left out of cost totals, with a note saying how many requests that is.
- A provider that does not report cached (or thinking) tokens gives `cache: null` (or `thinking: null`), shown as "not reported", never 0%. Rates use only the requests that reported.
- No savings report shows a sentence and no figures.

## Files

| File | What it holds |
|---|---|
| `types.ts` | Data types, the PROPOSED `SavingsReport`, and the `TokenUsageApi` adapter interface |
| `logic.ts` | Pure logic: rates, cost wording, grouping, suggestions, savings totals |
| `TokenUsage.tsx` | `TokenUsage` (loads through the adapter) and `TokenUsageBody` (the screen once data is in) |
| `token-usage.css` | Styles, tokens only; reuses `.metric-strip`, `.table`, `.share-bar` |
| `logic.test.ts`, `TokenUsage.test.ts`, `fixtures.test-data.ts` | Tests and their fixtures (never imported by the screen) |

## Wiring steps

1. **Record cached and thinking tokens.** Today `aai_gateway::Usage` and `model_usage` have only `input_tokens` and `output_tokens`. Add:
   - to `Usage` and `UsageRecord`: `cached_input_tokens: Option<u32>`, `thinking_tokens: Option<u32>`, filled per provider (OpenAI `prompt_tokens_details.cached_tokens` and `completion_tokens_details.reasoning_tokens`; Anthropic `cache_read_input_tokens`, added into input so cached stays a part of input; Gemini `cachedContentTokenCount` and `thoughtsTokenCount`). `None` when the provider did not report it, never 0.
   - a migration with three `ALTER TABLE model_usage ADD COLUMN` statements: `cached_input_tokens INTEGER`, `thinking_tokens INTEGER`, `run_id TEXT` (NULL means not reported). `run_id` lets top consumers rank runs; tasks use the existing `task_id`.
   - for large tool outputs: a `tool_output_tokens` and `largest_tool_output_tokens` per run (from the runtime, where tool results are added to the context). Until then return `null` for both: the screen shows "not measured" and makes no tool suggestion.
2. **Add commands** (`src-tauri/src/commands/`, `lib.rs`, `commands.list`, `capabilities/default.json`):
   - `token_usage_report { since, until, companyId }` → `TokenUsageReport`. One SQL pass per grouping over `model_usage` joined to employees (for company and labels) and accounts (for provider kind). Per group: `COUNT(*)`, `SUM(input_tokens)`, `SUM(output_tokens)`, `SUM(cost_usd)`, `SUM(cost_usd IS NULL AND success)` for unknown cost, and for cache: `SUM(cached_input_tokens)`, `SUM(CASE WHEN cached_input_tokens IS NOT NULL THEN input_tokens END)`, `COUNT(cached_input_tokens)`; `cache` is `null` when that count is 0. The same for thinking with `output_tokens`. Model groups carry `price` from the model catalogue (`null` when unknown). `top_consumers`: group by `run_id` and `task_id`, order by total tokens, limit 20.
   - `token_savings_report { since, until, companyId }` → `SavingsReport | null`, from `aai-context` once it exists. Until then the adapter returns `null`.
   - Companies: the existing `companies_list` (map to `{ id, name }`).
   The existing `usage_summary` / `usage_breakdown` (by account, model, employee) can back an interim adapter with `cache: null` and `thinking: null` everywhere, `by_company: []`, `by_provider` derived from accounts and `top_consumers: []`; the screen then shows "not reported" honestly.
3. **Write the adapter** in `lib/api-token-usage.ts`, exporting one module-level `tokenUsageApi: TokenUsageApi` (stable identity), using the typed `call<T>()` wrappers in `lib/api.ts`.
4. **Replace the PROPOSED savings types** in `types.ts` with the real `aai_context::SavingsReport` once it lands, or map it in the adapter (`techniques[].estimated_tokens_saved`, `estimated_usd_saved` or `null`, `method`).
5. **Mount it**, for example at `/token-use` in `app/routes.tsx` with a nav entry in `app/nav.ts`:
   ```tsx
   <TokenUsage api={tokenUsageApi} initialCompanyId={activeCompanyId} />
   ```
