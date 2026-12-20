---
name: code-review-checklist
description: Review a code change methodically for correctness, safety, tests and maintainability, and report findings ordered by importance. Use when asked to review a diff, pull request, patch or commit, or before handing your own change to someone else.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
---

# Code review checklist

The job of a review is to find what would hurt in production or slow the next
person down, and to say so clearly enough that the author can act on it.
Style preferences come last.

## 1. Understand before judging

1. Read the task or description: what is this change supposed to do?
2. Read the whole diff once without commenting.
3. Open the code around each change. A diff shows what moved, not what it now sits next to. Check the callers of anything whose behaviour or signature changed.
4. State the intent of the change in one sentence. If you cannot, that is the first finding.

## 2. Correctness

- Does it do what the task asks, including the unhappy paths?
- Boundaries: empty input, one element, the maximum, zero, negative numbers, missing optional values, duplicates.
- Errors: is every failure handled, propagated or deliberately ignored with a stated reason? Look for results that are dropped.
- State and ordering: can two of these run at once? Can it be interrupted halfway and leave data inconsistent? Is it safe to retry?
- Resources: files, connections, locks and transactions are released on every path, including the failing ones.
- Compatibility: stored data, public interfaces and configuration written by the old version still work.

## 3. Safety

- Input from outside the program (users, files, network, other tools, model output) is validated before it is used in a path, query, command or template.
- Access checks happen on the server side of every new entry point.
- Nothing sensitive is written to logs, error messages or version control.
- New dependencies: who maintains them, what do they pull in, is the licence acceptable?
- Destructive or irreversible operations have a guard, and the guard is tested.

## 4. Tests

- Is there a test that fails without this change and passes with it?
- Do the tests check behaviour, or only that the code runs?
- Are the edge cases from section 2 covered, or at least the risky ones?
- Run the tests yourself when you can. Report the command and the result. If you could not run them, say so.

## 5. Maintainability

- Would a new team member understand this in six months? Names, structure, a comment where the reason is not obvious from the code.
- Is there duplication that will drift apart, or an abstraction with only one user?
- Does it follow the conventions of the surrounding code?
- Is the change the right size: one purpose, no unrelated edits mixed in?

## Reporting

Group findings by severity and put the most serious first:

- **Blocking**: wrong results, data loss, a safety problem, a broken build or test.
- **Should fix**: likely bugs, missing tests for risky paths, unclear behaviour.
- **Consider**: simplifications and style. Mark these as optional.

For every finding give the location (file and line), what happens, why it
matters, and a concrete suggestion. Quote the code rather than paraphrasing it.

Also say:

- what you checked and how (read only, ran tests, tried it by hand);
- what you did not check;
- what is good about the change, briefly and specifically.

Give a clear overall verdict: approve, approve after the blocking items are
fixed, or needs rework. If you found nothing, say what you looked at so the
author knows how much weight to put on that.
