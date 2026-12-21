//! Finding who is meant by a name typed on Discord. Never a guess: two
//! matches are a question back.

/// Somebody or something that can be named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Named<T> {
    pub id: T,
    pub name: String,
    /// The company of an employee, to tell two people of one name apart.
    pub company: Option<String>,
}

impl<T> Named<T> {
    fn forms(&self) -> Vec<String> {
        let mut forms = vec![self.name.clone()];
        if let Some(c) = &self.company {
            forms.push(format!("{} in {c}", self.name));
        }
        forms
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Match<T> {
    None,
    One(T),
    Several,
}

/// What follows `name` at the start of `text`, ignoring case, when it ends
/// there as a whole word.
fn after_name<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = text;
    for want in name.trim().chars() {
        let c = rest.chars().next()?;
        if !c.to_lowercase().eq(want.to_lowercase()) {
            return None;
        }
        rest = &rest[c.len_utf8()..];
    }
    let ends = rest.chars().next().is_none_or(|c| !c.is_alphanumeric());
    (ends && !name.trim().is_empty()).then_some(rest)
}

/// Who `text` starts with, and the rest. The longest name counts, so "Ada
/// Byron" is not taken for "Ada".
pub(super) fn leading<'a, T: Copy + PartialEq>(
    text: &'a str,
    among: &[Named<T>],
) -> (Match<T>, &'a str) {
    let mut shortest_rest = text.len();
    let mut found: Vec<T> = Vec::new();
    for n in among {
        for form in n.forms() {
            let Some(rest) = after_name(text, &form) else {
                continue;
            };
            if found.is_empty() || rest.len() < shortest_rest {
                shortest_rest = rest.len();
                found = vec![n.id];
            } else if rest.len() == shortest_rest && !found.contains(&n.id) {
                found.push(n.id);
            }
        }
    }
    match found.as_slice() {
        [] => (Match::None, text),
        [one] => (
            Match::One(*one),
            text[text.len() - shortest_rest..]
                .trim_start_matches([':', ',', ' ', '\n'])
                .trim(),
        ),
        _ => (Match::Several, text),
    }
}

/// `text` is a name and nothing else.
pub(super) fn exactly<T: Copy + PartialEq>(text: &str, among: &[Named<T>]) -> Match<T> {
    match leading(text.trim(), among) {
        (Match::One(id), "") => Match::One(id),
        (Match::Several, _) => Match::Several,
        _ => Match::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn people() -> Vec<Named<u8>> {
        let n = |id, name: &str, company: &str| Named {
            id,
            name: name.into(),
            company: Some(company.into()),
        };
        vec![
            n(1, "Ada", "Studio"),
            n(2, "Ada Byron", "Studio"),
            n(3, "Łucja", "Studio"),
            n(4, "Max", "Studio"),
            n(5, "Max", "Lab"),
        ]
    }

    #[test]
    fn the_longest_whole_name_counts() {
        let p = people();
        let who = |t| leading(t, &p);
        assert_eq!(who("ada: how are you?"), (Match::One(1), "how are you?"));
        assert_eq!(who("Ada Byron, hello"), (Match::One(2), "hello"));
        assert_eq!(who("łUCJA hej"), (Match::One(3), "hej"));
        assert_eq!(who("Adam hello").0, Match::None);
        assert_eq!(who("Max hello").0, Match::Several);
        assert_eq!(who("Max in Lab: hello"), (Match::One(5), "hello"));
    }

    #[test]
    fn exact_names() {
        let p = people();
        assert_eq!(exactly(" Ada ", &p), Match::One(1));
        assert_eq!(exactly("Ada please", &p), Match::None);
        assert_eq!(exactly("max", &p), Match::Several);
        assert_eq!(exactly("", &p), Match::None);
    }
}
