use super::facts::MAX_FACT_FILE;
use super::*;

mod classes;
mod project;
mod rules;

fn split(cmd: &str) -> (String, Vec<String>) {
    let mut parts = cmd.split_whitespace().map(str::to_string);
    let program = parts.next().unwrap();
    (program, parts.collect())
}

fn direct(cmd: &str) -> CommandClass {
    let (program, args) = split(cmd);
    ShellPolicy::default().classify_direct(&program, &args, &ProjectFacts::default())
}

fn direct_in(cmd: &str, facts: &ProjectFacts) -> CommandClass {
    let (program, args) = split(cmd);
    ShellPolicy::default().classify_direct(&program, &args, facts)
}

fn script(s: &str) -> CommandClass {
    ShellPolicy::default().classify_script(s, &ProjectFacts::default())
}

fn needs_approval(class: &CommandClass) -> bool {
    matches!(class, CommandClass::NeedsApproval { .. })
}

fn high(class: &CommandClass) -> bool {
    matches!(
        class,
        CommandClass::NeedsApproval { .. } | CommandClass::Unrestricted { .. }
    )
}
