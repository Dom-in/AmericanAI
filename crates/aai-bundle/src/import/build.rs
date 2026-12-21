//! Turning bundle definitions into the subsystems' input types.

use crate::error::{BundleError, BundleResult};
use crate::model::{
    CompanyDef, EmployeeDef, FILL_PREFIX, McpTransportDef, PlaceholderKind, REF_PREFIX, ValueDef,
    parse_marker,
};
use crate::permissions;
use crate::plan::ImportPlan;
use aai_automation::WorkflowSpec;
use aai_core::id::{CompanyId, DepartmentId};
use aai_mcp::{HttpAuth, HttpConfig, McpTransport, SecretRef, SecretTemplate, StdioConfig};
use aai_org::{
    CompanyPolicy, EmployeeProfile, ModelPolicy, NewCompany, NewEmployee, Personality, Skill,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

/// The company to create. Settings looser than the defaults are applied
/// only when the owner accepted them (see [`crate::permissions`]).
pub(crate) fn new_company(plan: &ImportPlan, c: &CompanyDef) -> NewCompany {
    let ok = |id: &str| plan.accepted(id);
    NewCompany {
        name: plan.company_name.clone(),
        description: c.description.clone(),
        mission: c.mission.clone(),
        monthly_budget_usd: c.monthly_budget_usd,
        policy: CompanyPolicy {
            max_employees: c.policy.max_employees,
            max_employees_per_department: c.policy.max_employees_per_department,
            recruitment_requires_approval: permissions::recruitment_requires_approval(
                c.policy.recruitment_requires_approval,
                ok,
            ),
            max_concurrent_working: c.policy.max_concurrent_working,
            allowed_tools: permissions::company_tools(&c.policy.allowed_tools, ok),
            approval_policy: permissions::approval_policy(c.policy.approval_policy, ok),
            // Not part of a bundle: an imported company starts with the default.
            ..CompanyPolicy::default()
        },
    }
}

/// The employee to hire; tool grants and decision authority only as accepted.
pub(crate) fn new_employee(
    plan: &ImportPlan,
    company: CompanyId,
    e: &EmployeeDef,
    departments: &HashMap<String, DepartmentId>,
    manager: Option<aai_core::id::EmployeeId>,
) -> NewEmployee {
    let h = &e.model_hints;
    let ok = |id: &str| plan.accepted(id);
    NewEmployee {
        company_id: company,
        department_id: e
            .department
            .as_ref()
            .and_then(|d| departments.get(d).copied()),
        manager_id: manager,
        name: e.name.clone(),
        title: e.title.clone(),
        role_kind: e.role_kind,
        description: e.description.clone(),
        profile: EmployeeProfile {
            personality: Personality {
                communication_style: e.communication_style.clone(),
                traits: e.traits.clone(),
            },
            skills: e
                .proficiencies
                .iter()
                .map(|s| Skill::new(s.name.clone(), s.level))
                .collect(),
            responsibilities: e.responsibilities.clone(),
            tool_permissions: permissions::employee_tools(&e.key, &e.tool_permissions, ok),
            model_policy: ModelPolicy {
                preferred_tier: h.preferred_tier,
                requires_tools: h.requires_tools,
                requires_vision: h.requires_vision,
                requires_long_context: h.requires_long_context,
                preferred_models: h.preferred_models.clone(),
                max_cost_per_task_usd: h.max_cost_per_task_usd,
                allow_local_only: h.allow_local_only,
            },
            decision_authority: permissions::decision_authority(&e.key, e.decision_authority, ok),
            // Can only make the company's policy stricter, so nobody has to agree.
            approval_policy: e.approval_policy,
            dotted_line_departments: e
                .dotted_line_departments
                .iter()
                .filter_map(|d| departments.get(d).copied())
                .collect(),
            avatar: String::new(),
        },
    }
}

/// Replace every `<<aai-ref:KEY>>` with the new id and every
/// `<<aai-fill:KEY>>` with the supplied value, then read the definition as a
/// paused workflow of `company`. A marker without a value is an error.
pub(crate) fn workflow_spec(
    plan: &ImportPlan,
    spec: &Value,
    refs: &HashMap<String, String>,
    company: CompanyId,
) -> BundleResult<WorkflowSpec> {
    let mut v = spec.clone();
    substitute(plan, &mut v, refs)?;
    let mut spec: WorkflowSpec = serde_json::from_value(v)
        .map_err(|e| BundleError::NotApplicable(format!("automation definition: {e}")))?;
    spec.company = Some(company);
    spec.enabled = false;
    if let aai_automation::Trigger::Webhook { token, secret_ref } = &mut spec.trigger {
        token.clear();
        *secret_ref = None;
    }
    Ok(spec)
}

fn substitute(
    plan: &ImportPlan,
    v: &mut Value,
    refs: &HashMap<String, String>,
) -> BundleResult<()> {
    match v {
        Value::String(s) => {
            if let Some(k) = parse_marker(s, REF_PREFIX) {
                let id = refs.get(k).ok_or_else(|| {
                    BundleError::NotApplicable(format!("reference to {k} has no imported record"))
                })?;
                *s = id.clone();
            } else if let Some(k) = parse_marker(s, FILL_PREFIX) {
                *s = required(plan, k)?.to_string();
            } else if s.contains(FILL_PREFIX) || s.contains(REF_PREFIX) {
                return Err(BundleError::NotApplicable(
                    "an automation contains a malformed placeholder".into(),
                ));
            }
        }
        Value::Array(items) => {
            for i in items {
                substitute(plan, i, refs)?;
            }
        }
        Value::Object(map) => {
            for (_, i) in map.iter_mut() {
                substitute(plan, i, refs)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn required<'p>(plan: &'p ImportPlan, key: &str) -> BundleResult<&'p str> {
    let v = plan.value(key);
    if v.is_empty() {
        return Err(BundleError::NotApplicable(format!(
            "no value was supplied for {key}"
        )));
    }
    Ok(v)
}

fn kind_of(plan: &ImportPlan, key: &str) -> Option<PlaceholderKind> {
    plan.bundle
        .payload
        .placeholders
        .iter()
        .find(|p| p.key == key)
        .map(|p| p.kind)
}

/// A filled placeholder as a template: a secret reference for
/// `SecretReference` placeholders, literal text otherwise.
fn template(plan: &ImportPlan, key: &str, prefix: &str) -> BundleResult<SecretTemplate> {
    let value = required(plan, key)?;
    let mut parts = SecretTemplate::default();
    if !prefix.is_empty() {
        parts = SecretTemplate::plain(prefix);
    }
    match kind_of(plan, key) {
        Some(PlaceholderKind::SecretReference) => {
            parts.0.push(aai_mcp::TemplatePart::Secret {
                reference: SecretRef::new(value),
            });
        }
        Some(_) => parts.0.push(aai_mcp::TemplatePart::Text {
            text: value.to_string(),
        }),
        None => {
            return Err(BundleError::NotApplicable(format!(
                "unknown placeholder {key}"
            )));
        }
    }
    Ok(parts)
}

fn value_template(plan: &ImportPlan, v: &ValueDef) -> BundleResult<SecretTemplate> {
    match v {
        ValueDef::Text(t) => Ok(SecretTemplate::plain(t.clone())),
        ValueDef::Fill(k) => template(plan, k, ""),
        ValueDef::Prefixed { prefix, fill } => template(plan, fill, prefix),
    }
}

/// Plain text of a value that must not be a secret (a command or a URL).
fn plain_value(plan: &ImportPlan, v: &ValueDef, what: &str) -> BundleResult<String> {
    let t = value_template(plan, v)?;
    if !t.is_plain() {
        return Err(BundleError::NotApplicable(format!(
            "the {what} cannot be a secret reference"
        )));
    }
    Ok(t.display())
}

pub(crate) fn mcp_transport(plan: &ImportPlan, t: &McpTransportDef) -> BundleResult<McpTransport> {
    Ok(match t {
        McpTransportDef::Stdio {
            command,
            args,
            env,
            working_dir,
        } => {
            let mut config =
                StdioConfig::new(plain_value(plan, command, "command")?, Vec::<String>::new());
            config.args = args
                .iter()
                .map(|a| value_template(plan, a))
                .collect::<BundleResult<_>>()?;
            config.env = env
                .iter()
                .map(|n| Ok((n.name.clone(), template(plan, &n.fill, "")?)))
                .collect::<BundleResult<BTreeMap<_, _>>>()?;
            config.working_dir = working_dir
                .as_deref()
                .map(|k| plan.value(k))
                .filter(|v| !v.is_empty())
                .map(PathBuf::from);
            McpTransport::Stdio(config)
        }
        McpTransportDef::Http {
            url,
            headers,
            bearer_token,
        } => {
            let mut config = HttpConfig::new(plain_value(plan, url, "server address")?);
            config.headers = headers
                .iter()
                .map(|n| Ok((n.name.clone(), template(plan, &n.fill, "")?)))
                .collect::<BundleResult<BTreeMap<_, _>>>()?;
            if let Some(k) = bearer_token {
                config.auth = HttpAuth::Bearer {
                    token: SecretRef::new(required(plan, k)?),
                };
            }
            McpTransport::Http(config)
        }
    })
}
