---
name: query-result-check
description: Check that a database query or report answers the question that was asked, catching joins that multiply rows, lost rows, time-zone shifts and silent null behaviour. Use when a query has been written or inherited, when two reports disagree, or before a number from a database goes into a decision.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: data-analytics
  display-name: "Query result check"
  never: "Never runs a statement that changes data, and never presents a number as verified when only the query text was read."
---

# Query result check

A query that runs is not a query that is right. Check meaning first, speed last.

## 1. Restate the question

Write one sentence: "Count of **distinct customers** who **paid** at least once
**in March, Warsaw time**, excluding **refunds and test accounts**." Every bold
part is a decision. Get the missing ones from the person, or list them as
assumptions next to the number.

Then write what **one row** means for each table and for the result. Most wrong
numbers come from not knowing this.

## 2. Read the query for these faults

| Fault | Sign |
|-------|------|
| Rows multiplied | Joining two "many" tables to one parent, then `SUM` or `COUNT(*)`. `DISTINCT` hides it for counts and not for sums |
| Outer join undone | `LEFT JOIN x` followed by `WHERE x.col = ...` drops the unmatched rows again. The condition belongs in `ON` |
| Nulls | `NOT IN (subquery)` returns nothing if the subquery holds one null. `col <> 'a'` also drops rows where `col` is null. `COUNT(col)` skips nulls |
| Period end | `BETWEEN '2026-03-01' AND '2026-03-31'` on a timestamp loses nearly all of the 31st. Use `>= start` and `< next start` |
| Time zone | Stored in UTC, reported by local day |
| Integer division | `5/10` gives 0 in several engines |
| Average of averages | A ratio per group averaged instead of total over total |
| Current value for the past | Joining today's price or region to old orders |
| Soft-deleted or test rows | Not filtered in one of the tables |
| Top rows | A limit without a full ordering returns different rows each time |

## 3. Prove it with small checks

Offer these as separate read-only queries:

1. Row count before and after each join. Any growth must be expected.
2. Count of rows and of distinct keys in the result.
3. Five individual cases followed by hand from the raw tables to the result.
4. The parts add up to the total, including a row for "unknown".
5. The same figure from another source for one closed period, with the difference
   explained and not only measured.

## 4. When two reports disagree

Compare for **one day and one customer**, not for the year. Then list differences
in definition in this order: period and time zone, status included, test data,
currency and tax, time of refresh. Usually both are right about different
questions. Say which one fits the question in step 1.

## Report

The number, its one-sentence definition, the period and time zone, when the data
was last refreshed, which checks were run by whom and which were not. If you only
read the query, the first line says so.
