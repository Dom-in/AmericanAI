---
name: bank-reconciliation
description: Match a bank statement against the books for a period, explain every difference and list what must be corrected. Use when the bank balance and the bookkeeping do not agree, at month end, or when payments have to be matched to invoices.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: business-admin
  display-name: "Bank reconciliation"
  never: "Never posts or changes an entry, and never adds a balancing line to make the totals agree."
---

# Bank reconciliation

The aim is not a difference of zero. It is that every difference has a name.

## 1. Check the inputs

- The same account, currency and period in both.
- Opening balance in the books = the reconciled closing balance of last time. If
  not, an older period was changed. Find that first.
- Statement complete: opening balance + all lines = closing balance. If not, a page
  or a line is missing from the export.
- Which sign means money in? Exports differ, and so do bank and books.

## 2. Match in rounds

1. Same amount, same reference, date within a few days.
2. Same amount, name fits, date within about a week.
3. One to many: a card payout or a bulk transfer against several invoices, often
   less a fee.
4. What remains, by hand.

Never match by amount alone when the same amount occurs more than once. Mark each
match with its round, so that the weak ones can be looked at again.

## 3. Name what is left

| Left over | Usual reason | What happens |
|-----------|--------------|--------------|
| Only in the books, recent | On its way, not yet at the bank | Nothing. Must clear next period |
| Only in the books, old | Never paid, entered twice, wrong account | Ask. Do not carry it on for months |
| Only at the bank | Fee, interest, direct debit, unknown customer payment | To be booked, with its receipt |
| Amount differs | Fee taken off, currency, typing error | Correct the entry |

Tricks for finding the difference: divisible by 9 hints at swapped digits (540 and
450). An entry of exactly **half** the difference may carry the wrong sign. An
entry equal to the difference is missing on one side or doubled on the other.

A payment nobody knows, especially a small one or one to a new receiver, goes to
the owner **today**. The time to dispute a payment is limited.

## 4. Prove it

```
Balance on the statement                      ________
+ received in the books, not yet at the bank  ________
− paid in the books, not yet at the bank      ________
= corrected bank balance                      ________

Balance in the books                          ________
± entries still to be made (listed)           ________
= corrected book balance                      ________

Difference, must be 0                         ________
```

If it is not zero, write the amount as **unexplained** and stop there. Two errors
can cancel each other, so check also the number of lines and not only the sum.

## Report

The proof above, the open items with age in days, the entries proposed with the
paper that supports each, the questions for a person, and weak matches. Do not
decide about tax treatment; mark it for the bookkeeper. Show only the last four
digits of account numbers.
