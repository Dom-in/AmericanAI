//! Looking a GitHub login up, so people are matched by account id.

use crate::api::{Fetched, GitHubApi, enc};
use crate::error::{CiError, CiResult};
use serde_json::Value;

/// An account. The login can change hands; the id cannot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubUser {
    /// As GitHub writes it.
    pub login: String,
    pub id: i64,
}

/// `GET /users/{login}`. An organisation is refused: it writes no comments.
pub async fn find_user(api: &dyn GitHubApi, login: &str) -> CiResult<GitHubUser> {
    let user = match api.get_json(&format!("/users/{}", enc(login)), None).await {
        Ok(Fetched::Fresh { json, .. }) => json,
        Ok(Fetched::NotModified) => Value::Null,
        Err(CiError::NotFound(_)) => {
            return Err(CiError::invalid(format!(
                "GitHub has no user named '{login}'"
            )));
        }
        Err(e) => return Err(e),
    };
    if user["type"].as_str() == Some("Organization") {
        return Err(CiError::invalid(format!(
            "'{login}' is an organisation; list the people"
        )));
    }
    match (user["id"].as_i64(), user["login"].as_str()) {
        (Some(id), Some(found)) if found.eq_ignore_ascii_case(login) => Ok(GitHubUser {
            login: found.to_string(),
            id,
        }),
        _ => Err(CiError::Decode(format!(
            "GitHub did not return the user '{login}'"
        ))),
    }
}
