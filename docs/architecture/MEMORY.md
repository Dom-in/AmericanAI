# Memory

`aai-memory` stores what agents and the owner want kept: decisions,
conventions, discoveries, known bugs, failed approaches. Each memory has a
scope that decides who may retrieve it, and the crate assembles a
token-bounded context pack for a given employee and task.

**Status: Built and tested; not wired.** Tests are in
[crates/aai-memory/tests/it/](../../crates/aai-memory/tests/it/): `context.rs`
(3), `dedupe.rs` (10), `lifecycle.rs` (7), `maintenance.rs` (3), `search.rs`
(9), `transfer.rs` (3). Nothing outside this crate calls it: the agent runtime
does not read or write memory, and the desktop's Knowledge Base screen is a
placeholder.

## Model

Source: [src/model.rs](../../crates/aai-memory/src/model.rs).

| Type | Notes |
|------|-------|
| `Scope` | `Employee(id)`, `Department(id)`, `Company(id)`, `Project(id)`, `Task(id)`, `Shared`. Serialised as `{level, id}` |
| `Kind` | `Decision`, `Research`, `Discovery`, `Convention`, `Instruction`, `KnownBug`, `Solution`, `FailedApproach`, `Skill`, `TaskOutcome`, `Architecture`, `Documentation`, `Fact` and others; see the enum |
| `Memory` | Title, content, scope, kind, importance, source, timestamps, access counters, optional expiry, superseded-by link |

Tables: `memories`, `memory_versions` (prior content on every edit or merge),
`memory_vectors`, and the FTS5 index `memories_fts` (migration `0008`).

## Public API

`MemoryService::new(db)`, with builder methods `with_events`, `with_embedder`,
`without_embedder`, `with_summariser`, `with_config`
([src/service.rs](../../crates/aai-memory/src/service.rs)).

| Area | Methods |
|------|---------|
| Write | `remember` -> `RememberOutcome::{Created, Duplicate, Merged}`, `update`, `supersede`, `restore` |
| Erase | `forget`, `forget_scope` |
| Read | `get`, `history`, `list`, `search(Query)` -> `SearchResults`, `context_for(ContextRequest)` -> `ContextPack` |
| Maintenance | `expire_due`, `decay_unused`, `consolidate`, `purge_superseded`, `reindex`, `prune_vectors` |
| Transfer | `export`, `export_all`, `import` |

### Search

Hybrid: FTS5 keyword match combined with vector similarity, then ranked. Each
result carries a `ScoreBreakdown`, and `SearchResults` reports a
`SemanticStatus` saying whether the vector half ran.

| Weights ([src/config.rs](../../crates/aai-memory/src/config.rs)) | keyword | semantic | importance | recency | frequency | scope |
|---------|---------|----------|------------|---------|-----------|-------|
| `RankWeights::SEARCH` | 0.40 | 0.20 | 0.15 | 0.10 | 0.05 | 0.10 |
| `RankWeights::CONTEXT` | 0.30 | 0.15 | 0.15 | 0.05 | 0.05 | 0.30 |

**The default embedder is not semantic.** `HashingEmbedder`
([src/embed.rs](../../crates/aai-memory/src/embed.rs), 384 dimensions) hashes
word features. It finds overlapping vocabulary, not meaning. Real semantic
search needs an `Embedder` implementation backed by an embedding model, which
does not exist in the repository. Vectors from different embedders are never
compared (`vectors_from_a_different_embedder_are_never_compared`).

### Context assembly

`context_for(ContextRequest { employee, department, company, project, task,
query, token_budget })` gathers memories from every scope the request names,
puts instructions first, orders by scope closeness, removes duplicates across
scopes, cites sources, and stops at the token budget. The request must name at
least one scope.

### Storage policy

`remember` refuses content that is trivial, chat filler, oversized, or that
looks like a credential (`find_secret` in
[src/policy.rs](../../crates/aai-memory/src/policy.rs)). Near-duplicates in
the same scope and kind are merged or counted instead of stored twice
(`near_duplicate_jaccard` default 0.8).

## Invariants and tests

| Invariant | Test |
|-----------|------|
| One employee's personal memory is never returned to another | `search.rs`: `personal_memory_never_leaks_to_another_employee` |
| Project memories do not cross projects | `search.rs`: `project_memories_do_not_leak_across_projects` |
| Credentials are not stored | `dedupe.rs`: `credentials_never_enter_memory` |
| Editing keeps the prior version | `lifecycle.rs`: `editing_keeps_the_prior_version` |
| `forget` erases the row, index entry, vectors and history | `lifecycle.rs`: `forget_erases_row_index_vectors_and_history` |
| The context pack never exceeds its token budget | `context.rs`: `context_never_exceeds_the_token_budget` |
| Query text is treated as plain text, not FTS syntax | `search.rs`: `hostile_query_text_is_plain_text` |
| An embedder failure degrades to keyword search and says so | `search.rs`: `embedder_failure_degrades_to_keyword_search_and_is_reported` |
| Merging a reworded near-duplicate loses nothing | `dedupe.rs`: `merging_a_reworded_near_duplicate_loses_nothing` |
| Works with a pooled file database | `lifecycle.rs`: `works_on_a_file_database_with_a_connection_pool` |

## Known gaps

- Not connected to the runtime: no memory is injected into an agent's prompt
  and nothing an agent learns is saved.
- Scope isolation is enforced by the queries this crate builds from the
  caller's stated identity. The caller is trusted to state it truthfully;
  there is no authentication below the service.
- `find_secret` is pattern matching. It will miss credentials that do not look
  like known formats.
- Publishes no events, so memory changes do not appear in the activity log.
- The default summariser (`DeterministicSummariser`) merges texts sentence by
  sentence, dropping sentences whose words are already present; it does not
  use a model.
- Token budgets use an estimate, not a tokenizer.
- Content is stored unencrypted in the SQLite file.
