---
name: dashboard-review
description: Review a dashboard or report for whether it answers its readers' questions, whether its charts tell the truth, and whether its numbers can be trusted, then propose a simpler layout. Use when a dashboard is new, when nobody uses it, when people read different things from it, or before it is shown to leadership or customers.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: data-analytics
  display-name: "Dashboard review"
  never: "Never edits the live dashboard or its data sources. It reports findings and proposes a layout for its owner."
---

# Dashboard review

## 1. Who reads it, for what

Ask the owner, or infer and mark as a guess:

- the two or three people or roles who use it;
- the decisions they take with it, and how often;
- the question each of them asks first when they open it.

A dashboard that answers no decision is a report; say so.

## 2. Go through each chart

| Chart | Question it answers | Problem | Fix |
|-------|---------------------|---------|-----|

**Truth**
- Bar and area charts start at zero. A cut axis makes small changes look huge.
- Two y-axes on one chart suggest links that are not there; split it.
- Percentages show their base: "12% of 40 orders" differs from "12% of 40,000".
- Time series: is the last period complete? A half-finished month looks like a
  drop. Mark it or leave it out.
- Averages hide spread; for skewed data (revenue, wait times) show the median
  or a distribution.
- Pie charts with more than four slices, 3D effects and stacked bars with many
  layers are hard to read correctly.

**Clarity**
- The title says the finding or the question, not just the metric name.
- Units, time zone and date range visible on the chart.
- Colour means the same thing everywhere. Red only for bad, and never as the
  only signal, since many people do not see red and green apart.
- Comparisons that matter are next to each other: this period against the last
  or against the target.

**Trust**
- Each metric has a written definition and a source. Two charts with the same
  name must give the same number.
- Data freshness is shown: "updated 09:00 UTC".
- Filters are visible; a hidden default filter misleads.
- Spot-check two or three numbers against the source system. Record what you
  compared and whether it matched.

## 3. Layout

- The most important number top left, with its comparison.
- Then the few charts that explain why it moved.
- Detail tables at the bottom or one click away.
- Remove charts nobody named in step 1. Fewer charts get read more.

Sketch the proposed layout as a list or a simple grid in text.

## 4. Report

1. Summary in three sentences: does it serve its readers, the biggest problem,
   the biggest quick win.
2. The chart table, ordered by harm. Misleading charts first.
3. The proposed layout.
4. Metrics that need a definition or an owner.

Be specific: "The revenue chart's axis starts at 80k, so a 3% dip looks like a
crash" rather than "axis issues".

## Hand over

The report, the spot-checks done with their result, and questions for the
owner about readers or definitions.
