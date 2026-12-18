# aai-codeindex

Fast, bounded code navigation for AI employees working on large
multi-language worktrees (for example a Rust workspace with Lua/FiveM
resources, C# services, JS/TS front-ends, Python and PowerShell scripts).
Instead of reading whole files, an employee asks for a repo map, finds
symbols, outlines a file and reads only the lines it needs.

## What it provides

| Piece | Entry point | Notes |
|---|---|---|
| Incremental indexer | `CodeIndex::open(root, cache_dir, IndexOptions)` | One JSON file per worktree in a cache directory the caller passes. No database, no migration. |
| Symbol extractors | `extract(Lang, text)` | Line-based patterns, **approximate** (see below). |
| Repo map | `build_repo_map(root, &index, RepoMapOptions)`, `fence_map` | Size-capped (12 KiB by default); fenced as untrusted for prompts. |
| Queries | `search_symbols`, `grep` | Ranked symbol search with filters; bounded regex grep with context. |
| Tools | `register_code_tools(registry, roots, cache_dir)` | `code.map`, `code.symbols`, `code.outline`, `code.grep`, `code.read_range`. |

## Indexing

* **Walk:** sorted, never follows symlinks or junctions, never enters
  `.git/`, `target/` or `node_modules/`. `.gitignore` files are honoured at
  every level (negation, anchoring, `**`, character classes), plus
  `.git/info/exclude`. A file inside an ignored directory cannot be
  re-included, as in git. The global `core.excludesFile` is not read.
* **Skipped:** binary and asset files by extension (images, archives, fonts,
  executables, GTA V stream assets such as `.ytd`/`.ydr`/`.yft`) and by
  content (a NUL byte in the first 8 KiB); sensitive files on the
  `aai_tools` deny list (`.env`, keys, credentials); files over
  `max_file_bytes` (1 MiB by default). The walk stops at `max_files`
  (100 000). Every skip is counted in `RefreshStats`, and unreadable paths are
  listed with their error rather than dropped silently.
* **Incremental:** a file is read again only when its size or mtime changed.
  If its content hash (FNV-1a 64, a change detector, not a security measure)
  is the same, only the metadata is updated; otherwise its symbols are
  extracted again. Deleted files are dropped. A corrupt or outdated index
  file is rebuilt and the reason is reported (`rebuilt_because`) and logged.
* Index files are written atomically (temporary file, then rename).

## Symbols (approximate)

| Language | Extracted |
|---|---|
| Rust | `mod`, `fn`, `struct`, `enum`, `union`, `trait`, `impl`, `const`, `static`, `type`, `macro_rules!`, with visibility (`pub`, `pub(crate)`, `private`; `#[macro_export]` macros are `pub`) and impl/trait/mod nesting. |
| Lua | `function a.b()`, `function a:b()`, `local function`, `x = function()`, and registrations: `RegisterNetEvent`, `RegisterServerEvent`, `AddEventHandler` (event), `RegisterCommand`, `RegisterKeyMapping` (command), `exports('x', ...)` (export), `RegisterNUICallback`, `*.CreateCallback`, `*.RegisterServerCallback`, `lib.callback.register`, usable items (callback). |
| C# | `namespace` (block and file-scoped), `class`/`struct`/`interface`/`enum`/`record`, methods and constructors with at least one modifier. |
| JS/TS | `function`, `class`, `export const/let/var`, top-level arrow functions, TS `interface`/`enum`/`type`. |
| Python | `def`, `async def`, `class` (methods nested by indentation; `_name` is private). |
| PowerShell | `function`, `filter`, `class`. |

Each symbol has its file, 1-based line, kind, the declaration's first line
(cut to 200 characters), visibility where the language states it, and its
container. Known gaps: multi-line declarations are found by their first line
only; declarations inside multi-line strings can be reported; brace counting
can be confused by macros or unbalanced braces in strings; C# interface
members and modifier-less methods, JS class methods and Lua methods
registered through tables are not listed. The source stays the truth.

## Tools

All five require the permission `code.read`, are Low risk, `Effect::Read`,
run in `ExecEnvironment::Workspace`, mark their output **untrusted** (the
gatekeeper fences it) and cap it at 64 KiB.

| Tool | Arguments | Bound |
|---|---|---|
| `code.map` | `max_bytes`, `folder_depth` | 1-64 KiB (12 KiB default) |
| `code.symbols` | `query`, `kind`, `path`, `exact`, `offset`, `limit` | 50 per page (max 500) |
| `code.outline` | `path` | files up to 8 MiB |
| `code.grep` | `pattern`, `literal`, `case_sensitive`, `path`, `glob`, `context`, `max_matches`, `offset` | 50 matches per page (max 500), context up to 10, 1 MiB regex size limit |
| `code.read_range` | `path`, `start`, `end` | 400 lines per call |

Confinement: every path goes through the run's `Workspace::resolve_checked`
(no `..`, no absolute paths outside, no drive changes, ADS, device names or
links out; sensitive files need `fs.sensitive`). The run's workspace must
also lie inside one of the `roots` given at registration. `code.grep` only
searches indexed files, so it inherits the walker's skips (sensitive files
are never searched).

## Dependencies

No new dependency. The `ignore` crate is not in the workspace's
`Cargo.lock`, so `.gitignore` handling is a small built-in matcher
(`gitignore.rs`). `regex` 1 is already in the lock file (aai-tools).

## Benchmark

```
cargo test -p aai-codeindex --release --test bench -- --ignored --nocapture
```

builds a synthetic tree (20 crates x 40 Rust files, 150 Lua resources x 6
files; about 1 900 files) and prints the cold build, no-change refresh and
edited-refresh times.
