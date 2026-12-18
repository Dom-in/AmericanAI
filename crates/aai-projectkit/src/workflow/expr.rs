//! The small part of GitHub Actions expressions a local mirror needs: matrix
//! expansion, `${{ matrix.* }}` / `${{ runner.os }}` / `${{ env.* }}`
//! substitution, and `if:` conditions that compare the runner OS. Anything
//! else is left in place and reported as unresolved, so the owner decides.

use crate::source::HostOs;
use regex::Regex;
use serde_yaml_ng::Value;
use std::collections::BTreeMap;
use std::sync::LazyLock;

pub(crate) type Combo = BTreeMap<String, String>;

const MAX_COMBOS: usize = 64;

static EXPR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\{\{\s*(.*?)\s*\}\}").expect("constant regex"));
static COMPARE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*([A-Za-z0-9_.\-]+|'[^']*'|"[^"]*")\s*(==|!=)\s*([A-Za-z0-9_.\-]+|'[^']*'|"[^"]*")\s*$"#)
        .expect("constant regex")
});

pub(crate) fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Matrix combinations of a job (one empty combination without a matrix).
pub(crate) fn expand_matrix(strategy: Option<&Value>) -> Result<Vec<Combo>, String> {
    let Some(matrix) = strategy.and_then(|s| s.get("matrix")) else {
        return Ok(vec![Combo::new()]);
    };
    let Value::Mapping(m) = matrix else {
        return Err("the job's matrix comes from an expression, which is only known in CI".into());
    };
    let mut combos = vec![Combo::new()];
    for (k, v) in m {
        let Some(key) = scalar(k) else { continue };
        if key == "include" || key == "exclude" {
            continue;
        }
        let values: Vec<String> = match v {
            Value::Sequence(seq) => seq.iter().filter_map(scalar).collect(),
            other => scalar(other).into_iter().collect(),
        };
        if values.is_empty() {
            return Err(format!(
                "matrix key {key:?} has values that are not plain text"
            ));
        }
        let mut next = Vec::new();
        for c in &combos {
            for val in &values {
                let mut c = c.clone();
                c.insert(key.clone(), val.clone());
                next.push(c);
            }
        }
        if next.len() > MAX_COMBOS {
            return Err(format!(
                "the matrix has more than {MAX_COMBOS} combinations"
            ));
        }
        combos = next;
    }
    let entries = |name: &str| -> Vec<Combo> {
        m.get(name)
            .and_then(Value::as_sequence)
            .map(|seq| {
                seq.iter()
                    .filter_map(Value::as_mapping)
                    .map(|e| {
                        e.iter()
                            .filter_map(|(k, v)| Some((scalar(k)?, scalar(v)?)))
                            .collect()
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let base_keys: Vec<String> = combos
        .first()
        .map(|c| c.keys().cloned().collect())
        .unwrap_or_default();
    for ex in entries("exclude") {
        combos.retain(|c| !ex.iter().all(|(k, v)| c.get(k) == Some(v)));
    }
    let only_empty = combos.len() == 1 && combos[0].is_empty();
    for inc in entries("include") {
        let matches = |c: &Combo| {
            inc.iter()
                .filter(|(k, _)| base_keys.contains(k))
                .all(|(k, v)| c.get(k) == Some(v))
        };
        let mut extended = false;
        if !only_empty && !base_keys.is_empty() {
            for c in combos.iter_mut().filter(|c| matches(c)) {
                for (k, v) in &inc {
                    c.entry(k.clone()).or_insert_with(|| v.clone());
                }
                extended = true;
            }
        }
        if !extended {
            combos.push(inc);
        }
    }
    if only_empty && combos.len() > 1 {
        combos.remove(0);
    }
    if combos.len() > MAX_COMBOS {
        return Err(format!(
            "the matrix has more than {MAX_COMBOS} combinations"
        ));
    }
    Ok(combos)
}

pub(crate) struct Scope<'a> {
    pub matrix: &'a Combo,
    pub env: &'a BTreeMap<String, String>,
    pub os: Option<HostOs>,
}

/// Substitute what is known; returns the text and the expressions left as written.
pub(crate) fn substitute(text: &str, scope: &Scope<'_>) -> (String, Vec<String>) {
    let mut unresolved = Vec::new();
    let out = EXPR.replace_all(text, |c: &regex::Captures<'_>| {
        let inner = c[1].trim();
        match resolve(inner, scope) {
            Some(v) => v,
            None => {
                unresolved.push(c[0].to_string());
                c[0].to_string()
            }
        }
    });
    (out.into_owned(), unresolved)
}

fn resolve(path: &str, scope: &Scope<'_>) -> Option<String> {
    if let Some(k) = path.strip_prefix("matrix.") {
        return scope.matrix.get(k).cloned();
    }
    if let Some(k) = path.strip_prefix("env.") {
        return scope.env.get(k).cloned();
    }
    if path == "runner.os" {
        // GitHub's values are `Windows`, `Linux` and `macOS`, the same as `HostOs::name`.
        return scope.os.map(|o| o.name().to_string());
    }
    None
}

fn operand(raw: &str, scope: &Scope<'_>) -> Option<String> {
    let raw = raw.trim();
    if let Some(s) = raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
        return Some(s.to_string());
    }
    if let Some(s) = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
        return Some(s.to_string());
    }
    resolve(raw, scope)
}

/// Evaluate an `if:` condition: `Some(bool)` when it only compares known
/// values (runner OS, matrix, env) or is `always()`/`success()`; `None` otherwise.
pub(crate) fn evaluate_if(condition: &str, scope: &Scope<'_>) -> Option<bool> {
    let inner = condition.trim();
    let inner = inner
        .strip_prefix("${{")
        .and_then(|s| s.strip_suffix("}}"))
        .unwrap_or(inner)
        .trim();
    if matches!(inner, "always()" | "success()" | "true") {
        return Some(true);
    }
    let c = COMPARE.captures(inner)?;
    let a = operand(&c[1], scope)?;
    let b = operand(&c[3], scope)?;
    // Expression string comparison is case-insensitive.
    let equal = a.eq_ignore_ascii_case(&b);
    Some(if &c[2] == "==" { equal } else { !equal })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn y(s: &str) -> Value {
        serde_yaml_ng::from_str(s).unwrap()
    }

    #[test]
    fn matrix_cartesian_include_and_exclude() {
        let s = y(
            "matrix:\n  os: [a, b]\n  n: [1, 2]\n  exclude:\n    - os: b\n      n: 2\n  include:\n    - os: a\n      extra: x\n    - os: c\n      n: 9\n",
        );
        let c = expand_matrix(Some(&s)).unwrap();
        assert_eq!(c.len(), 4);
        assert!(
            c.iter()
                .filter(|c| c["os"] == "a")
                .all(|c| c["extra"] == "x")
        );
        assert!(c.iter().any(|c| c["os"] == "c" && c["n"] == "9"));
        let inc = y(
            "matrix:\n  include:\n    - os: ubuntu-latest\n      target: x\n    - os: macos-latest\n      target: y\n",
        );
        let c = expand_matrix(Some(&inc)).unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c[1]["target"], "y");
        assert!(expand_matrix(Some(&y("matrix: ${{ fromJson(x) }}"))).is_err());
    }

    #[test]
    fn substitution_and_conditions() {
        let m: Combo = [("target".to_string(), "x86".to_string())].into();
        let env = BTreeMap::new();
        let s = Scope {
            matrix: &m,
            env: &env,
            os: Some(HostOs::Linux),
        };
        let (t, u) = substitute(
            "cargo test --target ${{ matrix.target }} ${{ github.sha }}",
            &s,
        );
        assert_eq!(t, "cargo test --target x86 ${{ github.sha }}");
        assert_eq!(u, vec!["${{ github.sha }}"]);
        assert_eq!(evaluate_if("runner.os == 'Linux'", &s), Some(true));
        assert_eq!(evaluate_if("${{ runner.os != 'linux' }}", &s), Some(false));
        assert_eq!(evaluate_if("github.event_name == 'push'", &s), None);
    }
}
