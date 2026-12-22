//! The import plan: what an import will create, in which state, what the
//! owner must supply first, and what deserves a second look.
//!
//! A plan is produced only by [`crate::BundleServices::preview`] from a
//! validated bundle. It is `Serialize` (for the review screen) but not
//! `Deserialize`: the application keeps the plan on its side and the screen
//! sends back only values, exclusions and the company name.

use crate::error::{BundleError, BundleResult};
use crate::limits::Limits;
use crate::model::{Bundle, Placeholder};
use crate::permissions::PermissionChange;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Company,
    Department,
    Employee,
    Skill,
    Automation,
    McpServer,
    Document,
}

/// What applying the plan does with one item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "action", content = "reason", rename_all = "snake_case")]
pub enum PlannedAction {
    /// Created ready to use (structure only: company, departments).
    Create,
    /// Created offline, with no AI account and no file access.
    CreateOffline,
    /// Assigned but switched off for its scope.
    AssignInactive,
    /// Created paused (disabled).
    CreatePaused,
    /// Created disabled, with no launch approval and untrusted.
    CreateUnapproved,
    /// Not imported.
    Skip(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanItem {
    /// Bundle key; for skills `package/skill@scope`.
    pub key: String,
    pub kind: ItemKind,
    pub label: String,
    pub action: PlannedAction,
}

/// A value the owner must (or may) supply before applying.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InputRequest {
    pub placeholder: Placeholder,
    /// Key of the automation or MCP server that uses it.
    pub used_by: String,
    /// Whether a value has been supplied.
    pub filled: bool,
}

/// Where a piece of text in the plan came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TextOrigin {
    /// Written by whoever made the bundle: untrusted, shown for review.
    Bundle,
}

/// The standing instructions an imported employee would get, exactly as the
/// bundle states them. Untrusted: the owner reads them before approving the
/// import, since they become the employee's own instructions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EmployeeInstructions {
    /// Employee key in the bundle.
    pub key: String,
    pub name: String,
    pub title: String,
    /// Always [`TextOrigin::Bundle`].
    pub origin: TextOrigin,
    pub description: String,
    pub responsibilities: Vec<String>,
    pub communication_style: String,
    pub traits: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportPlan {
    /// Name the new company gets. Starts as the name in the bundle.
    pub company_name: String,
    pub items: Vec<PlanItem>,
    /// Settings looser than this installation's defaults. None is applied
    /// unless accepted one by one; see [`crate::permissions`].
    pub permission_changes: Vec<PermissionChange>,
    pub warnings: Vec<String>,
    /// Every imported employee's instruction text, untrusted, for review.
    pub employee_instructions: Vec<EmployeeInstructions>,
    /// Whether the bundle carried an integrity digest (it was verified if so).
    pub integrity_verified: bool,
    #[serde(skip)]
    pub(crate) bundle: Bundle,
    #[serde(skip)]
    pub(crate) values: BTreeMap<String, String>,
    /// Name shown as who saved the imported documents.
    #[serde(skip)]
    pub(crate) author: Option<String>,
    pub(crate) excluded: BTreeSet<String>,
    #[serde(skip)]
    pub(crate) limits: Limits,
}

/// The record key a placeholder belongs to (`m1.p3` -> `m1`).
pub(crate) fn owner_of(placeholder_key: &str) -> &str {
    placeholder_key
        .rsplit_once(".p")
        .map_or(placeholder_key, |(owner, _)| owner)
}

impl ImportPlan {
    /// The validated bundle this plan was made from.
    pub fn bundle(&self) -> &Bundle {
        &self.bundle
    }

    /// Every placeholder of an item that is still included.
    pub fn inputs(&self) -> Vec<InputRequest> {
        self.bundle
            .payload
            .placeholders
            .iter()
            .filter(|p| !self.excluded.contains(owner_of(&p.key)))
            .map(|p| InputRequest {
                placeholder: p.clone(),
                used_by: owner_of(&p.key).to_string(),
                filled: self.values.get(&p.key).is_some_and(|v| !v.is_empty()),
            })
            .collect()
    }

    /// Keys of required inputs without a value.
    pub fn missing_inputs(&self) -> Vec<String> {
        self.inputs()
            .into_iter()
            .filter(|i| i.placeholder.required && !i.filled)
            .map(|i| i.placeholder.key)
            .collect()
    }

    /// Supply the value of a placeholder. Values are checked like bundle text.
    pub fn set_value(&mut self, key: &str, value: impl Into<String>) -> BundleResult<()> {
        let value = value.into();
        if !self
            .bundle
            .payload
            .placeholders
            .iter()
            .any(|p| p.key == key)
        {
            return Err(BundleError::NotApplicable(format!(
                "the bundle has no placeholder {key:?}"
            )));
        }
        if value.chars().count() > self.limits.max_text_chars || value.chars().any(char::is_control)
        {
            return Err(BundleError::NotApplicable(format!(
                "the value for {key} is too long or contains control characters"
            )));
        }
        self.values.insert(key.to_string(), value);
        Ok(())
    }

    /// Leave an automation, MCP server or document out of the import.
    pub fn exclude(&mut self, key: &str) -> BundleResult<()> {
        let p = &self.bundle.payload;
        let excludable = p.automations.iter().any(|a| a.key == key)
            || p.mcp_servers.iter().any(|m| m.key == key)
            || p.documents.iter().any(|d| d.key == key);
        if !excludable {
            return Err(BundleError::NotApplicable(format!(
                "{key:?} is not an automation, MCP server or document of this bundle"
            )));
        }
        self.excluded.insert(key.to_string());
        for item in &mut self.items {
            if item.key == key {
                item.action = PlannedAction::Skip("left out by the owner".into());
            }
        }
        Ok(())
    }

    /// Who is shown as having saved the imported documents: the name of the
    /// person who applies the plan.
    pub fn set_author(&mut self, name: impl Into<String>) {
        self.author = Some(name.into());
    }

    /// Rename the company to be created.
    pub fn set_company_name(&mut self, name: impl Into<String>) -> BundleResult<()> {
        let name = name.into();
        let trimmed = name.trim();
        if trimmed.is_empty()
            || trimmed.chars().count() > self.limits.max_short_chars
            || trimmed.chars().any(char::is_control)
        {
            return Err(BundleError::NotApplicable(format!(
                "the company name must be 1 to {} printable characters",
                self.limits.max_short_chars
            )));
        }
        self.company_name = trimmed.to_string();
        Ok(())
    }

    /// Accept one permission change (the owner ticked it). Each change must
    /// be accepted on its own; there is deliberately no "accept all".
    pub fn accept_permission(&mut self, id: &str) -> BundleResult<()> {
        let change = self
            .permission_changes
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| {
                BundleError::NotApplicable(format!("there is no permission change {id:?}"))
            })?;
        change.accepted = true;
        Ok(())
    }

    /// Whether the change `id` was accepted. Unknown ids are not accepted.
    pub(crate) fn accepted(&self, id: &str) -> bool {
        self.permission_changes
            .iter()
            .any(|c| c.id == id && c.accepted)
    }

    pub(crate) fn is_excluded(&self, key: &str) -> bool {
        self.excluded.contains(key)
    }

    /// The supplied value of a placeholder; empty when none was given.
    pub(crate) fn value(&self, key: &str) -> &str {
        self.values.get(key).map_or("", String::as_str)
    }
}
