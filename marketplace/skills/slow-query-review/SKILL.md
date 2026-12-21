---
name: slow-query-review
description: Find out why a SQL query is slow or heavy, read its query plan, and propose an index or a rewrite that returns exactly the same rows. Use when a query or page is slow, the database is busy, a query plan is shared, or before a new query goes to a large table.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
  display-name: "Slow query review"
  never: "Never runs a query that changes data, never creates or drops an index on a live database, and never claims a speed-up that was not measured."
---

# Slow query review

A faster query that returns different rows is a bug. Every proposal keeps the
result identical, and says how that was checked.

## 1. Collect

- The query text with real parameter values, and the database and its version.
- How slow, how often, and since when. "Slow since Tuesday" points to a change
  in data or code; "always slow" points to the design.
- Table sizes and the existing indexes of every table in the query.
- The plan. Ask for the measured plan (`EXPLAIN ANALYZE` in PostgreSQL,
  `EXPLAIN ANALYZE` or `EXPLAIN FORMAT=TREE` in MySQL, the actual plan in SQL
  Server). Measuring runs the query, so on a write query it must be done in a
  transaction that is rolled back, or on a copy. Say so to the person.

## 2. Read the plan

Start from the step that takes most of the time, not from the top.

| Sign | Usual cause |
|------|-------------|
| Full scan of a large table for few rows | no usable index for the filter |
| Estimated rows far from actual rows | old statistics, or a filter on an expression |
| Nested loop running thousands of times | join without an index on the inner side |
| Sort or hash spilling to disk | too many rows reach the sort |
| Many rows read, few returned | filter applied late, or a function on the column |

## 3. Common fixes, in this order

1. **Ask for less.** Name the columns instead of `*`; filter and limit in the
   database, not in the app; stop counting all rows to show a page.
2. **Let an index be used.** A function or cast on the column
   (`WHERE date(created_at) = ...`, a text column compared with a number), a
   leading wildcard `LIKE '%x'`, or `OR` across columns stops it. Rewrite as a
   range or a union.
3. **Add an index that fits.** Columns compared with `=` first, then the range
   or sort column. A covering index can answer without the table. Each index
   slows writes and takes space; say how much the table is written.
4. **Paging.** Large `OFFSET` reads and throws away rows; page by the last seen
   key instead.
5. **N+1 queries from code.** One query per item in a loop: load them in one
   query.
6. **Statistics.** If estimates are far off, refresh them before changing code.

## 4. Prove it is the same result

- Run old and new on the same data and compare row counts and a checksum or a
  sorted diff of the rows.
- Test the edge cases: no rows, NULL values, duplicates, time-zone boundaries.

## 5. Report

| Finding | Plan evidence | Change | Result check | Measured before / after |
|---------|---------------|--------|--------------|-------------------------|

For a new index: the exact statement, whether the database can build it without
locking the table (for example `CREATE INDEX CONCURRENTLY` in PostgreSQL) and a
note that a person runs it at a quiet time.

## Hand over

The main cause in one sentence, the proposed query or index, the proof that the
rows are the same, measured times or "not measured", and what to watch after.
