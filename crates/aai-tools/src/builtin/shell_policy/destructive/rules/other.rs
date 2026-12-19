//! `find`, `robocopy`, `rimraf`, database and disk commands.

use super::*;

/// The remaining destructive programs: bulk deletes outside `rm`, dropped
/// databases and formatted or wiped disks.
pub(super) fn other(
    name: &str,
    args: &[Word],
    lower: &[String],
    all: &[&str],
    out: &mut Vec<DestructiveFinding>,
) {
    match name {
        "find" => {
            let exec_rm = lower.windows(2).any(|w| {
                matches!(w[0].as_str(), "-exec" | "-execdir" | "-ok")
                    && matches!(program_name(&w[1]).as_str(), "rm" | "del" | "rmdir")
            });
            if lower.iter().any(|a| a == "-delete") || exec_rm {
                let roots = args
                    .iter()
                    .take_while(|a| !a.text.starts_with('-'))
                    .map(|a| a.text.clone())
                    .collect();
                out.push(finding(DestructiveKind::ManyFiles, all, roots));
            }
        }
        "robocopy" => {
            if lower.iter().any(|a| a == "/mir" || a == "/purge") {
                let dest = args
                    .get(1)
                    .map(|a| vec![a.text.clone()])
                    .unwrap_or_default();
                out.push(finding(DestructiveKind::ManyFiles, all, dest));
            }
        }
        "rimraf" | "deltree" => {
            let targets = args
                .iter()
                .filter(|a| !a.text.starts_with('-'))
                .map(|a| a.text.clone())
                .collect();
            out.push(finding(DestructiveKind::RecursiveDelete, all, targets));
        }
        "dropdb" | "dropuser" => out.push(finding(DestructiveKind::DropData, all, vec![])),
        "format" if lower.iter().any(|a| a.len() == 2 && a.ends_with(':')) => {
            out.push(finding(DestructiveKind::Format, all, vec![]));
        }
        "format-volume" | "clear-disk" | "initialize-disk" | "reset-physicaldisk"
        | "remove-partition" | "diskpart" | "wipefs" => {
            out.push(finding(DestructiveKind::Format, all, vec![]));
        }
        n if n.starts_with("mkfs") => out.push(finding(DestructiveKind::Format, all, vec![])),
        "dd" if lower.iter().any(|a| a.starts_with("of=/dev/")) => {
            out.push(finding(DestructiveKind::Format, all, vec![]));
        }
        "cipher" if lower.iter().any(|a| a.starts_with("/w")) => {
            out.push(finding(DestructiveKind::Format, all, vec![]));
        }
        _ => {}
    }
}
