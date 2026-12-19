# Wiring aai-retools into the application

Nothing outside this crate uses it yet. Three small changes connect it.

## 1. Register the tools (aai-app)

In `AppCore::assemble` (`crates/aai-app/src/lib.rs`), after
`register_workforce_tools(...)` and before the registry is wrapped in an
`Arc`:

```rust
// Reverse-engineering tools: read-only static analysis inside company
// workspaces. Each run is still confined to its own company workspace by
// the run's ToolContext; the root below only bounds all of them.
std::fs::create_dir_all(&workspaces)
    .map_err(|e| CoreError::Internal(format!("workspaces folder: {e}")))?;
aai_retools::register_re_tools(&mut registry, &[workspaces.clone()])?;
```

and add `aai-retools.workspace = true` to `crates/aai-app/Cargo.toml`.

Notes:

- `roots` must exist when registering (they are canonicalised then). Passing
  the parent folder of all company workspaces is right: a path must be inside
  the **run's** workspace (`ToolContext::workspace`, one company) *and* inside
  a root, so one company can never read another's files.
- To confine analysis to a dedicated folder (for example
  `<company workspace>/samples`), pass that folder instead; files elsewhere in
  the workspace are then refused.
- An empty slice means "the run's workspace only".
- `register_re_tools` returns `ToolError` (converts into `CoreError`) if an
  id is already taken or a root is missing.
- For a different input cap use `register_re_tools_with(.., ReLimits { max_file_bytes })`.

## 2. Map the role grant to the permission (aai-workforce)

All eight tools require one permission, `aai_retools::perm::RE_ANALYZE`
(`"re.analyze"`). Employees get permissions from role grants in
`role_permissions` (`crates/aai-workforce/src/tools.rs`). Add:

```rust
"re.analyze" => &[aai_retools::perm::RE_ANALYZE],
```

(and `aai-retools.workspace = true` in `crates/aai-workforce/Cargo.toml`, or
the string literal `"re.analyze"` to avoid the dependency).

## 3. The Reverse Engineer job profile (aai-jobs)

The profile should grant `re.analyze` plus the read-only file grant
`fs.read` (fs.read, fs.list, fs.search), so the employee can find samples
and read notes. Tool ids the profile uses:

| Tool id | Use |
|---|---|
| `re.identify` | First look: type, size, hashes (for reports and lookups). |
| `re.headers` | Structure, imports/exports, mitigations, anomalies. |
| `re.strings` | Indicators: URLs, IPs, paths, registry keys, embedded blobs. |
| `re.hexdump` | Inspect specific offsets (headers, overlays, magic values). |
| `re.entropy` | Find packed, compressed or encrypted regions. |
| `re.diff` | Compare versions of a binary or format sample. |
| `re.archive_list` | Look inside JAR/APK/NuGet/VSIX/Office files without extracting. |
| `re.tools_detect` | Know whether Ghidra, radare2, ILSpy CLI or jadx are available. |

Useful alongside: `fs.read`, `fs.list`, `fs.search`, `memory.search`,
`memory.remember`, `task.*`, `research.*`/`web.fetch` (documentation of
formats and protocols). The profile should **not** grant `shell.run`,
`shell.unrestricted` or `fs.write` by default; running external decompilers
is a separate, approval-gated decision (see README, "How wrappers would run
them later").

## Permission level and risk

| Tool | Permission | Risk | Effect | Environment | Approval under default policy |
|---|---|---|---|---|---|
| all `re.*` | `re.analyze` | Low | Read | Workspace (in-process) | none: `ApprovalPolicy::decide` allows Low under every policy (`AlwaysAsk` included); the emergency stop denies them like everything else |

Why Low: the tools only read files the run's workspace guard already allows
(the same boundary as `fs.read`), never execute, load, write or reach the
network, and their output is fenced as untrusted. Reading a sensitive file
(`.env`, keys) still needs `fs.sensitive`, exactly as for `fs.read`.
No tool overrides `requires_approval`. `re.tools_detect` reports
install paths on the local machine (outside the workspace); it reads
directory listings only, which is why it is in the same Low bucket.
