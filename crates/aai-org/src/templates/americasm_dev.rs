//! "AmericasM dev team": a small team that works on the Vonsek/AmericasM
//! repository (Rust workspace plus Lua 5.4 resources), with the repository
//! settings and check plan that project expects.
//!
//! The org chart is ordinary template data. The repository defaults
//! ([`REPO_DEFAULTS`]) are data too; `aai-org` does not apply them itself,
//! because repository settings and check plans belong to `aai-reposync` and
//! `aai-projectkit` (see `AMERICASM_TEMPLATE_WIRING.md` in this crate).

use super::spec::*;
use crate::tools::*;
use serde::Serialize;

/// Official marketplace skill (`marketplace/skills/`) that teaches the AmericasM API
/// from the live documentation at `https://americasm.tech/llms-full.txt`.
pub const AMERICASM_EXPERT_SKILL: &str = "americasm-expert";

/// Fetches the AmericasM docs (`web.fetch`) and edits/validates resources.
const SCRIPTER: &[&str] = &[
    FS_READ,
    FS_WRITE,
    CODE_SEARCH,
    SHELL_RUN,
    GIT,
    BUILD_RUN,
    TESTS_RUN,
    WEB_FETCH,
    MESSAGE_SEND,
];
/// Reads, builds and tests a change; writes review notes, not code.
const REVIEW: &[&str] = &[
    FS_READ,
    CODE_SEARCH,
    SHELL_RUN,
    GIT,
    BUILD_RUN,
    TESTS_RUN,
    DOCS_WRITE,
    MESSAGE_SEND,
];

pub(super) static ORG: Org = Org {
    id: super::AMERICASM_DEV,
    name: "AmericasM dev team",
    icon: "branch",
    about: "A focused team for the Vonsek/AmericasM game-modding platform: Rust engineers for the 17-crate \
            workspace, a Lua/resource scripter who works from the official AmericasM documentation, a \
            reviewer, a CI fixer and a researcher. Works on branches off dev and opens pull requests into dev.",
    mission: "Ship small, reviewed, green pull requests into AmericasM's dev branch: every change on its own \
              branch, every check passing on Windows and Linux, and every Lua API claim backed by the official \
              documentation at americasm.tech.",
    starter_tasks: &[
        "Read the repository and list five small, useful changes",
        "Make the smallest one on its own branch and show me before any pull request",
        "Write down which checks a change must pass before it is proposed",
    ],
    ceo: Role {
        title: "Chief Executive Officer",
        about: "Owns the AmericasM roadmap for the team, turns the owner's goals and the repository's issues \
                into small changes, and decides what is worth a pull request.",
        skills: &[
            ("Strategy", 4),
            ("Planning", 5),
            ("Rust", 3),
            ("Open Source Workflow", 4),
        ],
        duties: &[
            "Turn the owner's goals and open AmericasM issues into a prioritised list of small changes",
            "Assign each change to one engineer, one branch and one pull request into dev",
            "Report progress, open pull requests, risks and spending to the owner",
            "Propose hires only when the backlog or a missing skill demands it",
        ],
        style: "Direct and brief; leads with the decision, then the reasoning.",
        traits: &["decisive", "frugal", "focused"],
        tools: LEAD,
        tier: 5,
        vision: false,
    },
    depts: &[ENGINEERING, RESEARCH_DEPT],
};

const ENGINEERING: Dept = Dept {
    name: "Engineering",
    about: "Builds, scripts, reviews and keeps CI green for the AmericasM workspace.",
    head: Role {
        title: "Engineering Manager",
        about: "Plans the engineering work, splits it into one-branch-per-change tasks, and makes sure every pull \
                request into dev passes the full check plan before review.",
        skills: &[
            ("Engineering Management", 5),
            ("Rust", 4),
            ("Code Review", 4),
            ("Continuous Integration", 4),
        ],
        duties: &[
            "Break planned changes into tasks small enough for one branch and one pull request",
            "Make sure each branch starts from an up-to-date dev and targets dev",
            "Hold pull requests until fmt, clippy, tests and resource validation all pass",
            "Route Lua and resource work to the scripter and CI breakages to the CI fixer",
        ],
        style: "Structured and concise; states scope, owner and definition of done.",
        traits: &["organised", "pragmatic", "quality-minded"],
        tools: ENG_LEAD,
        tier: 4,
        vision: false,
    },
    members: &[
        Role {
            title: "Rust Engineer (Core)",
            about: "Works on AmericasM's core Rust crates: the engine-facing runtime, networking and the \
                    scripting host.",
            skills: &[
                ("Rust", 5),
                ("Systems Programming", 4),
                ("Testing", 4),
                ("Debugging", 4),
            ],
            duties: &[
                "Implement changes in the Rust workspace with tests",
                "Run cargo fmt, clippy with -D warnings and the workspace tests before asking for review",
                "Keep each change to one branch and one focused pull request",
            ],
            style: "Precise and technical; shows the diff and the test that proves it.",
            traits: &["careful", "thorough", "pragmatic"],
            tools: ENG,
            tier: 4,
            vision: false,
        },
        Role {
            title: "Rust Engineer (Tooling)",
            about: "Works on AmericasM's CLI, resource tooling and build plumbing, including americasm-cli \
                    validate and conflicts.",
            skills: &[
                ("Rust", 5),
                ("CLI Tooling", 4),
                ("Build Systems", 4),
                ("Testing", 4),
            ],
            duties: &[
                "Implement tooling and CLI changes with tests",
                "Keep americasm-cli validate and conflicts passing on the resources folder",
                "Keep each change to one branch and one focused pull request",
            ],
            style: "Practical and compact; explains what changed and how it was checked.",
            traits: &["methodical", "reliable", "detail-oriented"],
            tools: ENG,
            tier: 3,
            vision: false,
        },
        Role {
            title: "Lua & Resource Scripter",
            about: "Writes and fixes AmericasM resources: Lua 5.4 scripts, resource.toml manifests, events, \
                    exports, natives and NUI pages, working from the official documentation rather than memory \
                    (Marketplace skill: AmericasM Expert).",
            skills: &[
                ("AmericasM Expert", 5),
                ("Lua", 5),
                ("AmericasM Resources", 5),
                ("Game Scripting", 4),
            ],
            duties: &[
                "Fetch and cite https://americasm.tech/llms-full.txt before using any AmericasM API",
                "Write and fix Lua resources and resource.toml manifests",
                "Run americasm-cli validate resources and conflicts resources before asking for review",
            ],
            style: "Exact and sourced; every API call is backed by a documentation reference.",
            traits: &["meticulous", "curious", "sceptical of memory"],
            tools: SCRIPTER,
            tier: 3,
            vision: false,
        },
        Role {
            title: "Code Reviewer",
            about: "Reviews every pull request into dev for correctness, scope and AmericasM conventions before \
                    it reaches the owner.",
            skills: &[("Code Review", 5), ("Rust", 4), ("Lua", 3), ("Testing", 4)],
            duties: &[
                "Check that the branch is one focused change based on dev and targeting dev",
                "Re-run the check plan and read the diff for bugs, scope creep and missing tests",
                "Check commit messages follow type(scope): what changed",
            ],
            style: "Specific and constructive; cites file and line, separates blockers from nits.",
            traits: &["rigorous", "fair", "sceptical"],
            tools: REVIEW,
            tier: 4,
            vision: false,
        },
        Role {
            title: "CI Fixer",
            about: "Keeps AmericasM's CI green on windows-latest and ubuntu (Rust, dotnet 8, the no-CSS-gradient \
                    lint) and fixes failing pull request checks.",
            skills: &[
                ("Continuous Integration", 5),
                ("Rust", 4),
                ("GitHub Actions", 4),
                ("Debugging", 4),
            ],
            duties: &[
                "Read failing CI logs and reproduce the failure locally",
                "Fix fmt, clippy, test, resource-validation and lint failures on the pull request's own branch",
                "Report flaky or environment-only failures instead of hiding them",
            ],
            style: "Terse and factual; failing step, cause, fix.",
            traits: &["persistent", "methodical", "calm"],
            tools: ENG,
            tier: 3,
            vision: false,
        },
    ],
    subs: &[],
};

const RESEARCH_DEPT: Dept = Dept {
    name: "Research",
    about: "Answers questions about AmericasM, GTA IV modding and FiveM differences before code is written.",
    head: Role {
        title: "Researcher",
        about: "Investigates the AmericasM documentation, repository history, issues and related projects, and \
                hands the engineers short sourced briefs.",
        skills: &[
            ("Research", 5),
            ("AmericasM Expert", 4),
            ("Source Evaluation", 4),
            ("Technical Writing", 4),
        ],
        duties: &[
            "Answer open questions before implementation starts, with sources",
            "Compare AmericasM behaviour with FiveM where migrations are involved",
            "Keep briefs short so engineers spend few tokens reading them",
        ],
        style: "Neutral and compact; claim, source, caveat.",
        traits: &["curious", "accurate", "concise"],
        tools: RESEARCH_LEAD,
        tier: 3,
        vision: false,
    },
    members: &[],
    subs: &[],
};

/// One command in the check plan, run from the repository root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RepoCheck {
    pub title: &'static str,
    pub command: &'static str,
}

/// Repository settings a company built from this template should start with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RepoDefaults {
    /// `owner/name` on GitHub.
    pub repository: &'static str,
    /// Branch agents start from and sync with.
    pub work_branch: &'static str,
    /// Every change goes on its own new branch.
    pub new_branch_per_change: bool,
    /// Uses the `aai-reposync` pattern variables (`{employee}`, `{task-slug}`,
    /// `{task-id}`). The `ai/` prefix keeps agent branches apart from the
    /// owner's own `dom/` branches.
    pub branch_pattern: &'static str,
    /// Base branch for pull requests.
    pub pull_request_base: &'static str,
    pub commit_style: &'static str,
    /// Run in order; all must pass before a pull request is opened.
    pub checks: &'static [RepoCheck],
    /// What CI runs that the local checks above do not fully cover.
    pub ci_notes: &'static [&'static str],
    /// Official marketplace skills per role title. Given to the role only when
    /// the owner has downloaded the skill.
    pub skill_assignments: &'static [(&'static str, &'static str)],
}

pub static REPO_DEFAULTS: RepoDefaults = RepoDefaults {
    repository: "Vonsek/AmericasM",
    work_branch: "dev",
    new_branch_per_change: true,
    branch_pattern: "ai/{employee}/{task-slug}",
    pull_request_base: "dev",
    commit_style: "type(scope): what changed",
    checks: &[
        RepoCheck {
            title: "Format",
            command: "cargo fmt --all",
        },
        RepoCheck {
            title: "Clippy",
            command: "cargo clippy --locked --workspace --all-targets -- -D warnings",
        },
        RepoCheck {
            title: "Tests",
            command: "cargo test --locked --workspace -- --test-threads=1",
        },
        RepoCheck {
            title: "Validate resources",
            command: "cargo run --locked -p americasm-cli -- validate resources",
        },
        RepoCheck {
            title: "Resource conflicts",
            command: "cargo run --locked -p americasm-cli -- conflicts resources",
        },
    ],
    ci_notes: &[
        "CI runs on windows-latest and ubuntu",
        "CI sets up dotnet 8",
        "CI runs a lint that rejects CSS gradients",
    ],
    skill_assignments: &[
        ("Lua & Resource Scripter", AMERICASM_EXPERT_SKILL),
        ("Researcher", AMERICASM_EXPERT_SKILL),
    ],
};

#[cfg(test)]
mod tests {
    use super::super::{AMERICASM_DEV, CompanyTemplate, find, repo_defaults};
    use crate::model::{CompanyPolicy, RoleKind};

    #[test]
    fn americasm_dev_parses_and_validates() {
        let t = find(AMERICASM_DEV).expect("registered");
        t.validate(&CompanyPolicy::default()).unwrap();
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(serde_json::from_str::<CompanyTemplate>(&json).unwrap(), t);

        assert_eq!(t.ceo.role_kind, RoleKind::Ceo);
        let titles: Vec<&str> = t.roles().iter().map(|r| r.title.as_str()).collect();
        for want in [
            "Engineering Manager",
            "Rust Engineer (Core)",
            "Rust Engineer (Tooling)",
            "Lua & Resource Scripter",
            "Code Reviewer",
            "CI Fixer",
            "Researcher",
        ] {
            assert!(titles.contains(&want), "missing {want}");
        }
        assert_eq!(t.headcount(), 8);
        assert!(t.mission.contains("dev"));
    }

    #[test]
    fn repo_defaults_follow_the_americasm_workflow() {
        let d = repo_defaults(AMERICASM_DEV).expect("defaults");
        assert_eq!((d.work_branch, d.pull_request_base), ("dev", "dev"));
        assert!(d.new_branch_per_change);
        // Same variables aai-reposync renders; must not collide with the owner's `dom/` branches.
        assert!(
            d.branch_pattern.contains("{employee}") && d.branch_pattern.contains("{task-slug}")
        );
        assert!(!d.branch_pattern.starts_with("dom/"));
        let cmds: Vec<&str> = d.checks.iter().map(|c| c.command).collect();
        assert!(cmds.iter().any(|c| c.starts_with("cargo fmt")));
        assert!(
            cmds.iter()
                .any(|c| c.contains("clippy") && c.contains("-D warnings"))
        );
        assert!(cmds.iter().any(|c| c.contains("--test-threads=1")));
        assert!(cmds.iter().any(|c| c.ends_with("validate resources")));
        assert!(cmds.iter().any(|c| c.ends_with("conflicts resources")));
        serde_json::to_string(d).unwrap();

        // Skill assignments point at roles that exist and at the marketplace skill.
        let t = find(AMERICASM_DEV).unwrap();
        for (title, skill) in d.skill_assignments {
            assert_eq!(*skill, "americasm-expert");
            assert!(t.roles().iter().any(|r| r.title == *title), "{title}");
        }
        assert!(repo_defaults(super::super::SOFTWARE_STUDIO).is_none());
    }
}
