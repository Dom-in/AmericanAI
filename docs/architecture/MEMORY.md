# Memory

`aai-memory` stores what agents and the owner want kept: decisions,
conventions, discoveries, known bugs, failed approaches. Each memory has a
scope that decides who may retrieve it, and the crate assembles a
token-bounded context pack for a given employee and task.

**Status: Built, tested and wired.** Employees write memories with the
`memory.*` tools and get their lessons at the start of a run; the owner edits
them in the employee's profile. The company's documents, the
[Knowledge Base](#knowledge-base), are a separate store in the same crate.
Tests are in [crates/aai-memory/tests/it/](../../crates/aai-memory/tests/it/).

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

## Knowledge Base

Source: [src/knowledge.rs](../../crates/aai-memory/src/knowledge.rs). Documents
and notes the owner writes down for a company, shown on the Knowledge Base
screen. They are not memories: a document is long, is never merged with
another, and has readers instead of a scope.

| Rule | Where |
|------|-------|
| One document belongs to one company and is for the whole company, one department, or named employees | `Audience` |
| An employee reads a document only while they work in that company (not retired, not suspended) and are among its readers. One SQL condition (`may_read!`) decides, in the query itself, for searching and for reading | [store.rs](../../crates/aai-memory/src/knowledge/store.rs) |
| A document whose department or every reader is gone is read by nobody | same condition |
| A document an employee may not read looks to them like one that does not exist | `knowledge.read` |
| Only a signed-in person with `company.update` adds, changes or deletes; every change, and one that fails, is on the audit trail | [aai-app/src/knowledge.rs](../../crates/aai-app/src/knowledge.rs) |
| People with only `company.view` see the documents for the whole company, not the narrower ones | same |
| Text with a recognised credential is refused; a probable one is replaced by `[redacted]` and the person is told | `find_secret`, `redact_probable_counted` |
| Passages are recorded as handed over (`knowledge_handed_over`: names and part numbers, no text) before an employee gets them. Sources are shown from that record; what an answer names is only compared with it | [sources.rs](../../crates/aai-memory/src/knowledge/sources.rs), migration `0137` |
| People without `company.update` get no result of a `knowledge.*` call, nor of a fetch of one, in a run's record or its rewound steps | [in_records.rs](../../crates/aai-app/src/knowledge/in_records.rs) |
| Deleting removes the text, its passages and the search index entry (`secure-delete`) | migration `0119`, `KnowledgeBase::delete` |
| Document text reaches a model only fenced as untrusted content | `aai-tools` `fence_untrusted` |

Limits: 200,000 characters a document, 500 documents a company, 12,000
characters a read. The text is cut into passages of up to 1,500 characters for
search. Search is by words, beginning of word included, not by meaning.

**How employees get it.** With any tool grant an employee holds the baseline
permission `memory.read` and with it `knowledge.search` and `knowledge.read`.
Employees without tools (the first employee of the simple start, for one) and
those who work through another company's app are given up to three passages that
fit the task or message
([handover.rs](../../crates/aai-app/src/knowledge/handover.rs)). Both are asked
to name the document they used.

**Not covered.** Only text files are read; PDF and Word are refused with a
message to paste the text. Someone who has read a document can repeat it. Text
an employee has already used stays in that work's record, and a deleted
document stays in backups made before.

Tests: `aai-memory` `tests/it/knowledge.rs`, `aai-toolkit` `tests/knowledge.rs`,
`aai-app` `tests/knowledge.rs`, `tests/knowledge_sources.rs`, `tests/cli_chat.rs`
and `tests/team_chat_cli.rs`.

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
