# Storage

All durable state is one SQLite database opened through `aai_storage::Db`,
with migrations embedded in the binary. `aai-storage` itself owns only the
pool, the migrations, the event log and key/value settings; each domain crate
keeps its own SQL next to the types it maps.

**Status: Built and tested.** Tests are inline in
[crates/aai-storage/src/](../../crates/aai-storage/src/) (4 tests:
`migrations_apply_to_fresh_file_database`, `foreign_keys_are_enforced`,
`events_roundtrip_newest_first`, `settings_upsert`). PostgreSQL, mentioned in
the root `ARCHITECTURE.md`, is **Planned**: there is no code for it.

## Opening a database

```rust
pub async fn open(path: &Path) -> Result<Self, StorageError>
pub async fn open_in_memory() -> Result<Self, StorageError>
```

| | `Db::open` | `Db::open_in_memory` |
|---|---|---|
| Journal | WAL | default |
| `synchronous` | `NORMAL` | default |
| Foreign keys | on | on |
| Busy timeout | 5 s | default |
| Pool size | 8 connections | **1 connection**, never recycled |

Both run every pending migration before returning. `Db::pool()` exposes the
`sqlx::SqlitePool`; `Db::events()` and `Db::settings()` return the two
cross-cutting stores. The crate re-exports `sqlx` so domain crates use the
same version. Errors are `StorageError` (`Sqlx`, `Migrate`, `Json`, `Io`,
`Corrupt`).

### The single-connection caveat for tests

`open_in_memory` uses one connection because every SQLite in-memory connection
is a separate database. Consequences:

- Queries from concurrent tasks are serialised by the pool. A test passing
  against an in-memory database says nothing about behaviour under the
  eight-connection WAL pool.
- Code that holds a transaction and asks the pool for a second connection
  before committing waits forever in tests, and would not against a file
  database. This follows from the pool settings; no test demonstrates it.
- Where pool behaviour matters, test against a temporary file. Two tests do:
  `migrations_apply_to_fresh_file_database` here, and
  `works_on_a_file_database_with_a_connection_pool` in
  [crates/aai-memory/tests/it/lifecycle.rs](../../crates/aai-memory/tests/it/lifecycle.rs).

## Conventions

| Thing | Convention | Where |
|-------|------------|-------|
| Ids | UUIDv7 as `TEXT`, one Rust type per entity | `typed_id!` in [aai-core/src/id.rs](../../crates/aai-core/src/id.rs) |
| Timestamps | RFC 3339 UTC `TEXT`, microseconds, `Z` suffix | `aai_storage::ts`, `aai_storage::parse_ts` |
| Structured fields | JSON `TEXT` columns owned by a serde type | each repository |
| Enums in columns | The serde snake_case string | each repository |
| Corrupt rows | Reported as `StorageError::Corrupt`, never defaulted | `parse_ts`, id parsing |
| Cross-subsystem references | Newer tables (tools, memory, comms, git, bridge, MCP) hold plain id columns without foreign keys to other subsystems | migration files |

Ids defined in `aai-core`: `CompanyId`, `DepartmentId`, `EmployeeId`,
`ProjectId`, `TaskId`, `AccountId`, `EventId`, `MessageId`, `ChannelId`,
`RunId`, `DeviceId`. Other crates define further ids of the same shape locally.

## SQL safety rule

sqlx 0.9 does not accept a runtime-built `String` as a query. The rule (also in
`CONTRIBUTING.md`):

- A query string assembled at runtime may contain only constants (column
  lists, fixed fragments) and must be wrapped in `sqlx::AssertSqlSafe`.
- Every value is a bound parameter. No value is formatted into SQL.

`AssertSqlSafe` is an assertion by the author, not a check. A reviewer must
confirm that nothing but constants reaches the `format!`. Files using it on
2026-12-17: comms 8, git 5, tasks 5, org 3, app 2, bridge 2, gateway 2,
tools 2, memory 1, runtime 1.

## Event log and settings

- `EventLog::append(&Event)` inserts into `events`; `EventLog::recent(limit)`
  returns newest first (`ORDER BY at DESC, id DESC`), `limit` clamped to
  1..=1000. There is no update or delete method; no trigger prevents either.
- `Settings::get::<T>(key)` / `Settings::set(key, &value)` store JSON under a
  string key with upsert semantics.

## Migrations

Files are in
[crates/aai-storage/migrations/](../../crates/aai-storage/migrations/) and are
embedded at compile time. One number is reserved per crate; see
[../development/CONVENTIONS.md](../development/CONVENTIONS.md). "Committed"
means tracked in git at `738a415`.

| File | Owner | Committed | Adds |
|------|-------|-----------|------|
| `0001_foundation` | core | yes | `settings`, `events`, `companies`, `departments`, `employees`, `projects`, `tasks`, `task_dependencies`, `provider_accounts`, `models`, `model_usage` |
| `0002_org` | aai-org | yes | `updated_at` on `employees` and `departments`, an index, a unique index allowing one active CEO per company |
| `0003_tasks` | aai-tasks | yes | `tasks.status_reason`, indexes |
| `0004_router` | aai-router | yes | `router_model_stats` |
| `0005_conversations` | aai-app | yes | `conversations`, `conversation_messages` |
| `0006_runtime` | aai-runtime | yes | `agent_runs`, `run_messages`, `tool_executions`, `handovers` |
| `0007_tools` | aai-tools | yes | `tool_approvals`, `tool_audit` |
| `0008_memory` | aai-memory | yes | `memories`, `memory_versions`, `memory_vectors`, FTS5 table `memories_fts` with triggers |
| `0009_comms` | aai-comms | yes | `comms_channels`, `comms_members`, `comms_messages`, FTS5 `comms_messages_fts`, `comms_read_state`, `comms_presence`, `comms_inbox`, `comms_summaries`, `notifications` |
| `0010_git` | aai-git | yes | `git_accounts`, `git_repositories`, `git_worktrees`, `git_trace`, `git_issue_watches`, `git_issue_claims` |
| `0011_account_default_model` | aai-gateway | yes | `provider_accounts.default_model` (NULL means automatic) |
| `0012_bridge` | aai-bridge | **no** | `bridge_local_device`, `bridge_peers`, `bridge_resource_history`, `bridge_tasks`, `bridge_leases`, `bridge_held_leases`, `bridge_audit` |
| `0015_tasks_ext` | aai-tasks | **no** | `task_milestones`, `task_custom_statuses`, new columns on `tasks`, `task_status_history`, `task_links`, `task_dependency_overrides`, `task_saved_views`, an index on `events` |
| `0016_mcp` | aai-mcp | **no** | `mcp_servers`, `mcp_launch_approvals`, `mcp_tools`, `mcp_calls`, `mcp_log` |
| `0017_skills` | aai-skills | **no** | `skill_packages`, `skill_package_versions`, `skills`, `skill_assignments`, `skill_usage`, `skill_sources`, `skill_source_packages`, `skill_trusted_publishers`, `skill_audit` |
| `0018_browser` | aai-browser | **no** | `browser_domain_rules`, `browser_cache`, `browser_audit`, `browser_sessions`, `browser_session_queries`, `browser_session_pages`, `browser_sources`, `browser_excerpts` |
| `0127_repository_company` | aai-git | yes | `git_repositories.company_id` and the triggers that keep it: the project's company, else the only company, else empty until the owner chooses |
| `0138_deleted_company_repositories` | aai-app | yes | `git_repositories.owner_chooses_company`: a deleted company's repositories stay empty until the owner chooses, with everything automatic off; opening pull requests by itself also ends when a repository moves to another company |

Numbers `0013` and `0014` have no file. Which crates hold those reservations
could not be determined from the repository.

### Before relying on the migration set

- **Numbering is not delivery order.** `0006`, `0008`, `0009` and `0011` were
  committed before `0007`, and `0005` and `0010` after that; `0012` and
  `0015` to `0018` are still uncommitted. A database created from
  the committed set and later opened by a build that includes the lower
  numbers receives migrations out of order. Whether the embedded migrator
  accepts that on an existing database has not been tested here; the only
  migration test starts from an empty file. Treat existing development
  databases as disposable until it is tested.
- **Uncommitted migrations are part of every build of the working tree**,
  including ones still being edited. Editing a migration that has already been
  applied to a database makes that database fail to open (checksum mismatch).
  `CONTRIBUTING.md` states the rule: an applied migration is never edited.
- `0015_tasks_ext` adds an index to `events`, a table owned by `aai-storage`,
  from the tasks crate's migration.

## Schema coupling worth knowing

`tasks` and `projects` reference `companies`, and `tasks.assignee_id`
references `employees`, by foreign key in `0001_foundation`. `aai-tasks` does
not depend on `aai-org` in Rust, but its tables cannot be populated without
rows that `aai-org` owns. Task tests insert those rows directly
([crates/aai-tasks/tests/common/](../../crates/aai-tasks/tests/common/)).
