# Testing

How the tests are organised, what kinds exist, and what they do and do not
establish.

**Status: describes test files as they existed on 2026-12-17. The author of
this documentation did not execute any test.** An attempt to enumerate tests
with `cargo test -- --list` in a private target directory failed when the disk
filled during compilation. The counts below were obtained by searching source
files for `#[test]` and `#[tokio::test]`; they are counts of test functions
written, not of tests passing. Pass/fail status is the lead's to state after
running them.

## Principles in use

- No test needs the network, an API key or an external service
  (`CONTRIBUTING.md`).
- Each domain crate is tested alone against an in-memory SQLite database
  (`Db::open_in_memory()`), with test doubles for the traits it declares.
- Behaviour at a boundary is tested at that boundary: HTTP against loopback
  servers, process execution against real child processes, files in temporary
  directories.
- Tests are named as sentences stating the property
  (`a_tool_without_its_permission_never_runs`).

## Kinds of test

| Kind | Where | What it is |
|------|-------|------------|
| Unit | `#[cfg(test)]` modules in `src/` | Pure logic: scoring, state tables, parsers, classification |
| Service integration | `crates/<crate>/tests/` | A service against a real (in-memory) database and bus |
| Loopback contract | `aai-gateway/tests/contract.rs`, `aai-git/tests/github_provider.rs` | A local HTTP server imitates the remote API; the real client code runs over real HTTP |
| Scripted model | `aai-runtime/tests/switching.rs`, `aai-workforce/tests/` | A fake or mock model returns a prepared sequence of replies and failures |
| Cross-crate | `aai-workforce/tests/` | Real gateway, router, engine, task service, organisation and tool registry together, with mock providers |
| Real process | `aai-git/tests/local_git.rs`, `aai-mcp/tests/stdio_client.rs`, `aai-wintest/tests/fixture_e2e.rs` | Real `git`, a real MCP test server over stdio, a real fixture window |
| Frontend | `apps/desktop/src/**/*.test.ts(x)` (4 files) | vitest |

### Loopback contract tests

`crates/aai-gateway/tests/contract.rs` starts an axum server on `127.0.0.1`
that answers like an OpenAI-compatible or Anthropic endpoint, points an
account's `base_url` at it, and drives the real adapter. This exercises
request construction, headers, streaming parsing, status-code classification
and `Retry-After` handling. It establishes that the client agrees with the
fixture. It does not establish that the fixture agrees with the vendor. The
same applies to the GitHub provider tests.

### Scripted models

The runtime tests implement `ModelClient` directly with a script. The
workforce tests use `MockProvider` through `Gateway::install_provider`, so the
real gateway health logic and the real router run. Neither tells you how a
real model behaves when given a handover report or a tool refusal.

## Layout and counts by crate

Counted on 2026-12-17. "src" is test functions inside `src/`; "tests" is test
functions under `tests/`. Crates committed at `738a415` first; "in progress"
means the source is not in git.

| Crate | src | tests | Test files |
|-------|-----|-------|------------|
| aai-core | 9 | 0 | inline |
| aai-storage | 4 | 0 | inline |
| aai-gateway | 21 | 12 | `contract.rs` |
| aai-router | 63 | 31 | `routing.rs` 10, `fallback.rs` 15, `streaming.rs` 6 |
| aai-runtime | 3 | 16 | `switching.rs` |
| aai-tasks | 73 | 54 | `lifecycle.rs` 16, `structure.rs` 13, `reporting.rs` 5; uncommitted: `board_claims.rs` 12, `history_time.rs` 8 |
| aai-org | 56 | 39 | `org_service.rs` 19, `recruitment.rs` 14, `templates.rs` 6 |
| aai-memory | 22 | 35 | `tests/it/`: `context` 3, `dedupe` 10, `lifecycle` 7, `maintenance` 3, `search` 9, `transfer` 3 |
| aai-comms | 22 | 68 | `tests/it/`: `channels` 11, `messages` 7, `inbox` 8, `discussion` 4, `guard` 5, `notifications` 6, `mapping` 11, `search` 6, `payloads` 3, `read_state` 3, `summaries` 3, `presence` 1 |
| aai-workforce | 0 | 19 | `failover.rs` 9, `dispatch.rs` 5, `company.rs` 1, `tools.rs` 4 |
| aai-tools | 71 | 35 | `gatekeeper.rs` 22, `fs_tools.rs` 13 |
| aai-app | 23 | 0 | inline |
| aai-git | 72 | 53 | `local_git.rs` 12, `worktrees.rs` 6, `github_provider.rs` 11, `service.rs` 11, `watcher.rs` 13 |
| aai-mcp (in progress) | 62 | 30 | `stdio_client.rs` |
| aai-wintest (in progress) | 68 | 17 | `fixture_e2e.rs` |
| aai-bridge (in progress) | 37 | 0 | inline |
| aai-automation (in progress) | 75 | 0 | inline |
| aai-analytics (in progress) | 70 | 0 | inline |
| aai-browser (in progress) | 54 | 0 | inline |
| aai-skills (in progress) | 58 | 0 | inline, in files `lib.rs` did not yet declare, so not compiled |
| aai-backup (in progress) | 42 | 0 | inline |
| aai-security (in progress) | 18 | 0 | inline |
| desktop shell (`src-tauri`) | 6 | 0 | inline |

In-progress counts change by the hour and include tests in files that may not
be part of the compiled crate yet.

The `aai-comms` and `aai-memory` integration tests are a single test binary
each (`tests/it/main.rs` with modules), which keeps link time down.

## Running

```
cargo test --workspace
cargo test -p aai-runtime --test switching
cargo test -p aai-workforce --test failover -- --nocapture
cargo test -p aai-comms --test it mapping::
cd apps/desktop && pnpm test
```

When several people or agents build at once, give each a private target
directory (`--target-dir target/agent-<name>`) so they do not block on the
build lock; see [SWARM.md](SWARM.md) for the disk cost.

## What the test suite does not cover

- Any live provider, github.com, or third-party MCP server.
- The desktop application end to end: there is no test that launches the app
  and drives the UI. (`aai-wintest` is a library for that purpose, in
  progress, tested against its own fixture.)
- The real Windows Credential Manager (`KeyringStore`); tests use
  `MemorySecretStore`.
- Applying migrations to a database created by an older build.
- Behaviour under the pooled file database, except two tests
  ([../architecture/STORAGE.md](../architecture/STORAGE.md)).
- Event payload agreement between publishers and consumers. The notification
  mapping tests build payloads by hand; no test feeds events from the real
  publishers through the mapper, which is how the mismatches in
  [../architecture/EVENTS.md](../architecture/EVENTS.md) went unnoticed.
- Load, long-running soak, and multi-process access to one database.
- Security testing beyond the properties individual tests assert.

## Writing a test

- Put service-level tests in `tests/`; share fixtures in `tests/common/` (or
  `tests/it/common.rs`).
- Inject time. The router takes a clock and a sleeper; the bridge,
  automation, security and backup crates define clock traits. Do not sleep
  in tests.
- When asserting an event, assert the payload fields a consumer reads, and
  add the kind to [../architecture/EVENTS.md](../architecture/EVENTS.md).
- If the behaviour depends on connection pooling, use a temporary file
  database, not `open_in_memory`.
