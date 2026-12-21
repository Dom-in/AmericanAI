//! "Export this employee as a template": an employee's job as an agent
//! package another installation (or this one) can add as a source and review.
//!
//! aai-bundle reads the job and removes what belongs to this company,
//! aai-jobs writes the agent file and reads it back the way an importer
//! would. The owner sees the exact files and what was removed first
//! ([`AppCore::employee_template_preview`]); saving writes those same files
//! or nothing. Nothing is uploaded or published.

use super::hire::hiring_human;
use super::jobs_err;
use crate::AppCore;
use aai_bundle::{BundleError, FoundPiece, KnownNames};
use aai_core::id::EmployeeId;
use aai_core::{CoreError, CoreResult};
use aai_jobs::tools::known_tools;
use aai_jobs::{
    AgentTemplate, EmployeeJob, HiringOptions, JobSkill, agent_template, builtin_profiles,
};
use aai_org::Employee;
use aai_security::{Actor, AuditEntry, AuditOutcome};
use aai_skills::{MANIFEST_FILE, PackageManifest};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The licence of this app and of the job texts it ships (the LICENSE file).
const OWN_LICENSE: &str = env!("CARGO_PKG_LICENSE");
/// A shorter sentence is too ordinary to say whose text it is.
const OWN_SENTENCE_CHARS: usize = 30;

/// One file of the template package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateFile {
    /// Relative to the package folder, with `/`.
    pub path: String,
    pub text: String,
}

/// What saving would write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EmployeeTemplatePreview {
    pub title: String,
    pub summary: String,
    /// The folder the files go into.
    pub folder_name: String,
    pub files: Vec<TemplateFile>,
    /// Every piece that was replaced by a notice, as the owner wrote it. For
    /// this screen only: never stored, and a key is never repeated.
    pub removed: Vec<FoundPiece>,
    /// Every piece that stays although it may be private.
    pub kept: Vec<FoundPiece>,
    /// What else the file does not say, such as a tool left out.
    pub notes: Vec<String>,
    /// The licence the files state, when the job uses this app's own text.
    pub license: Option<String>,
}

fn bundle_err(e: BundleError) -> CoreError {
    match e {
        BundleError::Org(e) => e.into(),
        e => CoreError::Invalid(e.to_string()),
    }
}

impl AppCore {
    /// The files "Export as a template" would save, and what was left out.
    /// Owner or admin with the employee's company in scope. Writes nothing.
    pub async fn employee_template_preview(
        &self,
        actor: &Actor,
        employee: EmployeeId,
    ) -> CoreResult<EmployeeTemplatePreview> {
        let employee = self.org.get_employee(employee).await?;
        self.build_employee_template(actor, &employee).await
    }

    /// Save the previewed files in a new folder inside `parent` and return
    /// its path. `previewed` is what the person saw: if the employee changed
    /// since, nothing is written. Audited before anything is written.
    pub async fn employee_template_save(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        parent: &Path,
        previewed: &[TemplateFile],
    ) -> CoreResult<PathBuf> {
        let employee = self.org.get_employee(employee).await?;
        let template = self.build_employee_template(actor, &employee).await?;
        if template.files != previewed {
            return Err(CoreError::Conflict(
                "the employee changed since the preview; look at the template again".into(),
            ));
        }
        if !parent.is_absolute() || !parent.is_dir() {
            return Err(CoreError::Invalid(
                "choose an existing folder (its full path)".into(),
            ));
        }
        let target = parent.join(&template.folder_name);
        if target.exists() {
            return Err(CoreError::Conflict(format!(
                "{} already exists; choose another folder",
                target.display()
            )));
        }
        self.security
            .audit()
            .record(
                AuditEntry::custom(
                    actor,
                    "employee.template.export",
                    "employee",
                    AuditOutcome::Allowed,
                )
                .with_resource_id(employee.id.to_string())
                .with_company(employee.company_id)
                // What kinds and where, never the text itself: not the title,
                // and not the folder name made from it, which can hold a piece
                // that was only pointed out.
                .with_details(json!({
                    "parent_folder": parent.display().to_string(),
                    "removed": places(&template.removed),
                    "kept": places(&template.kept),
                    "notes": template.notes,
                    "license": template.license,
                })),
            )
            .await?;
        let (dir, files) = (target.clone(), template.files);
        tokio::task::spawn_blocking(move || write_new_folder(&dir, &files))
            .await
            .map_err(|e| CoreError::Internal(format!("template export: {e}")))?
            .map_err(|e| CoreError::Invalid(format!("the template could not be saved: {e}")))?;
        Ok(target)
    }

    async fn build_employee_template(
        &self,
        actor: &Actor,
        employee: &Employee,
    ) -> CoreResult<EmployeeTemplatePreview> {
        hiring_human(actor, employee.company_id)?;
        if let Some(package) = HiringOptions::new(&self.db)
            .employee_package(employee.id)
            .await
            .map_err(jobs_err)?
        {
            return Err(CoreError::Invalid(
                if package == aai_jobs::UNKNOWN_PACKAGE {
                    "this employee was imported without saying which package they came from, so their text may belong to someone else; it can't be shared as your own".to_string()
                } else {
                    format!(
                        "this employee was hired from the package {package}, whose text belongs to its publisher; share that package instead"
                    )
                },
            ));
        }
        let mut known = KnownNames {
            people: self
                .security
                .list_users(actor)
                .await?
                .into_iter()
                .map(|u| u.display_name)
                .collect(),
            projects: Vec::new(),
            words: known_tools().into_iter().map(str::to_string).collect(),
        };
        for company in self.org.list_companies().await? {
            let projects = self.tasks.list_projects(company.id).await?;
            known.projects.extend(projects.into_iter().map(|p| p.name));
        }
        let job = self
            .bundle
            .employee_template(employee.id, &known)
            .await
            .map_err(bundle_err)?;
        let file = agent_template(EmployeeJob {
            title: job.title,
            instructions: job.instructions,
            duties: job.duties,
            skills: job
                .skills
                .into_iter()
                .map(|s| JobSkill::new(s.name, s.level))
                .collect(),
            tools: job.tools,
            preferred_tier: job.preferred_tier,
            needs_vision: job.needs_vision,
        })
        .map_err(jobs_err)?;
        let license = uses_own_text(employee).then_some(OWN_LICENSE);
        let slug = slug(&file.title);
        let agent_path = format!("agents/{slug}.json");
        let manifest = manifest(&file, &slug, &agent_path, license)?;
        Ok(EmployeeTemplatePreview {
            title: file.title,
            summary: file.summary,
            folder_name: format!("{slug}-template"),
            files: vec![
                TemplateFile {
                    path: MANIFEST_FILE.to_string(),
                    text: manifest,
                },
                TemplateFile {
                    path: agent_path,
                    text: file.json,
                },
            ],
            removed: job.removed,
            kept: job.kept,
            notes: file.notes,
            license: license.map(str::to_string),
        })
    }
}

/// `instructions: address`, once for each kind and place.
fn places(found: &[FoundPiece]) -> BTreeSet<String> {
    let word = |v: serde_json::Result<serde_json::Value>| {
        v.ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default()
    };
    found
        .iter()
        .map(|f| {
            format!(
                "{}: {}",
                word(serde_json::to_value(f.place)),
                word(serde_json::to_value(f.piece.kind))
            )
        })
        .collect()
}

/// Whether the job still contains a sentence of a job this app ships: a
/// built-in agent profile or a role of a company template. Those texts are
/// the app's, under its licence, however the employee was hired or edited.
fn uses_own_text(e: &Employee) -> bool {
    let plain = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let mut theirs = plain(&e.description);
    for duty in &e.profile.responsibilities {
        theirs.push('\n');
        theirs.push_str(&plain(duty));
    }
    let mut own: Vec<String> = Vec::new();
    for p in builtin_profiles() {
        own.extend([p.spec.summary, p.spec.instructions, p.spec.deliverable]);
        own.extend(p.spec.duties);
    }
    for company in aai_org::templates::all() {
        for role in company.roles() {
            own.push(role.description.clone());
            own.extend(role.responsibilities.iter().cloned());
        }
    }
    own.iter()
        .flat_map(|text| text.split('\n'))
        .flat_map(|line| line.split(". "))
        .map(|s| {
            plain(
                s.trim_start_matches(['-', '*', '#', ' '])
                    .trim_end_matches('.'),
            )
        })
        .any(|s| s.chars().count() >= OWN_SENTENCE_CHARS && theirs.contains(&s))
}

/// Lower-case ASCII words joined by hyphens; `employee` when nothing is left.
fn slug(title: &str) -> String {
    let words: String = title
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect();
    let s = words.split_whitespace().collect::<Vec<_>>().join("-");
    let s: String = s.chars().take(40).collect();
    let s = s.trim_end_matches('-');
    if s.is_empty() {
        "employee".into()
    } else {
        s.into()
    }
}

/// The package manifest, checked with the reader an importer uses. Publisher
/// and licence are the owner's to state, so the file says they are not,
/// unless the text is this app's own (`license`).
fn manifest(
    file: &AgentTemplate,
    slug: &str,
    agent_path: &str,
    license: Option<&str>,
) -> CoreResult<String> {
    // A JSON string is a valid TOML basic string.
    let q = |s: &str| serde_json::Value::from(s.replace(['\n', '\r', '\t'], " ")).to_string();
    let tools: Vec<String> = file.requested_tools.iter().map(|t| q(t)).collect();
    let note = match license {
        Some(l) => format!(
            "# This job uses text that comes with AmericanAI, licensed under {l}.\n\
             # Keep that license when you share it. Fill in publisher."
        ),
        None => "# Fill in publisher and license before you share it.".to_string(),
    };
    let text = format!(
        "# Exported from AmericanAI as an employee template.\n\
         {note}\n\
         format = 1\n\
         id = \"template.{slug}\"\n\
         name = {}\n\
         version = \"1.0.0\"\n\
         publisher = \"Not stated\"\n\
         license = {}\n\
         description = {}\n\n\
         [contents]\n\
         role_templates = [{}]\n\n\
         [permissions]\n\
         tools = [{}]\n",
        q(&file.title),
        q(license.unwrap_or("Not stated")),
        q(&file.summary),
        q(agent_path),
        tools.join(", "),
    );
    PackageManifest::parse(&text)?;
    Ok(text)
}

/// Create `dir` and write the files in it. Never touches an existing folder;
/// a failed export leaves nothing behind.
fn write_new_folder(dir: &Path, files: &[TemplateFile]) -> std::io::Result<()> {
    std::fs::create_dir(dir)?;
    let written = files.iter().try_for_each(|f| {
        let path = dir.join(&f.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, &f.text)
    });
    if written.is_err()
        && let Err(e) = std::fs::remove_dir_all(dir)
    {
        tracing::warn!(error = %e, "a half-written employee template could not be removed");
    }
    written
}

#[cfg(test)]
mod tests {
    use super::slug;

    #[test]
    fn slugs_are_plain() {
        assert_eq!(
            slug("Head of [company] Support!"),
            "head-of-company-support"
        );
        assert_eq!(slug("Menedżer ds. ofert"), "mened-er-ds-ofert");
        assert_eq!(slug("経理"), "employee");
    }
}
