---
name: handover-note
description: Write a progress or handover note that lets someone else (or you, later, with no memory of this session) continue the work without asking questions. Use when pausing, finishing a work session, being reassigned, hitting a blocker, or when asked for a status update.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: productivity
---

# Handover-quality progress note

A handover note is finished when a capable colleague who has never seen this
task could pick it up from the note alone. Write for that reader. They have
the repository and the task description; they do not have your context.

## Before writing

1. Re-read the original task and its acceptance criteria. The note is measured against them, not against how much effort was spent.
2. Check the actual state rather than your recollection of it: what is committed, what is only in the working tree, which checks pass right now.
3. Separate three kinds of statement and keep them separate in the note:
   - **Verified**: you ran it or read it in this session and saw the result.
   - **Believed**: you have a reason to think so but did not check.
   - **Unknown**: you did not look.

## What the note must contain

Use the structure in [references/template.md](references/template.md). Every section is required; write "None" rather than dropping one.

- **Goal**: one or two sentences in your own words. If your understanding of the goal changed during the work, say how.
- **State**: done / in progress / not started, per piece of work. Give exact locations (file paths, branch names, task ids), not descriptions of them.
- **Evidence**: for each thing claimed as done, how it was checked and what the result was. "Tests pass" needs the command and the outcome. If something was not checked, say so here.
- **Decisions**: choices that someone might otherwise undo, each with the reason and the alternative that was turned down.
- **Open problems and risks**: failures, flaky behaviour, things that looked wrong and were left alone, assumptions that might not hold.
- **Next steps**: an ordered list where the first item can be started immediately. Name the command to run or the file to open.
- **Needs from others**: questions, approvals or access that work is waiting on, and who can give each one.

## Rules

- Lead with what matters most to the reader: usually whether the work is done, and if not, what blocks it.
- State failures and gaps as plainly as successes. A note that hides a failing test costs the next person more time than the failure itself.
- Do not write "should work", "mostly done" or "nearly there". Say what was verified and what remains.
- Give numbers with their units and where they came from.
- Leave out the story of how you got here unless a dead end would otherwise be repeated. If it would, name the dead end and why it failed, in one line.
- Keep it short enough to be read in two minutes. Link to detail instead of pasting it.

## Final check

Read the note as if you had just been assigned the task. Can you start the first next step without opening a chat with the author? If not, fix the note.
