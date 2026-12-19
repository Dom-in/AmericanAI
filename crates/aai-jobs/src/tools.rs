//! Tool ids a job profile may list.
//!
//! A profile may only name tools that exist: the built-in ids in
//! [`builtin`], or the reverse-engineering grant in [`retools`].
//!
//! [`builtin`] mirrors `aai_org::tools` (this crate does not depend on
//! aai-org, see ARCHITECTURE.md); a test with aai-org as a dev-dependency
//! keeps the two lists equal.

/// The built-in tool ids (same strings and order as `builtin::ALL`).
pub mod builtin {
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

    pub const ALL: &[&str] = &[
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
}

/// Trim, drop blanks, sort and de-duplicate tool ids (the stored form,
/// same as `aai_org::tools::normalize`).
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

/// **Provided by aai-retools, in progress.** Static reverse-engineering
/// tools. None of them executes the file under analysis.
///
/// A profile lists the grant [`retools::ANALYZE`] (`"re.analyze"`), the one
/// permission every `re.*` tool requires (`aai_retools::perm::RE_ANALYZE`);
/// [`retools::TOOLS`] names the individual tools it unlocks, for UIs. The
/// strings mirror aai-retools without depending on it while it is in
/// progress. Until the owner adds `re.analyze` to a company's
/// `allowed_tools`, a hire proposal lists it as withheld (see
/// [`crate::HireProposal::tools_withheld`]).
pub mod retools {
    /// The grant for every static reverse-engineering tool.
    pub const ANALYZE: &str = "re.analyze";

    /// Grants a profile may list (provided by aai-retools, in progress).
    pub const ALL: &[&str] = &[ANALYZE];

    /// The tools [`ANALYZE`] unlocks (`aai_retools::TOOL_IDS`), with what each is for.
    pub const TOOLS: &[(&str, &str)] = &[
        ("re.identify", "file type from magic bytes, size and hashes"),
        ("re.headers", "structure, sections, imports and exports"),
        (
            "re.strings",
            "printable strings and indicators, with offsets",
        ),
        ("re.hexdump", "hex view of a byte range"),
        ("re.entropy", "packed, compressed or encrypted regions"),
        ("re.diff", "differences between two versions of a file"),
        ("re.archive_list", "contents of archives without extracting"),
        ("re.tools_detect", "which external analysers are installed"),
    ];
}

/// Role grants provided by aai-researchkit (the string is mirrored, not
/// imported, as for [`retools`]).
pub mod researchkit {
    /// The task's research notebook: the seven `research.*` notebook tools
    /// (`aai_researchkit::perm::RESEARCH_NOTEBOOK`).
    pub const NOTEBOOK: &str = "research.notebook";

    pub const ALL: &[&str] = &[NOTEBOOK];
}

/// Whether `id` names a tool that exists: built-in, aai-retools or aai-researchkit.
pub fn is_known_tool(id: &str) -> bool {
    builtin::ALL.contains(&id) || retools::ALL.contains(&id) || researchkit::ALL.contains(&id)
}

/// Every tool id a profile may use, built-in first, for error messages and UIs.
pub fn known_tools() -> Vec<&'static str> {
    builtin::ALL
        .iter()
        .chain(retools::ALL.iter())
        .chain(researchkit::ALL.iter())
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retool_ids_are_new_and_unique() {
        for id in retools::ALL {
            assert!(!builtin::ALL.contains(id), "{id} clashes");
            assert!(is_known_tool(id));
        }
        assert!(retools::TOOLS.iter().all(|(id, _)| id.starts_with("re.")));
        let mut all = known_tools();
        let n = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), n);
        assert!(!is_known_tool("shell.anything"));
    }
}
