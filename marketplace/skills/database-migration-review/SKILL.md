---
name: database-migration-review
description: Review a database schema change before it runs on live data - what it locks, whether old and new code can both run during the release, how existing rows are filled in, and how to go back. Use when a migration adds, renames, drops or tightens a column, index or constraint, or when someone asks if a schema change is safe to deploy.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
  display-name: "Database migration review"
  never: "Never runs a migration or connects to a live database. It reads the migration and the code that uses the tables, and reports."
---

# Database migration review

A migration that passes on an empty test database can still stop a live one.
Judge it against real table sizes and against the release order, not only
against the final schema.

## 1. Establish the facts

- Database engine and exact version. Locking rules differ between versions.
- Row count and write rate of each touched table. If nobody knows, write
  "size unknown" and judge it as if the table were large.
- Release order: does the migration run before, during or after the new code
  starts? Are there several app instances, workers or old clients?
- Search the code for every table and column name in the migration, including
  raw SQL, reports and background jobs.

## 2. The compatibility question

While a release rolls out, old and new code use the same schema. For every
statement ask: **does the code that is running right now still work after this?**

| Change | Safe shape |
|--------|------------|
| Rename a column | Add new, write to both, copy old rows, read from new, stop writing old, drop in a later release. |
| Drop a column | First release code that no longer names it, including `SELECT *` mapped by position. Drop in the next release. |
| Make a column required | Write it from the code first, fill old rows, then add the rule. |
| Change a type | Treat as a rename unless the engine documents it as a change without a rewrite. |
| Add a unique rule | Count the duplicates first. Decide who resolves them. |

## 3. Locks and duration

Look up each statement in the engine's own documentation for that version. For
PostgreSQL, check these points in particular:

- Most forms of `ALTER TABLE` take the strictest lock. Even a fast one queues
  behind a long transaction and then blocks everyone who arrives later. Ask for
  a short `lock_timeout` and a retry.
- `ADD COLUMN` with a constant default does not rewrite the table. A volatile
  default, such as a random id per row, does.
- A plain `CREATE INDEX` blocks writes until it finishes. The `CONCURRENTLY`
  form does not, but it cannot run inside a transaction, which many migration
  tools open on their own. If it fails it leaves an invalid index that must be
  dropped or rebuilt.
- Add checks and foreign keys as `NOT VALID`, then run `VALIDATE CONSTRAINT`
  as a separate step under a lighter lock.

For another engine, do not carry these rules over. Look them up or mark them
"not verified".

## 4. Existing rows

- Filling in a large table happens in batches by key, with a commit per batch,
  outside the schema migration. It can stop and continue.
- State what happens to rows written while the fill is running.
- Every destructive step names the backup or copy that would bring data back,
  and when a restore was last tried.

## 5. Going back

A "down" script that recreates a dropped column does not bring back its data.
For each step say one of: reversible, reversible but loses data written since,
or not reversible.

## Report

Verdict first: **safe as written**, **safe with changes**, or **do not run**.
Then a table with statement, lock, effect on running code, duration risk and
way back. Finish with the corrected order of steps, the queries to run first
(row counts, duplicates, nulls) and everything you assumed.
