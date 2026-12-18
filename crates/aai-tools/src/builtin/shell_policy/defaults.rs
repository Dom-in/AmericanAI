//! The built-in program allowlist.

use super::{ProgramRule, Routine, ShellPolicy};

impl Default for ShellPolicy {
    fn default() -> Self {
        let node_package_manager = |name: &str| {
            ProgramRule::new(name)
                .elevate_subcommands(&[
                    "publish",
                    "unpublish",
                    "login",
                    "logout",
                    "adduser",
                    "token",
                    "owner",
                    "access",
                    "config",
                    "exec",
                    "x",
                    "dlx",
                    "create",
                    "init",
                    "link",
                    "ln",
                ])
                .elevate_args(&["-g", "--global", "--location"])
                .info(&["--version", "-v", "--help", "-h"])
        };
        let python = |name: &str| {
            ProgramRule::new(name)
                .elevate_args(&["pip", "ensurepip"])
                .info(&[
                    "--version",
                    "-v",
                    "-vv",
                    "--help",
                    "-h",
                    "--list",
                    "-0",
                    "--list-paths",
                    "-0p",
                ])
        };
        Self {
            allowed: vec![
                ProgramRule::new("cargo")
                    .elevate_subcommands(&[
                        "install",
                        "uninstall",
                        "publish",
                        "login",
                        "logout",
                        "owner",
                        "yank",
                    ])
                    .elevate_args(&["--config"])
                    .routine_subcommands(&[
                        "fmt",
                        "tree",
                        "metadata",
                        "locate-project",
                        "pkgid",
                        "verify-project",
                        "search",
                        "version",
                    ])
                    .info(&["--version", "-v", "-vv", "--list", "--help", "-h"])
                    .approve_args(&["-z", "-c"]),
                ProgramRule::new("rustc").info(&["--version", "-v", "-vv", "--help", "-h"]),
                ProgramRule::new("rustfmt").routine(Routine::Any),
                ProgramRule::new("git")
                    .only(GIT_READ_ONLY)
                    .routine_subcommands(GIT_READ_ONLY)
                    .elevate_args(&[
                        "--output",
                        "--no-index",
                        "--contents",
                        "--ext-diff",
                        "--textconv",
                        "--filters",
                    ]),
                ProgramRule::new("node")
                    .elevate_args(&["-e", "--eval", "-p", "--print"])
                    .info(&["--version", "-v", "--help", "-h"]),
                node_package_manager("npm")
                    .routine_subcommands(&[
                        "ls", "list", "la", "ll", "view", "v", "info", "show", "outdated", "why",
                        "explain",
                    ])
                    .flags(&[
                        "--json",
                        "--all",
                        "-a",
                        "--depth",
                        "--long",
                        "-l",
                        "--parseable",
                        "-p",
                        "--omit",
                        "--include",
                        "--workspace",
                        "-w",
                        "--workspaces",
                        "-ws",
                        "--package-lock-only",
                    ]),
                node_package_manager("pnpm"),
                python("python"),
                python("python3"),
                python("py"),
                ProgramRule::new("dotnet")
                    .elevate_subcommands(&["tool", "nuget", "workload", "sdk"])
                    .info(&[
                        "--version",
                        "--info",
                        "--list-sdks",
                        "--list-runtimes",
                        "--help",
                        "-h",
                    ]),
                ProgramRule::new("go")
                    .elevate_subcommands(&["install"])
                    // `go env -w` rewrites the user's Go settings (e.g. GOFLAGS=-toolexec=...).
                    .elevate_args(&["-w"])
                    .routine_subcommands(&["build", "vet", "fmt", "list", "doc", "version"])
                    .flags(&[
                        "-v",
                        "-x",
                        "-n",
                        "-a",
                        "-race",
                        "-tags",
                        "-trimpath",
                        "-mod",
                        "-o",
                        "-p",
                        "-json",
                        "-buildvcs",
                        "-modcacherw",
                        "-f",
                        "-m",
                        "-u",
                        "-e",
                        "-deps",
                        "-find",
                        "-test",
                        "-all",
                        "-c",
                        "-cmd",
                        "-short",
                        "-src",
                    ]),
            ],
            denied_programs: [
                "format", "diskpart", "bcdedit", "shutdown", "vssadmin", "cipher", "reg",
                "regedit", "takeown", "fsutil", "mkfs", "dd", "reboot",
            ]
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
            default_timeout_secs: 120,
            max_timeout_secs: 600,
            max_output_bytes: 48 * 1024,
            trust_project_builds: false,
        }
    }
}

const GIT_READ_ONLY: &[&str] = &[
    "status",
    "log",
    "diff",
    "show",
    "rev-parse",
    "ls-files",
    "ls-tree",
    "blame",
    "describe",
    "shortlog",
    "cat-file",
];
