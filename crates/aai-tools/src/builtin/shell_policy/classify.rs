//! Classifying direct invocations and scripts.

use super::args::*;
use super::*;

/// ssh programs (OpenSSH and PuTTY's), refused for every employee whatever
/// the owner's policy says: they would use the owner's own keys (`~/.ssh`,
/// which Windows' OpenSSH finds from the user profile, not from `HOME`) and
/// agents (ssh-agent's named pipe, Pageant). AmericanAI reaches repositories
/// over https with a token.
const SSH_PROGRAMS: &[&str] = &[
    "ssh",
    "scp",
    "sftp",
    "ssh-add",
    "ssh-agent",
    "plink",
    "pscp",
    "psftp",
    "pageant",
];

/// Programs that run another program or code named in their arguments.
/// Their arguments get the same deny-list check as a script. Matched by
/// name and by base name (`pwsh7` and `bash5` count as `pwsh` and `bash`).
const LAUNCHERS: &[&str] = &[
    "cmd",
    "powershell",
    "pwsh",
    "bash",
    "sh",
    "zsh",
    "env",
    "wsl",
    "start",
    "runas",
    "conhost",
    "wt",
    "busybox",
    "nohup",
    "timeout",
    "xargs",
    "sudo",
    "doas",
    "mshta",
    "cscript",
    "wscript",
    "rundll32",
    "regsvr32",
    "forfiles",
    "schtasks",
    "msiexec",
    "npx",
    "pnpx",
    "bunx",
    "pkexec",
    "systemd-run",
    "pcalua",
    "nice",
    "setsid",
    "watch",
    "parallel",
    "tmux",
    "screen",
    "flock",
    "stdbuf",
    "time",
    "strace",
    "chroot",
    "unshare",
    "nsenter",
    "valgrind",
    "firejail",
    "bwrap",
    "uvx",
    "ltrace",
    "ionice",
    "taskset",
    "chrt",
    "catchsegv",
];

/// Interpreters that run code given inline with one of these flags, by base
/// name (`python3.12`, `pythonw` and `node22` count as `python` and `node`).
const INLINE_INTERPRETERS: &[(&str, &[&str])] = &[
    ("python", &["-c"]),
    ("py", &["-c"]),
    ("node", &["-e", "--eval", "-p", "--print"]),
    ("deno", &["eval"]),
    ("bun", &["-e", "--eval"]),
    ("perl", &["-e", "-E"]),
    ("ruby", &["-e"]),
    ("php", &["-r"]),
    ("expect", &["-c"]),
    (
        "gdb",
        &[
            "-ex",
            "--ex",
            "-iex",
            "--iex",
            "--eval-command",
            "--init-eval-command",
            "-x",
            "--command",
            "-ix",
            "--init-command",
            "--args",
            "-p",
            "--pid",
        ],
    ),
    ("rscript", &["-e"]),
    ("osascript", &["-e"]),
    ("lua", &["-e"]),
    ("luajit", &["-e"]),
];

/// Single-dash words perl reads as `-v` or `-h`, which print and end before
/// any code runs: not a bundle that holds `-e`.
const PERL_EXITS_FIRST: &[&str] = &["-version", "-help"];

/// `python3.12` -> `python`, `pythonw` -> `python`, `node22` -> `node`.
fn base_name(stem: &str) -> &str {
    let bare = stem.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    match bare {
        "pythonw" => "python",
        other => other,
    }
}

/// `arg` gives the short flag `flag` (`-e`), alone, joined to its value
/// (`-c"code"`, `--eval=...`, via [`flag_hits`]) or inside a bundle of short
/// flags (`-ne`, `-pe`, `-le`).
fn gives_flag(arg: &str, flag: &str) -> bool {
    if flag_hits(arg, flag) {
        return true;
    }
    let mut letters = flag.chars().skip(1);
    let (Some('-'), Some(letter), None) = (flag.chars().next(), letters.next(), letters.next())
    else {
        return false;
    };
    arg.strip_prefix('-').is_some_and(|rest| {
        !rest.starts_with('-')
            && rest
                .chars()
                .take_while(char::is_ascii_alphabetic)
                .any(|c| c == letter)
    })
}

/// The arguments of a git call that set configuration for the command:
/// `core.pager`, `core.sshCommand`, filters, textconv, `gpg.program`,
/// `protocol.ext` and aliases all run programs. Only options before the
/// subcommand count; then only the `-c` values are checked, so words in a
/// commit message or a search are data. `--config-env` takes its value from
/// the environment, which cannot be seen here, so then every argument is
/// checked.
fn git_config_args(args: &[String]) -> Vec<&String> {
    let mut out = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if !arg.starts_with('-') {
            break;
        }
        if arg == "-c" {
            out.extend(it.next());
        } else if arg.starts_with("-c") {
            out.push(arg);
        } else if arg == "--config-env" || arg.starts_with("--config-env=") {
            return args.iter().collect();
        } else if matches!(
            arg.as_str(),
            // Options that take the next argument as their value.
            "-C" | "--git-dir" | "--work-tree" | "--namespace"
        ) {
            it.next();
        }
    }
    // An alias defined for later (`git config alias.x '!cmd'`): its name and
    // the value after it.
    let mut rest = args.iter().peekable();
    while let Some(arg) = rest.next() {
        if arg.to_lowercase().contains("alias.") {
            out.push(arg);
            out.extend(rest.peek());
        }
    }
    out
}

/// The arguments of `program` that hold a command line or code it runs, for
/// the deny-list check: all of them for a launcher, an interpreter given
/// inline code, `find -exec`, `su -c`, `script -c`, `wmic process call
/// create` or `awk` with `system()`; for `git`, the
/// configuration it is given. None when it runs nothing from them.
fn code_arguments<'a>(program: &str, args: &'a [String]) -> Vec<&'a String> {
    let Some(stem) = program_stem(program) else {
        return Vec::new();
    };
    let base = base_name(&stem);
    let has = |flags: &[&str]| {
        args.iter()
            .filter(|a| !(base == "perl" && PERL_EXITS_FIRST.contains(&a.as_str())))
            .any(|a| flags.iter().any(|f| gives_flag(a, f)))
    };
    let runs = if LAUNCHERS.contains(&stem.as_str()) || LAUNCHERS.contains(&base) {
        true
    } else if let Some((_, flags)) = INLINE_INTERPRETERS.iter().find(|(p, _)| *p == base) {
        has(flags)
    } else {
        match base {
            "find" => args.iter().any(|a| {
                ["-exec", "-execdir", "-ok", "-okdir"]
                    .iter()
                    .any(|f| a.eq_ignore_ascii_case(f))
            }),
            "su" | "script" => has(&["-c", "--command"]),
            // `pipx run x`: the package named next runs.
            "pipx" => args
                .iter()
                .find(|a| !a.starts_with('-'))
                .is_some_and(|a| a.eq_ignore_ascii_case("run")),
            // `uv run x`, `uv tool run x`, `uv --directory d run x`: options
            // take values, so `run` anywhere counts.
            "uv" => args.iter().any(|a| a.eq_ignore_ascii_case("run")),
            "wmic" => {
                let all = args.join(" ").to_lowercase();
                all.contains("process") && all.contains("create")
            }
            // `awk -f file` runs a program file, which is not seen here,
            // like any script an interpreter is given.
            "awk" | "gawk" | "mawk" | "nawk" => args.iter().any(|a| a.contains("system")),
            "git" => return git_config_args(args),
            _ => false,
        }
    };
    if runs {
        args.iter().collect()
    } else {
        Vec::new()
    }
}

/// Text that would choose the ssh command git runs: `GIT_SSH`,
/// `GIT_SSH_COMMAND`, `GIT_SSH_VARIANT`, `core.sshCommand` (also through
/// `GIT_CONFIG_KEY_n` or `git -c`).
fn sets_git_ssh(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("git_ssh") || lower.contains("sshcommand")
}

fn ssh_denied(what: &str) -> CommandClass {
    CommandClass::Denied {
        reason: format!(
            "{what}: employees do not use ssh; repositories are reached over https with a token"
        ),
    }
}

/// The program's name without folder or extension, also for a full path.
fn program_stem(program: &str) -> Option<String> {
    let file = program.rsplit(['/', '\\']).next().unwrap_or(program);
    normalise_program(file)
}

impl ShellPolicy {
    /// Classify a direct `program` + `args` invocation run in a directory
    /// described by `project`.
    pub fn classify_direct(
        &self,
        program: &str,
        args: &[String],
        project: &ProjectFacts,
    ) -> CommandClass {
        if let Some(stem) = program_stem(program)
            && SSH_PROGRAMS.contains(&stem.as_str())
        {
            return ssh_denied(&format!("{stem} is not allowed"));
        }
        if args.iter().any(|a| sets_git_ssh(a)) {
            return ssh_denied("choosing git's ssh command is not allowed");
        }
        // An argument can name the program that really runs (`cmd /c ssh`,
        // `wsl ssh`, `git clone ssh://...`): the words of every argument are
        // checked as in a script.
        if let Some(word) = args
            .iter()
            .flat_map(|a| script_words(a))
            .find(|w| SSH_PROGRAMS.contains(&w.as_str()))
        {
            return ssh_denied(&format!("{word} is not allowed"));
        }
        if let Some(word) = code_arguments(program, args)
            .into_iter()
            .flat_map(|a| script_words(a))
            .find(|w| self.denied_programs.contains(w))
        {
            return CommandClass::Denied {
                reason: format!("{word} is on the command deny list"),
            };
        }
        // A program named by its full path is still the program it names.
        if let Some(stem) = program_stem(program)
            && self.denied_programs.contains(&stem)
        {
            return CommandClass::Denied {
                reason: format!("{stem} is on the command deny list"),
            };
        }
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
        if let Some(reason) = self.unrestricted_use(&name, rule, args) {
            return CommandClass::Unrestricted { reason };
        }
        if let Some(reason) = self.non_routine_use(&name, rule, args) {
            return CommandClass::NeedsApproval { reason };
        }
        if let Some(arg) = args.iter().find(|a| points_outside(a)) {
            return CommandClass::NeedsApproval {
                reason: format!("argument `{arg}` of {name} points outside the workspace"),
            };
        }
        let after_toolchain = match args.first() {
            Some(first) if first.starts_with('+') => &args[1..],
            _ => args,
        };
        let is_info = |arg: &String| rule.info_args.iter().any(|i| i.eq_ignore_ascii_case(arg));
        let info_only = matches!(after_toolchain, [only] if is_info(only));
        if let Some(reason) = project.hazard_for(&name, info_only) {
            return CommandClass::NeedsApproval {
                reason: reason.to_string(),
            };
        }
        CommandClass::Allowlisted
    }

    /// Uses that need `shell.unrestricted`: non-allowlisted subcommands,
    /// installs/publishes/credentials, inline code, global scope.
    fn unrestricted_use(&self, name: &str, rule: &ProgramRule, args: &[String]) -> Option<String> {
        let first = args.first().map(|a| a.to_lowercase());
        if let Some(allowed) = &rule.allowed_subcommands {
            match &first {
                Some(sub) if allowed.contains(sub) => {}
                Some(sub) => {
                    return Some(format!("`{name} {sub}` is not an allowlisted subcommand"));
                }
                None => return Some(format!("`{name}` without a subcommand is not allowlisted")),
            }
        }
        // The subcommand is normally the first argument that is not a flag
        // (`cargo +nightly install`). When flags come first, which positional
        // is the subcommand depends on which flags take values, so every
        // positional argument is checked.
        let positionals: Vec<String> = args
            .iter()
            .map(|a| a.to_lowercase())
            .filter(|a| !a.starts_with('-') && !a.starts_with('+'))
            .collect();
        let flags_first = args
            .iter()
            .take_while(|a| a.starts_with('-') || a.starts_with('+'))
            .any(|a| a.starts_with('-'));
        let checked = if flags_first {
            &positionals[..]
        } else {
            &positionals[..positionals.len().min(1)]
        };
        if let Some(sub) = checked
            .iter()
            .find(|s| rule.elevated_subcommands.contains(s))
        {
            return Some(format!(
                "`{name} {sub}` installs, publishes, runs downloaded packages or changes credentials"
            ));
        }
        if let Some(arg) = args
            .iter()
            .find(|a| rule.elevated_args.iter().any(|flag| flag_hits(a, flag)))
        {
            return Some(format!("argument `{arg}` of {name} is not allowlisted"));
        }
        if is_python(name) {
            return python_elevation(args);
        }
        None
    }

    /// Why a call that is not unrestricted is still not routine.
    fn non_routine_use(&self, name: &str, rule: &ProgramRule, args: &[String]) -> Option<String> {
        if let [only] = args
            && rule.info_args.iter().any(|i| i.eq_ignore_ascii_case(only))
        {
            return None;
        }
        // rustup toolchain selector, only as the very first argument.
        let mut rest = args;
        if let Some(first) = args.first()
            && first.starts_with('+')
        {
            if !(matches!(name, "cargo" | "rustc" | "rustfmt") && plain_toolchain_name(first)) {
                return Some(format!("`{first}` is not a plain toolchain name"));
            }
            rest = &args[1..];
            if let [only] = rest
                && rule.info_args.iter().any(|i| i.eq_ignore_ascii_case(only))
            {
                return None;
            }
        }
        if let Some(arg) = rest.iter().find(|a| a.starts_with('+')) {
            return Some(format!("argument `{arg}` of {name} is not routine"));
        }
        match &rule.routine {
            Routine::Any => {}
            Routine::InfoOnly => {
                return Some(format!(
                    "`{}` can execute project or downloaded code; only version and help queries of {name} are routine",
                    preview(name, args)
                ));
            }
            Routine::Subcommands(list) => {
                let trusted_build = self.trust_project_builds && name == "cargo";
                match rest.first().map(|a| a.to_lowercase()) {
                    Some(sub)
                        if list.contains(&sub)
                            || (trusted_build
                                && PROJECT_BUILD_SUBCOMMANDS.contains(&sub.as_str())) => {}
                    Some(sub) if sub.starts_with('-') => {
                        return Some(format!(
                            "`{}`: a flag before the subcommand is not routine",
                            preview(name, args)
                        ));
                    }
                    Some(sub) => {
                        return Some(format!(
                            "`{name} {sub}` can build, run, test or install project or downloaded code"
                        ));
                    }
                    None => return Some(format!("`{name}` without a subcommand is not routine")),
                }
            }
        }
        if let Some(allowed) = &rule.routine_flags
            && let Some(flag) = rest
                .iter()
                .skip(1)
                .take_while(|a| *a != "--")
                .filter(|a| a.starts_with('-'))
                .find(|a| !allowed.iter().any(|f| flag_is(a, f)))
        {
            return Some(format!("flag `{flag}` of {name} is not routine"));
        }
        if let Some(arg) = rest
            .iter()
            .find(|a| rule.approval_args.iter().any(|flag| flag_hits(a, flag)))
        {
            return Some(format!("argument `{arg}` of {name} is not routine"));
        }
        None
    }

    /// Classify a shell script. Only a *simple command line* - bare words
    /// separated by spaces, no quoting, piping, chaining, variables or
    /// redirection - can be allowlisted, because only then is the program
    /// that runs certain to be the one that was checked. Everything else is
    /// arbitrary script and needs the unrestricted permission.
    pub fn classify_script(&self, script: &str, project: &ProjectFacts) -> CommandClass {
        if let Some(word) = script_words(script).find(|w| SSH_PROGRAMS.contains(&w.as_str())) {
            return ssh_denied(&format!("{word} is not allowed"));
        }
        if sets_git_ssh(script) {
            return ssh_denied("choosing git's ssh command is not allowed");
        }
        if let Some(word) = script_words(script).find(|w| self.denied_programs.contains(w)) {
            return CommandClass::Denied {
                reason: format!("{word} is on the command deny list"),
            };
        }
        match simple_command(script) {
            Some((program, args)) => self.classify_direct(&program, &args, project),
            None => CommandClass::Unrestricted {
                reason:
                    "shell scripts with quoting, pipes, chaining or variables are not allowlisted"
                        .into(),
            },
        }
    }
}

pub(super) fn preview(name: &str, args: &[String]) -> String {
    let mut text = std::iter::once(name)
        .chain(args.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    if text.chars().count() > 120 {
        text = text.chars().take(120).collect::<String>() + "...";
    }
    text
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
pub(super) fn script_words(script: &str) -> impl Iterator<Item = String> + '_ {
    script
        .split(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .filter(|w| !w.is_empty())
        .filter_map(normalise_program)
}
