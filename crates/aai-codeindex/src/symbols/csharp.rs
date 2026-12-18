//! C#: namespaces (block and file-scoped), class/struct/interface/enum/record
//! and methods/constructors that carry at least one modifier.

use super::{Scopes, Symbol, SymbolKind, c_like_code, signature};
use regex::Regex;
use std::sync::LazyLock;

const MODIFIERS: &str = "public|private|protected|internal|static|virtual|override|abstract|sealed|async|extern|unsafe|new|partial|readonly|file|required";

static NAMESPACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^namespace\s+(?P<name>[A-Za-z_][\w.]*)\s*(?P<semi>;)?")
        .expect("valid namespace pattern")
});

static TYPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?P<mods>(?:(?:{MODIFIERS}|ref)\s+)*)(?P<kw>class|struct|interface|enum|record(?:\s+class|\s+struct)?)\s+(?P<name>[A-Za-z_]\w*)"
    ))
    .expect("valid type pattern")
});

static METHOD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?P<mods>(?:(?:{MODIFIERS})\s+)+)(?:(?P<ret>[\w.]+(?:<[\w\s,.<>?\[\]()]*>)?(?:\[[\s,]*\])*\??)\s+)?(?P<name>[A-Za-z_]\w*)\s*(?:<[^>()]*>)?\s*\("
    ))
    .expect("valid method pattern")
});

/// Words that can follow modifiers but are not member names.
const NOT_NAMES: &[&str] = &[
    "class",
    "struct",
    "interface",
    "enum",
    "record",
    "delegate",
    "event",
    "operator",
    "implicit",
    "explicit",
    "return",
    "new",
    "if",
    "while",
    "for",
    "foreach",
    "switch",
    "using",
    "lock",
];

fn visibility(mods: &str) -> Option<String> {
    let words: Vec<&str> = mods.split_whitespace().collect();
    for v in ["public", "internal", "protected", "private"] {
        if words.contains(&v) {
            return Some(v.to_string());
        }
    }
    None
}

pub fn extract(text: &str) -> Vec<Symbol> {
    let mut out = Vec::new();
    let mut scopes = Scopes::default();
    let mut in_block = false;

    for (index, raw) in text.lines().enumerate() {
        let code = c_like_code(raw, &mut in_block);
        let trimmed = code.trim_start();
        let line = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let container = scopes.container();
        let innermost = scopes.innermost().map(str::to_string);
        let mut push = |name: &str, kind: SymbolKind, vis: Option<String>| {
            out.push(Symbol {
                name: name.to_string(),
                kind,
                line,
                signature: signature(raw),
                visibility: vis,
                container: container.clone(),
            });
        };

        if trimmed.starts_with('[') || trimmed.is_empty() {
            // Attributes and blank lines.
        } else if let Some(c) = NAMESPACE.captures(trimmed) {
            let name = c["name"].to_string();
            push(&name, SymbolKind::Namespace, None);
            if c.name("semi").is_some() {
                scopes.file_prefix = Some(name);
            } else {
                scopes.open(name);
            }
        } else if let Some(c) = TYPE.captures(trimmed) {
            let kind = match c["kw"].split_whitespace().next().unwrap_or("") {
                "class" => SymbolKind::Class,
                "struct" => SymbolKind::Struct,
                "interface" => SymbolKind::Interface,
                "enum" => SymbolKind::Enum,
                _ => SymbolKind::Record,
            };
            let name = c["name"].to_string();
            push(&name, kind, visibility(&c["mods"]));
            scopes.open(name);
        } else if let Some(c) = METHOD.captures(trimmed) {
            let name = &c["name"];
            let ret = c.name("ret").map(|m| m.as_str());
            if !NOT_NAMES.contains(&name) && !ret.is_some_and(|r| NOT_NAMES.contains(&r)) {
                let ctor = ret.is_none() && innermost.as_deref() == Some(name);
                if ret.is_some() || ctor {
                    let kind = if ctor {
                        SymbolKind::Constructor
                    } else {
                        SymbolKind::Method
                    };
                    push(name, kind, visibility(&c["mods"]));
                }
            }
        }
        scopes.advance(&code);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespaces_types_and_methods() {
        let src = r#"using System;
namespace Game.Server
{
    [Serializable]
    public sealed class Bank : BaseScript
    {
        public Bank() { }
        // public void Commented() {}
        public async Task<int> GetBalance(string id) { return 0; }
        private static Dictionary<string, List<int>> Cache(int n) => null;
        internal record struct Point(int X, int Y);
        public event Action Changed;
        void NoModifier() {}
    }
    public interface IStore
    {
        Task Save();
    }
    enum Mode { A, B }
}
"#;
        let s = extract(src);
        let find = |n: &str| {
            s.iter()
                .find(|x| x.name == n)
                .unwrap_or_else(|| panic!("{n}: {s:#?}"))
        };
        assert_eq!(find("Game.Server").kind, SymbolKind::Namespace);
        let bank = find("Bank");
        assert_eq!(bank.kind, SymbolKind::Class);
        assert_eq!(bank.container.as_deref(), Some("Game.Server"));
        let ctor = s
            .iter()
            .find(|x| x.kind == SymbolKind::Constructor)
            .expect("ctor");
        assert_eq!(ctor.line, 7);
        let m = find("GetBalance");
        assert_eq!(m.kind, SymbolKind::Method);
        assert_eq!(m.visibility.as_deref(), Some("public"));
        assert_eq!(m.container.as_deref(), Some("Game.Server::Bank"));
        assert_eq!(find("Cache").visibility.as_deref(), Some("private"));
        assert_eq!(find("Point").kind, SymbolKind::Record);
        assert_eq!(find("IStore").kind, SymbolKind::Interface);
        assert_eq!(find("Mode").kind, SymbolKind::Enum);
        assert_eq!(find("Mode").container.as_deref(), Some("Game.Server"));
        assert!(
            s.iter()
                .all(|x| x.name != "Commented" && x.name != "Changed")
        );
    }

    #[test]
    fn file_scoped_namespace() {
        let s =
            extract("namespace App.Core;\npublic class A\n{\n    public static void Run() {}\n}\n");
        let run = s.iter().find(|x| x.name == "Run").expect("Run");
        assert_eq!(run.container.as_deref(), Some("App.Core::A"));
    }
}
