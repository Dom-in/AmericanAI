---
name: experiment-readout
description: Read the result of an A/B test or other experiment honestly, checking the setup before the outcome, and turn it into ship, stop or keep running. Use when asked whether a test won, what an experiment showed, or how long one must run.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: data-analytics
  display-name: "Experiment readout"
  never: "Never calls a winner from a test whose traffic split or stopping rule is broken, and never searches the segments until something looks good."
---

# Experiment readout

Check whether the test can be trusted **before** looking at who won. Once people
have seen a winner they argue about the checks.

## 1. Ask for the plan

- The change and the one main metric, chosen before the start.
- The unit that was split: visitor, account or session.
- Planned size or end date, and the smallest effect worth having.
- Guard metrics that must not get worse, such as refunds, errors or cancellations.

If there was no plan, say that the result is exploratory and can suggest a next
test but not prove this one.

## 2. Can it be trusted?

| Check | Fail means |
|-------|------------|
| **Split.** For a planned 50/50, the difference between the groups should be under about 3 × √(total units). With 20,400 visitors that is roughly 430 | The assignment or the counting is broken. Stop. Nothing below is valid |
| **Same unit** in the split and in the calculation | Splitting by account but counting sessions makes noise look like proof |
| **Full weeks**, at least one, better two | Weekday mix distorts it |
| **Fixed end.** Stopped when planned, or a method made for repeated looks | Checking daily and stopping at the first good day finds false winners far more often than the stated 5% |
| **No overlap** with a sale, an outage, a price change or another test | The cause is unclear |
| **Enough events** in each group, not only enough visitors | Rates move by chance |

## 3. State the effect

Give both groups' counts, rates, the absolute difference and the **95%
interval** for it. "4.0% to 4.4%, difference +0.4 points, interval −0.1 to +0.9"
tells the reader more than "up 10%".

- Use a statistics tool for the interval. If you have none, give the counts and
  name the calculation to run. Do not estimate a p-value in your head.
- An interval that includes zero does not prove that there is no effect. It says
  how large an effect is still possible. Compare its ends with the smallest
  effect worth having.
- Just above the threshold is not "nearly significant, so let us run longer".
  Extending until it works is the same fault as stopping early.

## 4. Segments

Report only the segments in the plan. With 20 unplanned ones, about one will look
significant by chance. Anything found there is an idea for the next test.

## 5. Decide

| Result | Recommendation |
|--------|----------------|
| Trusted, interval above zero and worth it, guards fine | Ship, and watch the same metric after release |
| Trusted, whole interval below the useful effect | Stop. Keep the simpler version |
| Trusted, interval wide | Not answered. Give the size needed, or decide on other grounds and say so |
| A guard metric got worse | Do not ship without the owner weighing both |
| Not trusted | Fix and run again. No result |

## Report

The decision, the effect with its interval, the checks with pass or fail, what
was not planned, and one sentence on what was learned even if nothing won. Expect
the effect after release to be somewhat smaller than measured: winners are
picked partly for good luck.
