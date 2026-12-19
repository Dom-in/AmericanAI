# aai-undo

Undo of an employee's file changes: snapshot before each write, a per-run
change list with diffs, conflict-aware restore (whole run or one file), and
retention. No git; a small content-addressed store (SHA-256, `sha2` 0.11 as
used elsewhere in the workspace) under a folder the caller passes in.

**Status: wired (v0.1.1).** `aai-app/src/undo_hooks.rs` snapshots before
`fs.write` / `fs.edit` / `fs.delete` / `fs.move` (run tools through
`UndoTools`, approved calls through `AppCore::invoke_approved_guarded`;
every file under a deleted or moved folder, at most 2000 per call) and
calls `finish_run` when an activation ends (`UndoFinish`). Shell, cargo and
git tools are not snapshotted. Tests: `cargo test -p aai-undo`
(unit tests for the line diff in `src/diff.rs`; integration tests in
`tests/it/`: paths, snapshot, restore, retention).

## Storage

- Migration `crates/aai-storage/migrations/0039_file_snapshots.sql`:
  `undo_runs` (run, employee, `kept`), `undo_files` (one row per run and
  canonical path: hash before, state/hash after, restored_at),
  `undo_blobs` (hash, size), `undo_restores` (one row per file restore with
  outcome, actor, and the hash of what the restore overwrote).
- Blob bytes: `<store_dir>/<2 hex>/<sha256>`. Put `store_dir` under app data
  (for example `<app data>/undo`), never inside a company workspace.
  Identical content is stored once across runs.

## API in one screen

```rust
let undo = Undo::new(&db, UndoConfig::new(app_data.join("undo"), vec![workspace_root]))?;

// Tool layer, per file write/delete/move target:
undo.snapshot_before_write(run_id, employee_id, &abs_path).await?; // refuse the write on Err
/* ... write ... */
undo.record_after_write(run_id, &abs_path).await?;
// When the run ends (covers files a shell step changed after their snapshot):
undo.finish_run(run_id).await?;

// UI:
undo.recent_runs(50).await?;          // runs with snapshots, newest first
undo.changes(run_id).await?;          // per file: kind, unified diff or size/hash summary
undo.restore_run(run_id, &actor, RestoreOptions::default()).await?;   // Vec<RestoreRecord>
undo.restore_file(run_id, &path, &actor, RestoreOptions { force: true }).await?;
undo.set_kept(run_id, true).await?;   // exempt from retention
undo.prune(Retention { max_age_days: Some(30), max_total_bytes: Some(1 << 30) }, Utc::now()).await?;
```

Rules the crate enforces:

- Paths must be absolute, contain no `..`, and resolve (links and junctions
  included, also for not-yet-existing parents) strictly inside a configured
  root. Restores re-resolve the path, so a folder swapped for a link after
  the run makes that file `Failed`, never a write outside the root.
- The first snapshot of a path in a run is the one kept; later writes in the
  same run do not replace it. A run belongs to one employee.
- Files over `max_file_bytes` (64 MiB default) are refused with `TooLarge`.
- A restore needs `Actor::Human` (`NotHuman` otherwise). A file whose
  current hash is not the hash the run left (owner edited it, or the result
  was never recorded) is a `Conflict` and is left alone unless `force`.
  Whatever a restore overwrites is first stored, and its hash is in the
  record (`replaced_hash`), so the owner's edit is recoverable.
- Retention never drops a run marked kept; blobs are deleted only when no
  file or restore record refers to them, inside the same write transaction.

## Wiring notes: aai-toolkit / aai-tools write tools

The write tools live in `crates/aai-tools/src/builtin/fs.rs` (`fs.write`,
`fs.edit`, `fs.delete`, `fs.move`), each resolving paths through
`Workspace::resolve_checked`. Suggested wiring (not done here):

1. Give `ToolContext` an optional `Arc<dyn PreWriteHook>` (or an
   `Option<aai_undo::Undo>` plus the run and employee ids it already knows).
2. In each write tool's `execute`, after `resolve(...)` and before touching
   the file, call `snapshot_before_write(run, employee, path.abs())` for the
   target (both source and destination for `fs.move`). On `Err`, fail the
   tool call with the error text: no snapshot, no write.
3. After a successful write, call `record_after_write` for the same paths.
4. In the run loop (aai-runtime / aai-workforce), call `finish_run` when the
   run ends, so changes by shell steps to already-snapshotted files are
   recorded. Shell commands that create files the run never snapshotted are
   not covered; a later step could snapshot paths reported in
   `files_modified`.
5. The roots are the company workspaces the tools already confine to; build
   one `Undo` per app with all workspace roots, or one per company.

## Wiring notes: app "Undo changes" button

- Task or run detail page: "Changes by this run" from `changes(run_id)`;
  show `rel_path`, `kind`, and `Diff::Text` in a diff viewer or the
  `Diff::Summary` sizes/hashes. Mark `after_source == Disk` as "result not
  recorded".
- "Undo changes" calls `restore_run` (per-file "Restore" calls
  `restore_file`) with the actor from the command layer's session
  (`session.actor()`); never from an employee context.
- Show `Conflict` records with their `detail` and offer "Overwrite my
  changes" which repeats the call with `RestoreOptions { force: true }`.
- Write each `RestoreRecord` to the audit trail (aai-security), action for
  example `files.restore`, target the path, outcome and detail from the
  record, `forced` and `replaced_hash` in the payload. The crate stores its
  own `undo_restores` rows but does not write the hash-chained audit log.
- A "Keep" toggle calls `set_kept`. Run `prune` on startup or daily with the
  owner's retention settings.

## Rewind to a step (FG-04)

`snapshot_before_step_write(run, employee, step, path)` is
`snapshot_before_write` plus an `undo_versions` row for that step (migration
`0072_run_rewind.sql`); `record_after_write` fills in the newest version of
the path, `finish_run` does not (a shell step's later change is not the
write step's). `aai-app` `UndoGuard` passes the run's step.

```rust
undo.rewind_plan(run_id, step).await?;   // per file: target state, action, conflict
undo.rewind_files(run_id, step, &rewind_id, &actor, RestoreOptions::default()).await?;
```

A file's state after step N is its newest current version at or before N,
or its content from before the run when only later (or cut-off) steps wrote
it. A file with no versions at all (written before steps were tracked) or
whose version was never recorded is `Unknown` and left alone (`Failed`
record). Same rules as a restore: human only, conflicts left alone unless
`force`, what is overwritten is stored. A rewound file's recorded end state
becomes the rewound content, so a later full undo sees no false conflict.
Versions of later steps are marked `archived_by` the rewind, never deleted;
retention keeps every blob a version refers to.

## Limits

- File I/O is synchronous `std::fs` inside async methods; sizes are capped.
- A file changed between the conflict check and the write of a restore (a
  narrow window) is overwritten; what was overwritten is still stored.
- Restore records are removed with their run by retention; the audit log is
  the durable record.
