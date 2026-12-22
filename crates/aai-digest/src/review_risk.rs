//! The review inbox's risk rank (FG-06): a fixed, documented score computed
//! from recorded facts only. No model is asked, nothing is estimated, and the
//! same facts always give the same rank and the same reasons.
//!
//! | Factor | Points |
//! |--------|--------|
//! | The held action's risk class | low 0, medium 10, high 25, critical 40 |
//! | The held action deletes | 20 |
//! | The held action reaches outside the workspace (push, publish, install, network) | 10 |
//! | Files deleted | 15, plus 2 per further file (at most 10 more) |
//! | A path that looks like a secret (`.env`, keys, credentials, `.ssh/`) | 30 |
//! | A CI or release pipeline path (`.github/workflows/`, `.gitlab-ci.yml`, ...) | 20 |
//! | A dependency manifest or lockfile | 10 |
//! | A database migration | 10 |
//! | Files touched | 5 to 19: 8; 20 or more: 15 |
//! | Lines changed (added + removed) | 200 to 999: 8; 1000 or more: 15 |
//! | A recorded check failed | 20 |
//! | Files changed and no test was recorded | 10 |
//! | A claim the record contradicts | 15 |
//! | A side-effecting call whose outcome is not known | 10 |
//! | Files changed by an outside agent, whose work the app did not do itself | 15 |
//! | An outside agent worked and its files could not be read | 15 |
//!
//! Size that could not be measured (binary or oversized files) adds nothing
//! and is listed as a reason so the owner knows the size is a floor.
//!
//! The level is the band of the score (below 15 low, below 35 medium, below
//! 60 high, else critical), and never below the held action's own risk
//! class. An outside agent's changes, read or not, are therefore never low. The inbox sorts by score, highest first.

use aai_core::RiskLevel;
use serde::Serialize;

/// What kind of sensitive path a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PathKind {
    Secret,
    Ci,
    Dependency,
    Migration,
}

/// The recorded tests for the work under review.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestEvidence {
    /// Nothing to test against (no report, or nothing changed).
    #[default]
    NotApplicable,
    /// A test ran and passed, and no recorded check failed.
    Passed,
    /// At least one recorded check (test, lint, build, format) failed.
    Failed,
    /// Files changed and no test was recorded.
    NotRun,
}

/// The facts a rank is computed from. Each field is read from a record
/// (the approval, the run report, the undo snapshots); a value that was not
/// recorded is left at its default and adds nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewFacts {
    /// The held action's risk class, for a tool approval.
    pub risk_class: Option<RiskLevel>,
    /// The held action itself deletes something.
    pub action_deletes: bool,
    /// The held action reaches outside the workspace.
    pub action_reaches_outside: bool,
    /// Every path the item touches or targets (relative or absolute).
    pub paths: Vec<String>,
    /// How many of those files are deleted.
    pub deleted_files: usize,
    /// Lines added plus removed over the measured files, `None` when no file
    /// could be measured.
    pub lines_changed: Option<u64>,
    /// Files whose change could not be measured line by line.
    pub unmeasured_files: usize,
    pub tests: TestEvidence,
    pub contradicted_claims: usize,
    pub unconfirmed_calls: usize,
    /// Files an outside agent changed (from git).
    pub outside_agent_files: usize,
    /// An outside agent worked, and what it changed could not all be read.
    pub files_unknown: bool,
}

/// One reason an item got its rank, with the points it added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "factor", rename_all = "snake_case")]
pub enum RiskFactor {
    RiskClass { level: RiskLevel },
    ActionDeletes,
    ActionReachesOutside,
    Deletes { count: usize },
    SensitivePaths { kind: PathKind, paths: Vec<String> },
    FilesTouched { count: usize },
    LinesChanged { lines: u64 },
    SizeUnknown { files: usize },
    ChecksFailed,
    NoTests,
    ContradictedClaims { count: usize },
    UnconfirmedCalls { count: usize },
    OutsideAgent { count: usize },
    FilesUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RiskReason {
    #[serde(flatten)]
    pub factor: RiskFactor,
    pub points: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RiskRank {
    pub score: u32,
    pub level: RiskLevel,
    /// Highest points first; factors that added nothing are left out, except
    /// [`RiskFactor::SizeUnknown`] and a low risk class, which explain a rank.
    pub reasons: Vec<RiskReason>,
}

/// Paths shown per sensitive kind; the count of the rest is not lost, the
/// item still lists every file.
const PATHS_SHOWN: usize = 3;

/// Rank one item. Pure and deterministic.
pub fn rank(facts: &ReviewFacts) -> RiskRank {
    let mut reasons = Vec::new();
    let mut add = |factor: RiskFactor, points: u32| reasons.push(RiskReason { factor, points });

    if let Some(level) = facts.risk_class {
        add(RiskFactor::RiskClass { level }, class_points(level));
    }
    if facts.action_deletes {
        add(RiskFactor::ActionDeletes, 20);
    }
    if facts.action_reaches_outside {
        add(RiskFactor::ActionReachesOutside, 10);
    }
    if facts.deleted_files > 0 {
        let extra = (facts.deleted_files - 1).min(5) as u32;
        add(
            RiskFactor::Deletes {
                count: facts.deleted_files,
            },
            15 + 2 * extra,
        );
    }
    for kind in [
        PathKind::Secret,
        PathKind::Ci,
        PathKind::Dependency,
        PathKind::Migration,
    ] {
        let mut paths: Vec<String> = facts
            .paths
            .iter()
            .filter(|p| classify_path(p) == Some(kind))
            .cloned()
            .collect();
        if paths.is_empty() {
            continue;
        }
        paths.sort();
        paths.dedup();
        paths.truncate(PATHS_SHOWN);
        add(
            RiskFactor::SensitivePaths { kind, paths },
            kind_points(kind),
        );
    }
    let touched = distinct(&facts.paths);
    match touched {
        0..=4 => {}
        5..=19 => add(RiskFactor::FilesTouched { count: touched }, 8),
        _ => add(RiskFactor::FilesTouched { count: touched }, 15),
    }
    if let Some(lines) = facts.lines_changed {
        match lines {
            0..=199 => {}
            200..=999 => add(RiskFactor::LinesChanged { lines }, 8),
            _ => add(RiskFactor::LinesChanged { lines }, 15),
        }
    }
    if facts.unmeasured_files > 0 {
        add(
            RiskFactor::SizeUnknown {
                files: facts.unmeasured_files,
            },
            0,
        );
    }
    match facts.tests {
        TestEvidence::Failed => add(RiskFactor::ChecksFailed, 20),
        TestEvidence::NotRun => add(RiskFactor::NoTests, 10),
        TestEvidence::Passed | TestEvidence::NotApplicable => {}
    }
    if facts.contradicted_claims > 0 {
        add(
            RiskFactor::ContradictedClaims {
                count: facts.contradicted_claims,
            },
            15,
        );
    }
    if facts.unconfirmed_calls > 0 {
        add(
            RiskFactor::UnconfirmedCalls {
                count: facts.unconfirmed_calls,
            },
            10,
        );
    }
    if facts.outside_agent_files > 0 {
        add(
            RiskFactor::OutsideAgent {
                count: facts.outside_agent_files,
            },
            15,
        );
    }
    if facts.files_unknown {
        add(RiskFactor::FilesUnknown, 15);
    }

    let score = reasons.iter().map(|r| r.points).sum();
    let level = band(score).max(facts.risk_class.unwrap_or(RiskLevel::Low));
    // Stable: equal points keep the table's order.
    reasons.sort_by_key(|r| std::cmp::Reverse(r.points));
    RiskRank {
        score,
        level,
        reasons,
    }
}

fn class_points(level: RiskLevel) -> u32 {
    match level {
        RiskLevel::Low => 0,
        RiskLevel::Medium => 10,
        RiskLevel::High => 25,
        RiskLevel::Critical => 40,
    }
}

fn kind_points(kind: PathKind) -> u32 {
    match kind {
        PathKind::Secret => 30,
        PathKind::Ci => 20,
        PathKind::Dependency | PathKind::Migration => 10,
    }
}

fn band(score: u32) -> RiskLevel {
    match score {
        0..=14 => RiskLevel::Low,
        15..=34 => RiskLevel::Medium,
        35..=59 => RiskLevel::High,
        _ => RiskLevel::Critical,
    }
}

fn distinct(paths: &[String]) -> usize {
    let mut all: Vec<String> = paths.iter().map(|p| normalise(p)).collect();
    all.sort();
    all.dedup();
    all.len()
}

fn normalise(path: &str) -> String {
    path.trim().replace('\\', "/").to_ascii_lowercase()
}

/// Which sensitive kind a path is, if any. Case-insensitive; `\` and `/`
/// are the same. Secret wins over the others.
pub fn classify_path(path: &str) -> Option<PathKind> {
    let p = normalise(path);
    let segments: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    let name = *segments.last()?;
    let dirs = &segments[..segments.len() - 1];
    let has_dir = |d: &str| dirs.contains(&d);

    let secret_name = name == ".env"
        || name.starts_with(".env.")
        || name.ends_with(".env")
        || [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks", ".kdbx"]
            .iter()
            .any(|ext| name.ends_with(ext))
        || ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"]
            .iter()
            .any(|k| name.starts_with(k))
        || [
            ".npmrc",
            ".pypirc",
            ".netrc",
            ".git-credentials",
            ".htpasswd",
        ]
        .contains(&name)
        || name.starts_with("credentials")
        || name.starts_with("secrets")
        || name.starts_with("secret.");
    if secret_name || has_dir(".ssh") || has_dir(".aws") || has_dir(".gnupg") || has_dir("secrets")
    {
        return Some(PathKind::Secret);
    }

    let ci = (segments.len() >= 2
        && segments
            .windows(2)
            .any(|w| w == [".github", "workflows"] || w == [".github", "actions"]))
        || [
            ".gitlab-ci.yml",
            ".travis.yml",
            "azure-pipelines.yml",
            "jenkinsfile",
            "bitbucket-pipelines.yml",
            ".drone.yml",
            "codeowners",
        ]
        .contains(&name)
        || has_dir(".circleci")
        || has_dir(".buildkite");
    if ci {
        return Some(PathKind::Ci);
    }

    let dependency = [
        "cargo.toml",
        "cargo.lock",
        "package.json",
        "package-lock.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "pyproject.toml",
        "poetry.lock",
        "pipfile",
        "pipfile.lock",
        "go.mod",
        "go.sum",
        "gemfile",
        "gemfile.lock",
        "composer.json",
        "composer.lock",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
    ]
    .contains(&name)
        || (name.starts_with("requirements") && name.ends_with(".txt"));
    if dependency {
        return Some(PathKind::Dependency);
    }

    if has_dir("migrations") || has_dir("migrate") {
        return Some(PathKind::Migration);
    }
    None
}

/// Lines added plus removed in a unified diff of one file. Only lines inside
/// hunks count, so the `---`/`+++` header is skipped while a removed line
/// that itself starts with `--` is still counted.
pub fn unified_lines_changed(unified: &str) -> u64 {
    let mut in_hunk = false;
    let mut changed = 0;
    for line in unified.lines() {
        if line.starts_with("@@") {
            in_hunk = true;
        } else if in_hunk && (line.starts_with('+') || line.starts_with('-')) {
            changed += 1;
        }
    }
    changed
}
