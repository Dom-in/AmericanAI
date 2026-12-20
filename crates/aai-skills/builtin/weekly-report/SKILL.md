---
name: weekly-report
description: Write a short weekly status report from finished, ongoing and blocked work, with what changed since last week, risks and what needs a decision. Use when asked for a weekly update, a status report, a progress summary for a manager or client, or a "what happened this week" note.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: productivity
  never: "Never invents progress, percentages or dates, and never sends or publishes the report. It drafts from the records it was given."
---

# Weekly report

A weekly report is read in under two minutes by someone deciding where to
spend attention. It must say what changed, what is at risk and what the
reader needs to decide. It must not dress up a quiet week.

## 1. Gather the facts

Use only records you can point to: finished and open tasks, merged pull
requests, run reports, notes from the people involved. For each item, note:

- what it is, in the reader's words, not internal ticket names;
- its state now and its state a week ago;
- the evidence (a link, a task id, a merged change).

If something is reported as done but has no evidence, list it as "reported
done, not verified".

## 2. Choose what goes in

- **Done**: items finished this week that the reader cares about. Group small
  ones ("six small fixes to the import screen").
- **In progress**: only items that moved, with the next step.
- **Blocked or at risk**: everything that slipped or is stuck, with the reason
  and what would unblock it.
- **Decisions needed**: questions only the reader can answer, each with the
  options and your recommendation.

Leave out items that did not change unless the reader asked about them.

## 3. Format

```markdown
# Week of <date> — <team or project>

**Summary:** <one or two sentences: the most important change and the biggest risk.>

## Done
- <Outcome> (<link or id>)

## In progress
- <Item> — <what moved> — next: <step>, <owner>

## Blocked / at risk
- <Item> — <why> — needs: <what, from whom, by when>

## Decisions needed
1. <Question> — options: <A>, <B> — recommended: <A>, because <reason>

## Next week
- <Two to four planned outcomes>
```

## 4. Honesty rules

- No percentages of completion unless a real measure exists (tests passing,
  items closed out of a fixed list). Say which measure.
- A date that moved is reported as moved, with the old and the new date.
- "On track" needs a reason. If you do not know, say "status unknown" and who
  can tell.
- Keep it to one screen. Link to detail instead of pasting it.

Give the draft to whoever asked; they send it.
