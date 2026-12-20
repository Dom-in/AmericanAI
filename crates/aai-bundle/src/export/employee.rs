//! One employee's job as a shareable template: what the job is, without who
//! does it or where.
//!
//! Only the job definition is read (title, instructions, responsibilities,
//! skills, tool ids, model class). Memory, conversations, tasks, the
//! employee's name, style, model choice, accounts and spending limits are
//! not part of the result. What the owner typed into the kept fields may
//! still name people or the company, so every text goes through
//! [`clean_text`] and then a stricter pass: links, e-mail addresses, ids,
//! long numbers and the names the installation knows are replaced by visible
//! notices. Names it does not know (a customer mentioned in passing) cannot
//! be recognised: the owner reads the result before saving it.

use crate::error::BundleResult;
use crate::model::ProficiencyDef;
use crate::scrub::{PATH_REMOVED, SECRET_REMOVED, clean_text, looks_secret_strict};
use crate::services::BundleServices;
use aai_core::id::EmployeeId;
use aai_org::Employee;

pub const EMAIL_REMOVED: &str = "[e-mail removed]";
pub const LINK_REMOVED: &str = "[link removed]";
pub const ID_REMOVED: &str = "[id removed]";
pub const NUMBER_REMOVED: &str = "[number removed]";
pub const COMPANY_REMOVED: &str = "[company]";
pub const PERSON_REMOVED: &str = "[name]";
pub const PROJECT_REMOVED: &str = "[project]";

/// Digits in a row (ignoring spaces, dashes, dots and brackets) from which a
/// number is taken for a phone, tax or account number.
const LONG_NUMBER_DIGITS: usize = 9;

/// Names of the source installation that aai-bundle cannot look up itself.
#[derive(Debug, Clone, Default)]
pub struct KnownNames {
    /// People who use the app.
    pub people: Vec<String>,
    pub projects: Vec<String>,
}

/// The job of one employee, scrubbed.
#[derive(Debug, Clone, PartialEq)]
pub struct EmployeeTemplate {
    pub title: String,
    /// The standing instructions (`Employee::description`).
    pub instructions: String,
    pub duties: Vec<String>,
    pub skills: Vec<ProficiencyDef>,
    pub tools: Vec<String>,
    /// `ModelPolicy::preferred_tier`, a class and never a model.
    pub preferred_tier: u8,
    pub needs_vision: bool,
    /// What was removed and from where, for the owner to read before sharing.
    pub notes: Vec<String>,
}

impl BundleServices {
    /// The employee's job without anything that belongs to this company.
    pub async fn employee_template(
        &self,
        id: EmployeeId,
        known: &KnownNames,
    ) -> BundleResult<EmployeeTemplate> {
        let employee = self.org.get_employee(id).await?;
        let mut names = Names::default();
        for c in self.org.list_companies().await? {
            names.company(&c.name);
            // Retired people too: the text may still mention them.
            for e in self.org.list_employees(c.id, true).await? {
                names.person(&e.name);
            }
        }
        for p in &known.people {
            names.person(p);
        }
        for p in &known.projects {
            names.add(p, PROJECT_REMOVED, false);
        }
        Ok(template(&employee, names))
    }
}

fn template(e: &Employee, mut names: Names) -> EmployeeTemplate {
    names.longest_first();
    let mut notes = Vec::new();
    let mut clean = |what: &str, text: &str| {
        let (out, removed) = scrub(text, &names);
        if !removed.is_empty() {
            notes.push(format!("{what}: {} removed", removed.join(", ")));
        }
        out
    };
    let p = &e.profile;
    EmployeeTemplate {
        title: clean("title", &e.title),
        instructions: clean("instructions", &e.description),
        duties: p
            .responsibilities
            .iter()
            .map(|r| clean("duties", r))
            .collect(),
        skills: p
            .skills
            .iter()
            .map(|s| ProficiencyDef {
                name: clean("skills", &s.name),
                level: s.level,
            })
            .collect(),
        tools: p.tool_permissions.clone(),
        preferred_tier: p.model_policy.preferred_tier,
        needs_vision: p.model_policy.requires_vision,
        notes,
    }
}

struct Name {
    text: String,
    notice: &'static str,
    ignore_case: bool,
}

#[derive(Default)]
struct Names(Vec<Name>);

impl Names {
    fn add(&mut self, text: &str, notice: &'static str, ignore_case: bool) {
        let text = text.trim();
        if text.chars().count() >= 2 && !self.0.iter().any(|n| n.text == text) {
            self.0.push(Name {
                text: text.to_string(),
                notice,
                ignore_case,
            });
        }
    }

    /// The full name, and the name without its legal form ("Acme Ltd").
    fn company(&mut self, name: &str) {
        self.add(name, COMPANY_REMOVED, true);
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
            self.add(
                &name.chars().take(keep).collect::<String>(),
                COMPANY_REMOVED,
                true,
            );
        } else if let [rest @ .., last] = words.as_slice()
            && !rest.is_empty()
            && FORMS.contains(&last.to_lowercase().as_str())
        {
            self.add(rest.join(" ").trim_end_matches(','), COMPANY_REMOVED, true);
        }
    }

    /// The full name in any case, and each part of it as written: "Mark" is
    /// a person, "mark" is a word.
    fn person(&mut self, name: &str) {
        self.add(name, PERSON_REMOVED, true);
        for part in name.split_whitespace() {
            if part.chars().count() >= 3 && part.chars().next().is_some_and(char::is_uppercase) {
                self.add(part, PERSON_REMOVED, false);
            }
        }
    }

    fn longest_first(&mut self) {
        self.0
            .sort_by_key(|n| std::cmp::Reverse(n.text.chars().count()));
    }
}

/// Clean one text. Returns it with the kinds of things removed.
fn scrub(text: &str, names: &Names) -> (String, Vec<&'static str>) {
    let mut removed = Vec::new();
    let (text, _) = clean_text(text);
    if text.contains(SECRET_REMOVED) {
        removed.push("secret");
    }
    if text.contains(PATH_REMOVED) {
        removed.push("local path");
    }
    let text = scrub_tokens(&text, &mut removed);
    let mut text = scrub_numbers(&text, &mut removed);
    for n in &names.0 {
        let (next, hit) = replace_name(&text, n);
        if hit {
            text = next;
            push_once(
                &mut removed,
                match n.notice {
                    COMPANY_REMOVED => "company name",
                    PROJECT_REMOVED => "project name",
                    _ => "person's name",
                },
            );
        }
    }
    (text, removed)
}

fn push_once(list: &mut Vec<&'static str>, what: &'static str) {
    if !list.contains(&what) {
        list.push(what);
    }
}

/// Word by word: links, e-mail addresses, ids, what is left of a path with
/// spaces in it, and tokens that look like a key without a known format.
fn scrub_tokens(text: &str, removed: &mut Vec<&'static str>) -> String {
    let mut out = String::with_capacity(text.len());
    for piece in text.split_inclusive(char::is_whitespace) {
        let token = piece.trim_end_matches(char::is_whitespace);
        let hit = classify(token);
        match hit {
            Some((notice, what)) => {
                out.push_str(notice);
                push_once(removed, what);
            }
            None => out.push_str(token),
        }
        out.push_str(&piece[token.len()..]);
    }
    out
}

fn classify(token: &str) -> Option<(&'static str, &'static str)> {
    let lower = token.to_lowercase();
    if lower.contains("://") || lower.contains("www.") {
        return Some((LINK_REMOVED, "link"));
    }
    if let Some((user, host)) = token.split_once('@')
        && user.chars().last().is_some_and(char::is_alphanumeric)
        && host.contains('.')
    {
        return Some((EMAIL_REMOVED, "e-mail address"));
    }
    // "C:\Users\Ada Smith\work" arrives in two halves.
    if token.contains('\\') {
        return Some((PATH_REMOVED, "local path"));
    }
    let core = token.trim_matches(|c: char| !c.is_alphanumeric());
    if core
        .split(|c: char| !(c.is_ascii_hexdigit() || c == '-'))
        .any(|p| p.len() >= 32 && uuid::Uuid::parse_str(p).is_ok())
    {
        return Some((ID_REMOVED, "id"));
    }
    if looks_secret_strict(core) {
        return Some((SECRET_REMOVED, "secret"));
    }
    None
}

/// Phone, tax and account numbers: a run of digits that may be broken up by
/// single spaces, dashes, dots or brackets.
fn scrub_numbers(text: &str, removed: &mut Vec<&'static str>) -> String {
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
        if digits >= LONG_NUMBER_DIGITS {
            out.push_str(NUMBER_REMOVED);
            push_once(removed, "long number");
        } else {
            out.extend(&chars[i..end]);
        }
        i = end;
    }
    out
}

/// Replace whole-word occurrences of a name.
fn replace_name(text: &str, name: &Name) -> (String, bool) {
    let chars: Vec<char> = text.chars().collect();
    let want: Vec<char> = name.text.chars().collect();
    let same =
        |a: char, b: char| a == b || (name.ignore_case && a.to_lowercase().eq(b.to_lowercase()));
    let word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric());
    let (mut out, mut hit, mut i) = (String::with_capacity(text.len()), false, 0);
    while i < chars.len() {
        let end = i + want.len();
        let found = end <= chars.len()
            && chars[i..end].iter().zip(&want).all(|(a, b)| same(*a, *b))
            && !(i > 0 && word(chars.get(i - 1)) && word(want.first()))
            && !(word(chars.get(end)) && word(want.last()));
        if found {
            out.push_str(name.notice);
            hit = true;
            i = end;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    (out, hit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Names {
        let mut n = Names::default();
        n.company("Acme Foods Ltd");
        n.company("Żabka Testowa Sp. z o.o.");
        n.person("Mark Nowak");
        n.add("Falcon", PROJECT_REMOVED, false);
        n.longest_first();
        n
    }

    #[test]
    fn names_go_as_whole_words_only() {
        let (t, removed) = scrub(
            "ACME FOODS LTD and Acme Foods' site; ask Mark or mark nowak, then mark it done. Falcon, not falconry. żabka testowa.",
            &names(),
        );
        assert_eq!(
            t,
            "[company] and [company]' site; ask [name] or [name], then mark it done. [project], not falconry. [company]."
        );
        assert_eq!(
            removed,
            vec!["company name", "person's name", "project name"]
        );
    }

    #[test]
    fn contacts_ids_links_and_keys_go() {
        let (t, _) = scrub(
            "Write to (ada@acme.example), see https://intra.acme.example/x?t=1 or www.acme.example. \
             Task 6f9619ff-8b86-4d01-b42d-00cf4fc964ff. Call +48 601-234-567. Key x9Fq2LmZ7pR4tW8yK3vB \
             in C:\\Users\\Ada Smith\\notes.txt",
            &Names::default(),
        );
        for gone in [
            "ada@",
            "acme",
            "6f9619ff",
            "601",
            "x9Fq2",
            "Smith",
            "notes.txt",
            "Users",
        ] {
            assert!(!t.contains(gone), "{gone}: {t}");
        }
    }

    #[test]
    fn ordinary_job_text_is_left_alone() {
        let text = "Review each change within 24 hours.\n- Keep 100% of tests passing (2024-2025).\n- Use the 3-step check, v1.2.3.";
        assert_eq!(scrub(text, &names()), (text.to_string(), Vec::new()));
    }
}
