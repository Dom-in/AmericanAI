# Wiring aai-researchkit

`aai-researchkit` is a research notebook per task plus seven Low-risk tools
over it. It owns migration `0048_research_notebook.sql` (tables
`research_notebooks`, `research_questions`, `research_sources`,
`research_quotes`, `research_claims`, `research_claim_quotes`). Nothing
outside the crate uses it yet. Four small changes connect it.

## 1. Register the tools (aai-app)

In `AppCore::assemble` (`crates/aai-app/src/lib.rs`), next to the other
`register_*` calls and before the registry is wrapped in an `Arc`:

```rust
// Research notebook: questions, sources, quotes, claims per task.
aai_researchkit::register_research_notebook(&mut registry, &db)?;
```

and add `aai-researchkit.workspace = true` to `crates/aai-app/Cargo.toml`.
`register_research_notebook` returns `ToolError` (converts into `CoreError`)
if an id is already registered. The store only needs the app's `Db`; it
opens no connections of its own.

The notebook a call works on is derived from the run's `ToolContext`:
`task:<task_id>` when the run has a task, otherwise `run:<run_id>`. Make sure
the runtime sets `ToolContext::with_task(..)` (and `with_company(..)`) for
task runs, or a Researcher's notebook will not survive into its next run on
the same task. The model never passes a notebook id.

## 2. Map the role grant to the permission (aai-workforce)

All seven tools require one permission,
`aai_researchkit::perm::RESEARCH_NOTEBOOK` (`"research.notebook"`). They only
write the task's own notebook, so they are `RiskLevel::Low` and run without
approval under every policy except an emergency stop. In `role_permissions`
(`crates/aai-workforce/src/tools.rs`) add:

```rust
"research.notebook" => &["research.notebook"],
```

and grant it wherever `web.search` / `web.fetch` are granted for research
work (the string literal avoids a dependency on this crate).

## 3. The Researcher job profile (aai-jobs)

Tool ids (`aai_researchkit::TOOL_IDS`):

| Tool id | Use |
|---|---|
| `research.add_question` | Plan: 3-8 questions (`text`). Later resolve one: `question` + `status` (`answered` / `unresolvable` with `resolution`). |
| `research.add_source` | After reading a page: URL, title, publisher, `source_type` (`primary` / `official_docs` / `secondary` / `forum`), reliability note, `published_at`, `accessed_at` (default today), `content` (page text, hashed for duplicate detection) or `content_hash`, `dead`. |
| `research.add_quote` | Exact excerpt (<= 1500 chars) + location from a source. Stored as untrusted text. |
| `research.add_claim` | Claim text, `kind` (`fact` needs >= 1 quote; `inference`, `uncertain`), linked quotes, optional question. |
| `research.list` | What is missing: open questions, unsupported claims, unquoted sources, dead/duplicate sources. `detail` shows everything, quotes in `<quote>` blocks. |
| `research.check` | Citation lint of a Markdown draft (see below). |
| `research.export` | Final Markdown with `[1]`-style citations, a Sources list (title, publisher, URL, type, published, accessed) and open questions. Refuses while the lint has errors unless `force`. |

Job profiles list *role grants* (the `aai_org::tools` ids such as
`web.search`), which `role_permissions` in aai-workforce expands into tool
permissions. So the Researcher profile needs one new grant id,
`research.notebook`, which unlocks all seven tools above (section 2 maps it).
`aai_jobs::tools::is_known_tool` currently accepts only
`aai_org::tools::STANDARD` plus the retools ids. Add a module like the
existing `retools` one:

```rust
pub mod researchkit {
    /// Role grant provided by aai-researchkit: the seven research.* notebook tools.
    pub const NOTEBOOK: &str = "research.notebook";
    pub const ALL: &[&str] = &[NOTEBOOK];
}
```

(or add `RESEARCH_NOTEBOOK` to `aai_org::tools::STANDARD` if the owner of
aai-org prefers), then
include it in `is_known_tool` / `known_tools`, and append
`researchkit::NOTEBOOK` to the Researcher's `tools` in
`crates/aai-jobs/src/builtin/researcher.rs` (keeping `WEB_SEARCH`,
`WEB_FETCH`, `BROWSER`, ...). Suggested addition to the Researcher's
working instructions:

> Keep your research in the notebook. Record each question with
> research_add_question, each page you rely on with research_add_source (pass
> the page text as `content`), the exact words you rely on with
> research_add_quote, and every claim with research_add_claim. In the draft,
> cite claims as [C1]. Run research_check until it passes, then deliver the
> output of research_export.

The hire preview will list these tools as withheld until the company's
`allowed_tools` includes them, like any other tool.

## 4. Relation to the toolkit's research session tools

`aai-toolkit`'s `research.start` / `search` / `fetch` / `cite` /
`citations` / `finish` (budgeted browsing sessions) are separate and keep
working. The ids do not collide. A typical run: `research.start` ->
`research.search` / `research.fetch` -> `research.add_source` (+ `content`)
-> `research.add_quote` -> `research.add_claim` -> `research.check` ->
`research.export` -> `research.finish`.

Possible follow-ups (not done, they touch other crates):

- Let `research.add_source` take the content hash from the browser cache
  (`aai_browser` provenance `content_hash`) for a URL the session fetched,
  instead of the model passing `content`.
- Verify a quote is verbatim in the fetched page, as `research.cite` does.

## The citation lint (`research.check`)

| code | severity | when |
|---|---|---|
| `missing_citation` | error | a factual sentence has no `[Cn]` marker |
| `unknown_claim` | error | a marker names a claim not in the notebook |
| `dead_source` | error if every source of the claim is dead, else warning | |
| `misplaced_marker` | warning | `[S2]` or `[4]` instead of `[C2]` |
| `unsupported_claim` | warning | a cited claim links no quotes |
| `secondary_only` | warning | a cited claim rests only on secondary/forum sources |
| `duplicate_source` | warning | a cited source has the same content hash as an earlier one |
| `kind_mismatch` | warning | a sentence labelled `Fact:` cites no fact claim |
| `stale_current` | warning | current/latest/now/today wording backed by a date (in the sentence, or the cited sources' published date, else accessed date) older than `max_age_months` (default 12) |
| `open_question` | warning | a notebook question is still open |

Sentences that are questions, end in `:`, have fewer than four words, or
start with `Opinion:`, `Recommendation:`, `We recommend`, `Note:`,
`Open question:`, `Scope:`, `Question:` or `Out of scope:` need no
citation. Code blocks, headings, table header rows, horizontal rules and the
draft's own Sources/References section are not linted.

## URL normalisation and dedup

`normalise_url`: http(s) only; scheme and host lower-cased; default port,
credentials and fragment removed; tracking parameters removed (`utm_*`,
`pk_*`, `mtm_*`, `fbclid`, `gclid`, `msclkid`, `mc_cid`, `_ga`, `_hs*`, ...;
`ref` is kept because code hosts use it). The notebook holds one source per
normalised URL; recording it again refreshes access date, status and hash.
A source whose content hash (SHA-256 of the whitespace-collapsed page text)
equals an earlier source's is kept with `duplicate_of` set; the export cites
both as the earlier one.

## Safety

- All tool output is `untrusted`, so the registry fences it; stored text is
  also defused against `untrusted_content` and `quote` tags, so an excerpt
  cannot close the fence or fake a `<quote>` block.
- Exported Markdown escapes titles, publishers and questions (no injected
  links, HTML or headings); URLs are autolinks of the normalised URL.
- Per-notebook caps: 200 questions, 500 sources, 2000 quotes, 1000 claims,
  20 quotes per claim; excerpts <= 1500 characters (refused, never cut).
