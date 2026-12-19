//! A fixture repository shaped like a large mixed-language workspace
//! (Rust workspace, .NET 8, Lua, JS, Python, PowerShell), written for these
//! tests. Paths and wording are invented; only the shape matters.

use std::path::Path;

pub const CONTRIBUTING: &str = r#"# Contributing to Sample

Thanks for helping out.

## Reporting bugs

Use the issue form. Attach the log file.

```powershell
git clone https://example.invalid/sample.git
```

## Branches

- `main` is the latest release.
- `next` collects the coming release. **Open pull requests against `next`.**

Keep one change per pull request, and say how you tested it.

## Build and test

You need Rust 1.89 or newer and the .NET 8 SDK.

```powershell
cargo fmt --all
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace -- --test-threads=1
```

If you change bundled content, also run:

```powershell
cargo run --locked -p sample-cli -- validate content
cargo run --locked -p sample-cli -- conflicts content
```

To install the helper tool:

```sh
cargo install sample-helper
```

## Style

- Rust is formatted with `cargo fmt` and passes clippy with no warnings.
- Bundled UI uses flat colours: no CSS gradients in `content/` (CI checks this).
- Commit messages follow `type(scope): what changed`, for example `fix(client): keep the seat when a friend joins`.

## Licence

Your code is released under the licence of its folder: AGPL-3.0-or-later for `crates/`, `tools/` and `dotnet/`, MIT for `content/` and `sdk/`.
"#;

pub const CI: &str = r#"name: CI

on:
  push:
    branches: [main, next]
  pull_request:

env:
  CARGO_TERM_COLOR: always

jobs:
  node-runtime:
    name: Node runtime
    runs-on: ubuntu-latest
    strategy:
      matrix:
        node: ["22", "26"]
    steps:
      - uses: actions/checkout@v4
      - uses: actions/setup-node@v4
        with:
          node-version: ${{ matrix.node }}
      - name: Node tests
        env:
          SAMPLE_NODE_TESTS: "1"
        run: cargo test --locked -p sample-node

  windows:
    name: Windows workspace
    runs-on: windows-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@0123456789abcdef0123456789abcdef01234567 # stable
        with:
          toolchain: stable
          components: clippy
      - uses: Swatinem/rust-cache@v2
      - uses: actions/setup-dotnet@v4
        with:
          dotnet-version: "8.0.x"
      - name: Build C# runtime
        run: |
          dotnet build dotnet/Runtime -c Release -o target/dotnet
          dotnet build dotnet/Fixture -c Release -o target/dotnet-fixture
      - name: Clippy
        run: cargo clippy --locked --workspace --all-targets -- -D warnings
      - name: Test
        env:
          SAMPLE_CS_TESTS: "1"
        run: cargo test --locked --workspace -- --test-threads=1
      - name: Validate content
        run: |
          cargo run --locked -p sample-cli -- validate content
          cargo run --locked -p sample-cli -- conflicts content
      - name: Only on pushes
        if: github.event_name == 'push'
        run: cargo run --locked -p sample-cli -- publish-check
      - name: No gradients in content/
        shell: pwsh
        run: |
          $hits = Get-ChildItem -Path content -Recurse -File | Select-String -Pattern "gradient\("
          if ($hits) { exit 1 }

  unix:
    name: ${{ matrix.name }}
    strategy:
      matrix:
        include:
          - name: Linux
            os: ubuntu-latest
            target: x86_64-unknown-linux-gnu
          - name: macOS
            os: macos-latest
            target: aarch64-apple-darwin
    runs-on: ${{ matrix.os }}
    steps:
      - uses: actions/checkout@v4
      - name: Test
        env:
          SAMPLE_CS_TESTS: "1"
        run: >-
          cargo test --locked --target ${{ matrix.target }}
          -p sample-server
          -- --test-threads=1
      - name: Docs up to date
        if: runner.os == 'Linux'
        run: sh tools/gen-api.sh --check
"#;

pub const PR_TEMPLATE: &str = "## What this changes\n\n<!-- One or two sentences. -->\n\n## How it was tested\n\n<!-- Unit tests? In the app? -->\n\n## Checklist\n\n- [ ] Targets the `next` branch\n- [ ] `cargo fmt --all` and `cargo clippy --locked --workspace --all-targets -- -D warnings` pass\n- [ ] `cargo test --locked --workspace` passes\n";

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

pub fn package(name: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n")
}

/// Write the fixture repository under `root`.
pub fn write_repo(root: &Path) {
    write(
        root,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\", \"tools/sample-cli\"]\nexclude = [\"crates/skipped\"]\n\n[workspace.package]\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    for c in [
        "crates/sample-proto",
        "crates/sample-server",
        "crates/sample-node",
        "crates/skipped",
        "tools/sample-cli",
    ] {
        write(
            root,
            &format!("{c}/Cargo.toml"),
            &package(c.rsplit('/').next().unwrap()),
        );
        write(root, &format!("{c}/src/lib.rs"), "");
    }
    write(
        root,
        "dotnet/Runtime/Runtime.csproj",
        "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>",
    );
    write(
        root,
        "dotnet/Fixture/Fixture.csproj",
        "<Project><PropertyGroup><TargetFrameworks>net8.0;netstandard2.0</TargetFrameworks></PropertyGroup></Project>",
    );
    write(root, "content/ui/main.lua", "print('hi')\n");
    write(root, "content/ui/hud.lua", "return {}\n");
    write(
        root,
        "content/web/package.json",
        "{\"name\":\"web\",\"engines\":{\"node\":\">=22\"}}",
    );
    write(root, "content/web/pnpm-lock.yaml", "lockfileVersion: 9\n");
    write(
        root,
        "content/LICENSE",
        "MIT License\n\nCopyright (c) Sample\n\nPermission is hereby granted, free of charge...\n",
    );
    write(
        root,
        "LICENSE",
        "                    GNU AFFERO GENERAL PUBLIC LICENSE\n                       Version 3\n",
    );
    write(root, "tools/gen.ps1", "Write-Host hi\n");
    write(root, "tools/gen-api.sh", "#!/bin/sh\n");
    write(root, "tools/stats.py", "print(1)\n");
    write(root, "docker/Dockerfile", "FROM scratch\n");
    write(root, "sdk/README.md", "sdk\n");
    write(root, "node_modules/ignored/package.json", "{}");
    write(root, "CONTRIBUTING.md", CONTRIBUTING);
    write(root, ".github/workflows/ci.yml", CI);
    write(
        root,
        ".github/workflows/release.yml",
        "name: Release\non:\n  release:\n    types: [published]\njobs:\n  x:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo release\n",
    );
    write(root, ".github/workflows/broken.yml", "jobs: [unclosed\n");
    write(root, ".github/pull_request_template.md", PR_TEMPLATE);
    write(
        root,
        ".github/CODEOWNERS",
        "# owners\n* @lead\ncontent/ @ui-team @lead\n",
    );
}

/// History subjects shaped like a project that uses conventional commits.
pub fn subjects() -> Vec<String> {
    [
        "Merge #12: feat(compat): entity natives for client scripts",
        "fix(launcher): tell the player when update checks fail",
        "fix(voice): drop only the frame when a decode panics",
        "test(server): let soak bots join from one address",
        "chore(release): 3.6.0",
        "docs: patch notes",
        "client: serve page files early",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}
