//! After an outside agent finished: AmericanAI, not the agent, commits what
//! it changed, runs the project's checks and prepares the pull request, or
//! opens it where the owner allowed that.
//!
//! A run that failed, was stopped or changed nothing publishes nothing. A
//! problem here never turns finished work into a failed run: the files stay
//! where they are, and the task and the repository say what is missing.

use super::permission::RunPermissions;
use crate::AppCore;
use aai_comms::{EntityRefs, NewNotification, NotificationKind, Severity};
use aai_core::CoreResult;
use aai_extagent::ExternalRunReport;
use aai_git::pr::{NewProposal, Proposal, ProposalState, TemplateVars};
use aai_git::service::{CollectedWork, FinishedWork, WorkOutcome};
use aai_git::{ConnectedRepo, Identity, ManagedWorktree};
use aai_projectkit::{CheckPlan, CheckStatus, HostOs, RecordedCheck, how_i_tested};
use aai_runtime::Run;
use aai_security::redact;
use aai_tasks::Task;
use aai_tools::{CancellationToken, ToolStatus};
use std::sync::Arc;

/// Longest one check command may take.
const CHECK_LIMIT_SECS: u64 = 600;
/// Said where a Stop came after the agent had finished.
const STOPPED: &str = "The run was stopped, so the pull request is only prepared.";
/// Why no check ran after a run with a refused request.
const REFUSED: &str = "some of the agent's requests were not allowed";
/// Most of the agent's own words kept in a pull request.
const MAX_WORDS: usize = 4_000;

pub(super) struct Finished<'a> {
    pub task: &'a Task,
    pub run: &'a Run,
    pub repo: &'a ConnectedRepo,
    pub worktree: &'a ManagedWorktree,
    pub report: &'a ExternalRunReport,
    pub permissions: Arc<RunPermissions>,
}

/// What became of the finished work, in a sentence for the task; `None`
/// when there was nothing to publish.
pub(super) async fn after_run(core: &AppCore, f: Finished<'_>) -> Option<String> {
    if !f.report.succeeded() || f.report.handover.is_some() || f.repo.account_id.is_none() {
        return None;
    }
    // It changed nothing itself: what the folder still holds is an earlier run's.
    if f.report.no_change_allowed {
        return None;
    }
    let mut left_out = Vec::new();
    let said = match settle(core, &f, &mut left_out).await {
        Ok(said) => said,
        Err(e) => {
            tracing::error!(error = %e, task = %f.task.id, "finished work could not be turned into a pull request");
            let why = format!("The pull request could not be prepared: {e}.");
            tell_owner(core, &f, &why).await;
            Some(why)
        }
    };
    if left_out.is_empty() {
        return said;
    }
    let note = format!(
        "Left out, because it leads to files outside the work folder: {}.",
        redact(&left_out.join(", "))
    );
    Some(said.map_or(note.clone(), |said| format!("{said} {note}")))
}

async fn settle(
    core: &AppCore,
    f: &Finished<'_>,
    left_out: &mut Vec<String>,
) -> CoreResult<Option<String>> {
    let settings = core
        .repos
        .sync
        .settings(f.repo.id)
        .await
        .map_err(crate::repos::sync_err)?;
    if !settings.selected_for_agents {
        return Ok(None);
    }
    core.ensure_running()?;
    let target = core.publish_target(f.repo).await?;
    let mut vars = TemplateVars {
        task_id: Some(f.task.id),
        title: redact(&f.task.title),
        employee: f.run.state.identity.name.clone(),
        employee_id: Some(f.run.employee_id),
        issue_number: None,
        summary: String::new(),
    };
    let identity = Identity::no_reply(
        &vars.employee,
        &f.run.employee_id.to_string(),
        aai_git::EMPLOYEE_EMAIL_DOMAIN,
    );
    let collected = core
        .git
        .collect_work(
            f.repo,
            &FinishedWork {
                workdir: &f.worktree.path,
                branch: &f.worktree.branch,
                message: &f.repo.templates.commit_message(&vars)?,
                identity: &identity,
            },
            &target,
        )
        .await?;
    let mut new = NewProposal {
        repository_id: f.repo.id,
        branch: f.worktree.branch.clone(),
        task_id: Some(f.task.id),
        employee_id: Some(f.run.employee_id),
        base_branch: target.base_branch.clone(),
        head_commit: String::new(),
        title: String::new(),
        body: String::new(),
        files: Vec::new(),
        state: ProposalState::Ready,
        problem: None,
    };
    let work = match collected {
        WorkOutcome::Nothing { left_out: links } => {
            *left_out = links;
            return Ok(None);
        }
        WorkOutcome::Refused {
            report,
            files,
            base_commit,
        } => {
            vars.summary = words(f);
            new.title = f.repo.templates.pr_title(&vars)?;
            new.body = f.repo.templates.pr_body(&vars)?;
            new.head_commit = base_commit;
            new.files = files;
            new.state = ProposalState::Blocked;
            new.problem = Some(redact(&report.summary()));
            core.git.proposals().save(&new).await?;
            let why = format!(
                "The repository's rules refused the change, so nothing was published: {}.",
                redact(&report.summary())
            );
            tell_owner(core, f, &why).await;
            return Ok(Some(why));
        }
        WorkOutcome::Committed(work) => {
            left_out.clone_from(&work.left_out);
            work
        }
    };
    if let Some(known) = core
        .git
        .proposals()
        .for_branch(f.repo.id, &f.worktree.branch)
        .await?
        && known.head_commit == work.commit
        && known.state != ProposalState::Blocked
    {
        return Ok(Some("This run changed nothing new.".into()));
    }
    let (checks, stopped) = run_checks(core, f, &work).await?;
    let failed = checks.iter().any(|c| c.status == CheckStatus::Failed);
    vars.summary = format!(
        "{}\n\n## How I tested\n\n{}",
        words(f),
        how_i_tested(&checks)
    );
    new.title = f.repo.templates.pr_title(&vars)?;
    new.body = f.repo.templates.pr_body(&vars)?;
    new.head_commit = work.commit;
    new.files = work.files;
    new.problem = failed.then(|| "A check failed.".to_string());
    let proposal = core.git.proposals().save(&new).await?;
    if failed {
        return Ok(Some(
            "A check failed, so the pull request is only prepared; look at it and open it yourself."
                .into(),
        ));
    }
    // Not all checks ran. The emergency stop may be released again by now.
    let mut said = if stopped {
        STOPPED.to_string()
    } else {
        publish(core, f, &proposal).await?
    };
    if f.report.refused_a_request() && !checks.is_empty() {
        said.push_str(&format!(
            " The project's checks were skipped, because {REFUSED}."
        ));
    }
    Ok(Some(said))
}

async fn publish(core: &AppCore, f: &Finished<'_>, proposal: &Proposal) -> CoreResult<String> {
    if !core.may_open_by_itself(f.repo.id, f.task.company).await? {
        return Ok("The pull request is prepared; open it from the task.".into());
    }
    // It may hold what the automation just read, and nobody watched it.
    if !f.permissions.attended() {
        return Ok(
            "An automation started this work, so the pull request is only prepared; open it from the task."
                .into(),
        );
    }
    // Some of its changes were refused, so the work may be half done.
    if f.report.denials.iter().any(|d| d.writes) {
        return Ok(
            "Some changes were not allowed, so the pull request is only prepared; look at it and open it from the task."
                .into(),
        );
    }
    // The owner may have pressed Stop while the checks ran. The run is still
    // open then, so only the mark on the task's worker tells it.
    if core.work.stop_asked(f.task.id) {
        return Ok(STOPPED.into());
    }
    match core
        .open_by_itself(proposal, f.task.company, f.run.employee_id)
        .await
    {
        Ok(p) if p.opened => Ok(format!("Pull request #{} opened: {}", p.number, p.url)),
        Ok(p) => Ok(format!("Pull request #{} updated: {}", p.number, p.url)),
        Err(e) => {
            let why = format!("The pull request is prepared but could not be opened: {e}.");
            tell_owner(core, f, &why).await;
            Ok(why)
        }
    }
}

/// The project's check plan for the changed files, through the same guarded
/// `shell.run` the employees use, under this employee's rules. A command
/// that needs a person's approval is recorded as skipped, never as passed.
/// A Stop ends the one that is running and skips the rest; the second value
/// tells of it. After a run with a refused request none runs: the agent could
/// have written what was refused into a script that a check starts.
async fn run_checks(
    core: &AppCore,
    f: &Finished<'_>,
    work: &CollectedWork,
) -> CoreResult<(Vec<RecordedCheck>, bool)> {
    let store = &core.project_setup.store;
    let Some(plan) = store.plan(f.repo.id).await? else {
        return Ok((Vec::new(), false));
    };
    // Of this run's activation, so that a Stop of an earlier one does not
    // count. A Stop from before it is known by its mark.
    let stop = core.cancellation.begin_run(f.run.id);
    let checks = run_steps(core, f, work, &plan.effective, &stop).await;
    core.cancellation.end_run(f.run.id);
    Ok((checks?, stop.is_cancelled()))
}

async fn run_steps(
    core: &AppCore,
    f: &Finished<'_>,
    work: &CollectedWork,
    plan: &CheckPlan,
    stop: &CancellationToken,
) -> CoreResult<Vec<RecordedCheck>> {
    let store = &core.project_setup.store;
    let refused = f.report.refused_a_request();
    let stopped = || stop.is_cancelled() || core.work.stop_asked(f.task.id);
    let build = store.build_settings(f.repo.id).await?.build_env();
    let changed: Vec<String> = work.files.iter().map(|c| c.path.clone()).collect();
    let mut out = Vec::new();
    for step in plan.steps_for(&changed)? {
        let mut check = RecordedCheck {
            step_id: step.id.clone(),
            command: step.command.clone(),
            status: CheckStatus::Skipped,
            exit_code: None,
            duration_ms: None,
            detail: Some(
                if refused {
                    REFUSED
                } else {
                    "the work was stopped before it ended"
                }
                .to_string(),
            ),
        };
        if !refused && !stopped() {
            let call = step.shell_run_call(HostOs::current(), &build, Some(CHECK_LIMIT_SECS))?;
            let ctx = f.permissions.for_checks().await?.with_cancel(stop.clone());
            let result = core.tools.invoke(&ctx, "shell.run", call.args).await;
            let exit = result
                .data
                .get("exit_code")
                .and_then(serde_json::Value::as_i64)
                .and_then(|c| i32::try_from(c).ok());
            check.exit_code = exit;
            (check.status, check.detail) = match (result.status, exit) {
                (ToolStatus::Success, Some(0)) => (CheckStatus::Passed, None),
                (ToolStatus::Success, _) => (CheckStatus::Failed, None),
                // Ended by the Stop, which says nothing about the work.
                (ToolStatus::Error, _) if stopped() => (check.status, check.detail),
                (ToolStatus::Error, _) => (
                    CheckStatus::Failed,
                    Some("it did not run to its end".to_string()),
                ),
                _ => (
                    CheckStatus::Skipped,
                    Some("this employee may not run it without your approval".to_string()),
                ),
            };
            check.duration_ms =
                (check.status != CheckStatus::Skipped).then_some(result.duration_ms);
        }
        store
            .record_check(f.run.id, f.repo.id, &check, aai_core::now())
            .await?;
        out.push(check);
    }
    Ok(out)
}

/// What the agent said, fit to be public: without secrets, without the
/// folders of this computer, and without calling anybody by `@name`.
fn words(f: &Finished<'_>) -> String {
    let said = f.report.final_text.as_deref().unwrap_or_default();
    let mut folders = vec![(f.worktree.path.display().to_string(), ".")];
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        folders.push((home.to_string_lossy().into_owned(), "~"));
    }
    let text = public_text(said, &folders);
    if text.is_empty() {
        f.task.title.clone()
    } else {
        text
    }
}

fn public_text(said: &str, folders: &[(String, &str)]) -> String {
    let mut text = redact(said.trim());
    for (folder, instead) in folders {
        let folder = folder.trim_start_matches(r"\\?\");
        if folder.len() < 4 {
            continue;
        }
        for form in [
            folder.replace('\\', r"\\"),
            folder.to_string(),
            folder.replace('\\', "/"),
        ] {
            text = text.replace(&form, instead);
        }
    }
    // An invisible joiner after "@" keeps GitHub from notifying people.
    text = text.replace('@', "@\u{2060}");
    if text.chars().count() > MAX_WORDS {
        text = text.chars().take(MAX_WORDS).collect::<String>() + " …";
    }
    text
}

async fn tell_owner(core: &AppCore, f: &Finished<'_>, why: &str) {
    let n = NewNotification::new(
        NotificationKind::AgentBlocked,
        Severity::Warning,
        format!("No pull request yet for “{}”", redact(&f.task.title)),
    )
    .body(why.to_string())
    .entities(EntityRefs {
        company: Some(f.task.company),
        employee: Some(f.run.employee_id),
        task: Some(f.task.id),
        ..EntityRefs::default()
    })
    .dedupe_key(format!("pull-request:{}:{}", f.task.id, f.run.id));
    if let Err(e) = core.notifications.notify(n).await {
        tracing::error!(error = %e, task = %f.task.id, "the owner could not be told about a missing pull request");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agents_words_lose_folders_names_and_secrets() {
        let folders = [
            (r"D:\work\acme\wt-1".to_string(), "."),
            (r"C:\Users\someone".to_string(), "~"),
        ];
        let said = "Changed D:\\work\\acme\\wt-1\\src\\a.rs and D:/work/acme/wt-1/b.rs, \
                    see C:\\Users\\someone\\notes. Thanks @maria! \
                    ghp_0123456789abcdefghijklmnopqrstuvwxyz";
        let text = public_text(said, &folders);
        assert!(
            text.contains(r".\src\a.rs") && text.contains("./b.rs"),
            "{text}"
        );
        assert!(text.contains(r"~\notes"), "{text}");
        assert!(!text.contains("@maria") && !text.contains("ghp_"), "{text}");
    }
}
