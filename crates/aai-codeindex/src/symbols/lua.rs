//! Lua (including FiveM/CitizenFX resources): `function a.b()`, `a:b()`,
//! `local function`, `x = function()`, and event/command/export/callback
//! registrations such as `RegisterNetEvent('x')`, `AddEventHandler('x', ...)`,
//! `RegisterCommand('x', ...)`, `exports('x', ...)` and the common
//! framework callback registrars (ESX, QBCore, ox_lib), found as plain patterns.

use super::{Symbol, SymbolKind, signature};
use regex::Regex;
use std::sync::LazyLock;

static FUNC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<local>local\s+)?function\s+(?P<name>[A-Za-z_][\w.:]*)\s*\(")
        .expect("valid lua function pattern")
});

static ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<local>local\s+)?(?P<name>[A-Za-z_][\w.]*)\s*=\s*function\s*\(")
        .expect("valid lua assignment pattern")
});

static REGISTRATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?P<call>[A-Za-z_][\w.:]*)\s*\(\s*["'](?P<name>[^"'\\]+)["']"#)
        .expect("valid lua registration pattern")
});

/// Registration kind by the last segment of the called name.
fn registration_kind(call: &str) -> Option<SymbolKind> {
    let last = call.rsplit(['.', ':']).next().unwrap_or(call);
    Some(match last {
        "RegisterNetEvent" | "RegisterServerEvent" | "AddEventHandler" => SymbolKind::Event,
        "RegisterCommand" | "RegisterKeyMapping" => SymbolKind::Command,
        "exports" if call == "exports" => SymbolKind::Export,
        "RegisterNUICallback"
        | "CreateCallback"
        | "RegisterServerCallback"
        | "RegisterClientCallback"
        | "RegisterCallback"
        | "RegisterUsableItem"
        | "CreateUseableItem" => SymbolKind::Callback,
        // lib.callback.register('name', ...) (ox_lib)
        "register" if call.ends_with("callback.register") => SymbolKind::Callback,
        _ => return None,
    })
}

/// The code part of a Lua line: `--` comments removed, string contents
/// blanked. `block` holds the `=` count of an open `--[==[` comment.
fn lua_code(line: &str, block: &mut Option<usize>) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    loop {
        if let Some(level) = *block {
            let close = format!("]{}]", "=".repeat(level));
            match rest.find(&close) {
                Some(at) => {
                    *block = None;
                    rest = &rest[at + close.len()..];
                }
                None => return out,
            }
        }
        let mut chars = rest.char_indices().peekable();
        let mut cut_at = None;
        while let Some((i, c)) = chars.next() {
            match c {
                '-' if rest[i..].starts_with("--") => {
                    cut_at = Some(i);
                    break;
                }
                '"' | '\'' => {
                    out.push(c);
                    // String contents are copied verbatim (registration
                    // names live there) but never scanned for `--`.
                    let mut escaped = false;
                    for (_, d) in chars.by_ref() {
                        out.push(d);
                        if escaped {
                            escaped = false;
                        } else if d == '\\' {
                            escaped = true;
                        } else if d == c {
                            break;
                        }
                    }
                }
                _ => out.push(c),
            }
        }
        let Some(at) = cut_at else {
            return out;
        };
        let after = &rest[at + 2..];
        if let Some(open) = after.strip_prefix('[') {
            let level = open.chars().take_while(|c| *c == '=').count();
            if open[level..].starts_with('[') {
                *block = Some(level);
                rest = &open[level + 1..];
                continue;
            }
        }
        return out;
    }
}

pub fn extract(text: &str) -> Vec<Symbol> {
    let mut out = Vec::new();
    let mut block = None;
    for (index, raw) in text.lines().enumerate() {
        let code = lua_code(raw, &mut block);
        let trimmed = code.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        let line = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let mut push = |name: &str, kind: SymbolKind, vis: &str| {
            out.push(Symbol {
                name: name.to_string(),
                kind,
                line,
                signature: signature(raw),
                visibility: Some(vis.to_string()),
                container: None,
            });
        };
        let declared = FUNC.captures(trimmed).or_else(|| ASSIGN.captures(trimmed));
        if let Some(c) = declared {
            let name = &c["name"];
            let local = c.name("local").is_some();
            let kind = if local {
                SymbolKind::LocalFunction
            } else if name.contains(':') {
                SymbolKind::Method
            } else {
                SymbolKind::Function
            };
            push(name, kind, if local { "local" } else { "global" });
        }
        for c in REGISTRATION.captures_iter(trimmed) {
            if let Some(kind) = registration_kind(&c["call"]) {
                push(&c["name"], kind, "global");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn functions_and_registrations() {
        let src = r#"local QBCore = exports['qb-core']:GetCoreObject()
-- function commented()
--[[ block
function hidden()
]]
local function helper(a) end
function Bank.deposit(src, amount) end
function Player:getName() return self.name end
Utils.round = function(n) end
RegisterNetEvent('bank:deposit', function(amount) end)
AddEventHandler("playerDropped", function() end) -- note
RegisterCommand('heal', function(source, args) end, false)
exports('GetBalance', function(id) end)
QBCore.Functions.CreateCallback('bank:getBalance', function(source, cb) end)
lib.callback.register('bank:history', function() end)
TriggerEvent('not:a:registration')
local s = "-- not a comment"
"#;
        let s = extract(src);
        let kinds: Vec<(&str, SymbolKind)> = s.iter().map(|x| (x.name.as_str(), x.kind)).collect();
        assert!(
            kinds.contains(&("helper", SymbolKind::LocalFunction)),
            "{kinds:?}"
        );
        assert!(kinds.contains(&("Bank.deposit", SymbolKind::Function)));
        assert!(kinds.contains(&("Player:getName", SymbolKind::Method)));
        assert!(kinds.contains(&("Utils.round", SymbolKind::Function)));
        assert!(kinds.contains(&("bank:deposit", SymbolKind::Event)));
        assert!(kinds.contains(&("playerDropped", SymbolKind::Event)));
        assert!(kinds.contains(&("heal", SymbolKind::Command)));
        assert!(kinds.contains(&("GetBalance", SymbolKind::Export)));
        assert!(kinds.contains(&("bank:getBalance", SymbolKind::Callback)));
        assert!(kinds.contains(&("bank:history", SymbolKind::Callback)));
        assert!(
            !kinds
                .iter()
                .any(|(n, _)| *n == "hidden" || *n == "commented")
        );
        assert!(!kinds.iter().any(|(n, _)| n.starts_with("not:a")));
        let helper = s.iter().find(|x| x.name == "helper").expect("helper");
        assert_eq!(helper.line, 6);
        assert_eq!(helper.visibility.as_deref(), Some("local"));
    }
}
