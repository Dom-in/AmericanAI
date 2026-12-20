---
name: usability-walkthrough
description: Walk through a product as a first-time user doing a real task, note every point where that person could get stuck, and rank the problems by harm. Use when asked why people drop out, whether a flow is easy to use, or for a quick expert review before testing with real users.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: design
  display-name: "Usability walkthrough"
  never: "Never presents its own walkthrough as a test with real users, and never invents what users said or did."
---

# Usability walkthrough

This method finds likely problems quickly. It cannot tell how many people have
them. Say that in the report.

## 1. Fix the person and the task

- **Person**: what they know, what they have just done, on which device, in what
  mood. "New customer, on a phone, one hand, wants to move a booking before a
  meeting."
- **Task** in their words, with a result they would recognise. Not "use the
  filter" but "find a red one in my size".
- **Start** where they really start: an email, a search result, a home screen.

Two or three tasks are enough. Include one where something goes wrong.

## 2. Ask four questions at every step

1. Will they know that this is the next thing to do?
2. Will they see the control for it without searching?
3. Will they connect its label with what they want?
4. After acting, will they see that it worked and what comes next?

A "no" or "not sure" is a finding. Write it down **before** thinking about a
solution, with the screen and the exact wording.

Walk it from real screens. If you have only a description or one picture, name the
steps that you could not see.

## 3. Walk the unhappy paths

- Mistyped, left empty, pasted with spaces.
- Back button, reload, closed and opened again: is the work still there?
- Slow or no connection.
- Nothing there yet: the first empty screen.
- Changed their mind: can they undo, cancel, or find the way out?
- Interrupted for a day, then back.

## 4. Rate the harm

| Level | Meaning |
|-------|---------|
| 4 Blocks | Cannot finish, loses work or money, or does something irreversible by mistake |
| 3 Serious | Many would need help or give up |
| 2 Slows | Finishes after hesitation or a detour |
| 1 Polish | Noticed, no effect on the task |

Three things raise the level: it occurs on the only path, it occurs every time, or
the user does not notice that it went wrong.

## 5. Report

Start with whether the task can be completed, and where the first likely stop is.

| # | Step and screen | What happens | Why a person gets stuck | Level | Smallest fix |
|---|-----------------|--------------|-------------------------|-------|--------------|

Give at most ten, the highest level first. Name two things that work and should
be kept. Prefer removing a step or changing words over adding a hint: a tooltip
that explains a confusing control leaves it confusing.

Finish with the two riskiest guesses and how to test them: five people from the
target group, the same task, nobody helping, and watching where they stop.
