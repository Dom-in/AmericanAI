//! Command policy for `shell.run`: which commands are routine, which need the
//! High-risk unrestricted permission, and which never run.
//!
//! The allowlist is about *intent and blast radius*, not isolation: an
//! allowlisted build tool still executes project code (build scripts, test
//! binaries, npm lifecycle scripts) with the user's OS privileges. It keeps
//! routine developer commands flowing while anything unusual is escalated.

use serde::{Deserialize, Serialize};

/// How one allowlisted program may be used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramRule {
    /// Program name without extension, lowercase (`cargo`).
    pub program: String,
    /// When set, the first argument must be one of these (e.g. git's read-only subcommands).
    pub allowed_subcommands: Option<Vec<String>>,
    /// First arguments that turn the call into an elevated one (install, publish, login...).
    pub elevated_subcommands: Vec<String>,
    /// Arguments that turn the call into an elevated one wherever they appear
    /// (inline code, global installs, redirected output). `--flag` also matches `--flag=value`.
    pub elevated_args: Vec<String>,
}

impl ProgramRule {
    fn new(program: &str) -> Self {
        Self {
            program: program.to_string(),
            allowed_subcommands: None,
            elevated_subcommands: Vec::new(),
            elevated_args: Vec::new(),
        }
    }

    fn only(mut self, subcommands: &[&str]) -> Self {
        self.allowed_subcommands = Some(subcommands.iter().map(|s| (*s).to_string()).collect());
        self
    }

    fn elevate_subcommands(mut self, subcommands: &[&str]) -> Self {
        self.elevated_subcommands = subcommands.iter().map(|s| (*s).to_string()).collect();
        self
    }

    fn elevate_args(mut self, args: &[&str]) -> Self {
        self.elevated_args = args.iter().map(|s| (*s).to_string()).collect();
        self
    }
}

/// The verdict on one command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandClass {
    /// Routine developer command: Medium risk, needs only `shell.run`.
    Allowlisted,
    /// Anything else: High risk, additionally needs `shell.unrestricted`.
    Unrestricted { reason: String },
    /// Never runs, whatever permissions are held.
    Denied { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellPolicy {
    pub allowed: Vec<ProgramRule>,
    /// Program names (lowercase, no extension) that are refused outright.
    pub denied_programs: Vec<String>,
    pub default_timeout_secs: u64,
    pub max_timeout_secs: u64,
    /// Cap on captured bytes per output stream.
    pub max_output_bytes: usize,
}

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
                    "dlx",
                ])
                .elevate_args(&["-g", "--global", "--location"])
        };
        let python = |name: &str| ProgramRule::new(name).elevate_args(&["-c", "pip", "ensurepip"]);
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
                    .elevate_args(&["--config"]),
                ProgramRule::new("rustc"),
                ProgramRule::new("rustfmt"),
                ProgramRule::new("git")
                    .only(&[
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
                    ])
                    .elevate_args(&[
                        "--output",
                        "--no-index",
                        "--contents",
                        "--ext-diff",
                        "--textconv",
                    ]),
                ProgramRule::new("node").elevate_args(&["-e", "--eval", "-p", "--print"]),
                node_package_manager("npm"),
                node_package_manager("pnpm"),
                python("python"),
                python("python3"),
                python("py"),
                ProgramRule::new("dotnet")
                    .elevate_subcommands(&["tool", "nuget", "workload", "sdk"]),
                ProgramRule::new("go").elevate_subcommands(&["install"]),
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
        }
    }
}

/// `C:\x\Cargo.EXE` is not normalised (explicit paths are never allowlisted);
/// `Cargo.exe` -> `cargo`.
fn normalise_program(program: &str) -> Option<String> {
    if program.is_empty() || program.contains(['/', '\\', ':']) {
        return None;
    }
    let lower = program.to_lowercase();
    let stem = [".exe", ".cmd", ".bat", ".com", ".ps1"]
        .iter()
        .find_map(|ext| lower.strip_suffix(ext))
        .unwrap_or(&lower);
    Some(stem.to_string())
}

fn arg_matches(arg: &str, flag: &str) -> bool {
    arg == flag
        || (flag.starts_with("--")
            && arg
                .strip_prefix(flag)
                .is_some_and(|rest| rest.starts_with('=')))
}

impl ShellPolicy {
    /// Classify a direct `program` + `args` invocation.
    pub fn classify_direct(&self, program: &str, args: &[String]) -> CommandClass {
        let Some(name) = normalise_program(program) else {
            return CommandClass::Unrestricted {
                reason: "an explicit program path is not on the allowlist".into(),
            };
        };
        if self.denied_programs.contains(&name) {
            return CommandClass::Denied {
                reason: format!("{name} is on the command deny list"),
            };
        }
        let Some(rule) = self.allowed.iter().find(|r| r.program == name) else {
            return CommandClass::Unrestricted {
                reason: format!("{name} is not on the command allowlist"),
            };
        };
        let first = args.first().map(|a| a.to_lowercase());
        if let Some(allowed) = &rule.allowed_subcommands {
            match &first {
                Some(sub) if allowed.contains(sub) => {}
                Some(sub) => {
                    return CommandClass::Unrestricted {
                        reason: format!("`{name} {sub}` is not an allowlisted subcommand"),
                    };
                }
                None => {
                    return CommandClass::Unrestricted {
                        reason: format!("`{name}` without a subcommand is not allowlisted"),
                    };
                }
            }
        }
        // The subcommand is the first argument that is not a flag (`cargo +nightly`
        // toolchain selectors and leading flags are skipped).
        let subcommand = args
            .iter()
            .map(|a| a.to_lowercase())
            .find(|a| !a.starts_with('-') && !a.starts_with('+'));
        if let Some(sub) = subcommand.filter(|s| rule.elevated_subcommands.contains(s)) {
            return CommandClass::Unrestricted {
                reason: format!("`{name} {sub}` installs, publishes or changes credentials"),
            };
        }
        if let Some(arg) = args
            .iter()
            .find(|a| rule.elevated_args.iter().any(|flag| arg_matches(a, flag)))
        {
            return CommandClass::Unrestricted {
                reason: format!("argument `{arg}` of {name} is not allowlisted"),
            };
        }
        CommandClass::Allowlisted
    }

    /// Classify a shell script. Only a *simple command line* - bare words
    /// separated by spaces, no quoting, piping, chaining, variables or
    /// redirection - can be allowlisted, because only then is the program
    /// that runs certain to be the one that was checked. Everything else is
    /// arbitrary script and needs the unrestricted permission.
    pub fn classify_script(&self, script: &str) -> CommandClass {
        if let Some(word) = script_words(script).find(|w| self.denied_programs.contains(w)) {
            return CommandClass::Denied {
                reason: format!("{word} is on the command deny list"),
            };
        }
        match simple_command(script) {
            Some((program, args)) => self.classify_direct(&program, &args),
            None => CommandClass::Unrestricted {
                reason:
                    "shell scripts with quoting, pipes, chaining or variables are not allowlisted"
                        .into(),
            },
        }
    }
}

/// Split a script into a program and arguments if, and only if, it contains
/// nothing a shell would interpret.
pub fn simple_command(script: &str) -> Option<(String, Vec<String>)> {
    const SHELL_SYNTAX: &[char] = &[
        ';', '|', '&', '$', '(', ')', '{', '}', '<', '>', '`', '"', '\'', '@', '#', ',', '%', '*',
        '?', '[', ']', '!', '~',
    ];
    if script
        .chars()
        .any(|c| c.is_control() || SHELL_SYNTAX.contains(&c))
    {
        return None;
    }
    let mut words = script.split_whitespace().map(str::to_string);
    let program = words.next()?;
    Some((program, words.collect()))
}

/// Lowercased command-like words of a script, extensions stripped, for the deny list.
fn script_words(script: &str) -> impl Iterator<Item = String> + '_ {
    script
        .split(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .filter(|w| !w.is_empty())
        .filter_map(normalise_program)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct(cmd: &str) -> CommandClass {
        let mut parts = cmd.split_whitespace().map(str::to_string);
        let program = parts.next().unwrap();
        ShellPolicy::default().classify_direct(&program, &parts.collect::<Vec<_>>())
    }

    fn script(s: &str) -> CommandClass {
        ShellPolicy::default().classify_script(s)
    }

    #[test]
    fn common_dev_commands_are_allowlisted() {
        for cmd in [
            "cargo build",
            "cargo test -p aai-tools --target-dir target/x",
            "cargo +nightly fmt --check",
            "Cargo.EXE clippy",
            "rustc --version",
            "git status",
            "git log --oneline -n 5",
            "git diff HEAD~1",
            "node index.js",
            "npm install",
            "npm run build",
            "pnpm test",
            "python script.py",
            "python -m pytest",
            "dotnet build",
            "go test ./...",
        ] {
            assert_eq!(direct(cmd), CommandClass::Allowlisted, "{cmd}");
        }
    }

    #[test]
    fn everything_else_needs_the_unrestricted_permission() {
        for cmd in [
            "curl https://example.com",
            "powershell -Command x",
            "cmd /c dir",
            "rm -rf x",
            "git push",
            "git commit -m x",
            "git checkout main",
            "git -C elsewhere status",
            "git",
            "git diff --output=C:/x",
            "git diff --no-index a b",
            "cargo install ripgrep",
            "cargo publish",
            "cargo +nightly install x",
            "cargo build --config x",
            "npm install -g typescript",
            "npm publish",
            "pnpm add --global x",
            "node -e process.exit()",
            "node --eval=1",
            "python -c print(1)",
            "python -m pip install requests",
            "dotnet tool install x",
            "go install example.com/x",
            "./cargo build",
            "C:\\tools\\cargo.exe build",
            "target\\debug\\app.exe",
        ] {
            assert!(
                matches!(direct(cmd), CommandClass::Unrestricted { .. }),
                "{cmd} => {:?}",
                direct(cmd)
            );
        }
    }

    #[test]
    fn deny_list_wins_over_everything() {
        for cmd in [
            "format C:",
            "shutdown /s",
            "reg add HKLM",
            "DiskPart.exe",
            "bcdedit /set x",
        ] {
            assert!(matches!(direct(cmd), CommandClass::Denied { .. }), "{cmd}");
        }
        for s in [
            "cargo build; shutdown /s",
            "Write-Host hi | format",
            "& reg.exe add x",
            "echo ok\nvssadmin delete shadows",
        ] {
            assert!(matches!(script(s), CommandClass::Denied { .. }), "{s}");
        }
        // Words that merely contain or parameterise a denied name are fine.
        assert!(!matches!(
            script("Get-Date -Format yyyy | Format-Table"),
            CommandClass::Denied { .. }
        ));
    }

    #[test]
    fn only_simple_command_lines_can_be_allowlisted_as_scripts() {
        assert_eq!(script("cargo test -p aai-tools"), CommandClass::Allowlisted);
        assert_eq!(script("  git   status  "), CommandClass::Allowlisted);
        for s in [
            "cargo build; Remove-Item -Recurse x",
            "cargo build && curl x",
            "cargo build | Out-File x",
            "cargo build > out.txt",
            "git status $(Remove-Item x)",
            "cargo test `n Remove-Item x",
            "cargo build\nRemove-Item x",
            "& cargo build",
            "cargo test 'quoted arg'",
            "cargo test \"quoted\"",
            "$env:X=1",
            "Get-ChildItem",
            "",
        ] {
            assert!(
                matches!(script(s), CommandClass::Unrestricted { .. }),
                "{s:?} => {:?}",
                script(s)
            );
        }
    }
}
