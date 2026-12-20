---
name: safe-bulk-file-changes
description: Plan a rename, move, sort, convert or clean-up of many files so it can be previewed, checked and undone. Use when someone wants to organise a folder, rename hundreds of photos, remove duplicates, or run a script that touches many files at once.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: automation
  display-name: "Safe bulk file changes"
  never: "Never moves, renames or deletes files itself. It prepares a plan, a preview and an undo list for a person to approve."
---

# Safe bulk file changes

One wrong pattern on 5,000 files takes a second to run and days to repair. The
order is always: list, preview, small trial, full run, count.

## 1. Look first

- Confirm the exact folder, and whether subfolders are included.
- Count files and total size by type.
- Is the folder synchronised to a cloud drive or used by a program? Then changes
  spread to other devices or break links, and the plan must say so.
- Is there a backup, and has anyone opened a file from it? If not, making a copy
  is step one.

## 2. Write the rule and its exceptions

State the rule in one sentence and show ten real examples, chosen to be awkward:

- names with spaces, accents, emoji, leading dots or no extension;
- names that differ only in upper and lower case, which normally clash on
  Windows and macOS;
- two files that would receive the same new name;
- very long paths, read-only files and files that are open;
- numbers that need leading zeros to sort correctly;
- photo dates: date taken, date copied and date in the name often disagree. Ask
  which one wins.

## 3. Preview

Produce the full list before anything changes:

| Old path | New path | Action | Problem |
|----------|----------|--------|---------|

Every conflict goes to a person. The rule must never overwrite an existing file.

## 4. Duplicates and deletion

- Two files are duplicates only when their **contents** are identical, compared
  by size and checksum. Equal names or similar pictures are only candidates.
- Move the extra copies to a dated holding folder instead of deleting them. The
  person empties it after a few weeks.

## 5. If a script is wanted

It must: show the preview by default and need an explicit option to act; check
that the target does not exist; write each planned action to an undo list
**before** doing it and mark it done after; stop at the first unexpected error;
and be safe to run a second time.

Trial it on a copy of about 20 files, including the awkward ones.

## Hand over

The rule, the preview list, the conflicts to decide, the undo list format and
the steps to reverse. After the run, compare: files before equals files after
plus files in the holding folder. If not, stop and find the difference.
