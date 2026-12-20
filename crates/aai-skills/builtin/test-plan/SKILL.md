---
name: test-plan
description: Write a test plan for a feature or change that covers the risks, the cases to test at each level (unit, integration, end to end, manual), test data, and what "tested" means for this change. Use when asked how to test something, to plan QA for a release, or to check that a change has enough tests before review.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
  never: "Never reports a test as run or passing unless it was run and the output was seen, and never weakens an existing test to make a change pass."
---

# Test plan

A test plan starts from what could go wrong, not from the code. It should
let a reviewer see quickly which risks are covered, which are not, and why.

## 1. Understand the change

- What it does for the user, and what it must not break.
- The parts of the system it touches: data, interfaces, other features that
  share code with it.
- The acceptance criteria, if the task has them. Each one needs at least one test.

## 2. List the risks

For each, one line: what could fail, how likely, how bad. Typical sources:

- edge inputs: empty, very large, unusual characters, wrong types;
- state: first run, upgrade from an older version, interrupted operations;
- concurrency and timing: two users, retries, slow networks, time zones;
- permissions: a user who should not be allowed, an expired session;
- integration: the other service is down, returns errors, or is slow;
- regression: existing features that share the changed code.

## 3. Choose cases and levels

| # | Case | Risk covered | Level | Automated? |
|---|------|--------------|-------|-----------|
| 1 | Import a file with 0 rows | empty input | unit | yes |
| 2 | Import while another import runs | concurrency | integration | yes |
| 3 | Upgrade with data from the previous version | upgrade | end to end | manual |

Put each case at the lowest level that can catch the problem: unit tests are
fast and precise; end-to-end tests are slow and catch wiring mistakes.
Prefer a few cases that each cover a distinct risk over many similar ones.

## 4. Test data and environment

What data each case needs, how to create it, and anything that must be set up
(feature flags, accounts, a clean database). Test data never uses real
customers' personal information.

## 5. Exit criteria

State what "tested" means here: which cases must pass, which commands must be
green (for example `cargo test -p <crate>`), and which risks are accepted as
not covered, with the reason.

## 6. Reporting results

When cases are run, report each with the exact command or steps and the
actual result. "Not run" is a valid result and must be reported as such.
