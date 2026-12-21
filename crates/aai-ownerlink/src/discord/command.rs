//! What a message asks for. A closed list: text that is not a command is
//! something to tell an employee, never something to run.

use crate::crypto;
use crate::model::PhoneVerdict;

/// The reply to "help".
pub const HELP: &str = "What you can write:\n\
**status** - what is running and what waits for you\n\
**tasks** - the open tasks\n\
**ask Ada** your question - write to an employee; what you write next goes to them too\n\
**new task:** title - add a task to the list\n\
**new task for Ada:** title - give it to an employee, who starts on it\n\
**pause Ada**, or a company's name - no new work until you resume it in the app\n\
**stop** - the emergency stop, for everything\n\
Approvals, resuming and releasing the stop are done in the app.";

/// Added to [`HELP`] for the account chosen for approvals.
pub const HELP_APPROVALS: &str = "\n\nYou may also decide approvals here, in this direct message only:\n\
**approve** CODE - allow one waiting action once, with the code from its message\n\
**deny** CODE - refuse it\n\
Actions marked for the desk can only be denied here.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatCommand {
    Help,
    Status,
    Tasks,
    /// `who`: an employee to give it to, or a company to put it in.
    NewTask {
        who: Option<String>,
        title: String,
    },
    /// Name and message in one: only the app knows the names.
    Ask(String),
    /// Nothing: whatever can only be meant.
    Pause(Option<String>),
    /// The emergency stop.
    Stop,
    /// Plain text, for the employee asked last.
    Say(String),
    /// "approve CODE" or "deny CODE": a decision on one held action, with
    /// the one-time code from the message about it. Only the link handles
    /// it; it never reaches the app as a command.
    Decide {
        verdict: PhoneVerdict,
        code: String,
    },
}

impl ChatCommand {
    /// For the events and the audit trail: never the text.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Help => "help",
            Self::Status => "status",
            Self::Tasks => "tasks",
            Self::NewTask { .. } => "new task",
            Self::Ask(_) => "ask",
            Self::Pause(_) => "pause",
            Self::Stop => "stop",
            Self::Say(_) => "say",
            Self::Decide { verdict, .. } => verdict.as_str(),
        }
    }
}

/// `rest` after `word` when `text` starts with it as a whole word.
fn after<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let head = text.get(..word.len())?;
    let rest = &text[word.len()..];
    let whole = rest.chars().next().is_none_or(|c| !c.is_alphanumeric());
    (head.eq_ignore_ascii_case(word) && whole).then_some(rest)
}

fn some(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// "approve CODE", "allow CODE", "deny CODE" or "reject CODE", and nothing
/// else: without a whole code it is only something said.
fn decision(text: &str) -> Option<ChatCommand> {
    let words = [
        ("approve", PhoneVerdict::AllowOnce),
        ("allow", PhoneVerdict::AllowOnce),
        ("deny", PhoneVerdict::Deny),
        ("reject", PhoneVerdict::Deny),
    ];
    words.into_iter().find_map(|(word, verdict)| {
        let rest = after(text, word)?;
        let code = crypto::normalise_code(rest.trim_start_matches(':'))?;
        Some(ChatCommand::Decide { verdict, code })
    })
}

pub fn parse(raw: &str) -> ChatCommand {
    let text = raw.trim();
    let text = text.strip_prefix(['/', '!']).unwrap_or(text).trim_start();
    let word = text.trim_end_matches(['.', '!', '?', ' ']).to_lowercase();
    match word.as_str() {
        "" | "help" => return ChatCommand::Help,
        "status" => return ChatCommand::Status,
        "tasks" | "list tasks" => return ChatCommand::Tasks,
        "stop" | "stop everything" | "stop all" | "emergency stop" => return ChatCommand::Stop,
        "pause" => return ChatCommand::Pause(None),
        _ => {}
    }
    if let Some(decide) = decision(text) {
        return decide;
    }
    if let Some(rest) = after(text, "new task") {
        let rest = rest.trim_start();
        let named = after(rest, "for").or_else(|| after(rest, "in"));
        if let Some((who, title)) = named.and_then(|n| n.split_once(':')) {
            return ChatCommand::NewTask {
                who: some(who),
                title: title.trim().to_string(),
            };
        }
        return ChatCommand::NewTask {
            who: None,
            title: rest.trim_start_matches(':').trim().to_string(),
        };
    }
    if let Some(rest) = after(text, "ask") {
        return ChatCommand::Ask(rest.trim().to_string());
    }
    if let Some(rest) = after(text, "pause") {
        return ChatCommand::Pause(some(rest.trim_end_matches(['.', '!'])));
    }
    ChatCommand::Say(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_commands() {
        use ChatCommand::*;
        let task = |who: Option<&str>, title: &str| NewTask {
            who: who.map(str::to_string),
            title: title.into(),
        };
        for (text, want) in [
            ("help", Help),
            ("", Help),
            ("Status?", Status),
            ("/tasks", Tasks),
            ("STOP!", Stop),
            (" stop everything ", Stop),
            ("pause", Pause(None)),
            ("Pause Ada.", Pause(Some("Ada".into()))),
            (
                "ask Ada: how is it going?",
                Ask("Ada: how is it going?".into()),
            ),
            ("new task: Fix the login", task(None, "Fix the login")),
            ("new task Fix the login", task(None, "Fix the login")),
            (
                "new task for Ada: Fix: login",
                task(Some("Ada"), "Fix: login"),
            ),
            ("new task in Studio: Fix it", task(Some("Studio"), "Fix it")),
            ("new task for the website", task(None, "for the website")),
            ("new task", task(None, "")),
        ] {
            assert_eq!(parse(text), want, "{text:?}");
        }
    }

    #[test]
    fn a_decision_needs_a_whole_code() {
        let decide = |verdict, code: &str| ChatCommand::Decide {
            verdict,
            code: code.into(),
        };
        for (text, want) in [
            (
                "approve K7QX-2MPA",
                decide(PhoneVerdict::AllowOnce, "K7QX2MPA"),
            ),
            (
                "Allow k7qx2mpa",
                decide(PhoneVerdict::AllowOnce, "K7QX2MPA"),
            ),
            ("/deny K7QX2MPA", decide(PhoneVerdict::Deny, "K7QX2MPA")),
            ("reject: K7QX 2MPA", decide(PhoneVerdict::Deny, "K7QX2MPA")),
        ] {
            assert_eq!(parse(text), want, "{text:?}");
        }
        for text in [
            "approve K7QX2MP",
            "approve K7QX2MPA please",
            "approve it K7QX2MPA",
            "approved K7QX2MPA",
            "please approve K7QX2MPA",
        ] {
            assert_eq!(parse(text), ChatCommand::Say(text.into()), "{text:?}");
        }
    }

    #[test]
    fn everything_else_is_only_said() {
        for text in [
            "rm -rf /",
            "cmd /c del C:\\",
            "approve",
            "allow it",
            "resume",
            "stopping is fine",
            "asked already",
            "tasks are late",
            "\u{e9}t\u{e9}",
        ] {
            assert_eq!(parse(text), ChatCommand::Say(text.into()));
        }
    }
}
