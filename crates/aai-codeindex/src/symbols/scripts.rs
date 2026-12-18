//! JavaScript/TypeScript, Python and PowerShell.

use super::{Symbol, SymbolKind, c_like_code, signature};
use regex::Regex;
use std::sync::LazyLock;

const JS_NAME: &str = r"[A-Za-z_$][\w$]*";

static JS_FUNCTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?P<export>export\s+(?:default\s+)?)?(?:declare\s+)?(?:async\s+)?function\s*\*?\s*(?P<name>{JS_NAME})"
    ))
    .expect("valid js function pattern")
});

static JS_CLASS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?P<export>export\s+(?:default\s+)?)?(?:declare\s+)?(?:abstract\s+)?class\s+(?P<name>{JS_NAME})"
    ))
    .expect("valid js class pattern")
});

static JS_EXPORT_CONST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^export\s+(?:declare\s+)?(?:const|let|var)\s+(?P<name>{JS_NAME})"
    ))
    .expect("valid js export pattern")
});

static TS_TYPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?P<export>export\s+)?(?:declare\s+)?(?:(?P<kw>interface|enum)\s+(?P<name>{JS_NAME})|type\s+(?P<alias>{JS_NAME})\s*(?:<[^=]*>)?\s*=)"
    ))
    .expect("valid ts type pattern")
});

static JS_ARROW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?:const|let|var)\s+(?P<name>{JS_NAME})\s*(?::[^=]+)?=\s*(?:async\s+)?(?:\([^)]*\)|{JS_NAME})\s*(?::[^=]+)?=>"
    ))
    .expect("valid js arrow pattern")
});

pub fn extract_js(text: &str) -> Vec<Symbol> {
    let mut out = Vec::new();
    let mut in_block = false;
    for (index, raw) in text.lines().enumerate() {
        let code = c_like_code(raw, &mut in_block);
        let trimmed = code.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        let line = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let exported = |c: &regex::Captures<'_>| c.name("export").map(|_| "export".to_string());
        let found = if let Some(c) = JS_FUNCTION.captures(trimmed) {
            Some((c["name"].to_string(), SymbolKind::Function, exported(&c)))
        } else if let Some(c) = JS_CLASS.captures(trimmed) {
            Some((c["name"].to_string(), SymbolKind::Class, exported(&c)))
        } else if let Some(c) = JS_EXPORT_CONST.captures(trimmed) {
            Some((
                c["name"].to_string(),
                SymbolKind::Const,
                Some("export".to_string()),
            ))
        } else if let Some(c) = TS_TYPE.captures(trimmed) {
            let (name, kind) = match (c.name("name"), c.name("alias")) {
                (Some(n), _) if &c["kw"] == "interface" => (n.as_str(), SymbolKind::Interface),
                (Some(n), _) => (n.as_str(), SymbolKind::Enum),
                (None, Some(a)) => (a.as_str(), SymbolKind::Type),
                (None, None) => continue,
            };
            Some((name.to_string(), kind, exported(&c)))
        } else if raw.starts_with(|ch: char| !ch.is_whitespace()) {
            JS_ARROW
                .captures(trimmed)
                .map(|c| (c["name"].to_string(), SymbolKind::Function, None))
        } else {
            None
        };
        if let Some((name, kind, visibility)) = found {
            out.push(Symbol {
                name,
                kind,
                line,
                signature: signature(raw),
                visibility,
                container: None,
            });
        }
    }
    out
}

static PY_DEF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<indent>[ \t]*)(?:async\s+)?(?P<kw>def|class)\s+(?P<name>[A-Za-z_]\w*)")
        .expect("valid python pattern")
});

/// Whether a line toggles a triple-quoted string (an odd number of `"""`/`'''`).
fn toggles_docstring(line: &str) -> bool {
    (line.matches("\"\"\"").count() + line.matches("'''").count()) % 2 == 1
}

pub fn extract_python(text: &str) -> Vec<Symbol> {
    let mut out = Vec::new();
    let mut in_string = false;
    // (indent width, class name)
    let mut classes: Vec<(usize, String)> = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        if in_string {
            if toggles_docstring(raw) {
                in_string = false;
            }
            continue;
        }
        if toggles_docstring(raw) {
            in_string = true;
        }
        let Some(c) = PY_DEF.captures(raw) else {
            continue;
        };
        let indent = c["indent"]
            .chars()
            .map(|ch| if ch == '\t' { 4 } else { 1 })
            .sum();
        while classes.last().is_some_and(|(i, _)| *i >= indent) {
            classes.pop();
        }
        let name = c["name"].to_string();
        let is_class = &c["kw"] == "class";
        let kind = match (is_class, classes.is_empty()) {
            (true, _) => SymbolKind::Class,
            (false, true) => SymbolKind::Function,
            (false, false) => SymbolKind::Method,
        };
        let private = name.starts_with('_') && !(name.starts_with("__") && name.ends_with("__"));
        let container = (!classes.is_empty()).then(|| {
            classes
                .iter()
                .map(|(_, n)| n.as_str())
                .collect::<Vec<_>>()
                .join("::")
        });
        out.push(Symbol {
            name: name.clone(),
            kind,
            line: u32::try_from(index + 1).unwrap_or(u32::MAX),
            signature: signature(raw),
            visibility: Some(if private { "private" } else { "public" }.to_string()),
            container,
        });
        if is_class {
            classes.push((indent, name));
        }
    }
    out
}

static PS_FUNCTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?P<kw>function|filter|class)\s+(?P<name>[\w-]+(?::[\w-]+)?)")
        .expect("valid powershell pattern")
});

pub fn extract_powershell(text: &str) -> Vec<Symbol> {
    let mut out = Vec::new();
    let mut in_block = false;
    for (index, raw) in text.lines().enumerate() {
        let mut line = raw;
        if in_block {
            match line.find("#>") {
                Some(at) => {
                    in_block = false;
                    line = &line[at + 2..];
                }
                None => continue,
            }
        }
        if let Some(at) = line.find("<#") {
            if !line[at..].contains("#>") {
                in_block = true;
            }
            line = &line[..at];
        }
        let code = line.split('#').next().unwrap_or(line);
        let Some(c) = PS_FUNCTION.captures(code) else {
            continue;
        };
        let kind = if c["kw"].eq_ignore_ascii_case("class") {
            SymbolKind::Class
        } else {
            SymbolKind::Function
        };
        out.push(Symbol {
            name: c["name"].to_string(),
            kind,
            line: u32::try_from(index + 1).unwrap_or(u32::MAX),
            signature: signature(raw),
            visibility: None,
            container: None,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &[Symbol]) -> Vec<(&str, SymbolKind)> {
        s.iter().map(|x| (x.name.as_str(), x.kind)).collect()
    }

    #[test]
    fn javascript_and_typescript() {
        let src = "export default async function main() {}\nfunction helper(a) {}\n// function no() {}\nexport class Store extends Base {}\nclass Local {}\nexport const API_URL = 'x';\nconst add = (a, b) => a + b;\n  const inner = () => 1;\nexport interface Props { a: string }\nexport type Id = string;\nenum Color { Red }\n";
        let s = extract_js(src);
        let n = names(&s);
        assert!(n.contains(&("main", SymbolKind::Function)), "{n:?}");
        assert!(n.contains(&("helper", SymbolKind::Function)));
        assert!(n.contains(&("Store", SymbolKind::Class)));
        assert!(n.contains(&("Local", SymbolKind::Class)));
        assert!(n.contains(&("API_URL", SymbolKind::Const)));
        assert!(n.contains(&("add", SymbolKind::Function)));
        assert!(n.contains(&("Props", SymbolKind::Interface)));
        assert!(n.contains(&("Id", SymbolKind::Type)));
        assert!(n.contains(&("Color", SymbolKind::Enum)));
        assert!(!n.iter().any(|(x, _)| *x == "no" || *x == "inner"));
        let main = s.iter().find(|x| x.name == "main").expect("main");
        assert_eq!(main.visibility.as_deref(), Some("export"));
    }

    #[test]
    fn python_classes_and_methods() {
        let src = "class Bank:\n    \"\"\"Docs.\n    def not_this(self): pass\n    \"\"\"\n    def deposit(self, n):\n        pass\n    async def _load(self): pass\n\ndef main():\n    pass\n";
        let s = extract_python(src);
        let n = names(&s);
        assert_eq!(
            n,
            vec![
                ("Bank", SymbolKind::Class),
                ("deposit", SymbolKind::Method),
                ("_load", SymbolKind::Method),
                ("main", SymbolKind::Function)
            ]
        );
        assert_eq!(s[1].container.as_deref(), Some("Bank"));
        assert_eq!(s[2].visibility.as_deref(), Some("private"));
        assert_eq!(s[3].line, 9);
    }

    #[test]
    fn powershell_functions() {
        let src = "<#\nfunction Hidden {}\n#>\nfunction Get-Thing {\n}\n  FUNCTION global:Set-Other($x) {}\n# function Commented {}\nclass Worker {}\n";
        let s = extract_powershell(src);
        let n = names(&s);
        assert_eq!(
            n,
            vec![
                ("Get-Thing", SymbolKind::Function),
                ("global:Set-Other", SymbolKind::Function),
                ("Worker", SymbolKind::Class)
            ]
        );
        assert_eq!(s[0].line, 4);
    }
}
