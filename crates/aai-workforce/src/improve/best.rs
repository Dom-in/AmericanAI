//! Who, or which AI model, does a kind of work best: counts of finished
//! tasks that went wrong at least once (sent back, failed or stuck), side by
//! side. Information for the owner; nothing is assigned or switched by it.
//!
//! Only comparable work is counted: the same company and the same kind of
//! work, done by one employee, and for a model by that model alone from start
//! to finish. Work of the kind "other" can be anything, so it is left out.
//! Below [`ENOUGH_TASKS`] on either side, or without a clear difference, that
//! is what is said.

use super::effort::Effort;
use super::measure::Tally;
use super::store::{CHAT_REPLY, ImproveStore, RECORDED, WORK_KIND, internal};
use crate::learning::LessonRecorder;
use aai_core::CoreResult;
use aai_core::id::CompanyId;
use serde::Serialize;
use sqlx::Row;
use std::collections::BTreeMap;

/// Comparable tasks each side needs before anything is said.
pub const ENOUGH_TASKS: u32 = 10;
/// The better one must have been spared at least this many problems, so one
/// unlucky task never decides.
const CLEAR_DIFFERENCE: u64 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Compared {
    Employees,
    Models,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Best {
    NotEnoughData,
    NoClearDifference,
    /// The first of the options did clearly better than every other one with
    /// enough work.
    First,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Candidate {
    /// The employee's id, or the model's name.
    pub id: String,
    pub name: String,
    pub tally: Tally,
    /// What a usual one of these tasks took. For the owner to see; it does
    /// not count in the verdict.
    pub usual: Effort,
}

/// One kind of work that several employees, or several models, have done.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BestFor {
    pub work_kind: String,
    pub compared: Compared,
    /// The best first; those with too little work after the others.
    pub options: Vec<Candidate>,
    pub verdict: Best,
    /// Tasks each needs before anything is said.
    pub needed: u32,
}

/// `a` had problems clearly less often than `b`.
fn clearly_better(a: Tally, b: Tally) -> bool {
    let (ap, at) = (u64::from(a.with_problem), u64::from(a.tasks));
    let (bp, bt) = (u64::from(b.with_problem), u64::from(b.tasks));
    // At most half as often, and by enough tasks: b's rate over a's work.
    ap * bt * 2 <= bp * at && bp * at >= (ap + CLEAR_DIFFERENCE) * bt
}

fn compare(work_kind: String, compared: Compared, mut options: Vec<Candidate>) -> BestFor {
    let enough = |c: &Candidate| c.tally.tasks >= ENOUGH_TASKS;
    options.sort_by(|a, b| {
        let rate = |c: &Candidate, other: &Candidate| {
            u64::from(c.tally.with_problem) * u64::from(other.tally.tasks)
        };
        enough(b)
            .cmp(&enough(a))
            .then_with(|| rate(a, b).cmp(&rate(b, a)))
            .then_with(|| b.tally.tasks.cmp(&a.tally.tasks))
            .then_with(|| a.name.cmp(&b.name))
    });
    let judged: Vec<&Candidate> = options.iter().filter(|c| enough(c)).collect();
    let verdict = match judged.split_first() {
        None | Some((_, [])) => Best::NotEnoughData,
        Some((first, rest)) if rest.iter().all(|o| clearly_better(first.tally, o.tally)) => {
            Best::First
        }
        Some(_) => Best::NoClearDifference,
    };
    BestFor {
        work_kind,
        compared,
        options,
        verdict,
        needed: ENOUGH_TASKS,
    }
}

/// By id, with what each of their tasks took.
type Options = BTreeMap<String, (Candidate, Vec<Effort>)>;

impl LessonRecorder {
    /// Side by side, for every kind of work more than one employee or model
    /// has done in the company. Kinds with something to say come first.
    pub async fn who_does_best(&self, company: CompanyId) -> CoreResult<Vec<BestFor>> {
        let effort = self.improve.effort(company).await?;
        let mut groups: BTreeMap<(Compared, String), Options> = BTreeMap::new();
        for t in self.improve.finished_work(company).await? {
            // Without a record of its calls, what a task took is not known.
            let took = effort.get(&t.task).copied().unwrap_or_default();
            let mut add = |compared, id: String, name: String| {
                let (one, all) = groups
                    .entry((compared, t.work_kind.clone()))
                    .or_default()
                    .entry(id.clone())
                    .or_insert_with(|| {
                        let one = Candidate {
                            id,
                            name,
                            tally: Tally::default(),
                            usual: Effort::default(),
                        };
                        (one, Vec::new())
                    });
                one.tally.add(t.problem);
                all.push(took);
            };
            add(Compared::Employees, t.employee, t.employee_name);
            if let Some(model) = t.model {
                add(Compared::Models, model.clone(), model);
            }
        }
        let mut out: Vec<BestFor> = groups
            .into_iter()
            .filter(|(_, options)| options.len() > 1)
            .map(|((compared, kind), options)| {
                let options = options.into_values().map(|(one, all)| Candidate {
                    usual: Effort::usual(&all),
                    ..one
                });
                compare(kind, compared, options.collect())
            })
            .collect();
        out.sort_by_key(|b| match b.verdict {
            Best::First => 0,
            Best::NoClearDifference => 1,
            Best::NotEnoughData => 2,
        });
        Ok(out)
    }
}

/// A task with an outcome that one employee worked on alone.
struct Finished {
    task: String,
    work_kind: String,
    employee: String,
    employee_name: String,
    /// The model that did all of it, if one did.
    model: Option<String>,
    problem: bool,
}

impl ImproveStore {
    async fn finished_work(&self, company: CompanyId) -> CoreResult<Vec<Finished>> {
        // Runs in a coding app have no model of ours, so they leave `models` short of `runs`.
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT t.id, {WORK_KIND} AS work_kind, e.id AS employee_id, e.name AS employee_name, \
                    COUNT(*) AS runs, COUNT(json_extract(r.state, '$.current_model.model_id')) AS models, \
                    COUNT(DISTINCT json_extract(r.state, '$.current_model.model_id')) AS different, \
                    SUM(COALESCE(json_extract(r.state, '$.model_switches'), 0)) AS switches, \
                    MAX(json_extract(r.state, '$.current_model.model_id')) AS model, \
                    EXISTS (SELECT 1 FROM work_failures f WHERE f.task_id = t.id) AS problem \
             FROM tasks t JOIN employees e ON e.id = t.assignee_id AND e.status <> 'retired' \
             JOIN agent_runs r ON r.task_id = t.id \
             WHERE t.company_id = ? AND {WORK_KIND} NOT IN ('other', '{CHAT_REPLY}') AND {RECORDED} \
               AND NOT EXISTS (SELECT 1 FROM employee_learning_settings s WHERE s.employee_id = e.id AND s.enabled = 0) \
               AND (t.status = 'completed' OR EXISTS (SELECT 1 FROM work_failures f WHERE f.task_id = t.id)) \
             GROUP BY t.id HAVING COUNT(DISTINCT r.employee_id) = 1 AND MIN(r.employee_id) = t.assignee_id"
        )))
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?;
        rows.iter()
            .map(|r| {
                let get = |c: &str| r.try_get::<String, _>(c).map_err(internal);
                let n = |c: &str| r.try_get::<i64, _>(c).map_err(internal);
                let alone =
                    n("models")? == n("runs")? && n("different")? == 1 && n("switches")? == 0;
                let model: Option<String> = r.try_get("model").map_err(internal)?;
                Ok(Finished {
                    task: get("id")?,
                    work_kind: get("work_kind")?,
                    employee: get("employee_id")?,
                    employee_name: get("employee_name")?,
                    model: model.filter(|_| alone),
                    problem: r.try_get("problem").map_err(internal)?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best(options: &[(&str, u32, u32)]) -> (Best, String) {
        let options = options
            .iter()
            .map(|(n, with_problem, tasks)| Candidate {
                id: (*n).into(),
                name: (*n).into(),
                tally: Tally {
                    with_problem: *with_problem,
                    tasks: *tasks,
                },
                usual: Effort::default(),
            })
            .collect();
        let b = compare("bug".into(), Compared::Employees, options);
        (b.verdict, b.options[0].name.clone())
    }

    #[test]
    fn too_little_work_says_nothing_however_good_it_looks() {
        assert_eq!(best(&[("a", 0, 9), ("b", 9, 9)]).0, Best::NotEnoughData);
        assert_eq!(best(&[("a", 0, 30), ("b", 9, 9)]).0, Best::NotEnoughData);
    }

    #[test]
    fn a_small_difference_is_no_difference() {
        assert_eq!(
            best(&[("a", 1, 10), ("b", 2, 10)]).0,
            Best::NoClearDifference
        );
        assert_eq!(
            best(&[("a", 10, 30), ("b", 15, 30)]).0,
            Best::NoClearDifference
        );
        assert_eq!(
            best(&[("a", 0, 10), ("b", 0, 10)]).0,
            Best::NoClearDifference
        );
    }

    #[test]
    fn a_clear_difference_names_the_better_one_and_must_hold_against_everyone() {
        let a_over_b = [("b", 5, 10), ("a", 1, 10)];
        assert_eq!(best(&a_over_b), (Best::First, "a".into()));
        // Someone with two good tasks does not take the first place.
        let with_new = [("new", 0, 2), ("b", 5, 10), ("a", 1, 10)];
        assert_eq!(best(&with_new), (Best::First, "a".into()));
        let close = [("c", 2, 10), ("b", 5, 10), ("a", 1, 10)];
        assert_eq!(best(&close).0, Best::NoClearDifference);
    }
}
