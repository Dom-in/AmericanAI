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

Also run `python tools/check-deps.py` (crate dependency classes, below). CI runs
it; `check.ps1` does not yet.

Pass `-TargetDir target/agent-<name>` to build in a private directory. The
Tauri command layer (`apps/desktop/src-tauri`) is outside the workspace; run
`cargo test` there separately. The toolchain is pinned in
[rust-toolchain.toml](rust-toolchain.toml). Running the app:
`cd apps/desktop; pnpm install; pnpm tauri dev`. Setup details:
[docs/development/SETUP.md](docs/development/SETUP.md).

## Branches and pull requests

- `dev` is the integration branch. `main` holds releases: `dev` is merged
  into `main` for a release.
- Make one branch per change, preferably in its own git worktree, and open a
  small pull request (one feature or one fix) into `dev`.
- CI runs on every pull request into `dev` or `main` and must pass.

## Licence of contributions

AmericanAI is offered under AGPL-3.0-only and under a commercial licence
([LICENSING.md](LICENSING.md)). By opening a pull request you confirm that you
may submit the work, you license it under AGPL-3.0-only, and you allow the
project owner to offer it under other licences too, including commercial ones.
You keep the copyright. Say in the pull request if code comes from somewhere
else, with its source and licence.

## Rules

- **A task is complete only when its acceptance criteria are met and its tests
  pass.** Update [TASKLIST.md](TASKLIST.md) in the same change, naming the
  test file.
- No fake data, simulated successes or placeholder features presented as
  working. Unbuilt areas say so. Do not claim something works unless it has
  been run.
- No hardcoded model lists, prices or rankings. Models are discovered.
- Errors are returned or logged, never swallowed.
- **Every crate has a class** (foundation, domain, tool, adapter,
  composition, app, test) and may depend only on the classes its row allows;
  see [ARCHITECTURE.md](ARCHITECTURE.md#dependency-rule). Domain crates do not
  depend on each other: a cross-domain need is a small trait declared in the
  crate that needs it and implemented in **`aai-workforce`** or, for wiring
  only the running application needs, in **`aai-app`**. A new crate must be
  given a class in ARCHITECTURE.md and in `tools/check-deps.py`, which fails
  on any violation.
- **Tests are required.** New behaviour and every bug fix come with a test
  that fails without the change. Tests need no network or API keys.
- **No hard-coded UI text.** Every user-visible string goes through `t()`
  from `apps/desktop/src/lib/i18n` with a key in each locale file. A guide
  (`docs/i18n/README.md`) is coming.
- **Design tokens only.** Colours, font sizes and durations are defined once
  in `apps/desktop/src/styles/tokens.css`; use the variables.
  `pnpm lint:tokens` fails on hard-coded values.
- Keep files focused. Split by responsibility before a file becomes a monolith.
- Every dependency needs a reason. Record significant ones in
  `docs/research/TECHNOLOGY_DECISIONS.md`.
- SQL built at runtime must come only from constants and be wrapped in
  `sqlx::AssertSqlSafe`. Values are always bound parameters.
- Conventions for errors, events, providers and tools:
  [docs/development/CONVENTIONS.md](docs/development/CONVENTIONS.md).

## Commit messages

One subsystem per commit. The subject says, in plain words, what now works,
with an optional area prefix; no type tags, no trailing full stop. Examples
from the log:

```
Desktop: cache number/date formatters; skip re-rendering old messages while streaming
Gateway: moving an account to another server needs a new key
Untrusted tool output can no longer break out of its fence; MCP approval always binding
```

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
