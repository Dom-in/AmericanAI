//! Building a plan: CI steps and CONTRIBUTING commands merged into one
//! ordered list. The CI order is the backbone (a C# build that tests need
//! stays before the tests); a CONTRIBUTING command that matches a CI step is
//! merged into it, and the CONTRIBUTING commands that come before it in the
//! document are placed just before it, so both orders are kept.

use super::{CheckPlan, CheckStep, MAX_STEPS, PLAN_VERSION, StepKind, StepShell, Trigger};
use crate::detect::DocCommand;
use crate::source::{HostOs, clip};
use crate::workflow::{CiStep, WorkflowReport};
use std::collections::BTreeMap;

pub struct PlanInputs<'a> {
    pub host: HostOs,
    pub doc_commands: &'a [DocCommand],
    pub workflows: &'a [WorkflowReport],
}

fn norm(cmd: &str) -> String {
    cmd.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether a multi-line `run:` is a list of independent simple commands that
/// can become separate steps (no control flow, continuations or variables).
fn simple_lines(script: &str) -> Option<Vec<String>> {
    let lines: Vec<&str> = script
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    if lines.len() < 2 {
        return None;
    }
    let simple = |l: &&str| {
        !l.contains(['{', '}', '$', '|', ';', '&', '(', ')', '<', '>'])
            && !l.ends_with(['\\', '`', '^'])
            && ![
                "if ",
                "for ",
                "while ",
                "else",
                "fi",
                "done",
                "function ",
                "set ",
            ]
            .iter()
            .any(|k| l.starts_with(k))
    };
    lines
        .iter()
        .all(simple)
        .then(|| lines.iter().map(|l| norm(l)).collect())
}

pub(crate) fn kind_of(cmd: &str) -> StepKind {
    let words: Vec<String> = cmd
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    let has = |w: &str| words.iter().any(|x| x == w);
    if has("fmt")
        || has("format")
        || words
            .first()
            .is_some_and(|w| w == "rustfmt" || w == "prettier" || w == "stylua")
    {
        StepKind::Format
    } else if has("clippy")
        || has("lint")
        || words
            .first()
            .is_some_and(|w| matches!(w.as_str(), "eslint" | "ruff" | "luacheck" | "mypy"))
    {
        StepKind::Lint
    } else if has("test")
        || has("tests")
        || words
            .first()
            .is_some_and(|w| w == "pytest" || w == "busted" || w == "ctest")
    {
        StepKind::Test
    } else if has("validate") || has("conflicts") || has("verify") || has("--check") || has("check")
    {
        StepKind::Validate
    } else if has("build") {
        StepKind::Build
    } else {
        StepKind::Other
    }
}

fn test_args(cmd: &str, kind: StepKind) -> Vec<String> {
    if kind != StepKind::Test {
        return Vec::new();
    }
    let words: Vec<&str> = cmd.split_whitespace().collect();
    match words.iter().position(|w| *w == "--") {
        Some(i) => words[i + 1..].iter().map(|s| s.to_string()).collect(),
        None => Vec::new(),
    }
}

fn step_from_ci(ci: &CiStep, command: String, host: HostOs) -> CheckStep {
    let declared = StepShell::from_ci(&ci.shell);
    let multi = command.lines().filter(|l| !l.trim().is_empty()).count() > 1;
    let mut review: Vec<String> = Vec::new();
    let posix_on_windows =
        matches!(declared, Some(StepShell::Bash | StepShell::Sh)) && host == HostOs::Windows;
    if posix_on_windows {
        review.push(format!(
            "written for {}, which Windows does not have by default",
            ci.shell
        ));
    }
    let shell = match declared {
        // A one-line command runs the same without naming a shell.
        Some(s) if multi || posix_on_windows || s == StepShell::Cmd => s,
        Some(_) => StepShell::Direct,
        None => {
            review.push(format!(
                "CI runs it with shell {:?}, which has no local equivalent",
                ci.shell
            ));
            StepShell::Direct
        }
    };
    for (k, v) in &ci.env {
        if !super::invoke::valid_env_name(k) {
            review.push(format!("{k:?} is not a valid environment variable name"));
        } else if let Err(e) = super::invoke::check_env_value(k, v) {
            review.push(e.to_string());
        }
    }
    if !ci.unresolved.is_empty() {
        review.push(format!(
            "uses values only CI knows: {}",
            ci.unresolved.join(", ")
        ));
    }
    if let Some(c) = &ci.condition {
        review.push(format!("CI runs it only when `{c}`"));
    }
    let kind = kind_of(&command);
    CheckStep {
        id: String::new(),
        title: ci
            .name
            .clone()
            .map(|n| clip(&n, 120))
            .unwrap_or_else(|| clip(command.lines().next().unwrap_or(""), 80)),
        test_args: test_args(&command, kind),
        command,
        shell,
        env: ci.env.clone(),
        working_directory: ci.working_directory.clone(),
        trigger: Trigger::Always,
        kind,
        enabled: review.is_empty(),
        needs_review: (!review.is_empty()).then(|| review.join("; ")),
        sources: vec![ci.source.clone()],
    }
}

fn step_from_doc(d: &DocCommand) -> CheckStep {
    let kind = kind_of(&d.command);
    let (trigger, review) = match (&d.condition, d.trigger_paths.is_empty()) {
        (None, _) => (Trigger::Always, None),
        (Some(_), false) => (
            Trigger::PathsChanged {
                globs: d.trigger_paths.clone(),
            },
            None,
        ),
        (Some(c), true) => (
            Trigger::Manual,
            Some(format!("CONTRIBUTING says to run it when: {c}")),
        ),
    };
    CheckStep {
        id: String::new(),
        title: clip(&d.command, 80),
        command: d.command.clone(),
        shell: StepShell::Direct,
        env: BTreeMap::new(),
        working_directory: None,
        trigger,
        kind,
        enabled: true,
        needs_review: review,
        sources: vec![d.source.clone()],
        test_args: test_args(&d.command, kind),
    }
}

/// Fold `doc` into the CI step it matches: both sources, CONTRIBUTING's trigger.
fn merge(mut ci: CheckStep, doc: CheckStep) -> CheckStep {
    let mut sources = doc.sources;
    sources.append(&mut ci.sources);
    ci.sources = sources;
    if doc.trigger != Trigger::Always {
        ci.trigger = doc.trigger;
    }
    ci
}

pub fn build_plan(inputs: &PlanInputs<'_>) -> CheckPlan {
    let mut ci_steps: Vec<CheckStep> = Vec::new();
    let mut skipped = Vec::new();
    let mut prerequisites = Vec::new();
    for w in inputs.workflows {
        skipped.extend(w.skipped.iter().cloned());
        for p in &w.prereqs {
            if !prerequisites.contains(p) {
                prerequisites.push(p.clone());
            }
        }
        for s in &w.steps {
            let commands = match StepShell::from_ci(&s.shell) {
                Some(StepShell::Bash | StepShell::Sh | StepShell::Pwsh | StepShell::PowerShell)
                | None => simple_lines(&s.command).unwrap_or_else(|| vec![s.command.clone()]),
                Some(_) => vec![s.command.clone()],
            };
            for c in commands {
                let step = step_from_ci(s, c, inputs.host);
                let dup = ci_steps.iter_mut().find(|x| {
                    norm(&x.command) == norm(&step.command)
                        && x.env == step.env
                        && x.working_directory == step.working_directory
                });
                match dup {
                    Some(x) => x.sources.extend(step.sources),
                    None => ci_steps.push(step),
                }
            }
        }
    }
    let docs: Vec<CheckStep> = inputs.doc_commands.iter().map(step_from_doc).collect();
    let mut used = vec![false; docs.len()];
    let mut steps: Vec<CheckStep> = Vec::new();
    for ci in ci_steps {
        let key = norm(&ci.command);
        match docs
            .iter()
            .enumerate()
            .position(|(j, d)| !used[j] && norm(&d.command) == key)
        {
            Some(j) => {
                for (flag, doc) in used[..j].iter_mut().zip(&docs) {
                    if !*flag {
                        *flag = true;
                        steps.push(doc.clone());
                    }
                }
                used[j] = true;
                steps.push(merge(ci, docs[j].clone()));
            }
            None => steps.push(ci),
        }
    }
    for (k, d) in docs.into_iter().enumerate() {
        if !used[k] {
            steps.push(d);
        }
    }
    let mut notes = Vec::new();
    if steps.len() > MAX_STEPS {
        notes.push(format!(
            "{} checks were found; only the first {MAX_STEPS} are kept",
            steps.len()
        ));
        steps.truncate(MAX_STEPS);
    }
    for (i, s) in steps.iter_mut().enumerate() {
        s.id = format!("check-{}", i + 1);
    }
    CheckPlan {
        version: PLAN_VERSION,
        host: inputs.host,
        steps,
        prerequisites,
        skipped,
        notes,
    }
}
