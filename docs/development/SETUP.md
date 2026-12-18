# Development setup

How to build and test AmericanAI from source on Windows: the tools needed,
the versions in use on the development machine, and the commands.

**Status: describes the repository as of 2026-12-17.** The commands are those
in [CONTRIBUTING.md](../../CONTRIBUTING.md) and
[apps/desktop/README.md](../../apps/desktop/README.md). While writing this
document only `cargo test ... -- --list` was attempted, and it failed because
the disk filled up; nothing here was re-verified by a full build. There is no
CI configuration in the repository.

## Requirements

| Tool | Version on the development machine | Pinned in the repository? |
|------|-------------------------------------|---------------------------|
| Rust (`rustc`, `cargo`) | 1.100.1, `x86_64-pc-windows-msvc` | **Yes.** [rust-toolchain.toml](../../rust-toolchain.toml) pins 1.100.1 with rustfmt, clippy and the MSVC target; rustup installs it on first use. The workspace uses edition 2024 and resolver 3 |
| MSVC build tools (linker) | installed with Visual Studio Build Tools | no |
| Node.js | v26.13.0 | no |
| pnpm | 12.16.1 | no |
| WebView2 runtime | required by Tauri 2; present on current Windows 11 | no |
| git | needed by the `aai-git` tests | no |

Main library versions, from [Cargo.toml](../../Cargo.toml) and
[apps/desktop/package.json](../../apps/desktop/package.json): tokio 1.54,
sqlx 0.9 (SQLite, bundled), reqwest 0.13 (rustls), uuid 1.29, chrono 0.4,
thiserror 2; Tauri 2, React 19.3, TypeScript 7, Vite 8, vitest 5.

No API keys, network access or external services are needed to build or run
the tests.

## Layout

```
Cargo.toml            workspace (22 member crates)
crates/               backend crates
apps/desktop/         React frontend
apps/desktop/src-tauri/   Tauri shell; excluded from the workspace, own Cargo.lock and target/
docs/                 documentation
tools/progress-monitor/   build progress window (PowerShell)
```

## Backend

```
cargo test --workspace                       # all backend tests
cargo test -p aai-gateway                    # one crate
cargo clippy --workspace -- -D warnings
cargo fmt --all
```

Notes:

- `[profile.dev.package."*"] opt-level = 1` is set, so dependencies are
  compiled with light optimisation in debug builds.
- A debug `target/` for the workspace was about 7 GB on the development
  machine, and each extra `--target-dir` between 0.5 and 2 GB. Check free
  disk space first; a full disk shows up as linker errors (`LNK1140`,
  `LNK1108`) and "os error 112".
- In-progress crates are workspace members. `cargo test --workspace` fails if
  any one of them does not compile at that moment. Use `-p` to test one crate.
- The `aai-git` tests need `git` on `PATH`. The `aai-wintest` end-to-end tests
  launch a fixture window on the desktop.

## Desktop application

```
cd apps/desktop
pnpm install
pnpm tauri dev        # run with hot reload
pnpm tauri build      # release executable and NSIS installer
pnpm typecheck        # tsc --noEmit
pnpm test             # vitest run
pnpm lint:tokens      # design-token check (scripts/check-tokens.mjs)
cd src-tauri && cargo test    # shell tests
```

The Tauri crate depends on `aai-app` by path and is built separately from the
workspace.

## Runtime locations

| What | Where |
|------|-------|
| Data directory | `%APPDATA%\com.americanai.desktop`, or the value of `AMERICANAI_DATA_DIR` |
| Database | `americanai.db` in the data directory (plus `-wal` and `-shm` files) |
| Logs | `logs\americanai.<date>.log` in the data directory; 14 files kept |
| Log level | environment variable `AAI_LOG` |
| API keys | Windows Credential Manager, entries under `AmericanAI` |

To develop without touching real data, set `AMERICANAI_DATA_DIR` to a scratch
folder. To try the application without any provider account, add the offline
mock provider in AI Accounts; its replies are scripted text.

Development databases should be treated as disposable while migrations are
being added out of numeric order; see
[../architecture/STORAGE.md](../architecture/STORAGE.md).

## Known issues for a fresh checkout

- At commit `738a415` nine workspace members have only their `Cargo.toml` in
  git (bridge, mcp, skills, automation, wintest, browser, analytics, security,
  backup); their sources are untracked. A clean checkout is therefore not
  expected to build. Building requires the working tree as it exists on the
  development machine. (Determined from `git ls-files`; a clean checkout was
  not tried.)
- The progress file notes a plan to move the project folder to another
  drive. Absolute paths in older notes may become stale; links in these
  documents are relative.
