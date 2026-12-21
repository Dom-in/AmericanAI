//! Whether a lesson helped: how often the same problem came up before it was
//! learned, against how often it came up in later similar work that was given
//! the lesson. Counts of recorded tasks only.
//!
//! "Similar" is the same employee and the same kind of work. The task the
//! lesson came from counts before, never after: redoing it is not later work.

use aai_core::id::TaskId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Later tasks needed before anything is said about a lesson, at least.
pub const MIN_LATER_TASKS: u32 = 3;

/// Tasks with the problem, of tasks that could have had it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tally {
    pub with_problem: u32,
    pub tasks: u32,
}

impl Tally {
    pub(super) fn add(&mut self, problem: bool) {
        self.tasks += 1;
        self.with_problem += u32::from(problem);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Not enough later work, or no clear difference yet.
    NotEnoughData,
    /// The problem came up at most half as often as before.
    Helped,
    /// It came up as often as before, or did not clearly drop in twice the
    /// work that was needed to tell.
    DidNotHelp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Measure {
    pub before: Tally,
    pub after: Tally,
    /// Later tasks needed before a verdict.
    pub needed: u32,
    pub verdict: Verdict,
}

impl Measure {
    pub fn of(before: Tally, after: Tally) -> Self {
        let needed = needed(before);
        Self {
            before,
            after,
            needed,
            verdict: verdict(before, after, needed),
        }
    }
}

/// Enough later tasks that the problem should have come up at least once
/// more had nothing changed.
fn needed(before: Tally) -> u32 {
    if before.with_problem == 0 {
        return MIN_LATER_TASKS;
    }
    before
        .tasks
        .div_ceil(before.with_problem)
        .max(MIN_LATER_TASKS)
}

fn verdict(before: Tally, after: Tally, needed: u32) -> Verdict {
    if before.with_problem == 0 || after.tasks < needed {
        return Verdict::NotEnoughData;
    }
    // Rates compared as fractions, without rounding.
    let was = u64::from(before.with_problem) * u64::from(after.tasks);
    let is = u64::from(after.with_problem) * u64::from(before.tasks);
    if is * 2 <= was {
        Verdict::Helped
    } else if is >= was || after.tasks >= needed * 2 {
        Verdict::DidNotHelp
    } else {
        Verdict::NotEnoughData
    }
}

/// What the records say about one task: when it got to a point where the
/// problem would have shown, and when it did show.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TaskRecord {
    pub work_kind: String,
    /// Failures were recorded from its start, so none means none.
    pub recorded: bool,
    /// Handed in or finished without a review.
    pub done: Vec<DateTime<Utc>>,
    pub accepted: Vec<DateTime<Utc>>,
    pub sent_back: Vec<DateTime<Utc>>,
    /// Failures with their signature.
    pub failures: Vec<(String, DateTime<Utc>)>,
}

/// The signature of a review that sent the work back.
pub const SENT_BACK: &str = "sent_back";

impl TaskRecord {
    /// Whether the problem came up in the part of the record `within`
    /// selects; `None` when nothing there could have shown it.
    fn problem(&self, signature: &str, within: impl Fn(&DateTime<Utc>) -> bool) -> Option<bool> {
        let any = |v: &[DateTime<Utc>]| v.iter().any(&within);
        if signature == SENT_BACK {
            // Only a review can send work back.
            let back = any(&self.sent_back);
            return (back || any(&self.accepted)).then_some(back);
        }
        let mut failed = self.failures.iter().filter(|(_, at)| within(at)).peekable();
        let seen =
            failed.peek().is_some() || (self.recorded && (any(&self.done) || any(&self.accepted)));
        let same = failed.any(|(s, _)| s == signature);
        seen.then_some(same)
    }
}

/// What is being measured.
#[derive(Debug, Clone, PartialEq)]
pub struct Subject<'a> {
    pub signature: &'a str,
    pub work_kind: &'a str,
    pub origin: Option<TaskId>,
    pub learned_at: DateTime<Utc>,
    /// First time each task was given it since it is in use.
    pub given: &'a HashMap<TaskId, DateTime<Utc>>,
}

/// Measure over the employee's tasks.
pub fn measure(subject: &Subject<'_>, tasks: &HashMap<TaskId, TaskRecord>) -> Measure {
    let (mut before, mut after) = (Tally::default(), Tally::default());
    for (id, t) in tasks {
        if t.work_kind != subject.work_kind {
            continue;
        }
        if let Some(p) = t.problem(subject.signature, |at| *at <= subject.learned_at) {
            before.add(p);
        }
        if Some(*id) == subject.origin {
            continue;
        }
        let Some(given) = subject.given.get(id) else {
            continue;
        };
        if let Some(p) = t.problem(subject.signature, |at| at > given) {
            after.add(p);
        }
    }
    Measure::of(before, after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t(with_problem: u32, tasks: u32) -> Tally {
        Tally {
            with_problem,
            tasks,
        }
    }

    #[test]
    fn nothing_is_said_from_too_little_work() {
        assert_eq!(
            Measure::of(t(1, 1), t(0, 2)).verdict,
            Verdict::NotEnoughData
        );
        // One in ten before: three good tasks prove nothing.
        let m = Measure::of(t(1, 10), t(0, 3));
        assert_eq!((m.needed, m.verdict), (10, Verdict::NotEnoughData));
        assert_eq!(
            Measure::of(t(0, 5), t(0, 50)).verdict,
            Verdict::NotEnoughData
        );
    }

    #[test]
    fn helped_and_did_not_help() {
        assert_eq!(Measure::of(t(1, 1), t(0, 3)).verdict, Verdict::Helped);
        assert_eq!(Measure::of(t(2, 3), t(1, 3)).verdict, Verdict::Helped);
        assert_eq!(Measure::of(t(1, 1), t(3, 3)).verdict, Verdict::DidNotHelp);
        assert_eq!(Measure::of(t(1, 3), t(1, 3)).verdict, Verdict::DidNotHelp);
        // Somewhat better: wait for more, then decide.
        assert_eq!(
            Measure::of(t(1, 1), t(2, 3)).verdict,
            Verdict::NotEnoughData
        );
        assert_eq!(Measure::of(t(1, 1), t(4, 6)).verdict, Verdict::DidNotHelp);
    }

    #[test]
    fn only_similar_later_work_that_was_given_the_lesson_counts() {
        let at = |h| Utc.with_ymd_and_hms(2026, 12, 21, h, 0, 0).unwrap();
        let rec = |kind: &str, done: u32, failed: Option<u32>| TaskRecord {
            work_kind: kind.into(),
            recorded: true,
            done: vec![at(done)],
            failures: failed
                .map(|h| ("step_limit".to_string(), at(h)))
                .into_iter()
                .collect(),
            ..Default::default()
        };
        let ids: Vec<TaskId> = (0..5).map(|_| TaskId::new()).collect();
        let mut origin = rec("docs", 9, Some(5));
        origin.done = vec![at(9)];
        let tasks = HashMap::from([
            (ids[0], origin),               // where it was learned, redone later
            (ids[1], rec("docs", 4, None)), // before
            (ids[2], rec("docs", 8, None)), // later, given the lesson
            (ids[3], rec("docs", 8, None)), // later, never given it
            (ids[4], rec("code", 8, None)), // other work
        ]);
        let given = HashMap::from([(ids[0], at(7)), (ids[2], at(7)), (ids[4], at(7))]);
        let m = measure(
            &Subject {
                signature: "step_limit",
                work_kind: "docs",
                origin: Some(ids[0]),
                learned_at: at(6),
                given: &given,
            },
            &tasks,
        );
        assert_eq!((m.before, m.after), (t(1, 2), t(0, 1)));
    }

    #[test]
    fn work_nobody_reviewed_says_nothing_about_send_backs() {
        let now = aai_core::now();
        let mut r = TaskRecord {
            recorded: true,
            done: vec![now],
            ..Default::default()
        };
        assert_eq!(r.problem(SENT_BACK, |_| true), None);
        assert_eq!(r.problem("step_limit", |_| true), Some(false));
        // Done before failures were recorded: whether it had one is not known.
        r.recorded = false;
        assert_eq!(r.problem("step_limit", |_| true), None);
    }
}
