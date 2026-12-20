//! PowerShell's own command line and `Set-Alias`.

use super::*;
use crate::builtin::shell_policy::destructive::lex::decode_encoded_command;

/// PowerShell's `-EncodedCommand` in every prefix spelling it accepts.
static ENCODED_RX: LazyLock<Regex> =
    LazyLock::new(|| rx(r"^[-/](e|ec|en(c(o(d(e(d(c(o(m(m(a(n(d)?)?)?)?)?)?)?)?)?)?)?)?)$"));

pub(super) fn define_ps_alias(lower: &[String], args: &[Word], aliases: &mut Aliases) {
    let mut name = None;
    let mut value = None;
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match lower[i].as_str() {
            "-name" | "-n" => {
                name = args.get(i + 1).map(|a| a.text.clone());
                i += 1;
            }
            "-value" | "-v" => {
                value = args.get(i + 1).map(|a| a.text.clone());
                i += 1;
            }
            t if t.starts_with('-') => {}
            _ => positional.push(args[i].text.clone()),
        }
        i += 1;
    }
    let mut positional = positional.into_iter();
    let name = name.or_else(|| positional.next());
    let value = value.or_else(|| positional.next());
    if let (Some(n), Some(v)) = (name, value) {
        aliases.0.insert(program_name(&n), vec![v]);
    }
}

pub(super) fn powershell(
    all: &[&str],
    args: &[Word],
    lower: &[String],
    depth: usize,
    aliases: &mut Aliases,
    out: &mut Vec<DestructiveFinding>,
) {
    const VALUE_FLAGS: &[&str] = &[
        "-executionpolicy",
        "-ex",
        "-ep",
        "-windowstyle",
        "-w",
        "-version",
        "-v",
        "-configurationname",
        "-workingdirectory",
        "-wd",
        "-outputformat",
        "-of",
        "-inputformat",
        "-if",
        "-psconsolefile",
        "-settingsfile",
    ];
    let mut i = 0;
    while i < args.len() {
        let t = lower[i].as_str();
        if ENCODED_RX.is_match(t) {
            match args
                .get(i + 1)
                .and_then(|a| decode_encoded_command(&a.text))
            {
                Some(script) => scan_script(&script, depth + 1, aliases, out),
                None => out.push(finding(DestructiveKind::Unreadable, all, vec![])),
            }
            return;
        }
        if t == "-file" || t == "-f" {
            return;
        }
        let command_flag = t.len() >= 2 && "-command".starts_with(t);
        if command_flag || !t.starts_with('-') {
            let from = if command_flag { i + 1 } else { i };
            let code = &args[from.min(args.len())..];
            if code.iter().any(|a| a.text == "-") {
                // The script comes from standard input: not readable here.
                out.push(finding(DestructiveKind::Unreadable, all, vec![]));
            } else {
                scan_script(&joined(code), depth + 1, aliases, out);
            }
            return;
        }
        i += if VALUE_FLAGS.contains(&t) { 2 } else { 1 };
    }
}
