---
name: refactor-plan
description: Plan a refactor as a sequence of small, behaviour-preserving steps, each independently reviewable and tested, with the safety net needed first and a way to stop halfway. Use when code needs restructuring, splitting, renaming or untangling, or when asked how to clean up a module without breaking it.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
  never: "Never mixes behaviour changes into refactor steps and never starts a large rewrite without the owner agreeing to the plan first."
---

# Refactor plan

A refactor changes structure without changing behaviour. Done in small steps,
each of which leaves the code working, it can be reviewed, merged and paused
at any point. Done as one large change, it is a rewrite with a rewrite's risks.

## 1. State the reason

One paragraph: what is hard today (a feature that keeps breaking, a module
nobody can change safely, duplicated logic) and what will be easier after.
If you cannot name a concrete benefit, recommend not refactoring.

## 2. Map the area

- The files, types and functions involved, and who calls them.
- Public interfaces that other code or users depend on. These change last,
  or not at all.
- Existing tests, and how well they cover the behaviour you must keep.

## 3. Safety net first

Before moving anything, add tests that pin down current behaviour where
coverage is thin, including the odd cases. If current behaviour looks like a
bug, write it down as a separate issue; do not fix it inside the refactor.

## 4. Steps

Each step:

- is one kind of change (extract, move, rename, inline, replace a duplicate);
- keeps all tests passing;
- is small enough to review in a sitting;
- could be the last one if work stopped there.

```markdown
| # | Step | Kind | Files | Check | Reversible by |
|---|------|------|-------|-------|---------------|
| 1 | Add tests for parse_header edge cases | safety net | parser_tests.rs | new tests pass | delete tests |
| 2 | Extract header parsing into header.rs | extract | parser.rs, header.rs | cargo test -p parser | revert commit |
```

Mark the steps that change a public interface and say who must be told.

## 5. Risks and stopping points

List what could go wrong (hidden callers, behaviour that only tests in
production would show, merge conflicts with work in flight) and name the
steps after which it is safe to pause for a while.

## 6. Hand-over

Give the owner the reason, the step table, the risks and an estimate as a
range. Start step 1 only once they agree.
