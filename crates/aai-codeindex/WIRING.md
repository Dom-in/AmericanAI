# Wiring aai-codeindex into the application

Nothing outside this crate uses it yet. Three small changes connect it.

## 1. Register the tools (aai-app)

In `AppCore::assemble` (`crates/aai-app/src/lib.rs`), next to the other
tool families (after `register_workforce_tools(...)`, before the registry is
wrapped in an `Arc`):

```rust
// Code navigation: repo map, symbol search, outlines, bounded grep and
// line ranges. Read-only. Each run is still confined to its own workspace
// by its ToolContext; the root below only bounds all of them.
std::fs::create_dir_all(&workspaces)
    .map_err(|e| CoreError::Internal(format!("workspaces folder: {e}")))?;
aai_codeindex::register_code_tools(
    &mut registry,
    &[workspaces.clone()],
    data_dir.join("cache").join("codeindex"),
)?;
```

and add `aai-codeindex.workspace = true` to `crates/aai-app/Cargo.toml`.

Notes:

- `roots` must exist at registration (they are canonicalised). Pass the
  folder that holds every company workspace and agent worktree (the git
  worktrees made by `aai-git` / `aai-reposync` for a cloned repository such
  as the `dev` branch of a project). A run's workspace outside every root is
  refused with `policy_denied`; an empty slice means "the run's workspace only".
- `cache_dir` is created on first use. Each worktree gets its own file
  `codeindex-<hash of root>.json`, so all worktrees can share one directory.
  Deleting the directory is always safe: the index is rebuilt on the next call.
  Keep it out of backups if size matters (it is a cache).
- The first call on a worktree builds the index (a few seconds for a few
  thousand files); later calls only re-read changed files. Tool timeouts are
  180 s for `code.map`/`code.symbols`, 120 s for `code.grep`, 30 s for the rest.
- `register_code_tools_with(.., IndexOptions { max_file_bytes, max_files })`
  changes the per-file cap (1 MiB) or the file cap (100 000).
- Errors are `ToolError` (converts into `CoreError`): a missing root or a
  taken tool id.

### Repo map in the employee's context (optional)

To give an employee the map at the start of a coding task without a tool
call, build it once and inject the fenced text:

```rust
let (index, _stats) = aai_codeindex::CodeIndex::open(&worktree, &cache_dir, Default::default())?;
let map = aai_codeindex::build_repo_map(&worktree, &index, Default::default());
let block = aai_codeindex::fence_map(&map); // fenced as untrusted, <= 12 KiB + fence
```

Run this on the blocking pool (`spawn_blocking`); it walks the worktree.

## 2. Map the role grants to the permission (aai-workforce)

All five tools require `aai_codeindex::perm::CODE_READ` (`"code.read"`).
In `role_permissions` (`crates/aai-workforce/src/tools.rs`), add it to the
existing read grants:

```rust
"fs.read" => &[perm::FS_READ, perm::FS_LIST, perm::FS_SEARCH, "code.read"],
"code.search" => &[perm::FS_LIST, perm::FS_SEARCH, "code.read"],
```

(or depend on `aai-codeindex` and use the constant). Every role that can
read or search code then navigates with the index too. The tools never
write, so no approval policy change is needed: they are Low risk.

## 3. Job profiles and prompts (aai-jobs / aai-staffing)

Grant `code.search` (or `fs.read`) to every engineering, review, QA and
documentation profile. A line for the system prompt of coding employees:

> On a large repository start with `code_map`, find code with
> `code_symbols` or `code_grep`, look at a file's structure with
> `code_outline`, and read only the lines you need with `code_read_range`.
> Avoid reading whole files.

| Tool id | Use |
|---|---|
| `code.map` | First look at a repository: packages, purposes, public items, languages per folder. |
| `code.symbols` | Where is X defined? Filter by `kind` (`fn`, `struct`, `event`, `export`, `class`, ...) and `path`; page with `offset`. |
| `code.outline` | Structure of one file with line numbers before reading it. |
| `code.grep` | Usages, strings, events (`TriggerServerEvent('bank:`), with context lines; page with `offset`. |
| `code.read_range` | Read lines N..M (max 400 per call). |
