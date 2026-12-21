//! The list as a Markdown file.
//!
//! The answers, the end times and the summaries come from the database, not
//! from the screen; the screen only brings the words, in the app's language.
//! Every text from the database goes through [`aai_security::redact`].

use super::{LineAnswer, Standing, UnaskedView};
use crate::AppCore;
use crate::save_as::{SaveFile, md_inline};
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_security::Actor;
use aai_security::grants::{Grant, GrantKind};
use chrono::{DateTime, FixedOffset, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt::Write as _;

/// Longest text accepted, and how many.
const MAX_TEXT: usize = 600;
const MAX_TEXTS: usize = 300;

/// The words of the file, by the screen's keys: `answer.alone`,
/// `group.internet`, `line.web_search`, `reason.policy`, `policy.always_ask`,
/// `automation.reads`,
/// `automation.nothing` and those named in [`render`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct ExportTexts(pub HashMap<String, String>);

impl ExportTexts {
    fn check(&self) -> CoreResult<()> {
        if self.0.len() > MAX_TEXTS
            || self
                .0
                .values()
                .any(|t| t.chars().count() > MAX_TEXT || t.contains(['\n', '\r']))
        {
            return Err(CoreError::Invalid(
                "a text is too long or has a line break".into(),
            ));
        }
        Ok(())
    }

    /// A missing text is an error: the file would otherwise leave out an
    /// answer without saying so.
    fn get(&self, key: &str) -> CoreResult<String> {
        self.0
            .get(key)
            .map(|t| md_inline(t))
            .ok_or_else(|| CoreError::Invalid(format!("the text `{key}` is missing")))
    }

    fn of<T: Serialize>(&self, prefix: &str, value: &T) -> CoreResult<String> {
        let name = serde_json::to_value(value)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .ok_or_else(|| CoreError::Internal(format!("`{prefix}` has no name")))?;
        self.get(&format!("{prefix}.{name}"))
    }
}

/// What the file holds.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportData {
    pub company_id: CompanyId,
    pub company: String,
    /// Each employee with what they were allowed one by one.
    pub employees: Vec<(UnaskedView, Vec<Grant>)>,
}

fn text(s: &str) -> String {
    md_inline(&aai_security::redact(s))
}

fn line_text(l: &LineAnswer, t: &ExportTexts) -> CoreResult<String> {
    let what = match (&l.tool_name, &l.app) {
        (Some(tool), Some(app)) => format!("{}: {}", text(app), text(tool)),
        (Some(tool), None) => text(tool),
        (None, _) => t.get(&format!("line.{}", l.key))?,
    };
    Ok(format!(
        "{what}: **{}**. {}",
        t.of("answer", &l.answer)?,
        t.of("reason", &l.reason)?
    ))
}

/// The file, headed in the language of `texts`.
pub fn render(
    data: &ExportData,
    texts: &ExportTexts,
    saved_at: DateTime<Utc>,
    offset_minutes: i32,
) -> CoreResult<SaveFile> {
    texts.check()?;
    let zone = (offset_minutes.abs() <= 14 * 60)
        .then(|| FixedOffset::east_opt(offset_minutes * 60))
        .flatten()
        .ok_or_else(|| CoreError::Invalid("not a time zone offset".into()))?;
    let when = |at: DateTime<Utc>| {
        at.with_timezone(&zone)
            .format("%Y-%m-%d %H:%M (UTC%:z)")
            .to_string()
    };
    let t = |key: &str| texts.get(key);
    let mut s = String::new();
    let _ = writeln!(s, "# {}: {}\n", t("title")?, text(&data.company));
    let _ = writeln!(s, "{}: {}\n", t("saved")?, when(saved_at));
    let _ = writeln!(s, "{}\n", t("about")?);
    for (v, grants) in &data.employees {
        let _ = writeln!(s, "## {}\n", text(&v.name));
        let _ = writeln!(s, "{}\n", texts.of("policy", &v.policy)?);
        if v.standing != Standing::Employed {
            let _ = writeln!(s, "{}\n", texts.of("standing", &v.standing)?);
        }
        if let Some(a) = &v.outside_agent {
            let _ = writeln!(s, "{}: {}\n", text(&a.name), t("outside_agent")?);
        }
        if v.plan_first.is_some() {
            let _ = writeln!(s, "{}\n", t("plan_first")?);
        }
        let automation = if v.reads_in_automations {
            "automation.reads"
        } else {
            "automation.nothing"
        };
        let _ = writeln!(s, "{}\n", t(automation)?);
        for g in &v.groups {
            let _ = writeln!(
                s,
                "### {}: {}\n",
                texts.of("group", &g.group)?,
                texts.of("answer", &g.answer)?
            );
            for l in &g.lines {
                let _ = writeln!(s, "- {}", line_text(l, texts)?);
            }
            s.push('\n');
        }
        let _ = writeln!(s, "### {}\n\n{}\n", t("money_title")?, t("money")?);
        let _ = writeln!(s, "### {}\n", t("allowed")?);
        if grants.is_empty() {
            let _ = writeln!(s, "{}\n", t("allowed_none")?);
        } else {
            for g in grants {
                let lasts = if g.kind == GrantKind::Run {
                    t("until_run_ends")?
                } else {
                    format!("{} {}", t("until")?, when(g.expires_at))
                };
                let _ = writeln!(s, "- {}: {lasts}", text(&g.summary));
            }
            s.push('\n');
        }
        let _ = writeln!(s, "### {}\n", t("for_everyone")?);
        for l in &v.for_everyone {
            let _ = writeln!(s, "- {}", line_text(l, texts)?);
        }
        s.push('\n');
    }
    Ok(SaveFile {
        suggested_name: "permissions.md".into(),
        contents: s,
    })
}

impl AppCore {
    /// Everything the file says about the employees of `company`. The caller
    /// authorises reading the company; the permissions given one by one are
    /// read as `actor`, and refused where they may not see them.
    pub async fn unasked_export(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<ExportData> {
        let grants = self.grants.list(actor, company, None, false).await?;
        let mut employees = Vec::new();
        for e in self.org.list_employees(company, false).await? {
            let own = grants
                .iter()
                .filter(|g| g.employee == e.id)
                .cloned()
                .collect();
            employees.push((self.unasked_view(e.id).await?, own));
        }
        Ok(ExportData {
            company_id: company,
            company: self.org.get_company(company).await?.name,
            employees,
        })
    }
}
