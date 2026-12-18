# Building a release

How to build the Windows installer for the desktop app, and what is not set up
yet. Written 2026-12-18 from `apps/desktop/README.md`,
`apps/desktop/src-tauri/tauri.conf.json` and `apps/desktop/package.json`.

**Not verified:** no installer had been built in this checkout when this was
written (`apps/desktop/src-tauri/target/release/bundle/` did not exist), and
none was built for this document. The steps below are what the configuration
says will happen.

## What gets built

| Setting | Value | Source |
|---------|-------|--------|
| Product name | AmericanAI | `tauri.conf.json` `productName` |
| Version | 0.1.0 (set in three places: `tauri.conf.json`, `apps/desktop/package.json`, root `Cargo.toml` `workspace.package`) | |
| Identifier | `com.americanai.desktop` (also the default data folder under `%APPDATA%`) | `tauri.conf.json` |
| Bundle | NSIS installer only (`bundle.targets = ["nsis"]`) | `tauri.conf.json` |
| Install mode | Per user (`installMode: currentUser`), no administrator rights | `bundle.windows.nsis` |
| WebView2 | Installer downloads the bootstrapper if WebView2 is missing (`downloadBootstrapper`); needs internet on such machines | `bundle.windows.webviewInstallMode` |

Outputs (from `apps/desktop/README.md`):

- `apps/desktop/src-tauri/target/release/americanai.exe`
- `apps/desktop/src-tauri/target/release/bundle/nsis/AmericanAI_<version>_x64-setup.exe`

## Steps

Prerequisites: Windows, the Rust toolchain in `rust-toolchain.toml` (MSVC),
Visual Studio C++ build tools, Node and pnpm. Tauri downloads NSIS on first
bundle if it is not installed.

1. Make sure the working tree builds and passes:
   `powershell -ExecutionPolicy Bypass -File scripts\check.ps1`.
   The desktop crate depends only on `aai-app`, `aai-core`, `aai-gateway` and
   `aai-storage`, but those are path dependencies into the workspace, so
   whatever `aai-app` depends on must compile.
2. Run the command-layer tests: `cd apps/desktop/src-tauri; cargo test`.
3. Bump the version in the three places listed above, together.
4. Build:

   ```
   cd apps/desktop
   pnpm install --frozen-lockfile
   pnpm tauri build
   ```

   `pnpm tauri build` runs `pnpm build` first (`beforeBuildCommand`: type
   check and Vite bundle into `dist/`), then compiles the Rust side in release
   mode and writes the installer.
5. Install the result on a clean Windows user account and check: the app
   starts, the data folder is created, an account can be added (the mock
   provider needs no key), and uninstall works. Record what was checked.

`src-tauri` is excluded from the root workspace and has its own `Cargo.lock`
and `target/`. A release build there needs several GB; check free space on the
drive first.

## Not set up

| Item | State |
|------|-------|
| Code signing | Not set up. No certificate and no `signCommand` or `certificateThumbprint` in `tauri.conf.json`. The installer and exe are unsigned; Windows SmartScreen will warn on download and first run. |
| Auto-update | Not set up. The Tauri updater plugin is not installed, there is no update endpoint and no update signing key. Users must install new versions by hand. |
| CI | Not set up. There is no `.github/` directory and no other CI configuration. Nothing builds or tests on push. |
| Release notes | `CHANGELOG.md` has only an Unreleased section. No tags exist. |
| Dependency audit | No `cargo audit` or `cargo deny` configuration. |
| Data migration on upgrade | Migrations run at start-up against the existing database. Migrations committed out of numeric order (see `CONTRIBUTING.md`) have not been tested as an upgrade path from an older installed version. |
| Backup before upgrade | Not done by the installer. `aai-backup` is in progress and not wired. |

## Proposed CI workflow (not added)

Kept here instead of in `.github/workflows/` so it does not run, and use the
owner's GitHub Actions minutes, until the owner decides to add it. Windows
runners are billed at a higher rate than Linux ones.

```yaml
# .github/workflows/check.yml (proposal)
name: check
on:
  pull_request:
  workflow_dispatch:
jobs:
  check:
    runs-on: windows-latest
    timeout-minutes: 60
    steps:
      - uses: actions/checkout@v4
      - run: rustup show            # installs the toolchain in rust-toolchain.toml
      - uses: Swatinem/rust-cache@v2
      - uses: pnpm/action-setup@v4
      - uses: actions/setup-node@v4
        with:
          node-version: lts/*
          cache: pnpm
          cache-dependency-path: apps/desktop/pnpm-lock.yaml
      - run: pnpm install --frozen-lockfile
        working-directory: apps/desktop
      - run: powershell -ExecutionPolicy Bypass -File scripts/check.ps1
      - run: cargo test
        working-directory: apps/desktop/src-tauri
```

Notes on the proposal:

- Triggered on pull requests and by hand only, not on every push, to limit
  minutes.
- It will fail until every workspace member's source is committed: at
  `4a1bffd` nine members have only a `Cargo.toml`.
- Some `aai-wintest` tests drive a real window through UI Automation; they may
  need a desktop session that hosted runners do not provide. Untested.
- A release job (build, sign, upload the installer) needs a signing
  certificate stored as a secret; not proposed until signing exists.
