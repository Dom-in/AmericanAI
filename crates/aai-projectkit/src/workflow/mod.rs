//! GitHub Actions workflows read as data and turned into local check steps.
//!
//! Only jobs that can run on this computer's OS are kept (a `windows-latest`
//! job on Windows, `ubuntu-latest` on Linux). From those, `run:` commands are
//! kept with their `env:`, `shell:` and `working-directory:`; `uses:` actions
//! are never run, only recorded as prerequisites. Matrix values, the runner
//! OS and `env.*` references are substituted; any other `${{ }}` expression is
//! left as written and the step is marked for the owner's review. Nothing is
//! executed here.

mod actions;
mod expr;
mod scan;

pub use actions::{CiPrereq, PrereqKind};

use crate::error::{KitResult, ProjectKitError};
use crate::source::{HostOs, SourceRef};
use expr::{Combo, Scope, evaluate_if, expand_matrix, scalar, substitute};
use scan::{Cursor, KeyKind};
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;
use std::collections::BTreeMap;

/// One `run:` step of a CI job that applies to this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiStep {
    pub job: String,
    pub name: Option<String>,
    pub command: String,
    /// `shell:` as given, or the runner's default (`pwsh` on Windows, `bash` elsewhere).
    pub shell: String,
    pub env: BTreeMap<String, String>,
    pub working_directory: Option<String>,
    /// An `if:` condition that could not be decided locally.
    pub condition: Option<String>,
    /// `${{ }}` expressions left in the command or env.
    pub unresolved: Vec<String>,
    pub source: SourceRef,
}

/// A job, step or workflow that was left out, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedCi {
    pub what: String,
    pub reason: String,
    pub source: SourceRef,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowReport {
    pub file: String,
    pub steps: Vec<CiStep>,
    pub prereqs: Vec<CiPrereq>,
    pub skipped: Vec<SkippedCi>,
}

const PR_EVENTS: &[&str] = &["push", "pull_request", "pull_request_target", "merge_group"];

fn triggers(doc: &Value) -> Vec<String> {
    let on = doc.get("on").or_else(|| doc.get(Value::Bool(true)));
    match on {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Sequence(seq)) => seq.iter().filter_map(scalar).collect(),
        Some(Value::Mapping(m)) => m.keys().filter_map(scalar).collect(),
        _ => Vec::new(),
    }
}

fn env_of(
    v: Option<&Value>,
    scope: &Scope<'_>,
    out: &mut BTreeMap<String, String>,
    unresolved: &mut Vec<String>,
) {
    if let Some(Value::Mapping(m)) = v {
        for (k, v) in m {
            if let (Some(k), Some(v)) = (scalar(k), scalar(v)) {
                let (s, mut u) = substitute(&v, scope);
                unresolved.append(&mut u);
                out.insert(k, s);
            }
        }
    }
}

fn run_default<'a>(doc: &'a Value, key: &str) -> Option<&'a Value> {
    doc.get("defaults")?.get("run")?.get(key)
}

/// The OS a job's `runs-on` (after matrix substitution) stands for.
fn job_os(job: &Value, scope: &Scope<'_>) -> Result<HostOs, String> {
    if job.get("container").is_some() {
        return Ok(HostOs::Linux);
    }
    let labels: Vec<String> = match job.get("runs-on") {
        Some(Value::Sequence(seq)) => seq.iter().filter_map(scalar).collect(),
        Some(Value::Mapping(m)) => m
            .get("labels")
            .map(|l| match l {
                Value::Sequence(seq) => seq.iter().filter_map(scalar).collect(),
                other => scalar(other).into_iter().collect(),
            })
            .unwrap_or_default(),
        Some(other) => scalar(other).into_iter().collect(),
        None => return Err("the job has no runs-on".into()),
    };
    let labels: Vec<String> = labels.iter().map(|l| substitute(l, scope).0).collect();
    labels
        .iter()
        .find_map(|l| HostOs::from_runner_label(l))
        .ok_or_else(|| {
            format!(
                "runs on {}, which names no operating system",
                labels.join(", ")
            )
        })
}

/// Parse one workflow file. `rel` is its repository-relative path.
pub fn parse_workflow(rel: &str, text: &str, host: HostOs) -> KitResult<WorkflowReport> {
    let doc: Value = serde_yaml_ng::from_str(text).map_err(|e| ProjectKitError::Parse {
        file: rel.to_string(),
        message: e.to_string(),
    })?;
    let mut report = WorkflowReport {
        file: rel.to_string(),
        ..WorkflowReport::default()
    };
    let at = |line: u32| SourceRef::new(rel, line);
    let events = triggers(&doc);
    if !events.iter().any(|e| PR_EVENTS.contains(&e.as_str())) {
        report.skipped.push(SkippedCi {
            what: format!("workflow {rel}"),
            reason: format!(
                "runs only on {} events, not on pushes or pull requests",
                events.join(", ")
            ),
            source: at(1),
        });
        return Ok(report);
    }
    let lines = scan::scan(text);
    let Some(Value::Mapping(jobs)) = doc.get("jobs") else {
        return Ok(report);
    };
    let empty = Combo::new();
    let mut top_env = BTreeMap::new();
    let mut top_unresolved = Vec::new();
    env_of(
        doc.get("env"),
        &Scope {
            matrix: &empty,
            env: &BTreeMap::new(),
            os: Some(host),
        },
        &mut top_env,
        &mut top_unresolved,
    );

    for (id, job) in jobs {
        let Some(id) = scalar(id) else { continue };
        let job_lines = lines.get(&id);
        let job_src = at(job_lines.map_or(1, |j| j.line));
        let skip = |reason: String| SkippedCi {
            what: format!("job {id}"),
            reason,
            source: job_src.clone(),
        };
        if job.get("uses").is_some() {
            report.skipped.push(skip(
                "calls a reusable workflow, which is only available in CI".into(),
            ));
            continue;
        }
        let combos = match expand_matrix(job.get("strategy")) {
            Ok(c) => c,
            Err(reason) => {
                report.skipped.push(skip(reason));
                continue;
            }
        };
        let steps: Vec<&Value> = job
            .get("steps")
            .and_then(Value::as_sequence)
            .map(|s| s.iter().collect())
            .unwrap_or_default();
        // Lines are per step, the same for every matrix combination.
        let mut cursor = Cursor::new(job_lines);
        let step_lines: Vec<u32> = steps
            .iter()
            .map(|s| {
                let kind = if s.get("run").is_some() {
                    KeyKind::Run
                } else {
                    KeyKind::Uses
                };
                cursor.take(kind).unwrap_or(job_src.line)
            })
            .collect();
        let mut other_os = Vec::new();
        for combo in &combos {
            let probe = Scope {
                matrix: combo,
                env: &top_env,
                os: None,
            };
            let os = match job_os(job, &probe) {
                Ok(os) => os,
                Err(reason) => {
                    report.skipped.push(skip(reason));
                    continue;
                }
            };
            if os != host {
                other_os.push(os.name());
                continue;
            }
            let mut env = top_env.clone();
            let mut job_unresolved = top_unresolved.clone();
            env_of(
                job.get("env"),
                &Scope {
                    matrix: combo,
                    env: &top_env,
                    os: Some(host),
                },
                &mut env,
                &mut job_unresolved,
            );
            let scope = Scope {
                matrix: combo,
                env: &env,
                os: Some(host),
            };
            let job_condition = match job.get("if").and_then(scalar) {
                Some(c) => match evaluate_if(&c, &scope) {
                    Some(true) => None,
                    Some(false) => {
                        report.skipped.push(skip(format!(
                            "its condition `{c}` is false on this computer"
                        )));
                        continue;
                    }
                    None => Some(c),
                },
                None => None,
            };
            let default_shell = run_default(job, "shell")
                .or_else(|| run_default(&doc, "shell"))
                .and_then(scalar);
            let default_wd = run_default(job, "working-directory")
                .or_else(|| run_default(&doc, "working-directory"))
                .and_then(scalar);
            for (step, line) in steps.iter().zip(&step_lines) {
                let src = at(*line);
                if let Some(uses) = step.get("uses").and_then(scalar) {
                    if let Some(p) = actions::prereq_for(&uses, step, &scope, src) {
                        if !report.prereqs.contains(&p) {
                            report.prereqs.push(p);
                        }
                    }
                    continue;
                }
                let Some(run) = step.get("run").and_then(scalar) else {
                    continue;
                };
                let name = step
                    .get("name")
                    .and_then(scalar)
                    .map(|n| substitute(&n, &scope).0);
                let mut step_env = env.clone();
                let mut unresolved = job_unresolved.clone();
                env_of(step.get("env"), &scope, &mut step_env, &mut unresolved);
                let step_scope = Scope {
                    matrix: combo,
                    env: &step_env,
                    os: Some(host),
                };
                let condition = match step.get("if").and_then(scalar) {
                    Some(c) => match evaluate_if(&c, &step_scope) {
                        Some(true) => job_condition.clone(),
                        Some(false) => {
                            report.skipped.push(SkippedCi {
                                what: format!(
                                    "step {} of job {id}",
                                    name.clone().unwrap_or_else(|| run
                                        .lines()
                                        .next()
                                        .unwrap_or("")
                                        .to_string())
                                ),
                                reason: format!("its condition `{c}` is false on this computer"),
                                source: at(*line),
                            });
                            continue;
                        }
                        None => Some(c),
                    },
                    None => job_condition.clone(),
                };
                let (command, mut u) = substitute(run.trim_end(), &step_scope);
                unresolved.append(&mut u);
                let shell = step
                    .get("shell")
                    .and_then(scalar)
                    .or_else(|| default_shell.clone())
                    .unwrap_or_else(|| {
                        if host == HostOs::Windows {
                            "pwsh".into()
                        } else {
                            "bash".into()
                        }
                    });
                let working_directory = step
                    .get("working-directory")
                    .and_then(scalar)
                    .or_else(|| default_wd.clone());
                unresolved.sort();
                unresolved.dedup();
                let ci = CiStep {
                    job: id.clone(),
                    name,
                    command,
                    shell,
                    env: step_env,
                    working_directory,
                    condition,
                    unresolved,
                    source: at(*line),
                };
                let duplicate = report.steps.iter().any(|s| {
                    s.command == ci.command
                        && s.env == ci.env
                        && s.shell == ci.shell
                        && s.working_directory == ci.working_directory
                });
                if !duplicate {
                    report.steps.push(ci);
                }
            }
        }
        if !other_os.is_empty() && !report.steps.iter().any(|s| s.job == id) {
            other_os.dedup();
            report.skipped.push(skip(format!(
                "runs on {}; this computer runs {}",
                other_os.join(" and "),
                host.name()
            )));
        }
    }
    Ok(report)
}
