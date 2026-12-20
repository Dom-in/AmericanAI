---
name: playtest-report
description: Plan a playtest and turn what testers did and said into a ranked list of problems with evidence. Use when testing a game, mod, map or game mode with players, or when there is a pile of tester comments and nobody knows what to change first.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: community
  display-name: "Playtest report"
  never: "Never mixes tester numbers with guesses, never quotes testers by name without their consent, and never decides the design."
---

# Playtest report

Players are right about **where** it hurts and often wrong about the cure. Watch
what they do, then listen to what they say.

## 1. Before: one question

"Do new players find the second room without help in five minutes?" is a question.
"Is it fun?" is not. For each question write down what you would see if the answer
were no, and what you would change then.

- Who: people like the later players, who do not know the game. Friends are too
  kind, and the team knows too much.
- How many: about five for each kind of player show most of the big problems in
  understanding. Balance needs many more games, or data.
- Build number, map, settings, and known bugs so that nobody reports them again.

## 2. During

Say: "We are testing the game, not you. Think aloud. I will not help unless you are
stuck for `<n>` minutes." Then be quiet. Each explanation you give hides a problem.

| Time | Player | Where | What they did | What they said | Helped? |
|------|--------|-------|---------------|----------------|---------|

Note: first hesitation, deaths and where, rules they guessed wrongly, things never
used, when they looked at their phone, when they laughed. Recording voice or screen
needs consent beforehand.

## 3. Afterwards, the same for everyone

1. What was it about? How do you win?
2. When did you want to stop?
3. What did you try that did not work?
4. Tell me about one good moment.
5. What would you do in the next game?

Do not ask "Did you like the new weapon?". No defending, no explaining.

## 4. Sort

Divide each note into **seen**, **said** and **suggested**. Behind a suggestion
look for the problem: "Give me more health" may mean "I did not see where the shots
came from".

| Problem | Seen at | Said by | Phase | Weight | Bug, understanding, balance or taste |
|---------|---------|---------|-------|--------|---------------------------------------|

Write "4 of 5 testers", never "80%". Weight: 3 stopped or could not go on; 2
frustrated or misunderstood the rules; 1 noticed. A problem in the first ten minutes
moves up, because later nobody is there to see the rest.

Win rates from a handful of games say nothing about balance. Note them as a hint for
a larger test.

If testers contradict each other, look at who they are: beginners and experts often
need different things.

## Report

1. The answer to the question from step 1: yes, no, or not clear, with evidence.
2. At most five problems, with the moment each was seen and the likely cause marked
   as a guess.
3. What worked and must stay.
4. Bugs on a separate list, with steps and build number.
5. Wishes, counted and not promised.
6. For each problem **two** possible changes and how the next test would show which
   one is better.
