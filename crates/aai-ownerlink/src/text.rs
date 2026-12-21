//! Outbound text. Messages are sent with NO parse mode, so untrusted content
//! (file names, commands, model text) cannot inject markup or links that
//! look like ours. On top of that every field is redacted for secrets,
//! stripped of control characters and length-capped.

use crate::model::{ApprovalNotice, Notice, phone_may_approve};
use aai_core::RiskLevel;

/// Telegram allows 4096 characters per message; stay well below.
pub const MAX_MESSAGE_CHARS: usize = 1500;
const MAX_FIELD_CHARS: usize = 300;
const MAX_ACTION_CHARS: usize = 600;

/// Redact secrets, drop control and bidi-override characters, collapse
/// whitespace runs, cap at `max` characters (with an ellipsis).
pub fn clean(raw: &str, max: usize) -> String {
    let redacted = aai_security::redact(raw);
    let mut out = String::with_capacity(redacted.len().min(max * 4));
    let mut last_space = false;
    let mut count = 0usize;
    for c in redacted.chars() {
        let c = if c == '\n' || c == '\t' { ' ' } else { c };
        if c.is_control() || is_bidi_control(c) {
            continue;
        }
        if c == ' ' {
            if last_space {
                continue;
            }
            last_space = true;
        } else {
            last_space = false;
        }
        if count + 1 > max {
            out.pop();
            out.push('\u{2026}');
            return out.trim().to_string();
        }
        out.push(c);
        count += 1;
    }
    out.trim().to_string()
}

/// Like [`clean`], keeping line breaks, for a service that shows markdown:
/// `[shown](target)` is broken up, so text cannot hide where a link goes.
pub fn clean_lines(raw: &str, max: usize) -> String {
    let redacted = aai_security::redact(raw);
    let mut out = String::with_capacity(redacted.len().min(max * 4));
    for (count, c) in redacted.chars().filter(|c| shown(*c)).enumerate() {
        if count >= max {
            out.push('\u{2026}');
            break;
        }
        if c == '(' && out.ends_with(']') {
            out.push(' ');
        }
        out.push(c);
    }
    out.trim().to_string()
}

fn shown(c: char) -> bool {
    matches!(c, '\n' | '\t') || !(c.is_control() || is_bidi_control(c))
}

fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn cap_message(s: String) -> String {
    if s.chars().count() <= MAX_MESSAGE_CHARS {
        return s;
    }
    let mut t: String = s.chars().take(MAX_MESSAGE_CHARS - 1).collect();
    t.push('\u{2026}');
    t
}

fn risk_label(r: RiskLevel) -> &'static str {
    match r {
        RiskLevel::Low => "low",
        RiskLevel::Medium => "medium",
        RiskLevel::High => "high",
        RiskLevel::Critical => "critical",
    }
}

/// The text of an approval message.
pub fn approval_text(n: &ApprovalNotice) -> String {
    let mut s = approval_facts(n);
    if phone_may_approve(n.risk, n.destructive) {
        s.push_str("\n\nAllow once approves only this action.");
    } else {
        s.push_str("\n\nThis cannot be approved from the phone: approve at your desk. You can still deny it here.");
    }
    cap_message(s)
}

/// What is to be decided, in plain words: what, who, the action and its risk.
fn approval_facts(n: &ApprovalNotice) -> String {
    let mut s = format!(
        "Approval needed: {}\nEmployee: {}\nAction: {}\nRisk: {}",
        clean(&n.title, MAX_FIELD_CHARS),
        clean(&n.employee, MAX_FIELD_CHARS),
        clean(&n.action_summary, MAX_ACTION_CHARS),
        risk_label(n.risk),
    );
    if n.destructive {
        s.push_str(" (destructive)");
    }
    s
}

/// The text of an approval message on a service without buttons (Discord).
/// The words to write, with the one-time code, are added when it is sent.
pub fn typed_approval_text(n: &ApprovalNotice) -> String {
    let mut s = approval_facts(n);
    if !phone_may_approve(n.risk, n.destructive) {
        s.push_str("\n\nThis can only be approved in the app on your PC. You can deny it here.");
    }
    cap_message(s)
}

/// [`notice_text`] for a service without buttons.
pub fn typed_notice_text(n: &Notice) -> String {
    match n {
        Notice::Approval(a) => typed_approval_text(a),
        Notice::Reminder {
            approval,
            waited_hours,
        } => cap_message(format!(
            "Still waiting for you ({waited_hours} h)\n{}",
            typed_approval_text(approval)
        )),
        other => notice_text(other),
    }
}

/// The text of any notice.
pub fn notice_text(n: &Notice) -> String {
    match n {
        Notice::Approval(a) => approval_text(a),
        Notice::Reminder {
            approval,
            waited_hours,
        } => cap_message(format!(
            "Still waiting for you ({waited_hours} h)\n{}",
            approval_text(approval)
        )),
        Notice::TaskFinished {
            title,
            employee,
            succeeded,
            summary,
        } => cap_message(format!(
            "Task {}: {}\nEmployee: {}\n{}",
            if *succeeded { "finished" } else { "failed" },
            clean(title, MAX_FIELD_CHARS),
            clean(employee, MAX_FIELD_CHARS),
            clean(summary, MAX_ACTION_CHARS),
        )),
        Notice::Budget { title, detail } => cap_message(format!(
            "Budget: {}\n{}",
            clean(title, MAX_FIELD_CHARS),
            clean(detail, MAX_ACTION_CHARS),
        )),
        Notice::Test => "AmericanAI test message. The owner link works.".to_string(),
    }
}

pub const PAIRED_TEXT: &str = "Paired with AmericanAI. You will get approvals and notices here. Send /stop for the emergency stop.";
pub const STOPPED_TEXT: &str =
    "Emergency stop engaged. All work is halted. Release it at your desk.";
/// Said instead of [`STOPPED_TEXT`] when the app could not save the stop.
pub const STOPPED_NOT_SAVED_TEXT: &str = "Emergency stop engaged. All work is halted. The app could not save this yet and keeps trying: if it restarts before that, the stop may be lost. Release it at your desk.";
pub const PAIRING_BURNT_TEXT: &str = "Someone sent too many wrong pairing codes, so the new code was cancelled. Your phone stays paired. Start pairing again at your desk if you meant to.";
pub const HELP_TEXT: &str = "Text never approves anything. Use the buttons on an approval, or send /stop for the emergency stop.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_strips_controls_and_caps() {
        assert_eq!(clean("a\u{202e}b\u{0007}c\n\n d", 50), "abc d");
        let long = "x".repeat(500);
        let c = clean(&long, 10);
        assert_eq!(c.chars().count(), 10);
        assert!(c.ends_with('\u{2026}'));
    }

    #[test]
    fn clean_redacts_secrets() {
        let out = clean(
            "curl -H 'Authorization: Bearer sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA'",
            300,
        );
        assert!(!out.contains("sk-ant-api03-AAAA"), "{out}");
    }

    #[test]
    fn clean_lines_keeps_lines_and_shows_link_targets() {
        let out = clean_lines("a\r\nb\u{202e}\u{0007}\n[bank](https://evil.example)", 100);
        assert_eq!(out, "a\nb\n[bank] (https://evil.example)");
        assert_eq!(clean_lines(&"x".repeat(50), 10).chars().count(), 11);
        let out = clean_lines("key sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", 300);
        assert!(!out.contains("sk-ant-api03-AAAA"), "{out}");
    }

    #[test]
    fn critical_text_says_desk() {
        let n = ApprovalNotice {
            approval_id: "a".into(),
            approval_kind: "tool_call".into(),
            title: "t".into(),
            employee: "e".into(),
            action_summary: "rm -rf build".into(),
            risk: RiskLevel::Critical,
            destructive: false,
        };
        assert!(approval_text(&n).contains("approve at your desk"));
    }
}
