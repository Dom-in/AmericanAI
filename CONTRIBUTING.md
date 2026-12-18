# Contributing

## Build and test

```
powershell -ExecutionPolicy Bypass -File scripts\check.ps1          # everything
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -Quick   # without clippy
```

`scripts/check.ps1` runs, and reports pass/fail for each:

| Step | Command |
|------|---------|
| Format | `cargo fmt --all -- --check` |
| Lint (skipped by `-Quick`) | `cargo clippy --workspace --all-targets -- -D warnings` |
| Rust tests | `cargo test --workspace` (no network or API keys needed) |
| Desktop types | `pnpm typecheck` in `apps/desktop` |
| Desktop tests | `pnpm test` in `apps/desktop` |
| Design tokens | `pnpm lint:tokens` in `apps/desktop` |

Pass `-TargetDir target/agent-<name>` to build in a private directory. The
Tauri command layer (`apps/desktop/src-tauri`) is outside the workspace; run
`cargo test` there separately. The toolchain is pinned in
[rust-toolchain.toml](rust-toolchain.toml). Running the app:
`cd apps/desktop; pnpm install; pnpm tauri dev`. Setup details:
[docs/development/SETUP.md](docs/development/SETUP.md).

## Rules

- **A task is complete only when its acceptance criteria are met and its tests
  pass.** Update [TASKLIST.md](TASKLIST.md) in the same change, naming the
  test file.
- No fake data, simulated successes or placeholder features presented as
  working. Unbuilt areas say so. Do not claim something works unless it has
  been run.
- No hardcoded model lists, prices or rankings. Models are discovered.
- Errors are returned or logged, never swallowed.
- Domain crates do not depend on each other. A cross-domain need is a small
  trait declared in the crate that needs it and implemented in
  **`aai-workforce`** (where the agent stack meets: router, runtime, tasks,
  organisation, tools) or, for wiring that only the running application
  needs, in **`aai-app`** (the composition root). See
  [ARCHITECTURE.md](ARCHITECTURE.md#dependency-rule).
- Keep files focused. Split by responsibility before a file becomes a monolith.
- Every dependency needs a reason. Record significant ones in
  `docs/research/TECHNOLOGY_DECISIONS.md`.
- SQL built at runtime must come only from constants and be wrapped in
  `sqlx::AssertSqlSafe`. Values are always bound parameters.
- Conventions for errors, events, providers and tools:
  [docs/development/CONVENTIONS.md](docs/development/CONVENTIONS.md).

## Migrations

All migrations live in `crates/aai-storage/migrations/` and are embedded in
the binary. Each crate that owns tables has a reserved number, so numbers are
not delivered in order.

- **An applied migration is never edited.** Once a migration has been
  committed, change the schema with a new file. A database that ran the old
  text will never run the new one.
- Use only your crate's reserved number. Ask the lead for a new reservation;
  do not take the next free number.
- A migration only creates or alters your crate's own tables. Do not alter
  tables owned by another crate.
- Until a migration is committed, development databases created from the
  working tree are disposable.

| Number | File | Owner | State (2026-12-18) |
|--------|------|-------|--------------------|
| 0001 | `0001_foundation.sql` | aai-storage (core tables) | Committed |
| 0002 | `0002_org.sql` | aai-org | Committed |
| 0003 | `0003_tasks.sql` | aai-tasks | Committed |
| 0004 | `0004_router.sql` | aai-router | Committed |
| 0005 | `0005_conversations.sql` | aai-app | Committed |
| 0006 | `0006_runtime.sql` | aai-runtime | Committed |
| 0007 | `0007_tools.sql` | aai-tools | Committed |
| 0008 | `0008_memory.sql` | aai-memory | Committed |
| 0009 | `0009_comms.sql` | aai-comms | Committed |
| 0010 | `0010_git.sql` | aai-git | Committed |
| 0011 | `0011_account_default_model.sql` | aai-gateway | Committed |
| 0012 | `0012_bridge.sql` | aai-bridge | File present, not committed |
| 0013 | `0013_testing.sql` | aai-wintest | Committed |
| 0014 | `0014_automation.sql` | aai-automation | File present, not committed |
| 0015 | `0015_tasks_ext.sql` | aai-tasks | Committed |
| 0016 | `0016_mcp.sql` | aai-mcp | File present, not committed |
| 0017 | `0017_skills.sql` | aai-skills | File present, not committed |
| 0018 | `0018_browser.sql` | aai-browser | Committed |
| 0019 | `0019_analytics.sql` | aai-analytics | File present, not committed |
| 0020 | `0020_backup.sql` | aai-backup | File present, not committed |
| 0021 | `0021_security.sql` | aai-security | File present, not committed |
| 0022 | `0022_planner.sql` | aai-planner | File present, not committed |
| 0023 | (none yet) | aai-toolkit | Reserved, no file |

Update this table when a reservation is made or a migration is committed.

## Working in parallel (swarm rules)

Several engineers (mostly AI agents) work in this repository at once,
coordinated by a lead. Background and the problems this has caused:
[docs/development/SWARM.md](docs/development/SWARM.md).

1. **One crate and one migration per engineer.** Edit only the crate (or app
   folder) you were given and your reserved migration. Shared files belong to
   the lead: the root `Cargo.toml`, `aai-core`, root documents, other crates.
   If you need a change there, say so in your report instead of making it.
2. **Private target directory.** Build with
   `--target-dir target/agent-<name>` (or `scripts/check.ps1 -TargetDir ...`)
   so builds do not wait on each other's lock. Build only your crate
   (`-p <crate>`) unless you must build more. Check free disk space first; the
   system drive has filled up before. Delete your directory when done; never
   `cargo clean` a directory you did not create.
3. **The lead reviews, tests and commits.** Engineers do not commit or push.
   The lead reads each report, runs the tests, makes any cross-crate change,
   and commits one subsystem per commit with a message that says what now
   works.
4. Report honestly: what you built, which tests you ran and their result, what
   you did not verify, and what needs a change outside your crate.
