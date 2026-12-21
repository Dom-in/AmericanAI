//! What an automation can watch, and what can go wrong when looking.

use aai_automation::PreCheck;
use aai_browser::sha256_hex;
use aai_git::RepositoryId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const MAX_URL: usize = 2000;
const MAX_PATH: usize = 400;

/// What "only when something changed" looks at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CheckSource {
    /// A public web page, or an RSS or Atom feed (told apart by looking).
    Web { url: String },
    /// A file or folder in the company's work folder (told apart by looking).
    /// `.` is the whole work folder.
    Path { path: String },
    /// New commits on the main branch of a connected repository.
    Repository { repository_id: RepositoryId },
}

impl CheckSource {
    /// As it is saved: trimmed, and refused when it could never be checked.
    pub(super) fn cleaned(&self) -> Result<Self, String> {
        Ok(match self {
            Self::Web { url } => {
                let url = url.trim();
                let host = url
                    .strip_prefix("https://")
                    .or_else(|| url.strip_prefix("http://"))
                    .map(|rest| rest.split(['/', '?', '#']).next().unwrap_or_default());
                match host {
                    None => return Err("a web address starts with https:// or http://".into()),
                    Some("") => return Err("the web address is not complete".into()),
                    // The address is kept with the automation and shown in its history.
                    Some(h) if h.contains('@') => {
                        return Err(
                            "the web address contains a user name or password; leave them out"
                                .into(),
                        );
                    }
                    Some(_) => {}
                }
                if url.len() > MAX_URL || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
                    return Err("this is not a usable web address".into());
                }
                if aai_security::redact(url) != url {
                    return Err("the web address contains something that looks like a password or key; it would be readable in the history".into());
                }
                Self::Web { url: url.into() }
            }
            Self::Path { path } => {
                let path = path.trim().replace('\\', "/");
                let path = path.trim_end_matches('/').trim_start_matches("./");
                let path = if path.is_empty() { "." } else { path };
                if path.len() > MAX_PATH || path.chars().any(char::is_control) {
                    return Err("this is not a usable file or folder name".into());
                }
                Self::Path { path: path.into() }
            }
            Self::Repository { .. } => self.clone(),
        })
    }

    pub(in crate::automations) fn pre_check(&self) -> PreCheck {
        let mut params = serde_json::to_value(self).unwrap_or(Value::Null);
        let kind = params
            .as_object_mut()
            .and_then(|o| o.remove("type"))
            .and_then(|t| t.as_str().map(str::to_string))
            .unwrap_or_default();
        PreCheck::Probe { kind, params }
    }

    pub(super) fn from_probe(kind: &str, params: &Value) -> Option<Self> {
        let mut value = params.as_object()?.clone();
        value.insert("type".into(), json!(kind));
        serde_json::from_value(Value::Object(value)).ok()
    }

    /// The source of a pre-check this app made; `None` for any other check.
    pub(super) fn of(check: &PreCheck) -> Option<Self> {
        match check {
            PreCheck::Probe { kind, params } => Self::from_probe(kind, params),
            _ => None,
        }
    }

    pub(super) fn digest(&self) -> String {
        let text = serde_json::to_string(self).unwrap_or_default();
        sha256_hex(text.as_bytes())
    }
}

/// Why a look failed. Each has a sentence of its own, which is stored with
/// the failed check; [`CheckProblem::of`] finds it again so the screen can
/// say it in the owner's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckProblem {
    NoEmployee,
    NotAllowed,
    AskFirst,
    Refused,
    Unreachable,
    Missing,
    TooLarge,
    RepositoryGone,
    RepositoryFailed,
    Stopped,
    TimedOut,
    Other,
}

const PROBLEMS: [(CheckProblem, &str); 11] = [
    (
        CheckProblem::NoEmployee,
        "nobody is assigned, so nobody's permissions allow the check",
    ),
    (CheckProblem::NotAllowed, "the employee may not read this"),
    (
        CheckProblem::AskFirst,
        "the employee has to ask before reading this, and a check cannot ask",
    ),
    (
        CheckProblem::Refused,
        "the app's safety rules do not allow this",
    ),
    (CheckProblem::Unreachable, "it could not be reached"),
    (CheckProblem::Missing, "it is not there"),
    (
        CheckProblem::TooLarge,
        "the folder has too many files to compare",
    ),
    (
        CheckProblem::RepositoryGone,
        "the repository is not connected to this company any more",
    ),
    (
        CheckProblem::RepositoryFailed,
        "GitHub did not give the commits",
    ),
    (CheckProblem::Stopped, "the emergency stop is on"),
    // The engine's own words (`aai_automation::service::gate`).
    (CheckProblem::TimedOut, "the pre-check timed out"),
];

impl CheckProblem {
    /// The stored text: the sentence, and what exactly happened.
    pub(super) fn because(self, detail: &str) -> String {
        let sentence = PROBLEMS
            .iter()
            .find(|(p, _)| *p == self)
            .map_or("it could not be checked", |(_, s)| s);
        let detail = aai_security::redact(detail.trim());
        if detail.is_empty() {
            sentence.to_string()
        } else {
            format!("{sentence} ({})", super::feed::cut(&detail, 400))
        }
    }

    pub(super) fn of(stored: &str) -> Self {
        let text = stored.strip_prefix("pre-check failed: ").unwrap_or(stored);
        PROBLEMS
            .iter()
            .find(|(_, s)| text.starts_with(s))
            .map_or(Self::Other, |(p, _)| *p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web(url: &str) -> Result<CheckSource, String> {
        CheckSource::Web { url: url.into() }.cleaned()
    }

    #[test]
    fn addresses_with_secrets_or_without_a_host_are_refused() {
        assert_eq!(
            web(" https://example.com/feed.xml ").unwrap(),
            CheckSource::Web {
                url: "https://example.com/feed.xml".into()
            }
        );
        for bad in [
            "example.com",
            "file:///C:/secrets.txt",
            "https://",
            "https://me:pw@example.com/",
            "https://example.com/a b",
            "https://example.com/?api_key=sk-ant-REDACTED",
        ] {
            assert!(web(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn paths_are_saved_one_way() {
        for (raw, saved) in [
            ("reports\\new\\", "reports/new"),
            ("./a.txt", "a.txt"),
            (" ", "."),
            (".", "."),
        ] {
            let got = CheckSource::Path { path: raw.into() }.cleaned().unwrap();
            assert_eq!(got, CheckSource::Path { path: saved.into() });
        }
    }

    #[test]
    fn a_source_survives_being_saved_as_a_check() {
        for source in [
            CheckSource::Web {
                url: "https://example.com".into(),
            },
            CheckSource::Path { path: ".".into() },
            CheckSource::Repository {
                repository_id: RepositoryId::new(),
            },
        ] {
            assert_eq!(CheckSource::of(&source.pre_check()), Some(source));
        }
        assert_eq!(
            CheckSource::of(&PreCheck::FileChanged {
                path: "C:/x".into()
            }),
            None
        );
    }

    #[test]
    fn every_problem_is_recognised_in_what_is_stored() {
        for (problem, _) in PROBLEMS {
            assert_eq!(CheckProblem::of(&problem.because("HTTP 500")), problem);
            assert_eq!(
                CheckProblem::of(&format!("pre-check failed: {}", problem.because(""))),
                problem
            );
        }
        assert_eq!(CheckProblem::of("something else"), CheckProblem::Other);
        assert_eq!(
            CheckProblem::of(&CheckProblem::Other.because("x")),
            CheckProblem::Other
        );
    }
}
