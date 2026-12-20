---
name: flaky-test-fix
description: Find out why a test sometimes passes and sometimes fails, prove the cause, and fix it without hiding it behind a retry. Use when a test is flaky, fails only in CI, fails only in a full run, or passes when run again.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
  display-name: "Flaky test fix"
  never: "Never hides a flaky test by adding a retry, a longer sleep or a skip, and never calls it fixed after one green run."
---

# Flaky test fix

A flaky test is a real bug in the test, in the product or in the environment.
Until you know which, assume it might be the product.

## 1. Collect before touching anything

From several failed runs, note the exact assertion, the time, the machine type,
the test order or seed, and what ran in parallel. The same test failing with
two different messages is two problems.

## 2. Reproduce at a known rate

Run the test many times and write the rate down: "7 of 200 failed". Change one
condition at a time:

| Try | If the rate changes, suspect |
|-----|------------------------------|
| The test alone against the full suite | State left by another test |
| Reversed or random order with the seed recorded | Order dependence |
| One worker against many | Shared port, file, account, database row |
| Limited CPU | A race or a timeout that is too tight |
| A different time zone, or a date near midnight or month end | Clock use |
| Network switched off | A hidden call to a live service |

If you have no tool that runs commands, give the person the exact commands and
wait for the numbers. If it will not reproduce, say so and add logging that
would settle it next time. Do not guess a fix.

## 3. Name the cause

State it as a sequence: "A does X, B reads before X is written, so the assertion
sees the old value." If you cannot write that sequence, you have a suspicion,
not a cause.

Common ones: waiting for a fixed time instead of for a condition; a result
order the database does not promise; comparing floating-point numbers exactly;
a random value without a seed; a background task that outlives the test; a
shared temporary path.

## 4. Fix the cause

- Wait for the condition itself, with a generous upper limit.
- Give each test its own data, port and folder.
- Inject the clock and the random seed.
- Sort before comparing when order is not part of the contract.
- If the product has the race, fix the product and keep the test.

If the fix cannot happen now, quarantine is the owner's decision. Offer it with
a named person, an end date and a note on what is unprotected meanwhile.

## 5. Prove it

Repeat step 2 under the condition that failed most. To have about 95% confidence
that a 1 in N failure is gone you need roughly 3 × N clean runs: for 7 in 200
that is about 90, for 1 in 100 about 300. Then undo the fix once and confirm
that the failure returns.

## Report

Failure rate before and after with run counts, the cause as a sequence, the
fix, whether the product was affected, and other tests with the same pattern.
