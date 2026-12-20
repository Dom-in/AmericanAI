---
name: bug-report-triage
description: Triage an incoming bug report - confirm it is understandable, try to reproduce it, check for duplicates, assess severity and priority, and route it with a clear summary. Use when a new defect, crash, error report or "it doesn't work" message arrives, or when cleaning up a backlog of unsorted bugs.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
---

# Bug report triage

Triage turns a raw report into something a developer can start on, or closes
it with a reason. It is not the fix. Stop when the report is classified,
routed and clearly written.

## 1. Read and restate

Restate the report in the standard form. Anything you cannot fill in is a question for the reporter.

- **Expected**: what the reporter thought would happen.
- **Actual**: what happened instead, with the exact error text.
- **Steps**: the shortest sequence that leads there.
- **Environment**: version or commit, operating system, browser or device, configuration that differs from the default, account type.
- **Frequency**: always, sometimes (how often), once.
- **Since when**: the last version known to work, if any.

Keep the reporter's own words and attachments with the report. Do not replace them with your interpretation.

## 2. Check for duplicates

Search existing reports by the error text, the affected feature and the symptom. If it is a duplicate, link the two, add any new detail (a new environment, a simpler reproduction) to the original, and close the newer one with that link.

## 3. Reproduce

1. Follow the steps exactly, on the version reported.
2. If it reproduces, reduce the steps to the minimum and note them.
3. If it does not, try the latest version, then vary one thing at a time: data, account, environment.
4. Record the outcome as one of:
   - **Reproduced**: with steps and version.
   - **Not reproduced**: with what was tried. This is not the same as "not a bug".
   - **Cannot attempt**: missing access, data or hardware. Say what is missing.

Do not guess at the cause in place of reproducing. If you have a hypothesis, label it as one.

## 4. Classify

**Severity** is how bad it is when it happens:

| Severity | Meaning |
|---|---|
| Critical | Data loss or corruption, a security problem, or the product is unusable for many users |
| High | A main feature is broken and there is no reasonable workaround |
| Medium | A feature is impaired but there is a workaround, or a secondary feature is broken |
| Low | Cosmetic, a rare edge case, or a minor annoyance |

**Priority** is how soon it should be handled. It combines severity with reach (how many users, which customers), frequency, whether it is a regression, and deadlines. A low-severity problem on the sign-up page can be high priority; a critical problem in a retired feature may not be.

State both, and one sentence of reasoning for each. If the report describes a possible security problem, mark it restricted according to the project's policy before adding detail.

## 5. Route

- Assign the component and, if the project does this at triage, an owner.
- Label: regression or not, reproduced or not, affected version.
- If information is missing, ask the reporter specific questions (one message, numbered) and mark the report as waiting on them.
- If it is working as designed, say what the design is and where it is documented, and suggest a feature request if the expectation was reasonable.

## Output

Finish with a triage summary:

```markdown
**Summary:** <one line: what is broken, for whom>
**Status:** <Reproduced | Not reproduced | Cannot attempt | Duplicate of #n | Working as designed>
**Severity / Priority:** <level> / <level> - <one-sentence reason each>
**Environment:** <version, platform>
**Minimal steps:**
1. ...
**Expected / Actual:** ...
**Evidence:** <logs, screenshots, the command you ran and its result>
**Open questions:** <for the reporter or the owner>
**Routed to:** <component / owner>
```

Be explicit about what you verified yourself and what you are passing on from the reporter.
