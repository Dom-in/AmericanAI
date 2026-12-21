//! Is this command a test run, and does its exit code speak for the tests?

use serde_json::Value;

/// A command that runs tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestCommand {
    /// As the employee gave it.
    pub text: String,
    /// The exit code is the test tool's own. False when the command is part
    /// of a longer script (`npm test; exit 0`) or names a program by its path
    /// (a file the employee may have written).
    pub reliable: bool,
    /// An argument leads out of the folder it runs in, so that folder's code
    /// is not (only) what was tested.
    pub elsewhere: bool,
}

/// The test command behind a call of `tool` with `args`, if it is one.
pub fn detect(tool: &str, args: &Value) -> Option<TestCommand> {
    match tool {
        // The app builds this command line itself; `text` comes from it.
        "cargo.test" => {
            let mut words = vec!["cargo".to_string(), "test".into()];
            if let Some(p) = args["package"].as_str() {
                words.extend(["-p".into(), p.into()]);
            }
            for flag in ["workspace", "release"] {
                if args[flag].as_bool() == Some(true) {
                    words.push(format!("--{flag}"));
                }
            }
            words.extend(args["filter"].as_str().map(str::to_string));
            Some(TestCommand {
                text: words.join(" "),
                reliable: true,
                elsewhere: false,
            })
        }
        "shell.run" => {
            let given = |key: &str| args[key].as_str().map(str::trim).filter(|s| !s.is_empty());
            if let Some(script) = given("command") {
                return in_script(script);
            }
            let program = given("program")?;
            let rest: Vec<&str> = args["args"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let text = std::iter::once(program)
                .chain(rest.iter().copied())
                .collect::<Vec<_>>()
                .join(" ");
            if matches!(
                program_name(program).as_str(),
                "pwsh" | "powershell" | "cmd" | "sh" | "bash" | "zsh"
            ) {
                return in_script(&rest.join(" ")).map(|_| TestCommand {
                    text,
                    reliable: false,
                    elsewhere: true,
                });
            }
            let mut words = vec![program];
            words.extend(rest);
            runs_tests(&words).then(|| TestCommand {
                text,
                reliable: is_bare(program),
                elsewhere: leads_out(&words),
            })
        }
        _ => None,
    }
}

fn in_script(script: &str) -> Option<TestCommand> {
    let mut tests = false;
    for part in script.split([';', '\n', '|', '&', '(', ')', '{', '}']) {
        let words = words_of(part);
        // `pwsh -Command npm test` reaches here with the flags in front.
        let start = words
            .iter()
            .position(|w| !w.starts_with(['-', '/']))
            .unwrap_or(words.len());
        tests |= runs_tests(&words[start..]);
    }
    if !tests {
        return None;
    }
    // One plain command: quotes and wildcards may be there, nothing that
    // chains, redirects, substitutes or hides another command.
    let plain = !script.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                ';' | '|' | '&' | '(' | ')' | '{' | '}' | '$' | '`' | '@' | '<' | '>' | '#'
            )
    });
    let words = words_of(script);
    Some(TestCommand {
        text: script.to_string(),
        reliable: plain && words.first().is_some_and(|w| is_bare(w)),
        elsewhere: !plain || leads_out(&words),
    })
}

fn words_of(text: &str) -> Vec<&str> {
    text.split_whitespace()
        .map(|w| w.trim_matches(['"', '\'']))
        .filter(|w| !w.is_empty())
        .collect()
}

/// A program looked up on the PATH, not named by a path: the shell tool
/// never finds one in the work folder that way.
fn is_bare(program: &str) -> bool {
    !program.contains(['/', '\\', ':'])
}

fn leads_out(words: &[&str]) -> bool {
    words.iter().skip(1).any(|w| {
        let value = w.split_once('=').map_or(*w, |(_, v)| v);
        value.split(['/', '\\']).any(|p| p == "..")
            || value.starts_with(['/', '\\', '~'])
            || value.as_bytes().get(1) == Some(&b':')
    })
}

fn program_name(word: &str) -> String {
    let base = word
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(word)
        .to_ascii_lowercase();
    for ext in [".exe", ".cmd", ".bat"] {
        if let Some(s) = base.strip_suffix(ext) {
            return s.to_string();
        }
    }
    base
}

/// Asked only to list, build or explain: exit code 0 then says nothing.
const NOT_A_RUN: &[&str] = &[
    "--help",
    "-h",
    "--version",
    "--no-run",
    "--list",
    "-list",
    "--list-tests",
    "--listtests",
    "--collect-only",
    "--co",
    "--dry-run",
    "--showconfig",
];

/// Package manager options that take the next word as their value.
const TAKES_VALUE: &[&str] = &[
    "-C",
    "--dir",
    "--cwd",
    "--prefix",
    "--filter",
    "-F",
    "-w",
    "--workspace",
];

/// The words from the first one that is not an option.
fn after_options<'a>(words: &'a [&'a str]) -> &'a [&'a str] {
    let mut i = 0;
    while i < words.len() && words[i].starts_with(['-', '+']) {
        i += if TAKES_VALUE.contains(&words[i]) {
            2
        } else {
            1
        };
    }
    words.get(i..).unwrap_or_default()
}

fn runs_tests(words: &[&str]) -> bool {
    let Some((program, args)) = words.split_first() else {
        return false;
    };
    if args
        .iter()
        .any(|a| NOT_A_RUN.contains(&a.to_ascii_lowercase().as_str()))
    {
        return false;
    }
    let rest = after_options(args);
    let sub = rest.first().copied().unwrap_or_default();
    let next = rest.get(1).copied().unwrap_or_default();
    match program_name(program).as_str() {
        "cargo" => matches!(sub, "test" | "t") || (sub == "nextest" && matches!(next, "run" | "r")),
        "npm" | "pnpm" | "yarn" | "bun" => match sub {
            "t" | "tst" => true,
            "run" | "run-script" => next.starts_with("test"),
            "exec" | "dlx" | "x" => runs_tests(after_options(&rest[1..])),
            s if s.starts_with("test") => true,
            _ => runs_tests(rest),
        },
        "npx" | "bunx" | "pnpx" => runs_tests(rest),
        "uv" | "poetry" | "pipenv" | "hatch" => {
            sub == "run" && runs_tests(after_options(&rest[1..]))
        }
        "vitest" => !matches!(sub, "list" | "init" | "bench"),
        "jest" | "mocha" | "ava" | "pytest" | "py.test" | "tox" | "nox" | "ctest" | "phpunit"
        | "rspec" => true,
        "playwright" => sub == "test",
        "cypress" => sub == "run",
        "python" | "python3" | "py" => {
            let module = args
                .iter()
                .position(|a| *a == "-m")
                .and_then(|i| args.get(i + 1));
            matches!(module, Some(&"pytest" | &"unittest" | &"tox" | &"nose2"))
                || (sub.ends_with("manage.py") && next == "test")
        }
        "go" | "dotnet" | "mix" | "deno" | "flutter" | "dart" | "swift" => sub == "test",
        "mvn" | "mvnw" => args
            .iter()
            .any(|a| matches!(*a, "test" | "verify" | "integration-test")),
        "gradle" | "gradlew" => args
            .iter()
            .any(|a| matches!(*a, "test" | "check") || a.ends_with(":test")),
        "make" | "just" | "rake" => args.iter().any(|a| a.starts_with("test") || *a == "check"),
        "node" => args.contains(&"--test"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shell(command: &str) -> Option<TestCommand> {
        detect("shell.run", &json!({ "command": command }))
    }

    #[test]
    fn test_commands_are_recognised() {
        for c in [
            "cargo test",
            "cargo +nightly test -p x",
            "cargo nextest run",
            "npm test",
            "npm run test:unit",
            "pnpm --filter web test",
            "pnpm exec vitest run",
            "npx vitest run src/a.test.ts",
            "npx jest \"a b\"",
            "yarn test",
            "pytest tests",
            "python -m pytest -q",
            "uv run pytest",
            "go test ./...",
            "dotnet test",
            "node --test",
            "make test",
        ] {
            let t = shell(c).unwrap_or_else(|| panic!("{c}"));
            assert!(t.reliable && !t.elsewhere, "{c}: {t:?}");
        }
    }

    #[test]
    fn other_commands_and_dry_runs_are_not() {
        for c in [
            "cargo build",
            "cargo test --no-run",
            "cargo test -- --list",
            "npm install jest",
            "npm run build",
            "pytest --collect-only",
            "vitest --version",
            "git commit -m test",
            "echo cargo test",
            "python tests.py",
        ] {
            assert_eq!(shell(c), None, "{c}");
        }
        assert_eq!(detect("fs.read", &json!({"command": "npm test"})), None);
    }

    #[test]
    fn an_exit_code_that_is_not_the_tests_own_does_not_count() {
        for c in [
            "npm test; exit 0",
            "npm test || true",
            "cd web && npm test",
            "npm test | Out-Null",
            "npm test\nexit 0",
            "& npm test",
            ".\\cargo.exe test",
            "./gradlew test",
        ] {
            let t = shell(c).unwrap_or_else(|| panic!("{c}"));
            assert!(!t.reliable, "{c}");
        }
        let t = detect(
            "shell.run",
            &json!({"program": "pwsh", "args": ["-Command", "npm test; exit 0"]}),
        )
        .unwrap();
        assert!(!t.reliable);
        let t = detect(
            "shell.run",
            &json!({"program": "tools/cargo", "args": ["test"]}),
        )
        .unwrap();
        assert!(!t.reliable);
    }

    #[test]
    fn a_path_out_of_the_folder_is_noticed() {
        for c in [
            "cargo test --manifest-path ../other/Cargo.toml",
            "pytest --rootdir=C:/other",
            "pytest /tmp/x",
            "npm --prefix ..\\web test",
        ] {
            assert!(shell(c).unwrap_or_else(|| panic!("{c}")).elsewhere, "{c}");
        }
        assert!(!shell("go test ./...").unwrap().elsewhere);
    }

    #[test]
    fn the_cargo_tool_is_a_test_run() {
        let t = detect("cargo.test", &json!({"package": "x", "filter": "a"})).unwrap();
        assert_eq!(t.text, "cargo test -p x a");
        assert_eq!(detect("cargo.build", &json!({})), None);
    }
}
