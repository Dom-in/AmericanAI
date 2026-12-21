//! Finding what does not belong in a shared text: keys, file paths, web and
//! mail addresses, machines, ids, long numbers and known names.
//!
//! Two results, and the owner sees both. What is recognised is replaced by a
//! visible notice and listed as *removed*. What only might be private (a file
//! name, a code, another form of a known name) stays and is listed as *kept*.
//! Between the two, an address or a path is rather removed. Nothing here can
//! recognise a name the installation does not know.

mod paths;
mod shapes;

use crate::scrub::{PATH_REMOVED, SECRET_REMOVED, looks_secret_strict, strip_secrets};
use serde::{Deserialize, Serialize};

pub const EMAIL_REMOVED: &str = "[e-mail removed]";
pub const LINK_REMOVED: &str = "[link removed]";
pub const ID_REMOVED: &str = "[id removed]";
pub const NUMBER_REMOVED: &str = "[number removed]";
pub const COMPANY_REMOVED: &str = "[company]";
pub const PERSON_REMOVED: &str = "[name]";
pub const PROJECT_REMOVED: &str = "[project]";

const NOTICES: &[&str] = &[
    SECRET_REMOVED,
    PATH_REMOVED,
    EMAIL_REMOVED,
    LINK_REMOVED,
    ID_REMOVED,
    NUMBER_REMOVED,
    COMPANY_REMOVED,
    PERSON_REMOVED,
    PROJECT_REMOVED,
];

/// Digits in a row (ignoring spaces, dashes, dots and brackets) from which a
/// number is taken for a phone, tax or account number.
const LONG_NUMBER_DIGITS: usize = 9;
/// Digits from which a number that stays is pointed out.
const DOUBTFUL_NUMBER_DIGITS: usize = 6;

/// What a removed or doubtful piece is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PieceKind {
    /// A key or password. Its text is never repeated, not even to the owner.
    Secret,
    Path,
    /// A web or network address, a host name or an IP address.
    Address,
    Email,
    Id,
    Number,
    Company,
    Person,
    Project,
    /// A file name without its folder.
    FileName,
    /// Letters and digits that may be a code, a machine or an account.
    Code,
}

/// One piece of the source text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    pub kind: PieceKind,
    /// As it was written; empty for a secret.
    pub text: String,
}

/// A cleaned text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Cleaned {
    pub text: String,
    pub removed: Vec<Piece>,
    pub kept: Vec<Piece>,
}

struct Name {
    text: String,
    kind: PieceKind,
    ignore_case: bool,
}

/// The names this installation knows, and words that are never private.
#[derive(Default)]
pub(super) struct Names {
    list: Vec<Name>,
    /// Dotted words that are no address, such as tool ids.
    words: Vec<String>,
}

impl Names {
    pub fn word(&mut self, word: &str) {
        self.words.push(word.to_lowercase());
    }

    fn is_word(&self, s: &str) -> bool {
        self.words.contains(&s.to_lowercase())
    }

    fn add(&mut self, text: &str, kind: PieceKind, ignore_case: bool) {
        let text = text.trim();
        if text.chars().count() >= 2 && !self.list.iter().any(|n| n.text == text) {
            self.list.push(Name {
                text: text.to_string(),
                kind,
                ignore_case,
            });
        }
    }

    pub fn project(&mut self, name: &str) {
        self.add(name, PieceKind::Project, false);
    }

    /// The full name, and the name without its legal form ("Acme Ltd").
    pub fn company(&mut self, name: &str) {
        self.add(name, PieceKind::Company, true);
        const FORMS: &[&str] = &[
            "ltd", "ltd.", "limited", "inc", "inc.", "llc", "gmbh", "ag", "ab", "sa", "s.a.",
            "plc", "corp", "corp.", "co", "co.", "company", "s.r.o.", "sarl", "bv", "b.v.",
        ];
        let words: Vec<&str> = name.split_whitespace().collect();
        let lower = name.to_lowercase();
        let polish = [" sp. z o.o.", " sp. z o. o.", " sp. k.", " sp. j."]
            .iter()
            .find(|f| lower.ends_with(*f));
        if let Some(form) = polish {
            let keep = name.chars().count() - form.chars().count();
            let short: String = name.chars().take(keep).collect();
            self.add(&short, PieceKind::Company, true);
        } else if let [rest @ .., last] = words.as_slice()
            && !rest.is_empty()
            && FORMS.contains(&last.to_lowercase().as_str())
        {
            let short = rest.join(" ");
            self.add(short.trim_end_matches(','), PieceKind::Company, true);
        }
    }

    /// The full name in any case, and each part of it as written: "Mark" is
    /// a person, "mark" is a word.
    pub fn person(&mut self, name: &str) {
        self.add(name, PieceKind::Person, true);
        for part in name.split_whitespace() {
            if part.chars().count() >= 3 && part.chars().next().is_some_and(char::is_uppercase) {
                self.add(part, PieceKind::Person, false);
            }
        }
    }

    pub fn longest_first(&mut self) {
        self.list
            .sort_by_key(|n| std::cmp::Reverse(n.text.chars().count()));
    }
}

/// Stands for a removed secret while words are read. Not alphanumeric, so
/// it separates the pieces of a word.
const SECRET_MARK: char = '\u{E000}';
const SECRET_MARK_STR: &str = "\u{E000}";

/// Clean one text.
pub(super) fn clean(text: &str, names: &Names) -> Cleaned {
    let (mut removed, mut kept) = (Vec::new(), Vec::new());
    let (text, secrets) = strip_secrets(text);
    if secrets > 0 {
        push_once(&mut removed, piece(PieceKind::Secret, ""));
    }
    // While words are read, a removed secret is one character, so an
    // address that held it (`acme.pl/find?token=...`) goes out whole and
    // nothing of the notice is left behind.
    let text = text
        .replace(SECRET_MARK, "\u{FFFD}")
        .replace(SECRET_REMOVED, SECRET_MARK_STR);
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let line = paths::remove(line, &mut removed, &mut kept);
        for part in line.split_inclusive(char::is_whitespace) {
            let word = part.trim_end_matches(char::is_whitespace);
            remove_word(word, names, &mut removed, &mut out);
            out.push_str(&part[word.len()..]);
        }
    }
    for p in removed.iter_mut().chain(kept.iter_mut()) {
        if p.text.contains(SECRET_MARK) {
            p.text = p.text.replace(SECRET_MARK, SECRET_REMOVED);
        }
    }
    let out = out.replace(SECRET_MARK, SECRET_REMOVED);
    let mut text = remove_numbers(&out, &mut removed);
    for n in &names.list {
        text = remove_name(&text, n, &mut removed);
    }
    find_doubtful(&text, names, &mut kept);
    Cleaned {
        text,
        removed,
        kept,
    }
}

fn piece(kind: PieceKind, text: impl Into<String>) -> Piece {
    Piece {
        kind,
        text: text.into(),
    }
}

fn push_once(list: &mut Vec<Piece>, p: Piece) {
    if !list.contains(&p) {
        list.push(p);
    }
}

fn notice(kind: PieceKind) -> &'static str {
    match kind {
        PieceKind::Secret => SECRET_REMOVED,
        PieceKind::Path | PieceKind::FileName => PATH_REMOVED,
        PieceKind::Address => LINK_REMOVED,
        PieceKind::Email => EMAIL_REMOVED,
        PieceKind::Id | PieceKind::Code => ID_REMOVED,
        PieceKind::Number => NUMBER_REMOVED,
        PieceKind::Company => COMPANY_REMOVED,
        PieceKind::Person => PERSON_REMOVED,
        PieceKind::Project => PROJECT_REMOVED,
    }
}

// --------------------------------------------------- addresses, ids, keys

/// Characters an address, a mail address or a key can consist of. Anything
/// else separates two pieces of one word.
fn separates(c: char) -> bool {
    !(c.is_alphanumeric()
        || matches!(
            c,
            '.' | '_' | '-' | ':' | '/' | '@' | '?' | '#' | '%' | '&' | '+' | '~' | '\\' | '$'
        ))
}

/// Links, mail addresses, hosts, IP addresses, ids and what looks like a key
/// without a known format, in one word.
fn remove_word(word: &str, names: &Names, removed: &mut Vec<Piece>, out: &mut String) {
    let lower = word.to_lowercase();
    // A whole link goes with everything attached to it.
    if lower.contains("://") || lower.contains("www.") || shapes::is_ipv6(word) {
        let (link, tail) = split_tail(word);
        push_once(removed, piece(PieceKind::Address, link));
        out.push_str(LINK_REMOVED);
        out.push_str(tail);
        return;
    }
    let mut pos = 0;
    for part in word.split_inclusive(separates) {
        let core = part.trim_end_matches(separates);
        let body = core.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '/');
        let Some(kind) = classify(body, names) else {
            out.push_str(part);
            pos += part.len();
            continue;
        };
        out.push_str(notice(kind));
        // What follows a path or a question mark belongs to the address:
        // `orders.acme.example/find?customer=Nowak`.
        if kind == PieceKind::Address && body.contains(['/', '?']) {
            let (link, tail) = split_tail(&word[pos..]);
            push_once(removed, piece(kind, link));
            out.push_str(tail);
            return;
        }
        let text = if kind == PieceKind::Secret { "" } else { body };
        push_once(removed, piece(kind, text));
        out.push_str(&part[body.len()..]);
        pos += part.len();
    }
}

/// A word without the punctuation that closes the sentence after it:
/// `acme.pl/admin,` is the address `acme.pl/admin` and a comma.
fn split_tail(word: &str) -> (&str, &str) {
    let closes = |c: char| {
        matches!(
            c,
            '.' | ',' | ';' | '!' | '?' | ')' | ']' | '}' | '>' | '\'' | '"'
        )
    };
    let mut end = word.trim_end_matches(closes).len();
    // `[2001:db8::1]` keeps its closing bracket.
    if word[..end].contains('[') && !word[..end].contains(']') && word[end..].starts_with(']') {
        end += 1;
    }
    word.split_at(end)
}

fn classify(s: &str, names: &Names) -> Option<PieceKind> {
    if shapes::is_ipv6(s) {
        return Some(PieceKind::Address);
    }
    let s = s.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '@');
    if s.is_empty() || s.split('/').all(|p| names.is_word(p)) {
        return None;
    }
    if s.split('/').any(shapes::is_mail) {
        return Some(PieceKind::Email);
    }
    if shapes::has_ipv4(s)
        || shapes::is_host(s)
        // Also behind a label or between other marks: `Panel:crm.acme.example`.
        || s.split(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '-' | '_')))
            .any(|p| !names.is_word(p) && shapes::is_host(p))
    {
        return Some(PieceKind::Address);
    }
    let core = s.trim_matches(|c: char| !c.is_alphanumeric());
    if core
        .split(|c: char| !(c.is_ascii_hexdigit() || c == '-'))
        .any(|p| p.len() >= 32 && uuid::Uuid::parse_str(p).is_ok())
        || shapes::is_mac(core)
    {
        return Some(PieceKind::Id);
    }
    looks_secret_strict(core).then_some(PieceKind::Secret)
}

// ------------------------------------------------------- numbers and names

/// Phone, tax and account numbers: a run of digits that may be broken up by
/// single spaces, dashes, dots or brackets.
fn remove_numbers(text: &str, removed: &mut Vec<Piece>) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let starts = chars[i].is_ascii_digit()
            || (chars[i] == '+' && chars.get(i + 1).is_some_and(char::is_ascii_digit));
        if !starts {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let (digits, end) = number_at(&chars, i);
        let number: String = chars[i..end].iter().collect();
        if digits >= LONG_NUMBER_DIGITS {
            out.push_str(NUMBER_REMOVED);
            push_once(removed, piece(PieceKind::Number, number));
        } else {
            out.push_str(&number);
        }
        i = end;
    }
    out
}

/// How many digits the number at `i` has, and where it ends.
fn number_at(chars: &[char], i: usize) -> (usize, usize) {
    let (mut digits, mut end, mut j, mut gap) = (0, i, i, 0);
    while j < chars.len() && gap <= 2 {
        if chars[j].is_ascii_digit() {
            digits += 1;
            gap = 0;
            end = j + 1;
        } else if matches!(chars[j], ' ' | '-' | '.' | '(' | ')' | '/' | '+') {
            gap += 1;
        } else {
            break;
        }
        j += 1;
    }
    (digits, end)
}

/// Replace whole-word occurrences of a name.
fn remove_name(text: &str, name: &Name, removed: &mut Vec<Piece>) -> String {
    let chars: Vec<char> = text.chars().collect();
    let want: Vec<char> = name.text.chars().collect();
    let same =
        |a: char, b: char| a == b || (name.ignore_case && a.to_lowercase().eq(b.to_lowercase()));
    let word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric());
    let (mut out, mut i) = (String::with_capacity(text.len()), 0);
    while i < chars.len() {
        let end = i + want.len();
        let found = end <= chars.len()
            && chars[i..end].iter().zip(&want).all(|(a, b)| same(*a, *b))
            && !(i > 0 && word(chars.get(i - 1)) && word(want.first()))
            && !(word(chars.get(end)) && word(want.last()));
        if found {
            let written: String = chars[i..end].iter().collect();
            push_once(removed, piece(name.kind, written));
            out.push_str(notice(name.kind));
            i = end;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

// ---------------------------------------------------------------- doubtful

/// Point out what stays although it may be private.
fn find_doubtful(text: &str, names: &Names, kept: &mut Vec<Piece>) {
    let mut text = text.to_string();
    for n in NOTICES {
        text = text.replace(n, " ; ");
    }
    for part in text.split(|c: char| c.is_whitespace() || separates(c)) {
        let part = part.trim_matches(|c: char| !c.is_alphanumeric() && c != '@');
        if let Some(kind) = doubtful(part, names) {
            push_once(kept, piece(kind, part));
        }
    }
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let (digits, end) = number_at(&chars, i);
        let number: String = chars[i..end].iter().collect();
        if digits >= DOUBTFUL_NUMBER_DIGITS && !is_date(&number) {
            push_once(kept, piece(PieceKind::Number, number));
        }
        i = end;
    }
}

/// `2024-2025`, `2026-12-20` and `20.12.2026` are ordinary numbers.
fn is_date(s: &str) -> bool {
    let parts: Vec<&str> = s.split(['-', '.', '/', ' ']).collect();
    let year = |p: &str| p.len() == 4 && (p.starts_with("19") || p.starts_with("20"));
    match parts.as_slice() {
        [a, b] => year(a) && year(b),
        [a, b, c] => b.len() <= 2 && (year(a) && c.len() <= 2 || year(c) && a.len() <= 2),
        _ => false,
    }
}

fn doubtful(s: &str, names: &Names) -> Option<PieceKind> {
    if s.is_empty() || s.split('/').all(|p| names.is_word(p)) {
        return None;
    }
    // An account name on some service.
    if s.starts_with('@') && s.chars().count() > 2 {
        return Some(PieceKind::Email);
    }
    if let Some(kind) = near_name(s, names) {
        return Some(kind);
    }
    if shapes::is_file_name(s) {
        return Some(PieceKind::FileName);
    }
    if shapes::may_be_host(s) {
        return Some(PieceKind::Address);
    }
    // SRV-ACME-01, INV-2026-17, acme-db01, dom_adm7
    let letters = s.chars().filter(|c| c.is_alphabetic()).count();
    let digits = s.chars().filter(char::is_ascii_digit).count();
    let mixed = s
        .split(['-', '_', '/', '#'])
        .any(|p| p.chars().any(char::is_alphabetic) && p.chars().any(|c: char| c.is_ascii_digit()));
    let code = letters >= 2
        && digits >= 1
        && letters + digits >= 6
        && s.contains(['-', '_', '/', '#'])
        && (mixed || s.contains('_') || s.chars().any(char::is_uppercase));
    code.then_some(PieceKind::Code)
}

/// Part of a company's or project's name ("Bluebird" of "Bluebird Bakery
/// Ltd"), or another form of a person's ("Tomaszowi", "Kowalskiego").
fn near_name(s: &str, names: &Names) -> Option<PieceKind> {
    let lower = s.to_lowercase();
    let capital = s.chars().next().is_some_and(char::is_uppercase);
    for n in &names.list {
        for word in n.text.split_whitespace() {
            let known = word.to_lowercase();
            let len = known.chars().count();
            if len < 4 {
                // "ABB" of "ABB Polska": only exactly as written.
                if len >= 2 && n.kind == PieceKind::Company && s == word && capital {
                    return Some(n.kind);
                }
                continue;
            }
            let pairs = known.chars().zip(lower.chars());
            let shared = pairs.take_while(|(a, b)| a == b).count();
            let near = capital && shared >= (len - 1).max(4) && lower.chars().count() <= len + 4;
            if near || lower == known && n.kind != PieceKind::Person {
                return Some(n.kind);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;
