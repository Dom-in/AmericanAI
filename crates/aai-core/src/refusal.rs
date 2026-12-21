//! Refusals a person can do something about.
//!
//! Most errors are text. A [`Refusal`] is an error whose cause the owner can
//! remove, so it also carries a stable code, the facts its sentence needs and
//! what it is about. The screens show the code's text in the owner's language
//! and one button that opens the place where the step is taken; they never
//! read the English message.
//!
//! A new code needs a text and a step in the desktop app: the checked-in list
//! `apps/desktop/src/lib/refusal-codes.json` is compared with
//! [`RefusalCode::ALL`] here and with the texts there.

use crate::error::CoreError;
use serde::{Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;

/// The general category a refusal falls under, as in [`CoreError::code`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalClass {
    Invalid,
    Conflict,
    PermissionDenied,
    ApprovalRequired,
    Provider,
}

impl RefusalClass {
    fn code(self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::Conflict => "conflict",
            Self::PermissionDenied => "permission_denied",
            Self::ApprovalRequired => "approval_required",
            Self::Provider => "provider",
        }
    }

    /// What `CoreError` puts before a message of this category.
    fn prefix(self) -> &'static str {
        match self {
            Self::Invalid => "invalid input",
            Self::Conflict => "conflict",
            Self::PermissionDenied => "permission denied",
            Self::ApprovalRequired => "approval required",
            Self::Provider => "provider error",
        }
    }
}

macro_rules! refusal_codes {
    ($($(#[$doc:meta])* $name:ident = $code:literal, $class:ident;)*) => {
        /// Why something was refused. The string is stable: screens and
        /// translations depend on it.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum RefusalCode {
            $($(#[$doc])* $name,)*
        }

        impl RefusalCode {
            pub const ALL: &'static [Self] = &[$(Self::$name,)*];

            pub fn as_str(self) -> &'static str {
                match self { $(Self::$name => $code,)* }
            }

            fn class(self) -> RefusalClass {
                match self { $(Self::$name => RefusalClass::$class,)* }
            }
        }
    };
}

refusal_codes! {
    /// The emergency stop is on.
    EmergencyStop = "emergency_stop", PermissionDenied;
    /// The company's work is stopped. Facts: `company`.
    CompanyStopped = "company_stopped", Conflict;
    /// The owner paused the whole company.
    CompanyPaused = "company_paused", Conflict;
    /// The owner paused the employee's department.
    DepartmentPaused = "department_paused", Conflict;
    /// The owner paused the employee.
    EmployeePaused = "employee_paused", Conflict;
    /// The task is finished or cancelled. Facts: `task`.
    TaskClosed = "task_closed", Conflict;
    /// Nobody has the task. Facts: `task`.
    TaskUnassigned = "task_unassigned", Invalid;
    /// The task waits for other tasks. Facts: `count`.
    TaskWaits = "task_waits", Conflict;
    /// Some of the task's conditions have no proof yet. Facts: `count`.
    TaskUnproven = "task_unproven", Conflict;
    /// Parts of the task are still open. Facts: `count`.
    SubtasksOpen = "subtasks_open", Conflict;
    /// The task's pull request is not merged.
    PullRequestOpen = "pull_request_open", Conflict;
    /// The employee works on another task. Facts: `task`; about that task.
    EmployeeBusy = "employee_busy", Conflict;
    /// The employee has as many tasks as allowed. Facts: `count`.
    EmployeeFull = "employee_full", Conflict;
    /// As many employees work as the company allows. Facts: `limit`.
    CompanyFull = "company_full", Conflict;
    /// Too much waits for the owner's check. Facts: `waiting`, `limit`.
    ReviewQueueFull = "review_queue_full", Conflict;
    /// Other work uses the same files. Facts: `other`; about that task.
    TaskOverlaps = "task_overlaps", Conflict;
    /// The result the task belongs to is paused, stopped or over. Facts: `result`.
    ResultOnHold = "result_on_hold", Conflict;
    /// The employee's app cannot keep to a result's spending limit. Facts: `app`.
    ResultNeedsModel = "result_needs_model", Conflict;
    /// The company has no boss who could draft a plan.
    NoBoss = "no_boss", Conflict;
    /// No AI is connected.
    NoAi = "no_ai", Provider;
    /// AIs are connected, but none can take the work now.
    AiUnavailable = "ai_unavailable", Provider;
    /// The AIs that could take it are not allowed for this employee.
    AiNotAllowed = "ai_not_allowed", ApprovalRequired;
    /// The AI service did not accept the key or sign-in.
    AiKeyRefused = "ai_key_refused", Provider;
    /// The AI service's own usage limit is reached.
    AiLimit = "ai_limit", Provider;
    /// A spending or token limit of the owner is used up.
    SpendingLimit = "spending_limit", Conflict;
    /// An action waits for the owner's decision.
    ApprovalWaits = "approval_waits", Conflict;
    /// An employee asked the owner something. Facts: `employee`.
    QuestionWaits = "question_waits", Conflict;
    /// The company or department has as many employees as its settings allow.
    HeadcountLimit = "headcount_limit", Conflict;
    /// The employee has left. Facts: `employee`.
    EmployeeLeft = "employee_left", Conflict;
}

impl Serialize for RefusalCode {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

/// A refusal with its code. Travels as [`CoreError::Refused`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Refusal {
    pub code: RefusalCode,
    /// English, for logs, the audit trail and "Details". Never a secret.
    pub message: String,
    /// What the translated sentence names: short names and numbers people
    /// know. Never secrets, ids or paths.
    pub facts: BTreeMap<&'static str, serde_json::Value>,
    /// The ids of what it is about (`task`, `employee`, `company`), so that
    /// the button can open it. Never shown.
    pub about: BTreeMap<&'static str, String>,
}

impl Refusal {
    pub fn new(code: RefusalCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            facts: BTreeMap::new(),
            about: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn fact(mut self, name: &'static str, value: impl Into<serde_json::Value>) -> Self {
        self.facts.insert(name, value.into());
        self
    }

    #[must_use]
    pub fn about(mut self, what: &'static str, id: impl ToString) -> Self {
        self.about.insert(what, id.to_string());
        self
    }

    /// The general code, as [`CoreError::code`].
    pub fn class_code(&self) -> &'static str {
        self.code.class().code()
    }
}

impl fmt::Display for Refusal {
    /// Reads as the plain error of its category always has.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.class().prefix(), self.message)
    }
}

impl std::error::Error for Refusal {}

impl From<Refusal> for CoreError {
    fn from(r: Refusal) -> Self {
        Self::Refused(Box::new(r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn a_refusal_keeps_the_category_and_text_of_a_plain_error() {
        let plain = CoreError::Conflict("no".into());
        let coded: CoreError = Refusal::new(RefusalCode::TaskClosed, "no").into();
        assert_eq!(coded.code(), plain.code());
        assert_eq!(coded.to_string(), plain.to_string());
        for code in RefusalCode::ALL {
            let class = code.class();
            let plain = match class {
                RefusalClass::Invalid => CoreError::Invalid("m".into()),
                RefusalClass::Conflict => CoreError::Conflict("m".into()),
                RefusalClass::PermissionDenied => CoreError::PermissionDenied("m".into()),
                RefusalClass::ApprovalRequired => CoreError::ApprovalRequired("m".into()),
                RefusalClass::Provider => CoreError::Provider("m".into()),
            };
            let coded = CoreError::from(Refusal::new(*code, "m"));
            assert_eq!(coded.code(), plain.code());
            assert_eq!(coded.to_string(), plain.to_string());
        }
    }

    /// The desktop app tests its texts against this file.
    #[test]
    fn the_desktop_app_lists_every_code() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../apps/desktop/src/lib/refusal-codes.json"
        );
        // Each code with the facts its text needs.
        let listed: BTreeMap<String, Vec<String>> =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let listed: Vec<&str> = listed.keys().map(String::as_str).collect();
        let mut ours: Vec<&str> = RefusalCode::ALL.iter().map(|c| c.as_str()).collect();
        ours.sort_unstable();
        assert_eq!(
            listed, ours,
            "put the new code in refusal-codes.json, then give it a text and a step"
        );
        assert_eq!(ours.iter().collect::<HashSet<_>>().len(), ours.len());
    }
}
