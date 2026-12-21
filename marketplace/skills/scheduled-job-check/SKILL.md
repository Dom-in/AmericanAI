---
name: scheduled-job-check
description: Check scheduled jobs such as cron entries, timers or workflow schedules for wrong times, time-zone and daylight-saving surprises, overlapping runs, silent failures and missing alerts. Use when setting up a recurring job, when a job ran twice, at the wrong hour or not at all, or when reviewing a list of jobs.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: automation
  display-name: "Scheduled job check"
  never: "Never starts, stops, edits or deletes a job. It reports what it found and proposes changes for the owner to make."
---

# Scheduled job check

## 1. List every job

| Job | Schedule as written | Means in words | Time zone | What it does | Owner |
|-----|---------------------|----------------|-----------|--------------|-------|

Translate each schedule into words and read it back: `0 3 * * 1-5` is "03:00 on
weekdays". Many mistakes show up here, such as day-of-month and day-of-week both
set (in classic cron that means either, not both), or `*/45` in the minute field
running at :00 and :45, not every 45 minutes.

## 2. Time

- **Which zone?** Server cron usually uses the machine's zone; hosted schedulers
  often use UTC. Write the zone next to every schedule.
- **Daylight saving.** Jobs between 01:00 and 03:00 local time can be skipped or
  run twice on change days. Use UTC, or move them out of that window.
- **Month ends.** A job on the 31st does not run in 30-day months. "Last day of
  the month" needs special handling.
- **Business hours.** If it must run before people start, check that it also
  finishes before then on the longest day.

## 3. Runs that meet

- How long does a run take on the worst day? If it can be longer than the gap,
  two copies will run at once. Ask for a lock or a "skip if still running".
- Do jobs that touch the same data start at the same minute? Spread them.
- Many jobs at exactly :00 load the machine and outside services together.

## 4. Failure

For each job ask:

1. **Who notices if it fails?** Exit code checked, error sent somewhere a person
   reads. Output sent to nowhere is a silent failure.
2. **Who notices if it does not run at all?** Only a check from outside (a
   heartbeat that expects a signal) catches a job that never started.
3. **Can it run again safely?** Running twice must not send two invoices or
   double a count. If it is not safe, say what would make it safe.
4. **Can it catch up?** After a machine was off for a night, does the missed run
   happen, and should it?
5. **Retries** with a limit and a pause, not forever.

## 5. Environment

Scheduled runs often get a smaller environment than a person's shell: a short
`PATH`, no profile, a different user and working folder. Look for relative
paths, tools found only by `PATH`, and settings read from a person's home folder.
Secrets come from the scheduler's secret store, not from the job line.

## 6. Report

| Job | Problem | Harm | Proposed change |
|-----|---------|------|-----------------|

Harm in plain words: "reports may be sent twice on 29 March". Order by harm.
Write proposed schedules both as the expression and in words.

## Hand over

The table, the jobs with no failure alert, the jobs that are not safe to run
twice, and questions about runtime or ownership that only a person can answer.
