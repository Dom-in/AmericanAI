---
name: reorder-point-check
description: Work out when to reorder each product and how much, from real sales and delivery times, and show which items will run out and which tie up money. Use when a shop, workshop or warehouse keeps running out, has too much stock, or orders by feeling.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: business-admin
  display-name: "Reorder point check"
  never: "Never places an order or changes stock figures. It proposes quantities for a person to approve."
---

# Reorder point check

## 1. Data, with a reality check

For each item: stock on the shelf, already ordered, promised to customers, sales
for each week of the last 6 to 12 months, supplier, real delivery time, pack size,
minimum order, cost, shelf life.

- Count five to ten important items by hand. If the system is wrong there, correct
  the stock first. Calculating with wrong stock is wasted effort.
- **Weeks with nothing in stock are not weeks without demand.** Leave them out of
  the average, or sales will look too low and you will run out again.
- Take out one-off bulk orders and mark promotions.
- Delivery time is from the decision to order until it stands on the shelf, worked
  out from past orders and not from the supplier's promise. Note the longest one.

## 2. Sort before calculating

Sort by yearly sales value. The small group that makes up about 80% of it gets
weekly attention, and the long tail gets a simple rule. Add cheap parts without
which other things cannot be sold.

## 3. Calculate

```
reserve       = (highest weekly sales × longest delivery time in weeks)
              − (average weekly sales × average delivery time in weeks)
reorder point = average weekly sales × average delivery time + reserve
available     = on the shelf + on order − promised
order when available ≤ reorder point
```

Example: 10 a week on average, 16 at most; delivery takes 2 weeks, 3 at worst.
Reserve = 48 − 20 = 28. Reorder point = 20 + 28 = **48**.

This simple reserve is deliberately careful. For expensive, slow or perishable
items choose a smaller one, and say out loud that it will sometimes run out.

**How much:** enough for the period between orders, rounded to pack size, at least
the minimum order. Then check the room, the cash, the shelf life, and whether the
discount for a larger quantity is worth the money it ties up.

Fewer than about ten sales a year: do not use the formula. Keep one or two, or
order on request.

Season: use the same weeks of last year, adjusted for the present level, and not
the average of the last months.

## 4. Report

| Item | Available | Lasts for (weeks) | Reorder point | Order now | Reason or doubt |
|------|-----------|-------------------|---------------|-----------|-----------------|

1. **Will run out before a delivery can arrive**: today, with a substitute.
2. **Order this week.**
3. **Too much**: more than about six months of sales, with the money tied up and an
   idea such as a bundle, a lower price or a return.
4. Items with doubtful data, and what to count.

Total cost of the proposal, compared with the money available. Look again in a
month: which items ran out, and was it the demand, the delivery time or the stock
figure that was wrong?
