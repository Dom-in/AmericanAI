//! Well-known tool identifiers.
//!
//! Tool permissions are plain string ids so that new tools (plugins, MCP
//! servers) need no change here. These constants name the built-in set that
//! company templates and the default company policy refer to.

pub const FS_READ: &str = "fs.read";
pub const FS_WRITE: &str = "fs.write";
pub const CODE_SEARCH: &str = "code.search";
pub const SHELL_RUN: &str = "shell.run";
pub const GIT: &str = "git";
pub const BUILD_RUN: &str = "build.run";
pub const TESTS_RUN: &str = "tests.run";
pub const WEB_SEARCH: &str = "web.search";
pub const WEB_FETCH: &str = "web.fetch";
pub const BROWSER: &str = "browser";
pub const DOCS_WRITE: &str = "docs.write";
pub const DATA_ANALYZE: &str = "data.analyze";
pub const IMAGE_GENERATE: &str = "image.generate";
pub const SECURITY_SCAN: &str = "security.scan";
pub const DB_QUERY: &str = "db.query";
pub const DEPLOY: &str = "deploy";
pub const TASK_MANAGE: &str = "task.manage";
pub const MESSAGE_SEND: &str = "message.send";

/// Every built-in tool id. The default [`crate::model::CompanyPolicy`] allows all of them.
pub const STANDARD: &[&str] = &[
    FS_READ,
    FS_WRITE,
    CODE_SEARCH,
    SHELL_RUN,
    GIT,
    BUILD_RUN,
    TESTS_RUN,
    WEB_SEARCH,
    WEB_FETCH,
    BROWSER,
    DOCS_WRITE,
    DATA_ANALYZE,
    IMAGE_GENERATE,
    SECURITY_SCAN,
    DB_QUERY,
    DEPLOY,
    TASK_MANAGE,
    MESSAGE_SEND,
];

/// The built-in tool ids as an owned, sorted list (the normalised form in
/// which tool lists are stored).
pub fn standard_set() -> Vec<String> {
    normalize(STANDARD.iter().map(|t| (*t).to_string()).collect())
}

/// Trim, drop blanks, sort and de-duplicate a list of tool ids.
pub fn normalize(tools: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = tools
        .into_iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Tools in `wanted` that are not present in `granted`, in `wanted` order.
pub fn missing_from<'a>(wanted: &'a [String], granted: &[String]) -> Vec<&'a str> {
    wanted
        .iter()
        .filter(|t| !granted.contains(t))
        .map(String::as_str)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_trims_sorts_and_dedups() {
        let got = normalize(vec![
            " git ".into(),
            "fs.read".into(),
            "".into(),
            "git".into(),
        ]);
        assert_eq!(got, vec!["fs.read".to_string(), "git".to_string()]);
    }

    #[test]
    fn missing_from_lists_only_ungranted_tools() {
        let wanted = vec!["git".to_string(), "deploy".to_string()];
        assert_eq!(missing_from(&wanted, &["git".to_string()]), vec!["deploy"]);
        assert!(missing_from(&wanted, &wanted).is_empty());
    }

    #[test]
    fn standard_ids_are_unique() {
        assert_eq!(standard_set().len(), STANDARD.len());
    }
}
