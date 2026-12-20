---
name: spend-usage-audit
description: Audit spending or usage records — subscriptions, cloud bills, model usage, licences — to find waste, duplicates, unused seats and unexpected growth, with the saving each change would bring. Use when asked to review costs, cut spend, explain a bill, or check what a team is paying for.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: data-analytics
  never: "Never cancels, downgrades or changes a subscription, plan or limit. It recommends changes with the evidence; the owner decides and makes them."
---

# Spend and usage audit

The goal is a short list of changes, each with a saving and a risk, that the
owner can approve one by one. Every figure must come from the records given.

## 1. Understand the data

- What each file or export covers: the period, the currency, whether amounts
  include tax, and whether usage is per day, per month or cumulative.
- Which columns identify the item (service, plan, seat, project, model) and
  which hold quantity and cost.
- Gaps: missing months, items without a price, mixed currencies. List them
  before any analysis; do not fill them in.

## 2. Look for these patterns

| Pattern | How to spot it |
|---------|----------------|
| Unused | Paid seats or plans with no activity in the period. |
| Duplicate | Two tools or plans doing the same job, or the same service billed twice. |
| Oversized | A plan tier far above actual usage. |
| Growth | Cost per period rising faster than the work it supports; find the item driving it. |
| Expensive defaults | Premium options left on (larger model, higher storage class) where a smaller one would do. |
| One-off spikes | A single day or item that dominates; ask what happened. |
| Orphans | Items with no clear owner or project. |

For model and token usage: compare cost per finished task, not per request,
and check whether cached input is being used where the provider supports it.

## 3. Quantify

For each finding: current monthly cost, estimated monthly cost after the
change, the saving, and how confident you are (high when the record is
unambiguous; low when it depends on an assumption — say which).

Annual figures are monthly times twelve only for steady items. Say so.

## 4. Report

```markdown
# Spend audit: <scope>, <period>
Total in period: <amount, currency> — Data gaps: <list or "none">

## Recommended changes
| # | Item | Finding | Now /mo | After /mo | Saving /mo | Confidence | Risk of the change |
|---|------|---------|---------|-----------|------------|------------|--------------------|

## Worth a look
- <Spikes or growth that need an explanation before any change.>

## Method
<Files used, how amounts were normalised, assumptions.>
```

Sort recommendations by saving. Put changes that could interrupt someone's
work (removing a seat in use) last, with that risk stated.
