//! Symbol extraction with careful line-based patterns, one extractor per
//! language. No parser is involved, so results are **approximate**:
//!
//! * declarations split over several lines are found by their first line
//!   only (the signature shown is that line);
//! * comments are skipped (`//`, `/* */`, `--`, `--[[ ]]`, `#`, `<# #>`), but
//!   declarations inside string literals spanning lines (Rust raw strings,
//!   template literals, here-strings, Lua long strings) can be reported;
//! * nesting (the `container`: impl/trait/mod, namespace/class, Python class)
//!   is tracked by counting braces or indentation, which macros and
//!   unbalanced braces in strings can confuse;
//! * C# methods are found only when they carry at least one modifier
//!   (`public`, `static`, ...), so interface members and bare private
//!   methods are missed; JS/TS arrow functions only when assigned at the top level.
//!
//! The goal is a cheap, good-enough table of contents that tells an employee
//! which lines to read; the source stays the truth.

mod csharp;
mod lua;
mod rust;
mod scripts;

use crate::lang::Lang;
use serde::{Deserialize, Serialize};

/// Most symbols kept for one file.
pub const MAX_SYMBOLS_PER_FILE: usize = 4000;
/// Signature lines are cut to this many characters.
pub const MAX_SIGNATURE_CHARS: usize = 200;

/// What a symbol is. Serialized and searched in snake_case (`fn`, `struct`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    Mod,
    Fn,
    Struct,
    Enum,
    Union,
    Trait,
    Impl,
    Const,
    Static,
    Type,
    Macro,
    Namespace,
    Class,
    Interface,
    Record,
    Method,
    Constructor,
    Function,
    LocalFunction,
    Event,
    Command,
    Export,
    Callback,
}

impl SymbolKind {
    pub const ALL: [SymbolKind; 23] = [
        Self::Mod,
        Self::Fn,
        Self::Struct,
        Self::Enum,
        Self::Union,
        Self::Trait,
        Self::Impl,
        Self::Const,
        Self::Static,
        Self::Type,
        Self::Macro,
        Self::Namespace,
        Self::Class,
        Self::Interface,
        Self::Record,
        Self::Method,
        Self::Constructor,
        Self::Function,
        Self::LocalFunction,
        Self::Event,
        Self::Command,
        Self::Export,
        Self::Callback,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::Fn => "fn",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::Union => "union",
            Self::Trait => "trait",
            Self::Impl => "impl",
            Self::Const => "const",
            Self::Static => "static",
            Self::Type => "type",
            Self::Macro => "macro",
            Self::Namespace => "namespace",
            Self::Class => "class",
            Self::Interface => "interface",
            Self::Record => "record",
            Self::Method => "method",
            Self::Constructor => "constructor",
            Self::Function => "function",
            Self::LocalFunction => "local_function",
            Self::Event => "event",
            Self::Command => "command",
            Self::Export => "export",
            Self::Callback => "callback",
        }
    }

    /// Parse a kind name (case-insensitive). `function` also matches Rust `fn`
    /// and methods when searching; see [`SymbolKind::matches_query`].
    pub fn parse(name: &str) -> Option<Self> {
        let name = name.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|k| k.as_str() == name)
    }

    /// Whether this kind satisfies a kind filter, treating the callable kinds
    /// (`fn`, `function`, `local_function`, `method`) as one family.
    pub fn matches_query(self, wanted: SymbolKind) -> bool {
        let callable = |k: SymbolKind| {
            matches!(
                k,
                Self::Fn | Self::Function | Self::LocalFunction | Self::Method
            )
        };
        self == wanted || (callable(self) && callable(wanted))
    }
}

/// One declaration found in a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    /// 1-based line number.
    pub line: u32,
    /// The declaration's first line, trimmed and cut to [`MAX_SIGNATURE_CHARS`].
    pub signature: String,
    /// `pub`, `pub(crate)`, `public`, `export`, `local`, `private`, ... when the
    /// language expresses it on the declaration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
    /// Enclosing impl/trait/mod/namespace/class, outermost first, joined by `::`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
}

impl Symbol {
    /// Whether the symbol is visible outside its file/module by the
    /// language's own rule (`pub`, `public`, `export`, Lua globals and registrations).
    pub fn is_public(&self) -> bool {
        matches!(
            self.visibility.as_deref(),
            Some("pub") | Some("public") | Some("export") | Some("global")
        )
    }
}

/// Extract the symbols of one file.
pub fn extract(lang: Lang, text: &str) -> Vec<Symbol> {
    let mut out = match lang {
        Lang::Rust => rust::extract(text),
        Lang::Lua => lua::extract(text),
        Lang::CSharp => csharp::extract(text),
        Lang::JavaScript | Lang::TypeScript => scripts::extract_js(text),
        Lang::Python => scripts::extract_python(text),
        Lang::PowerShell => scripts::extract_powershell(text),
    };
    out.truncate(MAX_SYMBOLS_PER_FILE);
    out
}

/// A trimmed, length-capped signature line.
pub(crate) fn signature(line: &str) -> String {
    let t = line.trim();
    if t.chars().count() <= MAX_SIGNATURE_CHARS {
        t.to_string()
    } else {
        let mut s: String = t.chars().take(MAX_SIGNATURE_CHARS - 1).collect();
        s.push('\u{2026}');
        s
    }
}

/// The code part of a C-like line: comments removed and string/char
/// literal contents blanked, so braces inside them are not counted.
/// `in_block` carries an open `/* */` comment across lines.
pub(crate) fn c_like_code(line: &str, in_block: &mut bool) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        if *in_block {
            if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                *in_block = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        match chars[i] {
            '/' if chars.get(i + 1) == Some(&'/') => break,
            '/' if chars.get(i + 1) == Some(&'*') => {
                *in_block = true;
                i += 2;
            }
            '"' => {
                out.push_str("\"\"");
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    i += if chars[i] == '\\' { 2 } else { 1 };
                }
                i += 1;
            }
            // A char literal ('x' or '\n'), not a Rust lifetime ('a).
            '\'' if chars.get(i + 1) == Some(&'\\') || chars.get(i + 2) == Some(&'\'') => {
                out.push_str("''");
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    i += if chars[i] == '\\' { 2 } else { 1 };
                }
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Brace-counted nesting of named blocks (impl/trait/mod, namespace/class).
#[derive(Debug, Default)]
pub(crate) struct Scopes {
    depth: usize,
    /// (name, depth outside the block)
    stack: Vec<(String, usize)>,
    /// A declared block whose `{` has not been seen yet.
    pending: Option<(String, usize)>,
    /// A file-scoped prefix (C# `namespace X;`).
    pub file_prefix: Option<String>,
}

impl Scopes {
    /// The current container path, outermost first.
    pub fn container(&self) -> Option<String> {
        let mut parts: Vec<&str> = Vec::new();
        if let Some(p) = &self.file_prefix {
            parts.push(p);
        }
        parts.extend(self.stack.iter().map(|(n, _)| n.as_str()));
        (!parts.is_empty()).then(|| parts.join("::"))
    }

    /// Name of the innermost open block.
    pub fn innermost(&self) -> Option<&str> {
        self.stack.last().map(|(n, _)| n.as_str())
    }

    /// Declare that the current line opens a named block.
    pub fn open(&mut self, name: String) {
        self.pending = Some((name, self.depth));
    }

    /// Account for the braces and semicolons of a line's code part.
    pub fn advance(&mut self, code: &str) {
        for ch in code.chars() {
            match ch {
                '{' => {
                    if let Some((name, d)) = self.pending.take()
                        && d == self.depth
                    {
                        self.stack.push((name, d));
                    }
                    self.depth += 1;
                }
                '}' => {
                    self.depth = self.depth.saturating_sub(1);
                    while self.stack.last().is_some_and(|(_, d)| *d >= self.depth) {
                        self.stack.pop();
                    }
                }
                ';' if self.pending.as_ref().is_some_and(|(_, d)| *d == self.depth) => {
                    self.pending = None;
                }
                _ => {}
            }
        }
    }
}
