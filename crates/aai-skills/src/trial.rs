//! Saved test inputs for a skill and the tries made with them.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::model::SkillRef;

/// Limits of a saved test, so a list stays readable and a task stays a task.
pub const TEST_NAME_MAX_CHARS: usize = 120;
pub const TEST_INPUT_MAX_CHARS: usize = 8_000;
pub const TEST_EXPECT_MAX_CHARS: usize = 200;
pub const TEST_EXPECTS_MAX: usize = 10;
pub const TESTS_PER_SKILL: usize = 20;

/// What the owner types for a test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillTestInput {
    pub name: String,
    /// What the employee is asked to do.
    pub input: String,
    /// Text a good answer contains. Compared without regard to case.
    #[serde(default)]
    pub expects: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillTest {
    pub id: String,
    pub skill: SkillRef,
    pub name: String,
    pub input: String,
    pub expects: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What a person said about an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestVerdict {
    Good,
    Bad,
}

impl TestVerdict {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Good => "good",
            Self::Bad => "bad",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "good" => Some(Self::Good),
            "bad" => Some(Self::Bad),
            _ => None,
        }
    }
}

/// One try of a test: an ordinary task. The answer lives on that task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillTestRun {
    pub id: String,
    pub test_id: String,
    /// The version installed when the try was started.
    pub version: String,
    pub task_id: String,
    pub employee_id: String,
    /// The test's expectations when it was started.
    pub expects: Vec<String>,
    pub verdict: Option<TestVerdict>,
    pub created_at: DateTime<Utc>,
}

/// Whether the answer contains one expected text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectCheck {
    pub text: String,
    pub found: bool,
}

/// Look for each expected text in `answer`. Plain text search without regard
/// to case: it says what is there, not whether the answer is good.
pub fn check_expects(expects: &[String], answer: &str) -> Vec<ExpectCheck> {
    let answer = answer.to_lowercase();
    expects
        .iter()
        .map(|text| ExpectCheck {
            text: text.clone(),
            found: answer.contains(&text.to_lowercase()),
        })
        .collect()
}
