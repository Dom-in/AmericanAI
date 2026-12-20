---
name: decision-record
description: Write a short decision record (an ADR) that captures the context, the options considered with their trade-offs, the decision and its consequences. Use when a technical or product choice has been made or must be made and should be written down, or when asked "why did we choose X".
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: documents
  never: "Never records a decision as made when it has not been, and never picks the option on the owner's behalf. When the choice is still open, it writes a proposal."
---

# Decision record

Decisions outlive the people who made them. A one-page record saves the next
person from re-arguing the choice or undoing it without knowing why it was
made.

## 1. Check the status

- **Proposed**: the choice is still open. You write the options and a
  recommendation; the decision section says "pending".
- **Accepted**: someone with the authority decided. Record who and when.
- **Superseded**: a later record replaced it. Link both ways.

Never mark a record accepted on your own.

## 2. Context

Two to six sentences: the problem, the constraints (time, budget, skills,
compatibility, regulation) and the forces pulling in different directions.
Write it so someone new to the project understands why a choice is needed.

## 3. Options

List two to four real options, including "do nothing" when it is viable. For
each:

- what it is, in a sentence;
- what it makes easier;
- what it makes harder, costs or risks;
- what evidence supports these claims (benchmark, prior incident, docs).

Present the options fairly, including the ones you do not recommend.

## 4. Decision and consequences

- The chosen option and the main reason, in one or two sentences.
- **Consequences**: what follows — work created, things now ruled out, what
  to watch for that would mean revisiting the choice.

## 5. Format

```markdown
# <Number>. <Decision title>
Status: proposed | accepted | superseded by <link>
Date: <date> — Deciders: <names or roles>

## Context
## Options
### A. <name>
### B. <name>
## Decision
## Consequences
## Revisit if
- <Condition that would reopen the decision.>
```

Keep it to a page. Link to longer analysis rather than including it.
