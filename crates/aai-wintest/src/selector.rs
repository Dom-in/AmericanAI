//! A small selector language for UI elements.
//!
//! ```text
//! selector := step ( '>' step )*            '>' means "descendant of"
//! step     := [Type | '*'] ['#' automation-id] ( '[' attr op value ']' )* [':nth(' n ')']
//! attr     := name | id | class | type | value
//! op       := '='  exact      '*='  contains (case-insensitive)      '^='  starts with
//! ```
//!
//! Examples: `#101`, `Button[name="Copy"]`, `Window > Edit:nth(2)`,
//! `*[name*="save"]`, `CheckBox[class=Button]`.
//!
//! Matching is pure (it runs over a flattened snapshot of the tree), so the
//! language is tested without any window.

use crate::error::{Result, WinTestError};
use crate::uia::UiElement;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attr {
    Name,
    Id,
    Class,
    Type,
    Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Equals,
    Contains,
    StartsWith,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Condition {
    attr: Attr,
    op: Op,
    value: String,
}

impl Condition {
    fn matches(&self, e: &UiElement) -> bool {
        let actual: &str = match self.attr {
            Attr::Name => &e.name,
            Attr::Id => &e.automation_id,
            Attr::Class => &e.class_name,
            Attr::Type => &e.control_type,
            Attr::Value => e.value.as_deref().unwrap_or(""),
        };
        match (self.op, self.attr) {
            // Control type and class names are identifiers: compare without case.
            (Op::Equals, Attr::Type | Attr::Class) => actual.eq_ignore_ascii_case(&self.value),
            (Op::Equals, _) => actual == self.value,
            (Op::Contains, _) => actual.to_lowercase().contains(&self.value.to_lowercase()),
            (Op::StartsWith, _) => actual.starts_with(&self.value),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Step {
    conditions: Vec<Condition>,
    /// 1-based position among the step's matches, in document order.
    nth: Option<usize>,
}

/// A parsed selector. Serialises as its source string.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Selector {
    source: String,
    steps: Vec<Step>,
}

impl fmt::Display for Selector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.source)
    }
}

impl From<Selector> for String {
    fn from(s: Selector) -> Self {
        s.source
    }
}

impl TryFrom<String> for Selector {
    type Error = WinTestError;
    fn try_from(s: String) -> Result<Self> {
        Selector::parse(&s)
    }
}

impl std::str::FromStr for Selector {
    type Err = WinTestError;
    fn from_str(s: &str) -> Result<Self> {
        Selector::parse(s)
    }
}

struct Parser<'a> {
    source: &'a str,
    chars: std::iter::Peekable<std::str::Chars<'a>>,
}

impl Parser<'_> {
    fn fail<T>(&self, reason: impl Into<String>) -> Result<T> {
        Err(WinTestError::InvalidSelector {
            selector: self.source.to_string(),
            reason: reason.into(),
        })
    }

    fn skip_ws(&mut self) {
        while self.chars.next_if(|c| c.is_whitespace()).is_some() {}
    }

    fn take_while(&mut self, keep: impl Fn(char) -> bool) -> String {
        let mut out = String::new();
        while let Some(c) = self.chars.next_if(|c| keep(*c)) {
            out.push(c);
        }
        out
    }

    fn expect(&mut self, want: char) -> Result<()> {
        match self.chars.next() {
            Some(c) if c == want => Ok(()),
            Some(c) => self.fail(format!("expected {want:?}, found {c:?}")),
            None => self.fail(format!("expected {want:?}, found end of selector")),
        }
    }

    fn step(&mut self) -> Result<Step> {
        let mut step = Step::default();
        let mut anything = false;
        self.skip_ws();
        if self.chars.next_if_eq(&'*').is_some() {
            anything = true;
        } else {
            let ty = self.take_while(|c| c.is_alphanumeric());
            if !ty.is_empty() {
                step.conditions.push(Condition {
                    attr: Attr::Type,
                    op: Op::Equals,
                    value: ty,
                });
                anything = true;
            }
        }
        loop {
            match self.chars.peek().copied() {
                Some('#') => {
                    self.chars.next();
                    let id = self
                        .take_while(|c| !c.is_whitespace() && !matches!(c, '[' | ':' | '>' | '#'));
                    if id.is_empty() {
                        return self.fail("'#' must be followed by an automation id");
                    }
                    step.conditions.push(Condition {
                        attr: Attr::Id,
                        op: Op::Equals,
                        value: id,
                    });
                }
                Some('[') => {
                    self.chars.next();
                    step.conditions.push(self.condition()?);
                }
                Some(':') => {
                    self.chars.next();
                    let word = self.take_while(|c| c.is_alphabetic());
                    if word != "nth" {
                        return self.fail(format!(
                            "unknown modifier ':{word}' (only :nth(n) is supported)"
                        ));
                    }
                    self.expect('(')?;
                    let digits = self.take_while(|c| c.is_ascii_digit());
                    self.expect(')')?;
                    match digits.parse::<usize>() {
                        Ok(n) if n >= 1 => step.nth = Some(n),
                        _ => return self.fail(":nth(n) needs a number starting at 1"),
                    }
                }
                _ => break,
            }
            anything = true;
        }
        self.skip_ws();
        if !anything {
            return self.fail("empty step");
        }
        Ok(step)
    }

    fn condition(&mut self) -> Result<Condition> {
        self.skip_ws();
        let attr = match self
            .take_while(|c| c.is_alphabetic())
            .to_ascii_lowercase()
            .as_str()
        {
            "name" => Attr::Name,
            "id" | "automationid" => Attr::Id,
            "class" => Attr::Class,
            "type" => Attr::Type,
            "value" => Attr::Value,
            other => {
                return self.fail(format!(
                    "unknown attribute {other:?} (use name, id, class, type or value)"
                ));
            }
        };
        self.skip_ws();
        let op = match self.chars.next() {
            Some('=') => Op::Equals,
            Some('*') | Some('~') => {
                self.expect('=')?;
                Op::Contains
            }
            Some('^') => {
                self.expect('=')?;
                Op::StartsWith
            }
            _ => return self.fail("expected one of =, *=, ^="),
        };
        self.skip_ws();
        let value = match self.chars.peek().copied() {
            Some(q @ ('"' | '\'')) => {
                self.chars.next();
                let mut v = String::new();
                loop {
                    match self.chars.next() {
                        Some('\\') => match self.chars.next() {
                            Some(c) => v.push(c),
                            None => return self.fail("dangling escape"),
                        },
                        Some(c) if c == q => break,
                        Some(c) => v.push(c),
                        None => return self.fail("unterminated quoted value"),
                    }
                }
                v
            }
            _ => self.take_while(|c| c != ']').trim().to_string(),
        };
        self.skip_ws();
        self.expect(']')?;
        Ok(Condition { attr, op, value })
    }
}

impl Selector {
    pub fn parse(source: &str) -> Result<Self> {
        let mut p = Parser {
            source,
            chars: source.chars().peekable(),
        };
        let mut steps = vec![p.step()?];
        loop {
            match p.chars.next() {
                None => break,
                Some('>') => steps.push(p.step()?),
                Some(c) => return p.fail(format!("unexpected {c:?}")),
            }
        }
        Ok(Self {
            source: source.trim().to_string(),
            steps,
        })
    }

    /// Convenience: match one automation id exactly, whatever characters it contains.
    pub fn automation_id(id: &str) -> Self {
        Self::from_condition(
            Attr::Id,
            id,
            format!("[id=\"{}\"]", id.replace('"', "\\\"")),
        )
    }

    /// Convenience: match one accessible name exactly.
    pub fn name(name: &str) -> Self {
        Self::from_condition(
            Attr::Name,
            name,
            format!("[name=\"{}\"]", name.replace('"', "\\\"")),
        )
    }

    fn from_condition(attr: Attr, value: &str, source: String) -> Self {
        let step = Step {
            conditions: vec![Condition {
                attr,
                op: Op::Equals,
                value: value.to_string(),
            }],
            nth: None,
        };
        Self {
            source,
            steps: vec![step],
        }
    }

    pub fn as_str(&self) -> &str {
        &self.source
    }

    /// Indices of matching elements in a flattened pre-order tree, in document
    /// order. `parents[i]` is the index of element `i`'s parent.
    pub(crate) fn select(&self, elements: &[&UiElement], parents: &[Option<usize>]) -> Vec<usize> {
        let mut current: Option<Vec<usize>> = None;
        for step in &self.steps {
            let mut hits: Vec<usize> = (0..elements.len())
                .filter(|&i| step.conditions.iter().all(|c| c.matches(elements[i])))
                .filter(|&i| match &current {
                    None => true,
                    Some(scope) => {
                        let mut up = parents[i];
                        loop {
                            match up {
                                Some(p) if scope.binary_search(&p).is_ok() => break true,
                                Some(p) => up = parents[p],
                                None => break false,
                            }
                        }
                    }
                })
                .collect();
            if let Some(n) = step.nth {
                hits = hits.get(n - 1).map(|&i| vec![i]).unwrap_or_default();
            }
            current = Some(hits);
        }
        current.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Rect;

    fn el(ty: &str, name: &str, id: &str, class: &str) -> UiElement {
        UiElement {
            control_type: ty.into(),
            name: name.into(),
            automation_id: id.into(),
            class_name: class.into(),
            framework: "Win32".into(),
            value: None,
            toggle_state: None,
            bounds: Rect::default(),
            enabled: true,
            focusable: false,
            offscreen: false,
            patterns: vec![],
            native_window: None,
        }
    }

    /// Window(0) > [Edit#101(1), Button "Copy"#102(2), Pane(3) > [Button "Save As"(4), Button "Copy"(5)]]
    fn tree() -> (Vec<UiElement>, Vec<Option<usize>>) {
        let els = vec![
            el("Window", "Main", "", "Frame"),
            el("Edit", "Input:", "101", "Edit"),
            el("Button", "Copy", "102", "Button"),
            el("Pane", "", "", "Panel"),
            el("Button", "Save As", "save.as", "Button"),
            el("Button", "Copy", "", "Button"),
        ];
        (els, vec![None, Some(0), Some(0), Some(0), Some(3), Some(3)])
    }

    fn run(sel: &str) -> Vec<usize> {
        let (els, parents) = tree();
        let refs: Vec<&UiElement> = els.iter().collect();
        Selector::parse(sel).unwrap().select(&refs, &parents)
    }

    #[test]
    fn selects_by_automation_id_type_and_name() {
        assert_eq!(run("#101"), vec![1]);
        assert_eq!(run("#save.as"), vec![4]);
        assert_eq!(run("Button"), vec![2, 4, 5]);
        assert_eq!(run("button[name=\"Copy\"]"), vec![2, 5]);
        assert_eq!(run("Button[name='Save As']"), vec![4]);
        assert_eq!(run("*[name*=save]"), vec![4]);
        assert_eq!(run("[name^=Sa]"), vec![4]);
        assert_eq!(run("[class=edit]"), vec![1]);
        assert_eq!(run("Edit#101[name = \"Input:\"]"), vec![1]);
    }

    #[test]
    fn descendant_steps_and_nth() {
        assert_eq!(run("Pane > Button"), vec![4, 5]);
        assert_eq!(run("Window > Pane > Button[name=Copy]"), vec![5]);
        assert_eq!(run("Button:nth(2)"), vec![4]);
        assert_eq!(run("Button[name=Copy]:nth(2)"), vec![5]);
        assert_eq!(run("Button:nth(9)"), Vec::<usize>::new());
        assert_eq!(run("Edit > Button"), Vec::<usize>::new());
    }

    #[test]
    fn rejects_malformed_selectors_with_a_reason() {
        for bad in [
            "",
            "Button >",
            "#",
            "[colour=red]",
            "[name",
            "[name=\"x]",
            "Button:first",
            "Button:nth(0)",
            "a b",
        ] {
            let err = Selector::parse(bad).unwrap_err();
            assert!(
                matches!(err, WinTestError::InvalidSelector { .. }),
                "{bad:?} gave {err:?}"
            );
        }
    }

    #[test]
    fn serialises_as_a_plain_string_and_validates_on_the_way_in() {
        let s: Selector = serde_json::from_str("\"Button[name=Copy]\"").unwrap();
        assert_eq!(serde_json::to_string(&s).unwrap(), "\"Button[name=Copy]\"");
        assert!(serde_json::from_str::<Selector>("\"[oops\"").is_err());
    }

    #[test]
    fn helper_constructors_match_awkward_values_exactly() {
        let (els, parents) = tree();
        let refs: Vec<&UiElement> = els.iter().collect();
        assert_eq!(
            Selector::automation_id("save.as").select(&refs, &parents),
            vec![4]
        );
        assert_eq!(Selector::name("Save As").select(&refs, &parents), vec![4]);
        // The generated source parses back to an equivalent selector.
        let odd = Selector::name("say \"hi\"]");
        assert_eq!(Selector::parse(odd.as_str()).unwrap().steps, odd.steps);
    }
}
