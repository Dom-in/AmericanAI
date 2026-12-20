---
name: project-plan
description: Turn a goal into a project plan with scope, milestones, tasks with owners and estimates as ranges, dependencies, risks and a first week that can start now. Use when asked to plan a project, break down a goal, prepare a roadmap for a piece of work, or estimate how long something will take.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: productivity
  never: "Never commits anyone's time, books resources or creates the tasks itself. It proposes a plan; the owner approves it and assigns the work."
---

# Project plan

A plan is useful when it makes the next decision easier: what to do first,
what could go wrong, and how anyone will know it is done. Long plans that
nobody reads are worse than a short one that is kept current.

## 1. Pin down the goal

Write, in two or three sentences:

- **Outcome**: what is true when the project is finished, in terms a user or
  customer would notice.
- **Done means**: two to five checkable conditions.
- **Out of scope**: what people might assume is included but is not.

If the request is too vague to write these, ask the person who asked before
planning. List the specific questions.

## 2. Find the milestones

A milestone is a state someone can check, not an activity. "Import works for
CSV files" is a milestone; "work on import" is not. Aim for three to seven.
Put the riskiest or least understood milestone as early as it can go.

## 3. Break milestones into tasks

For each task:

| Field | Rule |
|-------|------|
| Task | Verb first, finishable by one person in a few days at most. |
| Owner | A role or name; "unassigned" is allowed and visible. |
| Estimate | A range (2–4 days), never a single number. Wide ranges are honest. |
| Depends on | Task numbers that must finish first. |

Estimates are guesses. Say what they assume ("assumes the API is documented").

## 4. Risks

List the three to six things most likely to derail the plan. For each: how
likely, how bad, the early sign that it is happening, and what you would do.

## 5. Format

```markdown
# Plan: <project>

## Goal
<outcome> — Done means: <conditions> — Out of scope: <items>

## Milestones
1. <checkable state> — target: <date range or "after milestone 1">

## Tasks
| # | Task | Owner | Estimate | Depends on |
|---|------|-------|----------|------------|

## Risks
| Risk | Likelihood | Impact | Early sign | Response |
|------|------------|--------|------------|----------|

## First week
- <Tasks that can start immediately, with no open dependency.>

## Open questions
- <What the owner must decide before or during the work.>
```

## 6. Keep it honest

- Total time is the critical path, not the sum of all tasks, and it is a range.
- Do not plan people at 100%; leave room for review, meetings and surprises.
- Mark every assumption. When one turns out wrong, the plan is updated, not defended.
