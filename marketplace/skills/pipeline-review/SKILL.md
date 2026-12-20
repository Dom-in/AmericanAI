---
name: pipeline-review
description: Review a list of open sales deals, find the ones that are stuck or wishful, and produce an honest forecast with a next step for each. Use when asked to go through the sales pipeline, a customer list from a CRM, or to say what will close this month or quarter.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: marketing-sales
  display-name: "Pipeline review"
  never: "Never changes a deal, writes to a customer or raises a probability because the target needs it."
---

# Pipeline review

## 1. Check the list

For each deal: value, stage, owner, date created, date of the last contact **from
the customer**, expected closing date, next step with its date. Note empty fields.
Deals without a next step are the first finding.

Look for duplicates, the same value in every deal, closing dates in the past, and
dates that sit on the last day of the month because nobody asked.

## 2. Find the stuck ones

| Sign | Ask |
|------|-----|
| Older than about twice the usual time to win | What changed since it was fresh? |
| Closing date moved twice or more | What has to happen at the customer first? |
| Only we have written lately | When did they last do something? |
| One contact only | Who else has to agree? |
| "Waiting for budget" | Whose budget, decided on which day? |
| Offer sent, no conversation about it | Did they read it with us? |

Work out the usual time from this company's own won deals. If there are too few,
say so and use the judgement of the person who knows the customers.

## 3. Judge by what the customer did

Stages describe what **we** did. Count evidence from their side instead: told us
the problem and its cost, brought in the decision maker, shared how they buy, gave
a date with a reason, answered the offer with questions.

- **Commit**: agreed in words, only paperwork left, with a date.
- **Likely**: decision maker involved, plan and date from them.
- **Possible**: real interest, steps missing.
- **Out of this period**: everything else. Not lost, only not counted.

## 4. Forecast

Give three numbers for the period: commit only; commit plus likely; everything.
If past results exist, multiply each stage by its **real** win rate and say how
many deals that rate rests on.

With few deals, do not hide behind a weighted average. "Either 0 or 80,000,
depending on one customer" is the honest forecast.

Compare with what is still needed to reach the target. If it cannot be reached
from this list, say it now, while something can still be done.

## 5. Next step for each deal

One action, one person, one date, aimed at something the **customer** does:
"Anna asks Mr Lis to bring the workshop manager on Tuesday", not "follow up".

For deals with no answer, propose one friendly closing message: "Shall I close this
for now? I am happy to pick it up when it suits you." Then close it.

## Report

Forecast in three numbers, the change since last time with reasons, the five deals
where attention pays most, deals to close, the next-step table, and gaps in the
data. Keep remarks about customers factual. They may ask to see them.
