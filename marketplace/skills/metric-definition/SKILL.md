---
name: metric-definition
description: Write down exactly what a business number means, so that two people who calculate it get the same result. Use when teams argue over a figure, when a dashboard or goal is being set up, or when a metric such as active users, churn or conversion has no written definition.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: data-analytics
  display-name: "Metric definition"
  never: "Never sets a target or picks the official definition alone. It shows the choices and the effect of each, and the owner decides."
---

# Metric definition

"Active users went up" is not a fact until somebody has said what active means.

## 1. Start from the decision

Who looks at the number, how often, and what would they do differently if it
moved? If nobody can answer, propose not tracking it.

## 2. Settle the choices

Go through them one at a time. For each, show the options and, with data at hand,
what the number would be under each.

| Choice | Example question |
|--------|------------------|
| Unit | People, accounts, devices or orders? |
| Event | Opened the app, or did something useful in it? |
| Period | Calendar month or last 30 days? Which time zone? |
| Numerator and denominator | Churn of whom: customers at the start of the month, or all? |
| Who is out | Staff, test accounts, free trials, bots |
| Late changes | Is a refund next month taken from this month or that one? |
| Money | With or without tax, at which exchange rate, booked or paid? |
| Missing data | Zero, unknown or excluded? |

For rates, the denominator causes most arguments. Write it in words.

## 3. Write the card

```markdown
# <Name>

**In one sentence:** <what it counts, for whom, in which period>
**Formula:** <numerator> ÷ <denominator>
**Includes:** <list>  **Excludes:** <list>
**Time:** <window, time zone, when it is final>
**Source:** <system and table or report>
**Owner:** <who decides about changes>
**Worked example:** <small made-up data and the result>
**Does not tell you:** <what it is often misread as>
**Can be gamed by:** <how it could rise while things get worse>
**Read together with:** <the counter metric>
**Version:** <date, what changed>
```

The worked example matters most. Use five to ten rows including one awkward case,
and have another person calculate it from the card alone. If they get a different
number, fix the card, not the person.

## 4. Check it against reality

- Calculate one closed period and compare with the number used so far. Explain
  the difference in words.
- Follow three real cases: do they count as you would expect?
- Does it move when the business moves? A total that can only grow tells little.

## 5. Changing a definition

Never change it quietly. Show old and new side by side for at least a few
periods, mark the date on every chart, and recalculate history or draw a break in
the line.

## Hand over

The card marked **proposed**, the choices still open with the number under each
option, and where the old definition is still in use.
