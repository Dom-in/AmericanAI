---
name: regression-bisect
description: Find the exact change that introduced a bug by halving the history between a good and a bad version, then confirm that it is the cause. Use when something used to work, when nobody knows which update broke it, or when performance dropped between two releases.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
  display-name: "Regression bisect"
  never: "Never blames a commit or its author from reading the log alone. The change is confirmed by testing with and without it."
---

# Regression bisect

Halving finds one bad change among 1,000 in about ten tests. It only works when
the test for "bad" is the same every time, so most of the care goes there.

## 1. Build one reliable test

- Write a yes-or-no check that takes as little time as possible: a command with
  an exit code, or three clicks and one thing to look at.
- For slowness pick a number clearly between the two states. If good is 200 ms
  and bad is 900 ms, use 500. Take the median of several runs.
- Run it three times on the bad version. If the answers differ, fix the check
  first: one wrong answer sends the search to the wrong half.

## 2. Prove both ends

Actually test the version believed to be good. People are often wrong about it.
If the old version is now bad too, the cause is **outside the code**: data,
configuration, a service, an expired certificate, the operating system or an
unpinned dependency. Stop and look there.

## 3. Halve

Work in a separate copy of the repository so nobody's open work is disturbed.
With git the sequence is `git bisect start`, `git bisect bad`,
`git bisect good <version>`, then test and answer until it names a commit, and
`git bisect reset` at the end. `git bisect run <command>` automates it: exit
code 0 is good, 125 means "cannot test this one", any other code from 1 to 127
is bad, and higher codes stop the search.

- A version that does not build is **skipped**, never marked bad.
- Rebuild fully at each step, and install the dependencies of that version.
  Leftover build output gives false answers.
- If you cannot run commands, give the person one version at a time with the
  check, and keep the table.

| # | Version | Built | Result | Note |
|---|---------|-------|--------|------|

## 4. Confirm the suspect

1. Test its parent again: good. Test it again: bad.
2. On the newest version, undo only that change if it can be undone cleanly. The
   bug should go.
3. Explain the mechanism in two sentences. If the commit only exposed an older
   bug, say so, because undoing it would hide the real one.

If the named commit is a merge, test inside the merged branch. If it only
updates a dependency, repeat the search in that dependency's versions.

## Report

The commit and its purpose, the check used, the table, how it was confirmed, and
two options: undo it now, or fix forward. Say what undoing would take away.
