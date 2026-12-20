//! Who may change a budget.
//!
//! Budget decisions take an `aai_security::Actor`. Only `Actor::Human` can
//! pass, and an `aai_security::HumanActor` can only come from a verified
//! session, so model output, automations and webhooks cannot raise a cap.
//!
//! | Change | Needs |
//! |---|---|
//! | Anything that lets more be spent: raising or removing a cap, raise and resume, allowing unpriced usage, raising or turning off spend check-ins, letting a task keep going | `Role::Owner` |
//! | Anything that restricts or acknowledges: a new or lower cap, keep paused, dismiss, blocking unpriced usage, turning on or lowering spend check-ins | `Role::Manager` or above |
//!
//! In both cases the person's company scope must include the company.

use crate::error::{BudgetError, BudgetResult};
use aai_core::id::CompanyId;
use aai_security::{Actor, Role};

/// Whether a change lets more be spent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    Loosens,
    Tightens,
}

/// The person behind an authorised change, as recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Approver {
    pub user_id: String,
    pub session_id: String,
}

pub(crate) fn authorize(
    actor: &Actor,
    company: CompanyId,
    effect: Effect,
) -> BudgetResult<Approver> {
    let human = actor.human().ok_or_else(|| {
        BudgetError::PermissionDenied(format!(
            "budget changes need a signed-in person; a {} cannot make them",
            actor.kind().as_str()
        ))
    })?;
    if !human.scope().contains(company) {
        return Err(BudgetError::PermissionDenied(format!(
            "company {company} is outside this person's companies"
        )));
    }
    let needed = match effect {
        Effect::Loosens => Role::Owner,
        Effect::Tightens => Role::Manager,
    };
    if human.role() < needed {
        return Err(BudgetError::PermissionDenied(match effect {
            Effect::Loosens => {
                "only an owner can raise or remove a budget cap, allow unpriced usage or loosen a spend \
                 check-in".into()
            }
            Effect::Tightens => "budget changes need a manager, admin or owner".into(),
        }));
    }
    Ok(Approver {
        user_id: human.user_id().to_string(),
        session_id: human.session_id().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_core::id::EmployeeId;

    #[test]
    fn non_humans_are_refused() {
        for actor in [Actor::System, Actor::Employee(EmployeeId::new())] {
            for effect in [Effect::Loosens, Effect::Tightens] {
                let e = authorize(&actor, CompanyId::new(), effect).unwrap_err();
                assert!(matches!(e, BudgetError::PermissionDenied(_)), "{e}");
            }
        }
    }
}
