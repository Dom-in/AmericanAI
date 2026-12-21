//! How hard a vendor CLI's model thinks, only where the vendor documents a
//! flag for it (read on 2026-12-20):
//!
//! - Claude Code, <https://code.claude.com/docs/en/cli-reference>: "`--effort`
//!   ... Options: `low`, `medium`, `high`, `xhigh`, `max`". A level the model
//!   lacks is safe to pass: "Claude Code falls back to the highest supported
//!   level at or below the one you set" (<https://code.claude.com/docs/en/model-config>).
//! - Antigravity, <https://antigravity.google/docs/cli/headless/>: "`--effort`
//!   ... `low`, `medium`, `high`, `xhigh`, or `max` (depending on the model)".
//! - GitHub Copilot CLI,
//!   <https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-command-reference>:
//!   "`--effort=LEVEL` ... (`low`, `medium`, `high`, `xhigh`, `max`)".
//!
//! For the last two the docs do not say what an unsupported level does and
//! the CLI picks the model itself, so only the three common levels are
//! offered. Gemini CLI, Vibe, Muse Code, Freebuff and custom CLIs: no flag
//! was confirmed, so nothing is offered or passed.
//!
//! The level is a fixed word from this file, never text from a model.

use crate::spec::{ExternalAgentSpec, OutputFormat, RunStyle};
use aai_core::effort::Effort::{High, Low, Max, Medium, Xhigh};
use aai_core::effort::{Effort, EffortSupport, fit};
use std::ffi::OsString;
use std::path::Path;

/// The levels this agent's CLI takes, or `None` when it has no known flag
/// or the owner's template already sets one.
pub fn support(spec: &ExternalAgentSpec) -> Option<EffortSupport> {
    // Over the Agent Client Protocol the program is not started with the
    // documented one-shot flags, so none is added.
    if spec.run_style != RunStyle::Headless
        || spec.output_format == OutputFormat::AgentClientProtocol
        || spec
            .args
            .iter()
            .any(|a| a == "--effort" || a.starts_with("--effort="))
    {
        return None;
    }
    let levels = match stem(&spec.executable)?.as_str() {
        "claude" => vec![Low, Medium, High, Xhigh, Max],
        "agy" | "copilot" => vec![Low, Medium, High],
        _ => return None,
    };
    Some(EffortSupport {
        levels,
        default: None,
    })
}

/// The arguments that pass `asked`, and a note for the run's report when
/// the CLI gets another level or none.
pub(crate) fn args(
    spec: &ExternalAgentSpec,
    asked: Option<Effort>,
) -> (Vec<OsString>, Option<String>) {
    let Some(asked) = asked else {
        return (vec![], None);
    };
    let used = support(spec).and_then(|s| fit(asked, &s.levels));
    let note = match used {
        Some(u) if u == asked => None,
        Some(u) => Some(format!(
            "{} has no thinking level \"{asked}\"; it ran with \"{u}\"",
            spec.display_name
        )),
        None => Some(format!(
            "the thinking level \"{asked}\" was not passed on: {} has no known setting for it",
            spec.display_name
        )),
    };
    // Each in the form its vendor documents.
    let args = match used {
        None => vec![],
        Some(u) if stem(&spec.executable).as_deref() == Some("copilot") => {
            vec![format!("--effort={u}").into()]
        }
        Some(u) => vec!["--effort".into(), u.as_str().into()],
    };
    (args, note)
}

fn stem(executable: &str) -> Option<String> {
    Some(
        Path::new(executable)
            .file_stem()?
            .to_string_lossy()
            .to_ascii_lowercase(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets;

    #[test]
    fn only_documented_clis_get_the_flag() {
        for spec in presets::all() {
            let (arg, note) = args(&spec, Some(High));
            let expected = matches!(
                spec.id.as_str(),
                "claude-code" | "claude-code-key" | "antigravity" | "copilot-cli"
            );
            assert_eq!(!arg.is_empty(), expected, "{}", spec.id);
            assert_eq!(note.is_none(), expected, "{}", spec.id);
            assert_eq!(args(&spec, None), (vec![], None));
        }
    }

    #[test]
    fn a_level_the_cli_lacks_is_mapped_down_and_said() {
        let (arg, note) = args(&presets::copilot_cli(), Some(Max));
        assert_eq!(arg, ["--effort=high"]);
        assert!(note.is_some_and(|n| n.contains("\"max\"") && n.contains("\"high\"")));
        let (arg, _) = args(&presets::claude_code_subscription(), Some(Max));
        assert_eq!(arg, ["--effort", "max"]);
    }

    #[test]
    fn the_owners_own_template_wins() {
        let mut spec = presets::antigravity();
        spec.args.extend(["--effort".into(), "low".into()]);
        assert!(support(&spec).is_none());
        assert!(args(&spec, Some(High)).0.is_empty());
    }
}
