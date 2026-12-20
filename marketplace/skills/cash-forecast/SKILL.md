---
name: cash-forecast
description: Build a 13-week cash forecast for a small business that shows in which week the money gets tight and what could be done. Use when someone asks whether they can pay wages, tax or a purchase, how long the money will last, or wants to plan payments.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: business-admin
  display-name: "Cash forecast"
  never: "Never moves money, delays a payment or contacts a customer or bank, and never gives tax, credit or insolvency advice."
---

# Cash forecast

Profit and cash are different things. An invoice sent today is profit today and
cash in six weeks, if at all. This forecast uses only the days on which money
moves.

## 1. Starting point

Today's balance of each account **from the bank**, not from the books. Note
overdraft limits apart and do not count them as money. Take out money that is not
yours to spend, such as tax collected or customer deposits, and show it on its own
line.

## 2. Money in, by week

- Open invoices: not on the due date but when **this customer** usually pays. Work
  out the typical delay from the past; if unknown, add two weeks and say so.
- Regular income, with its season.
- Expected new orders on a separate line marked "not certain".
- Loans and grants only with a signed paper and a date.

## 3. Money out, by week

Wages, social contributions, tax dates, rent, loan payments, suppliers, card
statements, insurance, subscriptions, the owner's own drawings. Go through the
last 12 months of statements for payments that occur **once a quarter or a year**.
They are what people forget.

Use amounts including sales tax, because that is what leaves the account, and add
the tax payment itself in its week.

## 4. The table

| Week from | Start | In, certain | In, likely | Out | End, certain only | End, with likely |
|-----------|-------|-------------|------------|-----|-------------------|------------------|

Each week's end is the next week's start. Check: first start + all in − all out =
last end.

Look at the **lowest point**, not at the last week. Also look within the week:
wages on Monday and the customer's money on Friday is a gap.

## 5. Test it

1. The largest customer pays four weeks late.
2. Likely income is a quarter lower.
3. One surprise, such as a repair.

Agree with the owner on a smallest balance to keep. Show in which week each case
goes below it.

## 6. Options, in order of ease

Send invoices at once and remind politely; agree on part payments with customers;
move a purchase; ask suppliers for a later date **before** the due date; talk to
the bank early. For each: the amount, the week it helps, what it costs, who must
agree.

If wages or taxes cannot be covered in any case, say it in the first line and
advise the owner to see an accountant or adviser **this week**. In many countries
duties start quickly in that situation.

## Report

"Lowest point: week of `<date>`, about `<amount>`, if `<assumption>`." Then the
table, the three cases, options, and all assumptions. Next week replace the
forecast by what really happened and write down why it differed. That is how it
becomes better.
