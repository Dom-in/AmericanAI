//! Security-relevant settings in a bundle.
//!
//! A bundle is untrusted, so anything in it that is looser than this
//! application's defaults is a *permission change*. Each one is listed in
//! the import plan and is **not applied** unless the owner accepts that
//! exact item; otherwise the default is kept. Settings that are as strict as
//! the default, or stricter, are imported as they are.
//!
//! | Setting | Default kept unless accepted |
//! |---|---|
//! | Company approval policy | `ask_for_high_risk` (`always_ask` is stricter and kept) |
//! | Company recruitment approval | required |
//! | Company allowed tools | the standard set; each extra tool is its own change |
//! | Employee tool permissions | none; each tool is its own change |
//! | Employee decision authority | `low` |
//! | Employee whose origin the bundle does not state | no website at all |
//!
//! An employee who came from a package stays limited to the websites this
//! installation's owner granted that package. That is not a setting and cannot
//! be accepted away.

use crate::model::{COMPANY_KEY, EmployeeDef, OriginDef, Payload};
use aai_core::{ApprovalPolicy, RiskLevel};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PermissionChange {
    /// Stable id, e.g. `company.approval_policy` or `e2.tool.shell.run`.
    pub id: String,
    /// Bundle key of the company (`company`) or employee it applies to.
    pub subject: String,
    /// Display name of the subject.
    pub subject_label: String,
    /// What the setting is, for the review screen.
    pub setting: String,
    /// What the bundle asks for.
    pub requested: String,
    /// What is applied unless the owner accepts the change.
    pub default: String,
    /// Set only by [`crate::ImportPlan::accept_permission`].
    pub accepted: bool,
}

fn strictness(p: ApprovalPolicy) -> u8 {
    match p {
        ApprovalPolicy::AllowWithinLimits => 0,
        ApprovalPolicy::AskForHighRisk => 1,
        ApprovalPolicy::AlwaysAsk => 2,
    }
}

fn policy_name(p: ApprovalPolicy) -> String {
    serde_json::to_value(p)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| format!("{p:?}"))
}

/// The id of a company-level extra tool change.
pub(crate) fn company_tool_id(tool: &str) -> String {
    format!("{COMPANY_KEY}.allowed_tools.{tool}")
}

/// The id of an employee tool grant.
pub(crate) fn employee_tool_id(employee: &str, tool: &str) -> String {
    format!("{employee}.tool.{tool}")
}

pub(crate) const APPROVAL_POLICY_ID: &str = "company.approval_policy";
pub(crate) const RECRUITMENT_ID: &str = "company.recruitment_requires_approval";

pub(crate) fn authority_id(employee: &str) -> String {
    format!("{employee}.decision_authority")
}

/// The id of lifting the network block of an employee of unknown origin.
pub(crate) fn network_id(employee: &str) -> String {
    format!("{employee}.network")
}

/// The origin to record for a new employee: `None` when nothing limits them,
/// `Some(None)` when they are kept off the network.
pub(crate) fn origin_to_record(
    e: &EmployeeDef,
    accepted: impl Fn(&str) -> bool,
) -> Option<Option<&OriginDef>> {
    match &e.origin {
        Some(OriginDef::NoPackage) => None,
        Some(package) => Some(Some(package)),
        None if accepted(&network_id(&e.key)) => None,
        None => Some(None),
    }
}

/// Every setting in `p` that is looser than the defaults.
pub(crate) fn collect(p: &Payload) -> Vec<PermissionChange> {
    let mut out = Vec::new();
    let company = p.company.name.clone();
    let mut push =
        |id: String, subject: &str, label: &str, setting: &str, req: String, def: &str| {
            out.push(PermissionChange {
                id,
                subject: subject.to_string(),
                subject_label: label.to_string(),
                setting: setting.to_string(),
                requested: req,
                default: def.to_string(),
                accepted: false,
            });
        };
    let policy = &p.company.policy;
    let default_policy = ApprovalPolicy::default();
    if strictness(policy.approval_policy) < strictness(default_policy) {
        push(
            APPROVAL_POLICY_ID.into(),
            COMPANY_KEY,
            &company,
            "approval policy",
            policy_name(policy.approval_policy),
            &policy_name(default_policy),
        );
    }
    if !policy.recruitment_requires_approval {
        push(
            RECRUITMENT_ID.into(),
            COMPANY_KEY,
            &company,
            "recruitment needs approval",
            "no".into(),
            "yes",
        );
    }
    let standard: BTreeSet<String> = aai_org::tools::standard_set().into_iter().collect();
    for tool in tools(&policy.allowed_tools) {
        if !standard.contains(&tool) {
            push(
                company_tool_id(&tool),
                COMPANY_KEY,
                &company,
                "company may use tool",
                tool,
                "not allowed",
            );
        }
    }
    for e in &p.employees {
        for tool in tools(&e.tool_permissions) {
            push(
                employee_tool_id(&e.key, &tool),
                &e.key,
                &e.name,
                "tool permission",
                tool,
                "not granted",
            );
        }
        if e.decision_authority > RiskLevel::Low {
            push(
                authority_id(&e.key),
                &e.key,
                &e.name,
                "decides without approval up to risk",
                format!("{:?}", e.decision_authority).to_lowercase(),
                "low",
            );
        }
        if e.origin.is_none() {
            push(
                network_id(&e.key),
                &e.key,
                &e.name,
                "may use websites although the file does not say if a package limits them",
                "any website".into(),
                "no website",
            );
        }
    }
    out
}

/// Normalised, de-duplicated tool ids.
pub(crate) fn tools(list: &[String]) -> Vec<String> {
    aai_org::tools::normalize(list.to_vec())
}

/// The approval policy to apply: the bundle's unless it is looser than the
/// default and was not accepted.
pub(crate) fn approval_policy(
    requested: ApprovalPolicy,
    accepted: impl Fn(&str) -> bool,
) -> ApprovalPolicy {
    let default = ApprovalPolicy::default();
    if strictness(requested) < strictness(default) && !accepted(APPROVAL_POLICY_ID) {
        default
    } else {
        requested
    }
}

/// Recruitment approval to apply.
pub(crate) fn recruitment_requires_approval(
    requested: bool,
    accepted: impl Fn(&str) -> bool,
) -> bool {
    requested || !accepted(RECRUITMENT_ID)
}

/// Company tools to apply: standard tools the bundle lists, plus each
/// accepted extra tool.
pub(crate) fn company_tools(requested: &[String], accepted: impl Fn(&str) -> bool) -> Vec<String> {
    let standard: BTreeSet<String> = aai_org::tools::standard_set().into_iter().collect();
    tools(requested)
        .into_iter()
        .filter(|t| standard.contains(t) || accepted(&company_tool_id(t)))
        .collect()
}

/// Employee tool grants to apply: only accepted ones.
pub(crate) fn employee_tools(
    employee: &str,
    requested: &[String],
    accepted: impl Fn(&str) -> bool,
) -> Vec<String> {
    tools(requested)
        .into_iter()
        .filter(|t| accepted(&employee_tool_id(employee, t)))
        .collect()
}

/// Decision authority to apply.
pub(crate) fn decision_authority(
    employee: &str,
    requested: RiskLevel,
    accepted: impl Fn(&str) -> bool,
) -> RiskLevel {
    if requested > RiskLevel::Low && !accepted(&authority_id(employee)) {
        RiskLevel::Low
    } else {
        requested
    }
}
