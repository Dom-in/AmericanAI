//! The check on what a tool call sends out of this computer.
//!
//! Before a call that can reach the outside runs, the gatekeeper looks for
//! credentials in its arguments and in what the tool says it would send
//! besides ([`crate::Tool::outgoing`]: the commits of a push, say). A hit
//! holds the call for a person, whatever the approval policy and the grants
//! say, and nobody but a person can send it: once, and exactly as held.
//!
//! The person is shown the kind of secret and where it was going. The
//! secret itself is cut out of the stored request and kept by the
//! [`CredentialVault`] until the decision.
//!
//! What this cannot see: what a program does after it was started. The
//! command line of `shell.run` is checked, the files it then reads and sends
//! are not.

use crate::approval::ApprovalId;
use aai_security::outgoing::{
    FIELD_BREAK, STORED_CREDENTIAL, find_outgoing_secrets, is_named_secret,
};
use aai_security::{Finding, KnownSecrets, REDACTED};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// In the `AgentBlocked` event of a held or refused call: the kinds of
/// secret that were found.
pub const SECRET_KINDS: &str = "secret_kinds";

/// The content could not be checked, so a person decides.
pub const CHECK_INCOMPLETE: &str = "check_incomplete";

/// What a call sends besides its arguments, and where.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outgoing {
    /// For people: a host, a repository, an app. `None`: not known.
    pub destination: Option<String>,
    /// Text that leaves with the call.
    pub texts: Vec<String>,
    /// Text the owner exempted from the check by format. A credential stored
    /// in the app still counts.
    pub exempt: Vec<String>,
    /// Kinds of secret the tool's own rules found in it.
    pub kinds: Vec<String>,
    /// Part of what leaves could not be read.
    pub incomplete: bool,
    /// Names exactly what leaves besides the arguments: a commit id, say. A
    /// person's decision covers this state and no later one.
    pub state: Option<String>,
}

/// Why a call was held by this check. Never holds the secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutgoingHold {
    /// Kinds of secret, e.g. `github_token`, `stored_credential`.
    pub kinds: Vec<String>,
    pub destination: Option<String>,
}

impl OutgoingHold {
    /// One line for the approval card, the audit trail and notifications.
    pub(crate) fn sentence(&self) -> String {
        let kinds: Vec<String> = self.kinds.iter().map(|k| k.replace('_', " ")).collect();
        format!(
            "SECRET CHECK: this would send out what looks like a secret ({}) to {}",
            kinds.join(", "),
            self.destination.as_deref().unwrap_or("an unknown place")
        )
    }
}

/// The credentials stored in the app, and a safe place for what is cut out
/// of a held call. Implemented over the operating system's credential store.
#[async_trait]
pub trait CredentialVault: Send + Sync {
    /// Every credential stored in the app. An error holds the call.
    async fn known(&self) -> Result<Arc<KnownSecrets>, String>;
    async fn seal(&self, id: ApprovalId, hidden: &str) -> Result<(), String>;
    async fn open(&self, id: ApprovalId) -> Result<Option<String>, String>;
    async fn discard(&self, id: ApprovalId) -> Result<(), String>;
}

/// For a registry without a credential store: knows no stored credential and
/// forgets what was held when the app ends.
#[derive(Default)]
pub struct MemoryVault(Mutex<HashMap<ApprovalId, String>>);

impl MemoryVault {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<ApprovalId, String>> {
        // Every change is one insert or remove, so a poisoned map is whole.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[async_trait]
impl CredentialVault for MemoryVault {
    async fn known(&self) -> Result<Arc<KnownSecrets>, String> {
        Ok(Arc::default())
    }
    async fn seal(&self, id: ApprovalId, hidden: &str) -> Result<(), String> {
        self.map().insert(id, hidden.to_string());
        Ok(())
    }
    async fn open(&self, id: ApprovalId) -> Result<Option<String>, String> {
        Ok(self.map().get(&id).cloned())
    }
    async fn discard(&self, id: ApprovalId) -> Result<(), String> {
        self.map().remove(&id);
        Ok(())
    }
}

/// A piece cut out of one text of the arguments.
#[derive(Serialize, Deserialize)]
struct Cut {
    /// JSON pointer to the text.
    text: String,
    /// Where [`REDACTED`] stands in the masked text.
    at: usize,
    value: String,
}

/// What the vault keeps for a held call.
#[derive(Deserialize)]
struct Sealed {
    cuts: Vec<Cut>,
    #[serde(flatten)]
    seen: Seen,
}

/// What the person who decides was told about.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Seen {
    /// Of the kinds and secrets found, and of `state`.
    fingerprint: String,
    /// [`Outgoing::state`] when the call was held.
    pub state: Option<String>,
}

/// What the check found in one call. No `Debug`: it holds the secrets.
pub(crate) struct Found {
    pub hold: OutgoingHold,
    /// The arguments without the secrets.
    pub masked: Value,
    cuts: Vec<Cut>,
    /// To notice when something else would be sent than what was held.
    seen: Seen,
    /// The secrets, to keep them out of descriptions of the call.
    values: Vec<String>,
}

impl Found {
    pub(crate) fn sealed(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&serde_json::json!({
            "cuts": self.cuts,
            "fingerprint": self.seen.fingerprint,
            "state": self.seen.state,
        }))
    }

    /// `text` (a summary, possibly shortened) without the secrets, also
    /// without the beginning of one that was cut off.
    pub(crate) fn hide_in(&self, text: &str) -> String {
        aai_security::redact(&self.cut_from(text))
    }

    /// The same, but leaving everything else in `text` as it is.
    pub(crate) fn cut_from(&self, text: &str) -> String {
        let mut out = text.to_string();
        for word in self.values.iter().flat_map(|v| v.split_whitespace()) {
            // A shorter start (`ghp_`) says nothing yet.
            let Some(start) = word.get(..8) else { continue };
            let mut from = 0;
            while let Some(i) = out.get(from..).and_then(|t| t.find(start)) {
                let at = from + i;
                let same: usize = out[at..]
                    .chars()
                    .zip(word.chars())
                    .take_while(|(a, b)| a == b)
                    .map(|(a, _)| a.len_utf8())
                    .sum();
                out.replace_range(at..at + same, REDACTED);
                from = at + REDACTED.len();
            }
        }
        out
    }

    /// Every text in `value`, like [`Self::cut_from`].
    pub(crate) fn cut_from_value(&self, value: &mut Value) {
        match value {
            Value::String(s) => *s = self.cut_from(s),
            Value::Array(items) => items.iter_mut().for_each(|v| self.cut_from_value(v)),
            Value::Object(map) => map.values_mut().for_each(|v| self.cut_from_value(v)),
            _ => {}
        }
    }

    /// Whether a person approved exactly these secrets, in this state.
    pub(crate) fn same_as(&self, approved: &Seen) -> bool {
        self.seen.fingerprint == approved.fingerprint
    }
}

/// The exact arguments of a held call, and what the person was told about.
pub(crate) fn restore(masked: &Value, sealed: &str) -> Result<(Value, Seen), String> {
    let sealed: Sealed = serde_json::from_str(sealed).map_err(|_| "it is damaged".to_string())?;
    let mut args = masked.clone();
    // Backwards, so that earlier positions stay right.
    for cut in sealed.cuts.iter().rev() {
        let Some(Value::String(text)) = args.pointer_mut(&cut.text) else {
            return Err("it does not fit the request".into());
        };
        let end = cut.at + REDACTED.len();
        if text.get(cut.at..end) != Some(REDACTED) {
            return Err("it does not fit the request".into());
        }
        text.replace_range(cut.at..end, &cut.value);
    }
    Ok((args, sealed.seen))
}

/// One text of the arguments.
struct Leaf {
    /// JSON pointer to it.
    pointer: String,
    /// The field it stands in.
    name: String,
    text: String,
    /// Where it begins in the whole that is checked.
    start: usize,
}

fn leaves_of(value: &Value, name: &str, at: &str, whole: &mut String, out: &mut Vec<Leaf>) {
    match value {
        Value::String(s) => {
            out.push(Leaf {
                pointer: at.to_string(),
                name: name.to_string(),
                text: s.clone(),
                start: whole.len(),
            });
            whole.push_str(s);
            whole.push(FIELD_BREAK);
        }
        Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                leaves_of(v, name, &format!("{at}/{i}"), whole, out);
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                let step = k.replace('~', "~0").replace('/', "~1");
                leaves_of(v, k, &format!("{at}/{step}"), whole, out);
            }
        }
        _ => {}
    }
}

/// Every field name, one per line.
fn names_of(value: &Value, out: &mut String) {
    match value {
        Value::Array(items) => items.iter().for_each(|v| names_of(v, out)),
        Value::Object(map) => {
            for (k, v) in map {
                out.push_str(k);
                out.push('\n');
                names_of(v, out);
            }
        }
        _ => {}
    }
}

/// The kinds and values found so far.
#[derive(Default)]
struct Tally {
    kinds: Vec<String>,
    values: Vec<String>,
    hash: Sha256,
}

impl Tally {
    fn note(&mut self, kind: &str, value: &str) {
        if !self.kinds.iter().any(|k| k == kind) {
            self.kinds.push(kind.to_string());
        }
        self.hash.update(kind.as_bytes());
        self.hash.update([0]);
        self.hash.update(value.as_bytes());
        self.hash.update([0]);
        // A secret cut over two fields is described by its two pieces.
        self.values.extend(
            value
                .split(FIELD_BREAK)
                .filter(|v| !v.is_empty())
                .map(String::from),
        );
    }
}

/// Look for credentials in everything a call would send. `None`: nothing
/// found. Pure computation; run it off the async threads.
pub(crate) fn check(args: &Value, out: Outgoing, known: &KnownSecrets) -> Option<Found> {
    // All texts at once, so that a secret cut over two fields is seen.
    let mut whole = String::new();
    let mut leaves = Vec::new();
    leaves_of(args, "", "", &mut whole, &mut leaves);
    let mut found: Vec<Finding> = find_outgoing_secrets(&whole, known);
    for leaf in &leaves {
        let start = leaf.start + leaf.text.len() - leaf.text.trim_start().len();
        let end = leaf.start + leaf.text.trim_end().len();
        if is_named_secret(&leaf.name, &leaf.text)
            && !found.iter().any(|f| f.start < end && start < f.end)
        {
            found.push(Finding {
                kind: "named_value",
                confidence: aai_security::Confidence::Medium,
                start,
                end,
            });
        }
    }
    found.sort_by_key(|f| f.start);

    let mut tally = Tally::default();
    for f in &found {
        tally.note(f.kind, &whole[f.start..f.end]);
    }
    let mut names = String::new();
    names_of(args, &mut names);
    let in_names = find_outgoing_secrets(&names, known);
    for f in &in_names {
        tally.note(f.kind, &names[f.start..f.end]);
    }
    for text in &out.texts {
        for f in find_outgoing_secrets(text, known) {
            tally.note(f.kind, &text[f.start..f.end]);
        }
    }
    for text in &out.exempt {
        for f in find_outgoing_secrets(text, known) {
            if f.kind == STORED_CREDENTIAL {
                tally.note(f.kind, &text[f.start..f.end]);
            }
        }
    }
    for kind in &out.kinds {
        tally.note(kind, "");
    }
    if out.incomplete {
        tally.note(CHECK_INCOMPLETE, "");
    }
    if tally.kinds.is_empty() {
        return None;
    }

    let (masked, cuts) = if in_names.is_empty() {
        mask(args, &leaves, &found)
    } else {
        // A field name cannot be cut out and put back, so nothing of the
        // call is stored. It can only be refused: `restore` gives back an
        // empty object, which does not match the digest.
        (Value::Object(serde_json::Map::new()), Vec::new())
    };
    // Kinds that carry no value (a rule of the repository, content that could
    // not be read) say nothing about what was found: the state does.
    tally.hash.update(out.state.as_deref().unwrap_or_default());
    let digest = tally.hash.finalize();
    let mut found = Found {
        hold: OutgoingHold {
            kinds: tally.kinds,
            destination: None,
        },
        masked,
        cuts,
        seen: Seen {
            fingerprint: digest.iter().map(|b| format!("{b:02x}")).collect(),
            state: out.state,
        },
        values: tally.values,
    };
    // Where it goes can itself hold the secret: a host name, a path.
    found.hold.destination = out.destination.map(|d| found.hide_in(&d));
    Some(found)
}

/// The arguments with [`REDACTED`] in place of every finding, and the pieces.
fn mask(args: &Value, leaves: &[Leaf], found: &[Finding]) -> (Value, Vec<Cut>) {
    let mut masked = args.clone();
    let mut cuts = Vec::new();
    for leaf in leaves {
        let end = leaf.start + leaf.text.len();
        let mut shown = String::new();
        let mut from = 0;
        for f in found {
            if f.start >= end || f.end <= leaf.start {
                continue;
            }
            // Findings can overlap; what an earlier one took is gone.
            let a = f.start.max(leaf.start).saturating_sub(leaf.start).max(from);
            let b = f.end.min(end) - leaf.start;
            if a >= b {
                continue;
            }
            shown.push_str(&leaf.text[from..a]);
            cuts.push(Cut {
                text: leaf.pointer.clone(),
                at: shown.len(),
                value: leaf.text[a..b].to_string(),
            });
            shown.push_str(REDACTED);
            from = b;
        }
        if from == 0 {
            continue;
        }
        shown.push_str(&leaf.text[from..]);
        if let Some(slot) = masked.pointer_mut(&leaf.pointer) {
            *slot = Value::String(shown);
        }
    }
    (masked, cuts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn key() -> String {
        ["ghp_", "aB3dE5gH7jK9mN1pQ2rS4tU6vW8xY0zC1dEf"].concat()
    }

    fn found(args: &Value) -> Found {
        check(args, Outgoing::default(), &KnownSecrets::default()).expect("a finding")
    }

    #[test]
    fn a_held_call_is_masked_and_restored_exactly() {
        let key = key();
        let args = json!({
            "body": format!("é one {key} two {key} three"),
            "list": ["plain", {"a/b": format!("x {key}")}],
            "count": 3,
        });
        let f = found(&args);
        assert_eq!(f.hold.kinds, ["github_token"]);
        assert!(!f.masked.to_string().contains("ghp_"), "{}", f.masked);
        assert_eq!(f.masked["body"], "é one [redacted] two [redacted] three");
        let (back, print) = restore(&f.masked, &f.sealed().unwrap()).unwrap();
        assert_eq!(back, args);
        assert!(f.same_as(&print));
        assert!(restore(&json!({}), &f.sealed().unwrap()).is_err());
    }

    #[test]
    fn a_secret_cut_over_two_fields_is_found_and_hidden_in_both() {
        let key = key();
        let args = json!({"a": &key[..15], "b": &key[15..]});
        let f = found(&args);
        assert!(!f.masked.to_string().contains(&key[5..12]), "{}", f.masked);
        assert!(!f.masked.to_string().contains(&key[20..30]), "{}", f.masked);
        assert_eq!(restore(&f.masked, &f.sealed().unwrap()).unwrap().0, args);
    }

    #[test]
    fn descriptions_lose_the_secret_even_when_it_was_shortened() {
        let key = key();
        let f = found(&json!({"m": key}));
        let shown = f.hide_in(&format!("commit: use {}…", &key[..20]));
        assert_eq!(shown, "commit: use [redacted]…");
    }

    #[test]
    fn field_names_values_and_extra_content_count() {
        let f = found(&json!({"api_key": "kT9vQ2mZx7Lp4W"}));
        assert_eq!(f.masked["api_key"], REDACTED);

        let mut named = serde_json::Map::new();
        named.insert(key(), json!(1));
        assert_eq!(found(&Value::Object(named)).masked, json!({}));

        let out = Outgoing {
            destination: Some("github.com/acme/app".into()),
            texts: vec![format!("+ token = {}", key())],
            ..Outgoing::default()
        };
        let f = check(&json!({}), out, &KnownSecrets::default()).unwrap();
        assert!(f.hold.sentence().contains("github token"));
        assert!(f.hold.sentence().ends_with("to github.com/acme/app"));

        let out = Outgoing {
            incomplete: true,
            ..Outgoing::default()
        };
        let f = check(&json!({}), out, &KnownSecrets::default()).unwrap();
        assert_eq!(f.hold.kinds, [CHECK_INCOMPLETE]);

        let plain = json!({"q": "rust news", "url": "https://example.com/a?page=2"});
        assert!(check(&plain, Outgoing::default(), &KnownSecrets::default()).is_none());
    }
}
