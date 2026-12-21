//! Import, step one: [`BundleServices::preview`] turns a validated bundle
//! into an [`ImportPlan`] without writing anything. Step two,
//! [`BundleServices::apply`], is in `apply.rs`.

mod apply;
mod build;
mod documents;

pub use apply::ImportReport;

use crate::error::{BundleError, BundleResult};
use crate::integrity::verify;
use crate::model::{
    BUNDLE_FORMAT, BUNDLE_SCHEMA_VERSION, Bundle, EmployeeDef, FILL_PREFIX, McpTransportDef,
    OriginDef, REF_PREFIX, ScopeDef, SkillDef, ValueDef, parse_marker,
};
use crate::parse::{parse_bundle, validate_payload};
use crate::plan::{
    EmployeeInstructions, ImportPlan, ItemKind, PlanItem, PlannedAction, TextOrigin,
};
use crate::services::BundleServices;
use aai_automation::{Severity, WorkflowSpec};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

impl BundleServices {
    /// Parse untrusted bundle text with this installation's limits.
    pub fn parse(&self, text: &str) -> BundleResult<Bundle> {
        parse_bundle(text, &self.limits)
    }

    /// Parse, then [`preview`](Self::preview).
    pub async fn preview_text(&self, text: &str) -> BundleResult<ImportPlan> {
        let bundle = self.parse(text)?;
        self.preview(bundle).await
    }

    /// Everything an import would create and in which state, plus warnings
    /// and the values the owner must supply. Writes nothing. The bundle is
    /// validated again here, so a `Bundle` built in code gets the same checks
    /// as parsed text.
    pub async fn preview(&self, bundle: Bundle) -> BundleResult<ImportPlan> {
        if bundle.format != BUNDLE_FORMAT || bundle.schema_version != BUNDLE_SCHEMA_VERSION {
            return Err(BundleError::rejected(format!(
                "unsupported bundle (format {:?}, schema version {})",
                bundle.format, bundle.schema_version
            )));
        }
        validate_payload(&bundle.payload, &self.limits)?;
        if let Some(i) = &bundle.integrity {
            verify(i, &bundle.payload)?;
        }
        let p = &bundle.payload;
        let mut items = Vec::new();
        let mut warnings = Vec::new();
        if bundle.integrity.is_none() {
            warnings.push(
                "The bundle has no integrity digest, so damage to the file cannot be detected."
                    .into(),
            );
        }
        if self
            .org
            .list_companies()
            .await?
            .iter()
            .any(|c| c.name.eq_ignore_ascii_case(p.company.name.trim()))
        {
            warnings.push(format!(
                "A company called \"{}\" already exists; the import creates a second one. \
                 Consider renaming it.",
                p.company.name
            ));
        }
        items.push(item(
            "company",
            ItemKind::Company,
            &p.company.name,
            PlannedAction::Create,
        ));
        for d in &p.departments {
            items.push(item(
                &d.key,
                ItemKind::Department,
                &d.name,
                PlannedAction::Create,
            ));
        }
        for e in &p.employees {
            let label = format!("{} ({})", e.name, e.title);
            items.push(item(
                &e.key,
                ItemKind::Employee,
                &label,
                PlannedAction::CreateOffline,
            ));
        }
        if !p.employees.is_empty() {
            warnings.push(
                "Imported employees start offline with no AI account and no file access. \
                 Assign accounts and folders before giving them work."
                    .into(),
            );
            warnings.push(
                "Each employee's instructions, responsibilities, style and traits come from the \
                 bundle as written and become that employee's own instructions. Read them below \
                 before importing."
                    .into(),
            );
        }
        let employee_instructions = p
            .employees
            .iter()
            .map(|e| EmployeeInstructions {
                key: e.key.clone(),
                name: e.name.clone(),
                title: e.title.clone(),
                origin: TextOrigin::Bundle,
                description: e.description.clone(),
                responsibilities: e.responsibilities.clone(),
                communication_style: e.communication_style.clone(),
                traits: e.traits.clone(),
            })
            .collect();
        if p.employees.len() > p.company.policy.max_employees as usize {
            warnings.push(format!(
                "The bundle has {} employees but its policy allows {}; the import will fail.",
                p.employees.len(),
                p.company.policy.max_employees
            ));
        }
        let permission_changes = crate::permissions::collect(p);
        if !permission_changes.is_empty() {
            warnings.push(format!(
                "The bundle asks for {} permission(s) looser than this installation's defaults \
                 (approval policy, tools, decision authority). None is applied unless you accept \
                 it; otherwise the default is kept.",
                permission_changes.len()
            ));
        }
        self.preview_origins(&p.employees, &mut warnings).await?;
        self.preview_skills(&p.skills, &mut items, &mut warnings)
            .await?;
        self.preview_automations(&bundle, &mut items, &mut warnings);
        self.preview_mcp(&bundle, &mut items, &mut warnings);
        self.preview_documents(&bundle.payload.documents, &mut items, &mut warnings);
        Ok(ImportPlan {
            company_name: p.company.name.trim().to_string(),
            items,
            permission_changes,
            warnings,
            employee_instructions,
            integrity_verified: bundle.integrity.is_some(),
            bundle,
            values: BTreeMap::new(),
            author: None,
            excluded: BTreeSet::new(),
            limits: self.limits.clone(),
        })
    }

    /// Say which websites the imported employees will be able to reach.
    async fn preview_origins(
        &self,
        employees: &[EmployeeDef],
        warnings: &mut Vec<String>,
    ) -> BundleResult<()> {
        let (mut unknown, mut unlimited) = (Vec::new(), Vec::new());
        for e in employees {
            let (package_id, content_hash) = match &e.origin {
                None => {
                    unknown.push(e.name.as_str());
                    continue;
                }
                Some(OriginDef::NoPackage) => {
                    if !e.tool_permissions.is_empty() {
                        unlimited.push(e.name.as_str());
                    }
                    continue;
                }
                Some(OriginDef::Package {
                    package_id,
                    content_hash,
                    ..
                }) => (package_id, content_hash),
            };
            let approved = match &self.skills {
                Some(skills) => match skills.package(package_id).await {
                    Ok(p) if p.enabled => match p.active_version {
                        Some(v) => skills.version(package_id, &v).await?.approved_hash,
                        None => None,
                    },
                    Ok(_) | Err(aai_skills::SkillError::NotFound { .. }) => None,
                    Err(e) => return Err(e.into()),
                },
                None => None,
            };
            warnings.push(match approved {
                Some(hash) if hash == *content_hash => format!(
                    "{} was hired from the package {package_id} and may reach only the websites \
                     you allowed that package.",
                    e.name
                ),
                Some(_) => format!(
                    "{} was hired from the package {package_id} and may reach only the websites \
                     you allowed that package. The version you have differs from the one in the \
                     file.",
                    e.name
                ),
                None => format!(
                    "{} was hired from the package {package_id}, which is not in use here. They \
                     may not reach any website until you install and approve it.",
                    e.name
                ),
            });
        }
        if !unknown.is_empty() {
            warnings.push(format!(
                "The file does not say whether these employees came from a package: {}. They may \
                 not reach any website unless you accept that below.",
                unknown.join(", ")
            ));
        }
        if !unlimited.is_empty() {
            warnings.push(format!(
                "According to the file these employees came from no package: {}. That cannot be \
                 checked. No package limits which websites they reach with the web tools you \
                 accept below.",
                unlimited.join(", ")
            ));
        }
        Ok(())
    }

    async fn preview_skills(
        &self,
        defs: &[SkillDef],
        items: &mut Vec<PlanItem>,
        warnings: &mut Vec<String>,
    ) -> BundleResult<()> {
        if defs.is_empty() {
            return Ok(());
        }
        let Some(skills) = &self.skills else {
            for s in defs {
                items.push(skill_item(
                    s,
                    PlannedAction::Skip("skills are not available".into()),
                ));
            }
            return Ok(());
        };
        // package id -> (active version, its content hash, skill names)
        let mut installed: HashMap<String, (String, String, HashSet<String>)> = HashMap::new();
        for pkg in skills.list_packages().await? {
            let Some(version) = pkg.active_version else {
                continue;
            };
            let pv = skills.version(&pkg.id, &version).await?;
            let names = skills
                .skills_in_version(&pkg.id, &version)
                .await?
                .into_iter()
                .map(|s| s.skill.name)
                .collect();
            let hash = pv.approved_hash.unwrap_or(pv.content_hash);
            installed.insert(pkg.id, (version, hash, names));
        }
        for s in defs {
            let action = match installed.get(&s.package_id) {
                Some((version, hash, names)) if names.contains(&s.skill) => {
                    if s.content_sha256.as_deref().is_some_and(|h| h != hash) {
                        warnings.push(format!(
                            "Skill {}/{}: the installed package (version {version}) differs \
                             from the one the bundle was made with.",
                            s.package_id, s.skill
                        ));
                    }
                    PlannedAction::AssignInactive
                }
                _ => PlannedAction::Skip(format!(
                    "package {} is not installed here; install and approve it first",
                    s.package_id
                )),
            };
            items.push(skill_item(s, action));
        }
        Ok(())
    }

    fn preview_automations(
        &self,
        bundle: &Bundle,
        items: &mut Vec<PlanItem>,
        warnings: &mut Vec<String>,
    ) {
        for a in &bundle.payload.automations {
            let Some(automation) = &self.automation else {
                items.push(item(
                    &a.key,
                    ItemKind::Automation,
                    &a.name,
                    PlannedAction::Skip("automations are not available".into()),
                ));
                continue;
            };
            let mut probe = a.spec.clone();
            stand_in_values(&mut probe);
            let action = match serde_json::from_value::<WorkflowSpec>(probe) {
                Err(e) => PlannedAction::Skip(format!("definition not understood: {e}")),
                Ok(spec) => {
                    for problem in automation.validate(&spec) {
                        if problem.severity == Severity::Error {
                            warnings.push(format!(
                                "Automation \"{}\" will be refused: {} ({}). Leave it out to \
                                 import the rest.",
                                a.name, problem.message, problem.path
                            ));
                        }
                    }
                    if matches!(spec.trigger, aai_automation::Trigger::Webhook { .. }) {
                        warnings.push(format!(
                            "Automation \"{}\" gets a new webhook address and no signing secret.",
                            a.name
                        ));
                    }
                    PlannedAction::CreatePaused
                }
            };
            items.push(item(&a.key, ItemKind::Automation, &a.name, action));
        }
    }

    fn preview_mcp(&self, bundle: &Bundle, items: &mut Vec<PlanItem>, warnings: &mut Vec<String>) {
        for m in &bundle.payload.mcp_servers {
            if self.mcp.is_none() {
                items.push(item(
                    &m.key,
                    ItemKind::McpServer,
                    &m.name,
                    PlannedAction::Skip("MCP is not available".into()),
                ));
                continue;
            }
            if let McpTransportDef::Stdio { command, .. } = &m.transport {
                let shown = match command {
                    ValueDef::Text(t) => t.clone(),
                    ValueDef::Fill(_) | ValueDef::Prefixed { .. } => "a program you choose".into(),
                };
                warnings.push(format!(
                    "MCP server \"{}\" runs {shown} on this computer once you approve its launch.",
                    m.name
                ));
            }
            items.push(item(
                &m.key,
                ItemKind::McpServer,
                &m.name,
                PlannedAction::CreateUnapproved,
            ));
        }
    }
}

fn item(key: &str, kind: ItemKind, label: &str, action: PlannedAction) -> PlanItem {
    PlanItem {
        key: key.to_string(),
        kind,
        label: label.to_string(),
        action,
    }
}

fn skill_item(s: &SkillDef, action: PlannedAction) -> PlanItem {
    let scope = match &s.scope {
        ScopeDef::Company => "company".to_string(),
        ScopeDef::Department(k) | ScopeDef::Employee(k) => k.clone(),
    };
    item(
        &format!("{}/{}@{scope}", s.package_id, s.skill),
        ItemKind::Skill,
        &format!("{} ({})", s.skill, s.package_id),
        action,
    )
}

/// Replace markers with stand-ins so a definition can be checked before the
/// owner has supplied anything: references become a nil UUID, fills a word.
fn stand_in_values(v: &mut Value) {
    match v {
        Value::String(s) => {
            if parse_marker(s, REF_PREFIX).is_some() {
                *s = uuid::Uuid::nil().to_string();
            } else if parse_marker(s, FILL_PREFIX).is_some() {
                *s = "placeholder".into();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(stand_in_values),
        Value::Object(map) => map.values_mut().for_each(stand_in_values),
        _ => {}
    }
}
