---
name: game-economy-check
description: Check the money and items of a multiplayer game or role-play server for inflation, exploits and unfair grind by adding up what comes in, what goes out and what players earn per hour. Use when prices run away, new players cannot catch up, one job pays too much, or before adding jobs, shops or rewards.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: community
  display-name: "Game economy check"
  never: "Never changes live values or player balances, and never recommends selling chance-based rewards to players for real money."
---

# Game economy check

Money in a game appears from nothing and has to disappear again somewhere. Most
broken economies have good sources and weak drains.

## 1. Map it

| Source (creates money) | Per action | Limit | Needs risk or skill? |
|------------------------|------------|-------|----------------------|

| Drain (destroys money) | Cost | How often | Can it be avoided? |
|------------------------|------|-----------|--------------------|

Trading between players is neither: it only **moves** money. Include forgotten
sources: start money, daily bonus, refunds, selling to the shop, admin gifts,
events.

## 2. Earnings per hour

For every activity, measured by playing it or from logs, including travel, waiting,
fuel, tools and failures:

```
net per hour = (reward × success rate − costs) × runs per hour
```

Compare a beginner and an expert, alone and in a group. Put the risky and the
interesting ones above the safe ones. If one activity pays more than about twice its
equals, everybody will do it. If it can be done without sitting at the keyboard, it
should pay almost nothing.

## 3. Prices in hours, not in money

| Item | Price | Hours for a new player | Hours for a regular | Intended? |
|------|-------|------------------------|---------------------|-----------|

Decide the intended hours first and calculate the price from them. The first useful
thing should come within the first session.

## 4. Look at the real figures

Ask for figures without names: total money per week, created and destroyed per week,
the middle balance and the share of the richest 1%, sorted by playing time.

- Created is above destroyed week after week, while the number of players stays
  level: inflation.
- Average far above the middle: a few hold almost everything. New shop prices based
  on the average shut out everyone else.

## 5. Hunt for loops

- Buy here, sell there or take apart for more than it cost?
- Craft from parts that cost less than the result pays, without limit?
- Disconnect, die or restart between paying and receiving?
- Two accounts passing on the start bonus?
- Negative amounts, decimals, very large numbers?
- Is the reward decided by the server, or does it trust the player's computer?

Describe a loop to the owner and the team only, and not in a public channel.

## 6. Change it gently

Repairs, rent, fuel, fees and cosmetics are good drains: they grow with wealth and
do not punish beginners. Prefer a new drain or a cap to cutting wages, because
a loss annoys people more than a missing gain. Change one or two values at a time by 10 to
25%, announce it, and wait a week or two. Taking money away or resetting is the last
resort and a decision for the owner.

## Report

The three biggest causes with figures, a table of proposed values with the old ones
beside them, the expected effect in hours, what to measure and when, and how to go
back. Mark measured values and guesses.
