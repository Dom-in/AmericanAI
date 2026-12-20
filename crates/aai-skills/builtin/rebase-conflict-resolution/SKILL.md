---
name: rebase-conflict-resolution
description: Rebase your own agent branch onto the current work branch, resolve conflicts so both sides' intent survives, re-run the checks, and update the remote safely. Use when your branch is behind the target branch, a pull request reports merge conflicts, or the owner asks you to bring a branch up to date.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
---

# Rebase and conflict resolution

A good rebase leaves your change applying cleanly on top of the latest work
branch, with nobody else's work lost. When in doubt, keep both changes and
ask, rather than picking a side.

## 1. Before you start

- Confirm which branch is yours and which is the target (for example `dev`).
  Only rebase a branch you own. Shared branches are never rewritten.
- Make sure your working tree is clean: commit or stash your work first.
- Note the current tip of your branch (`git rev-parse HEAD`) so you can get back to it.
- Fetch: `git fetch origin`, then rebase onto `origin/<target>`, not a stale local copy.

## 2. Rebase

```
git rebase origin/<target>
```

When it stops on a conflict:

1. `git status` lists the conflicted files. Look at one at a time.
2. For each conflict, understand both sides before editing:
   - **Theirs (the target branch)**: what did that commit set out to do? Read its message and diff (`git log -p origin/<target> -- <file>`).
   - **Yours**: what was your commit for?
3. Write the result that does both. Common cases:
   - Both added items to a list or match: keep both, in a sensible order.
   - They renamed or moved something you edited: apply your edit to the new name or place.
   - They changed a signature you call: update your call sites to the new form.
   - The two intents truly contradict: stop, keep the target's version, and ask the owner how to proceed.
4. Remove every conflict marker. Search for `<<<<<<<`, `=======` and `>>>>>>>` before continuing.
5. `git add <file>` and `git rebase --continue`.

If the rebase turns into a mess, `git rebase --abort` returns you to where you
started. That is a fine outcome; report it and ask.

## 3. Check the result

- Build and run the project's checks on the rebased branch, not just the files that conflicted. Code that merged without a textual conflict can still be broken.
- Read the final diff against the target (`git diff origin/<target>...HEAD`). It should contain your change and nothing else. Lines from the target branch must not appear as removed.

## 4. Update the remote

- Push only your own branch, and only with a lease:
  `git push --force-with-lease origin <your-branch>`.
  The lease refuses the push if someone else changed the branch since you fetched.
- Never force-push the work branch, the default branch, or anyone else's branch.
  If such a push seems necessary, stop and ask the owner.
- Do not rewrite history someone else has already built on, even on your branch, without telling them.

## Report

- Target branch and the commit you rebased onto.
- Each conflicted file, what each side intended, and how you combined them.
- Anything you could not combine and the question you are asking.
- The checks you ran after the rebase and their results.
- The push command used, or that you did not push and why.
