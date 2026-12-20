---
name: acceptance-criteria
description: Write clear, testable acceptance criteria for a feature, task or user story, so that "done" can be checked instead of argued about. Use when defining or refining a task, breaking down a project, reviewing a vague request, or before starting work whose finish line is unclear.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: productivity
---

# Writing acceptance criteria

Acceptance criteria describe the observable conditions under which a piece of
work is accepted. Good criteria let two people who have never spoken check the
same result and reach the same verdict.

## Before writing

1. State the goal: who needs this and what will they be able to do afterwards? If nobody can say, raise that before writing criteria.
2. Find the boundaries: what is explicitly out of scope? Unstated scope is where disagreements start.
3. List what you are assuming. Each assumption is either confirmed, or becomes a question for the requester.

## What makes a criterion good

Each criterion should be:

- **Observable**: it describes something that can be seen from outside, such as an output, a state, a message or a measurement. It does not describe how the work is built.
- **Testable**: there is a concrete check with a yes or no answer. If you cannot describe the check, rewrite the criterion.
- **Specific**: it uses numbers, names and exact wording in place of "fast", "user-friendly", "robust" or "appropriate".
- **Independent**: it can pass or fail on its own.
- **Necessary**: if it were removed, something the requester cares about could be missing.

| Vague | Testable |
|---|---|
| Search should be fast | For a catalogue of 100,000 items, results for a one-word query appear in under 500 ms at the 95th percentile on the reference machine |
| Handle errors gracefully | If the payment provider does not answer within 10 seconds, the order stays in "pending", the customer sees "We could not confirm your payment yet", and no charge is recorded twice on retry |
| Works on mobile | Every action on the checkout page is reachable at a 360 px viewport width without horizontal scrolling |

## Format

Use whichever fits; do not mix them within one item.

**Checklist**, for rules and constraints:

```markdown
- [ ] A CSV export of one month contains one row per invoice and a header row.
- [ ] Amounts use a period as the decimal separator and two decimal places.
- [ ] A user without the "billing" role receives a 403 and no file.
```

**Given / When / Then**, for behaviour that depends on a starting state:

```markdown
Given a cart containing one item that has since gone out of stock
When the customer opens the checkout page
Then the item is shown as unavailable, the total excludes it,
 and the "Pay" button is disabled until the item is removed
```

## Cover more than the happy path

For each feature, ask and write criteria for the ones that matter:

- **Invalid and empty input**: what does the user see? What is stored?
- **Limits**: the largest, the smallest, zero, one, many.
- **Failure of something it depends on**: network, another service, a missing file.
- **Permissions**: who may do this, and what happens for everyone else?
- **Repetition and interruption**: done twice, cancelled halfway, two people at once.
- **Existing behaviour that must not change**: name it, so a regression is a failed criterion.
- **Non-functional needs**, only where they are real requirements: performance, accessibility, audit trail, data retention.

## Finish with

- **Out of scope**: a short list, so nobody assumes otherwise.
- **How it will be verified**: automated test, manual check, measurement, review by a named person. A criterion nobody will check is a wish.
- **Open questions**: anything you could not decide, with who can answer. Do not hide a guess inside a criterion.

## Self-check

Hand the criteria to an imaginary tester who cannot ask you anything. Could
they accept or reject the work? Then hand them to an imaginary implementer:
could they build something that passes every criterion and is still plainly
not what was wanted? If so, a criterion is missing.
