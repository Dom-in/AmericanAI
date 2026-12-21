---
name: automation-plan
description: Turn a repeated manual chore into an automation proposal with the trigger, the steps, the inputs, what needs a person's approval, failure handling and a way to switch it off. Use when someone says "I do this every week", asks to automate a workflow, or wants a recurring job or event-driven action designed.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: automation
  never: "Never creates, enables or runs an automation itself, and never designs one that acts on its own where a person's approval is needed. It writes a proposal for the owner to approve."
---

# Automation plan

An automation saves time only if people trust it. Design it so it is easy to
see what it did, easy to stop, and asks a person before anything that is
hard to undo.

## 1. Understand the chore as it is done today

Ask the person, or read their notes, and write down:

- how often it happens and how long it takes;
- each step, in order, including the judgement calls ("I skip invoices from
  internal teams");
- where the inputs come from and where the results go;
- what goes wrong today and how they notice.

If there is no clear rule for a judgement call, that step stays manual.

## 2. Is it worth automating?

Estimate the time saved per month against the effort to build and look after
it. Chores that are rare, change often or depend on judgement are poor
candidates; say so rather than forcing it.

## 3. Design

| Part | Decide |
|------|--------|
| Trigger | A schedule (every Monday 09:00) or an event (a file arrives, a task is finished). |
| Inputs | Exactly which data it reads, and from where. |
| Steps | Each step, and which tool or app does it. |
| Approval points | Every step that sends something outside, spends money, deletes, or changes shared data waits for a person. |
| Output | What it produces and where a person sees it. |
| Failure | What happens when a step fails: stop, retry once, notify whom. Never continue on a half-finished result. |
| Off switch | How to pause or disable it, and who may. |
| Log | What it records about each run. |

Use the least access that works. List the permissions and apps it needs.

## 4. Proposal format

```markdown
# Automation proposal: <name>

**Saves:** <estimate> per month — **Effort:** <estimate>
**Trigger:** <schedule or event>

## Steps
1. <step> — tool: <tool> — needs approval: yes/no

## Needs
- Apps: <list> — Permissions: <list>

## When something goes wrong
<behaviour, who is told>

## Turning it off
<how, who>

## Stays manual
- <judgement steps and why>
```

Try it on last month's real cases on paper before proposing it, and show the
results.
