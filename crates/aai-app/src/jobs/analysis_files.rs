//! The owner's go-ahead for analysis work, as the task page gives it: the
//! person picks files on this computer, the app copies them into the
//! company's workspace, and the authorisation of the task lists exactly
//! those copies. The originals are never touched.
//!
//! Only a signed-in person can do this (the gate checks). It covers one task
//! and the files picked for it; withdrawing it deletes the copies.

use super::jobs_err;
use crate::AppCore;
use crate::attachments::clean_name;
use crate::steer::NoteRequest;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_jobs::{AnalysisAuthorisation, AnalysisPurpose};
use aai_org::Employee;
use aai_security::{Action, Actor, Resource};
use aai_tools::Workspace;
use serde::Serialize;
use std::path::{Path, PathBuf};

const ANALYZE: &str = aai_retools::perm::RE_ANALYZE;

/// Where a task stands with the owner's go-ahead.
#[derive(Debug, Clone, Default, Serialize)]
pub struct AnalysisGoAhead {
    /// The task's employee has a job that waits for it.
    pub needed: bool,
    /// Their analysis tools are not switched on yet; giving the go-ahead does it.
    pub switches_on_tools: bool,
    pub authorisation: Option<AnalysisAuthorisation>,
}

/// What the person picked, copied and now allowed.
struct Copy {
    from: PathBuf,
    rel: String,
}

fn folder_of(task: TaskId) -> String {
    format!("analysis/{task}/")
}

/// Names for the copies: next to what is there already, never over it.
fn plan_copies(task: TaskId, picked: &[PathBuf], taken: &[String]) -> Vec<Copy> {
    let mut used: Vec<String> = taken.iter().map(|p| p.to_lowercase()).collect();
    picked
        .iter()
        .map(|from| {
            let name = clean_name(&from.to_string_lossy());
            let (stem, ext) = match name.rsplit_once('.') {
                Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
                _ => (name.clone(), String::new()),
            };
            let mut rel = format!("{}{name}", folder_of(task));
            let mut n = 2;
            while used.contains(&rel.to_lowercase()) {
                rel = format!("{}{stem} ({n}){ext}", folder_of(task));
                n += 1;
            }
            used.push(rel.to_lowercase());
            Copy {
                from: from.clone(),
                rel,
            }
        })
        .collect()
}

fn check_picked(picked: &[PathBuf], max_bytes: u64) -> CoreResult<()> {
    if picked.is_empty() {
        return Err(CoreError::Invalid("choose at least one file".into()));
    }
    for p in picked {
        let name = clean_name(&p.to_string_lossy());
        let meta = std::fs::metadata(p)
            .map_err(|e| CoreError::Invalid(format!("{name} cannot be read: {e}")))?;
        if !p.is_absolute() || !meta.is_file() {
            return Err(CoreError::Invalid(format!("{name} is not a file")));
        }
        if meta.len() > max_bytes {
            return Err(CoreError::Invalid(format!(
                "{name} is too large: the analysis tools read files up to {} MB",
                max_bytes / (1024 * 1024)
            )));
        }
    }
    Ok(())
}

/// Where the copies for `task` are on disk. The company's folder belongs to
/// its employees too: when a link there leads somewhere else, this refuses.
fn copies_folder(root: &Path, task: TaskId) -> std::io::Result<PathBuf> {
    let wanted = format!("analysis/{task}");
    let found = Workspace::new(root)
        .and_then(|w| w.resolve(&wanted))
        .map_err(std::io::Error::other)?;
    if found.rel() != wanted {
        return Err(std::io::Error::other("the folder leads elsewhere"));
    }
    Ok(found.abs().to_path_buf())
}

/// Copy `from` to `to`, which must not be there yet.
fn copy_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut source = std::fs::File::open(from)?;
    let mut target = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)?;
    if let Err(e) = std::io::copy(&mut source, &mut target) {
        drop(target);
        let _ = std::fs::remove_file(to);
        return Err(e);
    }
    Ok(())
}

/// All of them or none: a copy that fails takes back the ones before it.
fn copy_all(root: &Path, task: TaskId, copies: &[Copy]) -> std::io::Result<()> {
    std::fs::create_dir_all(root)?;
    let folder = copies_folder(root, task)?;
    std::fs::create_dir_all(&folder)?;
    let mut done: Vec<PathBuf> = Vec::new();
    for c in copies {
        let name = c.rel.rsplit('/').next().unwrap_or(&c.rel);
        let to = folder.join(name);
        if let Err(e) = copy_new(&c.from, &to) {
            for made in &done {
                let _ = std::fs::remove_file(made);
            }
            return Err(std::io::Error::new(e.kind(), format!("{name}: {e}")));
        }
        done.push(to);
    }
    Ok(())
}

/// Delete the copies made for `task`, and nothing else that was listed.
/// `false`: a copy could not be deleted.
pub(crate) fn delete_copies(root: &Path, task: TaskId, files: &[String]) -> bool {
    let folder = folder_of(task);
    // An employee can write here: a folder that now leads elsewhere, perhaps
    // to the originals, is left alone.
    let real = match (root.canonicalize(), root.join(&folder).canonicalize()) {
        (Ok(root), Ok(real)) if real == root.join("analysis").join(task.to_string()) => real,
        (_, Err(e)) if e.kind() == std::io::ErrorKind::NotFound => return true,
        (Err(e), _) | (_, Err(e)) => {
            tracing::warn!(error = %e, "the folder of files copied for analysis could not be read");
            return false;
        }
        _ => {
            tracing::warn!(%task, "the folder of files copied for analysis leads elsewhere; nothing there was deleted");
            return true;
        }
    };
    let mut done = true;
    // Copies lie directly in the folder.
    for name in files
        .iter()
        .filter_map(|f| f.strip_prefix(&folder))
        .filter(|n| !n.contains(['/', '\\']) && *n != "..")
    {
        if let Err(e) = std::fs::remove_file(real.join(name))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(error = %e, "a file copied for analysis could not be deleted");
            done = false;
        }
    }
    // Only when empty: an employee may have written next to them.
    let _ = std::fs::remove_dir(real);
    done
}

impl AppCore {
    /// The job of `employee` that waits for the owner's go-ahead, as
    /// (it waits, it uses the analysis tools).
    async fn analysis_job(&self, employee: &Employee) -> CoreResult<(bool, bool)> {
        let holds = employee
            .profile
            .tool_permissions
            .iter()
            .any(|t| t == ANALYZE);
        let job = self
            .jobs
            .list()
            .await
            .map_err(jobs_err)?
            .into_iter()
            .find(|p| p.spec.requires_authorisation && p.title() == employee.title);
        let uses = job
            .as_ref()
            .is_some_and(|p| p.spec.tools.iter().any(|t| t == ANALYZE));
        Ok((job.is_some() || holds, uses || holds))
    }

    async fn analysis_tools_missing(
        &self,
        company: CompanyId,
        employee: &Employee,
    ) -> CoreResult<bool> {
        let allowed = self.org.get_company(company).await?.policy.allowed_tools;
        let holds = &employee.profile.tool_permissions;
        Ok(!allowed.iter().any(|t| t == ANALYZE) || !holds.iter().any(|t| t == ANALYZE))
    }

    /// What the task page shows about the go-ahead for `task`.
    pub async fn analysis_go_ahead(&self, task: TaskId) -> CoreResult<AnalysisGoAhead> {
        let t = self.tasks.get_task(task).await?;
        let authorisation = self.analysis_authorisation(task).await?;
        let Some(assignee) = t.assignee else {
            return Ok(AnalysisGoAhead {
                authorisation,
                ..Default::default()
            });
        };
        let employee = self.org.get_employee(assignee).await?;
        let (needed, uses_tools) = self.analysis_job(&employee).await?;
        Ok(AnalysisGoAhead {
            needed,
            switches_on_tools: uses_tools
                && self.analysis_tools_missing(t.company, &employee).await?,
            authorisation,
        })
    }

    /// Give the go-ahead for `task`: copy the `picked` files into the
    /// company's workspace, allow exactly those (and what was allowed
    /// before), switch on the employee's analysis tools when they are off,
    /// and tell the employee.
    #[allow(clippy::too_many_arguments)]
    pub async fn allow_analysis_files(
        &self,
        actor: &Actor,
        company: CompanyId,
        task: TaskId,
        purpose: AnalysisPurpose,
        statement: &str,
        picked: Vec<PathBuf>,
        rights_confirmed: bool,
    ) -> CoreResult<AnalysisAuthorisation> {
        let t = self.tasks.get_task(task).await?;
        let Some(assignee) = t.assignee.filter(|_| t.company == company) else {
            return Err(CoreError::Invalid(
                "give the task to an employee of this company first".into(),
            ));
        };
        let employee = self.org.get_employee(assignee).await?;
        let (needed, uses_tools) = self.analysis_job(&employee).await?;
        if !needed {
            return Err(CoreError::Invalid(format!(
                "{} does not do analysis work",
                employee.name
            )));
        }
        let switch_on = uses_tools && self.analysis_tools_missing(company, &employee).await?;
        if switch_on {
            self.require_tool_switch(actor, company, assignee).await?;
        }
        check_picked(&picked, aai_retools::ReLimits::default().max_file_bytes)?;

        let before = self.analysis_authorisation(task).await?;
        let mut files = before.as_ref().map(|b| b.files.clone()).unwrap_or_default();
        let copies = plan_copies(task, &picked, &files);
        files.extend(copies.iter().map(|c| c.rel.clone()));
        // First the record: it refuses who may not do this, a missing
        // confirmation and refused aims, before anything is copied.
        let auth = self
            .record_analysis_authorisation(
                actor,
                company,
                task,
                purpose,
                statement,
                &files,
                rights_confirmed,
            )
            .await?;
        let root = self.folders.of(Some(company));
        let copied = tokio::task::spawn_blocking(move || copy_all(&root, task, &copies))
            .await
            .map_err(|e| CoreError::Internal(format!("copying stopped: {e}")))?;
        if let Err(e) = copied {
            // As it was: nothing is allowed that is not there.
            match before {
                Some(b) => {
                    self.record_analysis_authorisation(
                        actor,
                        company,
                        task,
                        b.purpose,
                        &b.statement,
                        &b.files,
                        true,
                    )
                    .await?;
                }
                None => {
                    self.revoke_analysis_authorisation(actor, company, task)
                        .await?;
                }
            }
            return Err(CoreError::Internal(format!(
                "the files could not be copied into the company's folder: {e}"
            )));
        }
        if switch_on {
            self.apply_grant(company, None, ANALYZE, true).await?;
            self.apply_grant(company, Some(assignee), ANALYZE, true)
                .await?;
        }
        self.tell_about_analysis(actor, task, auth.task_note())
            .await;
        Ok(auth)
    }

    /// Withdraw the go-ahead of `task` and delete the copies made for it.
    pub async fn withdraw_analysis_files(
        &self,
        actor: &Actor,
        company: CompanyId,
        task: TaskId,
    ) -> CoreResult<bool> {
        let before = self.analysis_authorisation(task).await?;
        let revoked = self
            .revoke_analysis_authorisation(actor, company, task)
            .await?;
        if let Some(b) = before.filter(|_| revoked) {
            let root = self.folders.of(Some(company));
            tokio::task::spawn_blocking(move || delete_copies(&root, task, &b.files))
                .await
                .map_err(|e| CoreError::Internal(format!("deleting stopped: {e}")))?;
            self.tell_about_analysis(
                actor,
                task,
                "The owner withdrew the authorisation to analyse files for this task. Stop the analysis.".into(),
            )
            .await;
        }
        Ok(revoked)
    }

    /// Switching on the tools changes what the company and the employee may do.
    async fn require_tool_switch(
        &self,
        actor: &Actor,
        company: CompanyId,
        employee: EmployeeId,
    ) -> CoreResult<()> {
        self.security
            .require_and_record(
                actor,
                Action::CompanyUpdate,
                &Resource::Company(company),
                serde_json::json!({ "grant": ANALYZE, "granted": true, "company_id": company }),
            )
            .await?;
        self.security
            .require_and_record(
                actor,
                Action::EmployeeGrantPermissions,
                &Resource::Employee {
                    company,
                    employee: Some(employee),
                },
                serde_json::json!({ "grant": ANALYZE, "granted": true, "company_id": company }),
            )
            .await?;
        Ok(())
    }

    /// The employee's instructions tell it to look for this on the task. The
    /// go-ahead holds without it, so a note that cannot be left is only logged.
    async fn tell_about_analysis(&self, actor: &Actor, task: TaskId, body: String) {
        let note = NoteRequest {
            run_id: None,
            task_id: Some(task),
            body,
        };
        if let Err(e) = self.send_note(actor, note).await {
            tracing::warn!(error = %e, "could not tell the employee about the analysis files");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_never_land_on_each_other_or_on_an_earlier_one() {
        let task = TaskId::new();
        let first = plan_copies(
            task,
            &[r"C:\a\save.dat".into(), r"D:\b\Save.dat".into()],
            &[],
        );
        let rels: Vec<_> = first.iter().map(|c| c.rel.clone()).collect();
        assert_eq!(
            rels,
            [
                format!("analysis/{task}/save.dat"),
                format!("analysis/{task}/Save (2).dat"),
            ]
        );
        let more = plan_copies(task, &[r"C:\a\save.dat".into()], &rels);
        assert_eq!(more[0].rel, format!("analysis/{task}/save (3).dat"));
    }

    /// A link to a folder, as an employee with a shell could make it.
    fn link_folder(link: &Path, target: &Path) {
        #[cfg(windows)]
        {
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[test]
    fn copies_do_not_follow_a_link_out_of_the_companys_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (root, away) = (dir.path().join("company"), dir.path().join("away"));
        std::fs::create_dir_all(root.join("analysis")).unwrap();
        std::fs::create_dir_all(&away).unwrap();
        let picked = dir.path().join("save.dat");
        std::fs::write(&picked, "the owner's").unwrap();
        let task = TaskId::new();
        let copies = plan_copies(task, &[picked], &[]);
        link_folder(&root.join("analysis").join(task.to_string()), &away);

        assert!(copy_all(&root, task, &copies).is_err());
        assert_eq!(std::fs::read_dir(&away).unwrap().count(), 0);

        // Withdrawing does not delete there either.
        std::fs::write(away.join("save.dat"), "not a copy").unwrap();
        delete_copies(&root, task, &[copies[0].rel.clone()]);
        assert!(away.join("save.dat").exists());
    }

    #[test]
    fn copies_are_new_files_or_none_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("company");
        let task = TaskId::new();
        let folder = root.join(format!("analysis/{task}"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("b.dat"), "the employee's").unwrap();
        let picked = [dir.path().join("a.dat"), dir.path().join("b.dat")];
        for p in &picked {
            std::fs::write(p, "the owner's").unwrap();
        }

        assert!(copy_all(&root, task, &plan_copies(task, &picked, &[])).is_err());
        assert!(!folder.join("a.dat").exists());
        let kept = std::fs::read_to_string(folder.join("b.dat")).unwrap();
        assert_eq!(kept, "the employee's");

        // With the name free again, the same files are copied.
        std::fs::remove_file(folder.join("b.dat")).unwrap();
        let copies = plan_copies(task, &picked, &[]);
        copy_all(&root, task, &copies).unwrap();
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        let made: Vec<_> = copies.iter().map(|c| c.rel.clone()).collect();
        delete_copies(&root, task, &made);
        assert!(!folder.exists());
    }

    #[test]
    fn only_the_copies_are_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let (root, task) = (dir.path(), TaskId::new());
        let folder = root.join(folder_of(task));
        assert!(delete_copies(root, task, &[]), "no folder: nothing to do");
        std::fs::create_dir_all(&folder).unwrap();
        for f in ["save.dat", "notes.txt"] {
            std::fs::write(folder.join(f), "x").unwrap();
        }
        std::fs::write(root.join("own.dat"), "x").unwrap();
        let listed = [
            format!("analysis/{task}/save.dat"),
            format!("analysis/{task}/../../own.dat"),
            "own.dat".to_string(),
        ];
        assert!(delete_copies(root, task, &listed));
        assert!(!folder.join("save.dat").exists());
        assert!(folder.join("notes.txt").exists() && root.join("own.dat").exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_that_leads_to_the_originals_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (root, task) = (dir.path().join("ws"), TaskId::new());
        let originals = dir.path().join("originals");
        std::fs::create_dir_all(root.join("analysis")).unwrap();
        std::fs::create_dir_all(&originals).unwrap();
        std::fs::write(originals.join("save.dat"), "x").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(root.join("analysis").join(task.to_string()))
            .arg(&originals)
            .status()
            .unwrap();
        assert!(made.success());
        delete_copies(&root, task, &[format!("analysis/{task}/save.dat")]);
        assert!(originals.join("save.dat").exists());
    }
}
