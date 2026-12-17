//! Pure policy evaluation.

use super::patterns::{BranchMatcher, NameMatcher, PathMatcher, file_name, norm_path};
use super::secrets::SecretScanner;
use super::{
    ChangeSet, FileChange, KeywordRule, MatchMode, PolicyReport, RepoPolicy, Rule, Severity, Stage,
    Violation,
};
use regex::{Regex, RegexBuilder};

struct CompiledKeyword<'a> {
    rule: &'a KeywordRule,
    regex: Regex,
    include: PathMatcher,
    exclude: PathMatcher,
}

/// A policy with every pattern compiled. Compilation problems are collected in
/// `errors`; evaluation turns them into blocking violations (fail closed).
pub(crate) struct Compiled<'a> {
    policy: &'a RepoPolicy,
    protected: BranchMatcher,
    allowed: PathMatcher,
    blocked: PathMatcher,
    blocked_names: NameMatcher,
    sensitive: PathMatcher,
    tests: PathMatcher,
    keywords: Vec<CompiledKeyword<'a>>,
    secrets: SecretScanner,
    secret_exclude: PathMatcher,
    blocked_packages: NameMatcher,
    pub errors: Vec<String>,
}

fn keyword_regex(rule: &KeywordRule) -> Result<Regex, regex::Error> {
    let source = match rule.mode {
        MatchMode::Substring => regex::escape(&rule.pattern),
        MatchMode::WholeWord => format!(
            "(?:^|[^A-Za-z0-9_])(?:{})(?:$|[^A-Za-z0-9_])",
            regex::escape(&rule.pattern)
        ),
        MatchMode::Regex => rule.pattern.clone(),
    };
    RegexBuilder::new(&source)
        .case_insensitive(!rule.case_sensitive)
        .build()
}

impl<'a> Compiled<'a> {
    pub fn new(policy: &'a RepoPolicy) -> Self {
        let mut errors = Vec::new();
        let mut keywords = Vec::new();
        for rule in &policy.blocked_keywords {
            if rule.pattern.is_empty() {
                errors.push("blocked keyword with an empty pattern".to_string());
                continue;
            }
            match keyword_regex(rule) {
                Ok(regex) => keywords.push(CompiledKeyword {
                    rule,
                    regex,
                    include: PathMatcher::new(&rule.include_paths, &mut errors),
                    exclude: PathMatcher::new(&rule.exclude_paths, &mut errors),
                }),
                Err(e) => errors.push(format!("blocked keyword {:?}: {e}", rule.pattern)),
            }
        }
        let lowered: Vec<String> = policy
            .dependencies
            .blocked_packages
            .iter()
            .map(|p| normalise_package(p))
            .collect();
        Self {
            policy,
            protected: BranchMatcher::new(&policy.protected_branches, &mut errors),
            allowed: PathMatcher::new(&policy.allowed_paths, &mut errors),
            blocked: PathMatcher::new(&policy.blocked_paths, &mut errors),
            blocked_names: NameMatcher::new(&policy.blocked_filenames, "file name", &mut errors),
            sensitive: PathMatcher::new(&policy.sensitive_files, &mut errors),
            tests: PathMatcher::new(&policy.test_paths, &mut errors),
            keywords,
            secrets: SecretScanner::new(&policy.secret_detection, &mut errors),
            secret_exclude: PathMatcher::new(&policy.secret_detection.exclude_paths, &mut errors),
            blocked_packages: NameMatcher::new(&lowered, "package", &mut errors),
            errors,
        }
    }
}

fn violation(
    rule: Rule,
    severity: Severity,
    path: Option<&str>,
    line: Option<u32>,
    message: impl Into<String>,
) -> Violation {
    Violation {
        rule,
        severity,
        path: path.map(str::to_string),
        line,
        message: message.into(),
    }
}

fn invalid_policy(errors: &[String]) -> Vec<Violation> {
    errors
        .iter()
        .map(|e| {
            violation(
                Rule::InvalidPolicy,
                Severity::Error,
                None,
                None,
                format!("invalid repository policy: {e}"),
            )
        })
        .collect()
}

/// Cargo treats `-` and `_` as the same; npm names are case-insensitive in practice.
fn normalise_package(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace('_', "-")
}

const CODE_EXTENSIONS: &[&str] = &[
    "rs", "py", "js", "jsx", "ts", "tsx", "mjs", "cjs", "go", "java", "kt", "cs", "c", "cc", "cpp",
    "h", "hpp", "rb", "php", "swift", "scala", "vue", "svelte",
];

fn is_code(path: &str) -> bool {
    file_name(path)
        .rsplit_once('.')
        .is_some_and(|(_, ext)| CODE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// Package names a manifest line introduces, for the two supported manifests.
fn declared_packages(file: &str, line: &str) -> Vec<String> {
    let t = line.trim();
    let mut names = Vec::new();
    match file {
        "Cargo.toml" => {
            if t.starts_with('#') {
                return names;
            }
            // [dependencies.foo] / [target.'cfg(..)'.dev-dependencies.foo]
            if let Some(inner) = t.strip_prefix('[').and_then(|s| s.split(']').next()) {
                if let Some((section, name)) = inner.rsplit_once('.')
                    && section.ends_with("dependencies")
                {
                    names.push(name.trim_matches(['"', '\'']).to_string());
                }
                return names;
            }
            // foo = "1" / foo = { .. } / foo.workspace = true
            let key: String = t
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                .collect();
            let after = t[key.len()..].trim_start();
            if !key.is_empty() && (after.starts_with('=') || after.starts_with('.')) {
                names.push(key);
            }
            // bar = { package = "real-name" }
            if let Some(i) = t.find("package") {
                let rest = t[i + "package".len()..].trim_start();
                if let Some(v) = rest.strip_prefix('=') {
                    let v = v.trim_start();
                    if let Some(q) = v.chars().next().filter(|c| matches!(c, '"' | '\''))
                        && let Some(end) = v[1..].find(q)
                    {
                        names.push(v[1..1 + end].to_string());
                    }
                }
            }
        }
        "package.json" => {
            // "name": "^1.2.3"
            if let Some(rest) = t.strip_prefix('"')
                && let Some((name, after)) = rest.split_once('"')
                && after.trim_start().starts_with(':')
                && after.trim_start()[1..].trim_start().starts_with('"')
            {
                names.push(name.to_string());
            }
        }
        _ => {}
    }
    names
}

/// Evaluate a change against a repository policy.
///
/// Pure: no I/O, no clock. Every applicable rule is checked and every finding
/// reported (not just the first), so an agent can fix all problems at once.
/// `allowed` is false when any violation has severity `Error`. An invalid
/// policy or an incompletely inspected diff fails closed.
pub fn evaluate_change(policy: &RepoPolicy, change: &ChangeSet) -> PolicyReport {
    let c = Compiled::new(policy);
    let mut v = invalid_policy(&c.errors);

    if change.truncated {
        v.push(violation(
            Rule::DiffTooLarge,
            Severity::Error,
            None,
            None,
            "the diff is too large to inspect completely; split the change",
        ));
    }

    // Direct changes to a protected branch.
    if matches!(change.stage, Stage::Commit | Stage::Push)
        && !policy.allow_direct_push
        && c.protected.is_match(&change.branch)
    {
        let what = if change.stage == Stage::Commit {
            "commits"
        } else {
            "pushes"
        };
        v.push(violation(
            Rule::ProtectedBranch,
            Severity::Error,
            None,
            None,
            format!("direct {what} to protected branch '{}' are not allowed; work on a branch and open a pull request", change.branch),
        ));
    }

    let mut total_lines: u64 = 0;
    let mut code_changed = false;
    let mut tests_changed = false;

    for file in &change.files {
        let path = norm_path(&file.path);
        total_lines += u64::from(file.added) + u64::from(file.deleted);
        let touched: Vec<String> = std::iter::once(path.clone())
            .chain(file.old_path.as_deref().map(norm_path))
            .collect();

        for p in &touched {
            if !c.allowed.is_empty() && !c.allowed.is_match(p) {
                v.push(violation(
                    Rule::AllowedPaths,
                    Severity::Error,
                    Some(p),
                    None,
                    format!("'{p}' is outside the paths this repository allows agents to change"),
                ));
            }
            if c.blocked.is_match(p) {
                v.push(violation(
                    Rule::BlockedPath,
                    Severity::Error,
                    Some(p),
                    None,
                    format!("'{p}' is in a blocked path"),
                ));
            }
            if c.blocked_names.is_match(file_name(p)) {
                v.push(violation(
                    Rule::BlockedFilename,
                    Severity::Error,
                    Some(p),
                    None,
                    format!("files named '{}' may not be changed", file_name(p)),
                ));
            }
            if c.sensitive.is_match(p) {
                v.push(violation(
                    Rule::SensitiveFile,
                    Severity::Warning,
                    Some(p),
                    None,
                    format!("'{p}' is a sensitive file; this change needs human review"),
                ));
            }
        }

        if c.tests.is_match(&path) {
            tests_changed = true;
        } else if is_code(&path) && file.kind != crate::local::ChangeKind::Deleted {
            code_changed = true;
        }

        scan_lines(&c, file, &path, &mut v, &mut tests_changed);
    }

    if policy.require_tests && change.stage == Stage::PullRequest && code_changed && !tests_changed
    {
        v.push(violation(
            Rule::RequireTests,
            Severity::Error,
            None,
            None,
            "source code changed but no tests were added or updated",
        ));
    }
    if let Some(max) = policy.max_changed_files
        && change.files.len() as u64 > u64::from(max)
    {
        v.push(violation(
            Rule::MaxChangedFiles,
            Severity::Error,
            None,
            None,
            format!("{} files changed; the limit is {max}", change.files.len()),
        ));
    }
    if let Some(max) = policy.max_changed_lines
        && total_lines > u64::from(max)
    {
        v.push(violation(
            Rule::MaxChangedLines,
            Severity::Error,
            None,
            None,
            format!("{total_lines} lines changed; the limit is {max}"),
        ));
    }

    PolicyReport::from_violations(v)
}

fn scan_lines(
    c: &Compiled<'_>,
    file: &FileChange,
    path: &str,
    v: &mut Vec<Violation>,
    tests_changed: &mut bool,
) {
    let keywords: Vec<&CompiledKeyword<'_>> = c
        .keywords
        .iter()
        .filter(|k| (k.include.is_empty() || k.include.is_match(path)) && !k.exclude.is_match(path))
        .collect();
    let scan_secrets = c.policy.secret_detection.enabled && !c.secret_exclude.is_match(path);
    let manifest = file_name(path);
    let check_deps = !c.policy.dependencies.blocked_packages.is_empty()
        && matches!(manifest, "Cargo.toml" | "package.json");

    for added in &file.added_lines {
        let text = added.text.as_str();
        if text.contains("#[test]")
            || text.contains("#[tokio::test")
            || text.contains("#[cfg(test)]")
        {
            *tests_changed = true;
        }
        for k in &keywords {
            if k.regex.is_match(text) {
                let message = k
                    .rule
                    .message
                    .clone()
                    .unwrap_or_else(|| format!("blocked keyword '{}'", k.rule.pattern));
                v.push(violation(
                    Rule::BlockedKeyword,
                    k.rule.severity,
                    Some(path),
                    Some(added.line),
                    message,
                ));
            }
        }
        if scan_secrets && let Some(finding) = c.secrets.scan_line(text) {
            // The value itself is deliberately not included.
            v.push(violation(
                    Rule::SecretDetected,
                    Severity::Error,
                    Some(path),
                    Some(added.line),
                    format!("possible credential ({}) - remove it and load it from the environment or a secret store", finding.rule),
                ));
        }
        if check_deps {
            for name in declared_packages(manifest, text) {
                if c.blocked_packages.is_match(&normalise_package(&name)) {
                    v.push(violation(
                        Rule::BlockedDependency,
                        Severity::Error,
                        Some(path),
                        Some(added.line),
                        format!("dependency '{name}' is not allowed in this repository"),
                    ));
                }
            }
        }
    }
}

/// Policy check for a push, independent of its content.
///
/// - Direct pushes to a protected branch need `allow_direct_push`.
/// - A forced push needs `allow_force_push` and is never allowed to a protected branch.
pub fn check_push(policy: &RepoPolicy, branch: &str, force: bool) -> PolicyReport {
    let mut errors = Vec::new();
    let protected_matcher = BranchMatcher::new(&policy.protected_branches, &mut errors);
    let mut v = invalid_policy(&errors);
    let protected = protected_matcher.is_match(branch);
    if protected && !policy.allow_direct_push {
        v.push(violation(
            Rule::ProtectedBranch,
            Severity::Error,
            None,
            None,
            format!(
                "direct pushes to protected branch '{branch}' are not allowed; open a pull request"
            ),
        ));
    }
    if force && protected {
        v.push(violation(
            Rule::ForcePush,
            Severity::Error,
            None,
            None,
            format!("force-pushing protected branch '{branch}' is never allowed"),
        ));
    } else if force && !policy.allow_force_push {
        v.push(violation(
            Rule::ForcePush,
            Severity::Error,
            None,
            None,
            "force pushes are disabled by the repository policy",
        ));
    }
    PolicyReport::from_violations(v)
}

#[cfg(test)]
mod tests {
    use super::super::{DependencyPolicy, SecretDetection};
    use super::*;
    use crate::local::ChangeKind;

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn change(stage: Stage, branch: &str, files: Vec<FileChange>) -> ChangeSet {
        ChangeSet::new(stage, branch, Some("main".into()), files)
    }

    fn rules(report: &PolicyReport) -> Vec<Rule> {
        report.violations.iter().map(|v| v.rule).collect()
    }

    fn file(path: &str, lines: &[&str]) -> FileChange {
        FileChange::modified(path, lines)
    }

    #[test]
    fn clean_change_is_allowed() {
        let r = evaluate_change(
            &RepoPolicy::default(),
            &change(
                Stage::Commit,
                "aai/ada/t1",
                vec![file("src/lib.rs", &["fn main() {}"])],
            ),
        );
        assert!(r.allowed && r.violations.is_empty() && !r.requires_review);
    }

    #[test]
    fn direct_commit_and_push_to_protected_branch_are_refused() {
        let p = RepoPolicy::default();
        for stage in [Stage::Commit, Stage::Push] {
            for branch in ["main", "master", "release/2.0"] {
                let r = evaluate_change(&p, &change(stage, branch, vec![file("a.rs", &["x"])]));
                assert!(!r.allowed, "{stage:?} {branch}");
                assert_eq!(rules(&r), vec![Rule::ProtectedBranch]);
            }
        }
        // A pull request whose head is a work branch is fine.
        assert!(
            evaluate_change(
                &p,
                &change(Stage::PullRequest, "aai/x", vec![file("a.rs", &["x"])])
            )
            .allowed
        );
        // Explicit opt-in.
        let open = RepoPolicy {
            allow_direct_push: true,
            ..RepoPolicy::default()
        };
        assert!(
            evaluate_change(
                &open,
                &change(Stage::Push, "main", vec![file("a.rs", &["x"])])
            )
            .allowed
        );
    }

    #[test]
    fn blocked_paths_and_filenames() {
        let p = RepoPolicy {
            blocked_paths: strings(&["infra/prod/**", "secrets"]),
            blocked_filenames: strings(&[".env", "*.pem"]),
            ..RepoPolicy::permissive()
        };
        let r = evaluate_change(
            &p,
            &change(
                Stage::Commit,
                "work",
                vec![
                    file("infra/prod/main.tf", &[]),
                    file("app/secrets/key.txt", &[]),
                    file("config/.env", &[]),
                    file("certs/tls.pem", &[]),
                    file("src/ok.rs", &[]),
                    file(".env.example", &[]),
                ],
            ),
        );
        assert!(!r.allowed);
        let hit: Vec<(Rule, &str)> = r
            .violations
            .iter()
            .map(|v| (v.rule, v.path.as_deref().unwrap()))
            .collect();
        assert_eq!(
            hit,
            vec![
                (Rule::BlockedPath, "infra/prod/main.tf"),
                (Rule::BlockedPath, "app/secrets/key.txt"),
                (Rule::BlockedFilename, "config/.env"),
                (Rule::BlockedFilename, "certs/tls.pem")
            ]
        );
    }

    #[test]
    fn renaming_out_of_a_blocked_path_is_still_a_touch() {
        let p = RepoPolicy {
            blocked_paths: strings(&["vendor/**"]),
            ..RepoPolicy::permissive()
        };
        let mut f = file("src/moved.rs", &[]);
        f.kind = ChangeKind::Renamed;
        f.old_path = Some("vendor/lib.rs".into());
        let r = evaluate_change(&p, &change(Stage::Commit, "work", vec![f]));
        assert_eq!(rules(&r), vec![Rule::BlockedPath]);
        // Deleting a blocked file is also refused.
        let mut d = file("vendor/x.rs", &[]);
        d.kind = ChangeKind::Deleted;
        assert!(!evaluate_change(&p, &change(Stage::Commit, "work", vec![d])).allowed);
    }

    #[test]
    fn allowed_paths_restrict_everything_else() {
        let p = RepoPolicy {
            allowed_paths: strings(&["docs/**", "src/web"]),
            ..RepoPolicy::permissive()
        };
        let r = evaluate_change(
            &p,
            &change(
                Stage::Commit,
                "work",
                vec![
                    file("docs/a.md", &[]),
                    file("src/web/app.ts", &[]),
                    file("src/core/db.rs", &[]),
                ],
            ),
        );
        assert_eq!(r.violations.len(), 1);
        assert_eq!(r.violations[0].rule, Rule::AllowedPaths);
        assert_eq!(r.violations[0].path.as_deref(), Some("src/core/db.rs"));
    }

    #[test]
    fn sensitive_files_warn_and_require_review_without_blocking() {
        let r = evaluate_change(
            &RepoPolicy::default(),
            &change(
                Stage::PullRequest,
                "work",
                vec![file(".github/workflows/ci.yml", &["on: push"])],
            ),
        );
        assert!(r.allowed);
        assert!(r.requires_review);
        assert_eq!(r.violations[0].severity, Severity::Warning);
    }

    #[test]
    fn keyword_modes() {
        let kw = |pattern: &str, mode, case_sensitive| KeywordRule {
            mode,
            case_sensitive,
            ..KeywordRule::substring(pattern)
        };
        let eval = |rule: KeywordRule, line: &str| {
            let p = RepoPolicy {
                blocked_keywords: vec![rule],
                ..RepoPolicy::permissive()
            };
            !evaluate_change(
                &p,
                &change(Stage::Commit, "work", vec![file("src/a.rs", &[line])]),
            )
            .allowed
        };
        // Substring, case-insensitive by default.
        assert!(eval(
            kw("todo", MatchMode::Substring, false),
            "// TODO: later"
        ));
        assert!(eval(kw("todo", MatchMode::Substring, false), "mastodon"));
        assert!(!eval(
            kw("todo", MatchMode::Substring, true),
            "// TODO: later"
        ));
        // Whole word.
        assert!(eval(
            kw("eval", MatchMode::WholeWord, true),
            "x = eval(input)"
        ));
        assert!(eval(kw("eval", MatchMode::WholeWord, true), "eval"));
        assert!(!eval(
            kw("eval", MatchMode::WholeWord, true),
            "let evaluation = retrieval();"
        ));
        assert!(!eval(
            kw("eval", MatchMode::WholeWord, true),
            "my_eval_fn()"
        ));
        // Special characters are literal outside regex mode.
        assert!(eval(kw("a.b(", MatchMode::Substring, true), "call a.b(1)"));
        assert!(!eval(kw("a.b(", MatchMode::Substring, true), "call aXb(1)"));
        // Regex.
        assert!(eval(
            kw(r"unsafe\s*\{", MatchMode::Regex, true),
            "unsafe  { ptr.read() }"
        ));
        assert!(!eval(
            kw(r"unsafe\s*\{", MatchMode::Regex, true),
            "// unsafe code is forbidden"
        ));
    }

    #[test]
    fn keyword_exclusions_keep_legitimate_files_unblocked() {
        let rule = KeywordRule {
            exclude_paths: strings(&["docs/**", "*.md", "tests/fixtures"]),
            message: Some("do not reference the internal codename".into()),
            ..KeywordRule::substring("project-phoenix")
        };
        let p = RepoPolicy {
            blocked_keywords: vec![rule],
            ..RepoPolicy::permissive()
        };
        let line = "see Project-Phoenix";
        let r = evaluate_change(
            &p,
            &change(
                Stage::Commit,
                "work",
                vec![
                    file("docs/history.txt", &[line]),
                    file("CHANGELOG.md", &[line]),
                    file("tests/fixtures/a.json", &[line]),
                    file("src/main.rs", &["ok", line]),
                ],
            ),
        );
        assert_eq!(r.violations.len(), 1);
        let v = &r.violations[0];
        assert_eq!(
            (v.rule, v.path.as_deref(), v.line),
            (Rule::BlockedKeyword, Some("src/main.rs"), Some(2))
        );
        assert_eq!(v.message, "do not reference the internal codename");
    }

    #[test]
    fn keyword_include_paths_and_severity() {
        let rule = KeywordRule {
            include_paths: strings(&["*.rs"]),
            severity: Severity::Warning,
            ..KeywordRule::substring("println!")
        };
        let p = RepoPolicy {
            blocked_keywords: vec![rule],
            ..RepoPolicy::permissive()
        };
        let r = evaluate_change(
            &p,
            &change(
                Stage::Commit,
                "work",
                vec![
                    file("src/a.rs", &["println!(\"x\")"]),
                    file("notes.txt", &["println!"]),
                ],
            ),
        );
        assert!(r.allowed, "warnings do not block");
        assert_eq!(r.violations.len(), 1);
    }

    #[test]
    fn secrets_are_blocked_with_location_and_without_the_value() {
        let token = format!("ghp_{}", "a1B2c3D4e".repeat(4));
        let line = format!("const TOKEN: &str = \"{token}\";");
        let r = evaluate_change(
            &RepoPolicy::default(),
            &change(
                Stage::Commit,
                "work",
                vec![file("src/cfg.rs", &["// header", &line])],
            ),
        );
        assert!(!r.allowed);
        let v = &r.violations[0];
        assert_eq!(
            (v.rule, v.path.as_deref(), v.line),
            (Rule::SecretDetected, Some("src/cfg.rs"), Some(2))
        );
        assert!(
            !serde_json::to_string(&r).unwrap().contains(&token),
            "the report must not contain the secret"
        );

        // Excluded paths and disabled detection.
        let excluded = RepoPolicy {
            secret_detection: SecretDetection {
                exclude_paths: strings(&["tests/fixtures/**"]),
                ..Default::default()
            },
            ..RepoPolicy::default()
        };
        assert!(
            evaluate_change(
                &excluded,
                &change(
                    Stage::Commit,
                    "work",
                    vec![file("tests/fixtures/sample.txt", &[&line])]
                )
            )
            .allowed
        );
        let off = RepoPolicy {
            secret_detection: SecretDetection {
                enabled: false,
                ..Default::default()
            },
            ..RepoPolicy::default()
        };
        assert!(
            evaluate_change(
                &off,
                &change(Stage::Commit, "work", vec![file("src/cfg.rs", &[&line])])
            )
            .allowed
        );
    }

    #[test]
    fn blocked_dependencies_in_manifests() {
        let p = RepoPolicy {
            dependencies: DependencyPolicy {
                blocked_packages: strings(&["openssl-sys", "left-pad", "@evil/*", "Event_Stream"]),
            },
            ..RepoPolicy::permissive()
        };
        let cargo = file(
            "crates/app/Cargo.toml",
            &[
                "serde = \"1\"",
                "openssl_sys = { version = \"0.9\" }",
                "[dependencies.event-stream]",
                "tls = { package = \"openssl-sys\", version = \"0.9\" }",
                "# left-pad = \"1\"",
                "left-pad.workspace = true",
            ],
        );
        let npm = file(
            "web/package.json",
            &[
                "    \"left-pad\": \"^1.3.0\",",
                "    \"@evil/core\": \"1.0.0\",",
                "    \"react\": \"^19.0.0\",",
                "  \"name\": \"left-pad-user\",",
            ],
        );
        // The same text in a non-manifest file is not a dependency.
        let other = file("README.md", &["left-pad = \"1\""]);
        let r = evaluate_change(&p, &change(Stage::Commit, "work", vec![cargo, npm, other]));
        let got: Vec<(&str, u32)> = r
            .violations
            .iter()
            .map(|v| (v.path.as_deref().unwrap(), v.line.unwrap()))
            .collect();
        assert!(
            r.violations
                .iter()
                .all(|v| v.rule == Rule::BlockedDependency)
        );
        assert_eq!(
            got,
            vec![
                ("crates/app/Cargo.toml", 2),
                ("crates/app/Cargo.toml", 3),
                ("crates/app/Cargo.toml", 4),
                ("crates/app/Cargo.toml", 6),
                ("web/package.json", 1),
                ("web/package.json", 2)
            ]
        );
    }

    #[test]
    fn require_tests_applies_to_pull_requests_that_change_code() {
        let p = RepoPolicy {
            require_tests: true,
            ..RepoPolicy::permissive()
        };
        let pr = |files| evaluate_change(&p, &change(Stage::PullRequest, "work", files));
        assert_eq!(
            rules(&pr(vec![file("src/a.rs", &["fn a() {}"])])),
            vec![Rule::RequireTests]
        );
        assert!(
            pr(vec![
                file("src/a.rs", &["fn a() {}"]),
                file("tests/a.rs", &["#[test] fn t() {}"])
            ])
            .allowed
        );
        assert!(
            pr(vec![file("src/a.rs", &["#[cfg(test)]", "mod tests {}"])]).allowed,
            "inline rust tests count"
        );
        assert!(
            pr(vec![
                file("web/a.ts", &["x"]),
                file("web/a.test.ts", &["y"])
            ])
            .allowed
        );
        assert!(pr(vec![file("README.md", &["docs only"])]).allowed);
        // Not enforced on intermediate commits.
        assert!(
            evaluate_change(
                &p,
                &change(
                    Stage::Commit,
                    "work",
                    vec![file("src/a.rs", &["fn a() {}"])]
                )
            )
            .allowed
        );
    }

    #[test]
    fn size_limits() {
        let p = RepoPolicy {
            max_changed_files: Some(2),
            max_changed_lines: Some(5),
            ..RepoPolicy::permissive()
        };
        let mut big = file("a.txt", &["1", "2", "3"]);
        big.deleted = 3;
        let r = evaluate_change(
            &p,
            &change(
                Stage::Commit,
                "work",
                vec![big, file("b.txt", &[]), file("c.txt", &[])],
            ),
        );
        assert_eq!(
            rules(&r),
            vec![Rule::MaxChangedFiles, Rule::MaxChangedLines]
        );
        assert!(
            evaluate_change(
                &p,
                &change(Stage::Commit, "work", vec![file("a.txt", &["1", "2"])])
            )
            .allowed
        );
    }

    #[test]
    fn truncated_diffs_and_invalid_policies_fail_closed() {
        let mut c = change(Stage::Commit, "work", vec![]);
        c.truncated = true;
        assert_eq!(
            rules(&evaluate_change(&RepoPolicy::permissive(), &c)),
            vec![Rule::DiffTooLarge]
        );

        let bad = RepoPolicy {
            blocked_keywords: vec![KeywordRule {
                mode: MatchMode::Regex,
                ..KeywordRule::substring("(unclosed")
            }],
            ..RepoPolicy::permissive()
        };
        let r = evaluate_change(
            &bad,
            &change(Stage::Commit, "work", vec![file("a.rs", &["x"])]),
        );
        assert!(!r.allowed);
        assert_eq!(rules(&r), vec![Rule::InvalidPolicy]);
        assert!(bad.validate().is_err());
        assert!(RepoPolicy::default().validate().is_ok());
    }

    #[test]
    fn push_checks() {
        let p = RepoPolicy::default();
        assert!(check_push(&p, "aai/ada/t1", false).allowed);
        assert_eq!(
            rules(&check_push(&p, "main", false)),
            vec![Rule::ProtectedBranch]
        );
        assert_eq!(
            rules(&check_push(&p, "aai/ada/t1", true)),
            vec![Rule::ForcePush]
        );
        let lax = RepoPolicy {
            allow_direct_push: true,
            allow_force_push: true,
            ..RepoPolicy::default()
        };
        assert!(check_push(&lax, "main", false).allowed);
        assert!(check_push(&lax, "feature", true).allowed);
        assert_eq!(
            rules(&check_push(&lax, "main", true)),
            vec![Rule::ForcePush],
            "protected branches are never force-pushed"
        );
    }

    #[test]
    fn policy_json_round_trip_and_strict_import() {
        let p = RepoPolicy {
            blocked_keywords: vec![KeywordRule {
                mode: MatchMode::WholeWord,
                exclude_paths: strings(&["docs/**"]),
                ..KeywordRule::substring("secret-sauce")
            }],
            required_checks: strings(&["ci/test"]),
            max_changed_lines: Some(2000),
            ..RepoPolicy::default()
        };
        let json = p.to_json().unwrap();
        assert_eq!(RepoPolicy::from_json(&json).unwrap(), p);
        // Partial documents fill in conservative defaults.
        let partial = RepoPolicy::from_json(
            r#"{"protected_branches": ["trunk"], "allow_automatic_merge": true}"#,
        )
        .unwrap();
        assert!(partial.is_protected("trunk") && !partial.is_protected("main"));
        assert!(partial.secret_detection.enabled && !partial.allow_direct_push);
        // Typos are rejected rather than ignored.
        assert!(RepoPolicy::from_json(r#"{"protected_branchs": ["main"]}"#).is_err());
        assert!(RepoPolicy::from_json(r#"{"blocked_paths": ["a/["]}"#).is_err());
        assert_eq!(RepoPolicy::default().approvals_needed(), 1);
        assert_eq!(
            RepoPolicy {
                required_reviewers: 2,
                ..RepoPolicy::default()
            }
            .approvals_needed(),
            2
        );
    }
}
