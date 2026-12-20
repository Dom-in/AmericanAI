---
name: spreadsheet-formula-audit
description: Check the formulas and structure of a spreadsheet for errors that still produce a believable number, such as ranges that miss rows, typed-over formulas and mixed units. Use when someone relies on a spreadsheet for money, planning or reporting, has inherited one, or says a total looks wrong.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: data-analytics
  display-name: "Spreadsheet formula audit"
  never: "Never changes the spreadsheet. It reports each problem with its cell and a proposed formula for a person to apply."
---

# Spreadsheet formula audit

The dangerous errors do not show `#REF!`. They show a number that looks fine.

## 1. Check what you can really see

Can you see the **formulas**, or only the values? An export to CSV has no
formulas, no hidden sheets and only one sheet. If that is what you have, say that
this is a check of values, and ask for the formulas of the key cells.

List all sheets including hidden ones, then the few output cells people actually
use. Trace backwards from those instead of reading the file from A1.

## 2. Look for these

| Problem | How to find it |
|---------|----------------|
| Range misses rows | Compare the last row in each `SUM` with the last row of data. New rows added at the bottom are the usual cause |
| Formula typed over | In a column of equal formulas, one cell holds a plain number |
| Reference slid when copied | A rate or total that should be fixed with `$` is not |
| Approximate lookup | `VLOOKUP` or `MATCH` without the exact-match argument on unsorted data returns a wrong row and no error |
| Error swallowed | `IFERROR(...,0)` turns "not found" into zero |
| Counted twice | A grand total that includes the subtotals |
| Averages of averages | Groups of different size averaged as if equal |
| Text that looks like a number | Not included in sums. Often left-aligned, or has a stray space |
| Hidden or filtered rows | `SUM` includes them, the eye does not |
| Units | Thousands with units, net with gross, two currencies, 5 with 5% |
| Dates | Day and month swapped for days up to 12; dates stored as text |
| Constants inside formulas | `*1.23` with no label and no date |

## 3. Recalculate independently

Do not only read. For each output that matters:

1. Recompute it by another route, for example from raw rows instead of subtotals.
2. Cross-foot: the sum of the row totals equals the sum of the column totals.
3. Change one input by a round amount and predict the output first. If the
   result differs from the prediction, one of you is wrong. Find out which.
4. Test zero, empty and negative input where they can occur.

Show the arithmetic. If you have no tool to calculate with, keep to small sums,
write them out, and mark large ones "to be confirmed in the sheet".

## 4. Report

| Cell | Problem | Effect on the result | Proposed formula | Certainty |
|------|---------|----------------------|------------------|-----------|

Order by effect on the output, with the corrected figure beside the present one.
Keep "wrong now" apart from "will go wrong later", such as a range that ends
exactly at today's last row.

End with: outputs you confirmed, outputs you could not, and three protections
that suit this sheet. Examples are inputs on one sheet with units, a visible
check cell that must be zero, and locked formula cells.
