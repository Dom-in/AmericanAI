//! One employee's job as a shareable template: what the job is, without who
//! does it or where.
//!
//! Only the job definition is read (title, instructions, responsibilities,
//! skills, tool ids, model class). Memory, conversations, tasks, the
//! employee's name, style, model choice, accounts and spending limits are
//! not part of the result. What the owner typed into the kept fields may
//! still name people or the company, so every text goes through
//! [`super::private_text`]: keys, paths, addresses, ids, long numbers and the
//! names the installation knows are replaced by visible notices, and what may
//! be private but stays is listed. Names it does not know (a customer
//! mentioned in passing) cannot be recognised: the owner reads the result
//! before saving it.

use super::private_text::{Names, Piece, clean};
use crate::error::BundleResult;
use crate::model::ProficiencyDef;
use crate::services::BundleServices;
use aai_core::id::EmployeeId;
use aai_org::Employee;
use serde::{Deserialize, Serialize};

/// The part of the job a piece was found in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    Title,
    Instructions,
    Duties,
    Skills,
}

/// A piece of the employee's own text, and where it stood.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundPiece {
    pub place: Place,
    #[serde(flatten)]
    pub piece: Piece,
}

/// Names of the source installation that aai-bundle cannot look up itself.
#[derive(Debug, Clone, Default)]
pub struct KnownNames {
    /// People who use the app.
    pub people: Vec<String>,
    pub projects: Vec<String>,
    /// Dotted words that are no address, such as tool ids.
    pub words: Vec<String>,
}

/// The job of one employee, scrubbed.
#[derive(Debug, Clone, PartialEq)]
pub struct EmployeeTemplate {
    pub title: String,
    /// The standing instructions (`Employee::description`).
    pub instructions: String,
    pub duties: Vec<String>,
    pub skills: Vec<ProficiencyDef>,
    pub tools: Vec<String>,
    /// `ModelPolicy::preferred_tier`, a class and never a model.
    pub preferred_tier: u8,
    pub needs_vision: bool,
    /// Everything that was replaced by a notice. For the owner's eyes: it
    /// repeats the private text (never a key) and must not be stored.
    pub removed: Vec<FoundPiece>,
    /// What stays although it may be private. Same rule.
    pub kept: Vec<FoundPiece>,
}

impl BundleServices {
    /// The employee's job without anything that belongs to this company.
    pub async fn employee_template(
        &self,
        id: EmployeeId,
        known: &KnownNames,
    ) -> BundleResult<EmployeeTemplate> {
        let employee = self.org.get_employee(id).await?;
        let mut names = Names::default();
        for c in self.org.list_companies().await? {
            names.company(&c.name);
            // Retired people too: the text may still mention them.
            for e in self.org.list_employees(c.id, true).await? {
                names.person(&e.name);
            }
        }
        for p in &known.people {
            names.person(p);
        }
        for p in &known.projects {
            names.project(p);
        }
        for w in &known.words {
            names.word(w);
        }
        Ok(template(&employee, names))
    }
}

fn template(e: &Employee, mut names: Names) -> EmployeeTemplate {
    names.longest_first();
    let (mut removed, mut kept) = (Vec::new(), Vec::new());
    let mut take = |place: Place, text: &str| {
        let cleaned = clean(text, &names);
        for (list, pieces) in [(&mut removed, cleaned.removed), (&mut kept, cleaned.kept)] {
            for piece in pieces {
                let found = FoundPiece { place, piece };
                if !list.contains(&found) {
                    list.push(found);
                }
            }
        }
        cleaned.text
    };
    let p = &e.profile;
    EmployeeTemplate {
        title: take(Place::Title, &e.title),
        instructions: take(Place::Instructions, &e.description),
        duties: p
            .responsibilities
            .iter()
            .map(|r| take(Place::Duties, r))
            .collect(),
        skills: p
            .skills
            .iter()
            .map(|s| ProficiencyDef {
                name: take(Place::Skills, &s.name),
                level: s.level,
            })
            .collect(),
        tools: p.tool_permissions.clone(),
        preferred_tier: p.model_policy.preferred_tier,
        needs_vision: p.model_policy.requires_vision,
        removed,
        kept,
    }
}
