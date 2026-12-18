//! Rust: mod, fn, struct, enum, union, trait, impl, const, static, type and
//! macro_rules, with visibility and impl/trait/mod nesting.

use super::{Scopes, Symbol, SymbolKind, c_like_code, signature};
use regex::Regex;
use std::sync::LazyLock;

const VIS: &str = r"(?P<vis>pub(?:\s*\([^)]*\))?\s+)?";

static FN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"^{VIS}(?:(?:default|const|async|unsafe|safe|extern(?:\s+"[^"]*")?)\s+)*fn\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)"#
    ))
    .expect("valid fn pattern")
});

static ITEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^{VIS}(?:(?:unsafe|auto)\s+)*(?P<kw>mod|struct|enum|union|trait|const|static|type)\s+(?:mut\s+)?(?P<name>[A-Za-z_][A-Za-z0-9_]*)"
    ))
    .expect("valid item pattern")
});

static IMPL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:unsafe\s+)?impl\b\s*(?:<[^{]*?>\s*)?(?P<rest>[^{;]*)")
        .expect("valid impl pattern")
});

static MACRO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^macro_rules!\s*(?P<name>[A-Za-z_][A-Za-z0-9_]*)").expect("valid macro pattern")
});

fn visibility(caps: &regex::Captures<'_>) -> Option<String> {
    Some(
        caps.name("vis")
            .map(|v| v.as_str().split_whitespace().collect::<String>())
            .unwrap_or_else(|| "private".to_string()),
    )
}

/// The impl's display name: `Display for Foo`, `Foo<T>` (without a `where` clause).
fn impl_name(rest: &str) -> String {
    let rest = rest.split(" where ").next().unwrap_or(rest);
    rest.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn extract(text: &str) -> Vec<Symbol> {
    let mut out = Vec::new();
    let mut scopes = Scopes::default();
    let mut in_block = false;
    let mut macro_export = false;

    for (index, raw) in text.lines().enumerate() {
        let was_in_block = in_block;
        let code = c_like_code(raw, &mut in_block);
        let trimmed = code.trim_start();
        let line = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let container = scopes.container();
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

        if !was_in_block || !trimmed.is_empty() {
            if trimmed.starts_with("#[macro_export") {
                macro_export = true;
            } else if let Some(c) = MACRO.captures(trimmed) {
                let vis = if macro_export { "pub" } else { "private" };
                push(&c["name"], SymbolKind::Macro, Some(vis.to_string()));
                macro_export = false;
            } else if let Some(c) = FN.captures(trimmed) {
                push(&c["name"], SymbolKind::Fn, visibility(&c));
            } else if let Some(c) = ITEM.captures(trimmed) {
                let kind = match &c["kw"] {
                    "mod" => SymbolKind::Mod,
                    "struct" => SymbolKind::Struct,
                    "enum" => SymbolKind::Enum,
                    "union" => SymbolKind::Union,
                    "trait" => SymbolKind::Trait,
                    "const" => SymbolKind::Const,
                    "static" => SymbolKind::Static,
                    _ => SymbolKind::Type,
                };
                let name = c["name"].to_string();
                push(&name, kind, visibility(&c));
                if matches!(kind, SymbolKind::Mod | SymbolKind::Trait) {
                    scopes.open(name);
                }
            } else if let Some(c) = IMPL.captures(trimmed) {
                let name = impl_name(&c["rest"]);
                if !name.is_empty() {
                    push(&name, SymbolKind::Impl, None);
                    scopes.open(format!("impl {name}"));
                }
            } else if !trimmed.starts_with("#[") && !trimmed.is_empty() {
                macro_export = false;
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
    fn items_visibility_and_nesting() {
        let src = r#"
//! docs fn not_this()
pub mod api;
mod inner {
    pub(crate) struct Hidden;
}
/* fn commented() {} */
pub struct Foo<T> { x: T }
pub(crate) enum E { A }
pub trait Shape {
    fn area(&self) -> f64;
}
impl<T: Clone> Shape for Foo<T> where T: Copy {
    pub async fn area(&self) -> f64 { let s = "fn fake() {"; 1.0 }
    const fn helper() {}
}
pub const MAX: usize = 3;
static mut COUNTER: u32 = 0;
pub type Alias<'a> = &'a str;
#[macro_export]
macro_rules! shout { () => {} }
pub unsafe extern "C" fn ffi() {}
fn after() {}
"#;
        let s = extract(src);
        let find = |n: &str| {
            s.iter()
                .find(|x| x.name == n)
                .unwrap_or_else(|| panic!("{n}: {s:#?}"))
        };
        assert_eq!(find("api").kind, SymbolKind::Mod);
        assert_eq!(find("Hidden").visibility.as_deref(), Some("pub(crate)"));
        assert_eq!(find("Hidden").container.as_deref(), Some("inner"));
        assert!(
            s.iter()
                .all(|x| x.name != "commented" && x.name != "not_this" && x.name != "fake")
        );
        assert_eq!(find("Foo").visibility.as_deref(), Some("pub"));
        assert_eq!(find("E").kind, SymbolKind::Enum);
        assert_eq!(find("Shape").kind, SymbolKind::Trait);
        let imp = find("Shape for Foo<T>");
        assert_eq!(imp.kind, SymbolKind::Impl);
        let area: Vec<_> = s.iter().filter(|x| x.name == "area").collect();
        assert_eq!(area.len(), 2);
        assert_eq!(area[0].container.as_deref(), Some("Shape"));
        assert_eq!(area[1].container.as_deref(), Some("impl Shape for Foo<T>"));
        assert_eq!(
            find("helper").container.as_deref(),
            Some("impl Shape for Foo<T>")
        );
        assert_eq!(find("MAX").kind, SymbolKind::Const);
        assert_eq!(find("COUNTER").kind, SymbolKind::Static);
        assert_eq!(find("Alias").kind, SymbolKind::Type);
        assert_eq!(find("shout").visibility.as_deref(), Some("pub"));
        assert_eq!(find("ffi").visibility.as_deref(), Some("pub"));
        assert_eq!(find("after").container, None);
        assert_eq!(find("after").line, 23);
    }
}
