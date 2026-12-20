---
name: runbook
description: Write an operational runbook for a recurring or emergency procedure, with prerequisites, numbered steps, the expected result of each step, checks, rollback and who to call. Use when asked to document how to deploy, restore, rotate, recover or operate something, or to turn a one-off fix into a repeatable procedure.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: automation
  never: "Never runs the procedure it documents and never includes real sign-in details or private keys in the text. It writes steps that a person carries out."
---

# Runbook

A runbook is read under pressure, sometimes at night, by someone who did not
write it. Each step must be unambiguous and say what the reader should see.

## 1. Scope

- **Purpose**: what the procedure achieves, in one sentence.
- **When to use it**: the trigger, alert or schedule.
- **When not to use it**: situations that look similar but need something else.
- **Time and impact**: how long it takes and whether users notice.

## 2. Prerequisites

Access and roles needed, tools and versions, and anything that must be true
first (a recent backup, a maintenance window agreed). Refer to sign-in
details by where they are kept ("the deploy account in the team vault"),
never by value.

## 3. Steps

Number every step. For each:

1. **Do**: one action, with the exact command or click path.
2. **Expect**: what success looks like (output, status, screen).
3. **If not**: what to do when the result differs — stop, go to a rollback
   step, or call someone.

Put checkpoints after risky steps. Mark irreversible steps clearly:
**IRREVERSIBLE — confirm before continuing**.

## 4. Verify and roll back

- **Verify**: how to confirm the whole procedure worked, from the user's
  point of view where possible.
- **Rollback**: the steps to return to the previous state, and the point
  after which rollback is no longer possible.

## 5. Format

```markdown
# Runbook: <procedure>
Owner: <team> — Last tested: <date> — Time: <estimate>

## Purpose / When to use / When not to use
## Prerequisites
## Steps
1. Do: … Expect: … If not: …
## Verify
## Rollback
## Contacts
| Situation | Who | How |
```

## 6. Keep it alive

Record when it was last followed for real or tested. Every time the
procedure surprises someone, the runbook gets a fix.
