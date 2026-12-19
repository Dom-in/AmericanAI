//! Matching a call against a grant's scope: argument fingerprints, working
//! folders and the narrow argument patterns allowed for read-only tools.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// SHA-256 (lower-case hex) over a canonical rendering of the arguments:
/// object keys sorted, no whitespace. The same construction as
/// `aai_tools::approval::args_digest`, so both crates name a call the same
/// way. Any change to any argument (including key order inside arrays, types,
/// or an added field) gives a different fingerprint.
pub fn fingerprint(args: &Value) -> String {
    let mut canonical = String::new();
    write_canonical(args, &mut canonical);
    data_encoding::HEXLOWER.encode(&Sha256::digest(canonical.as_bytes()))
}

fn write_canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                write_canonical(&map[k], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}

/// Normalise a folder for comparison: `/` separators, lower case (Windows
/// paths are case-insensitive), no `.` segments, no trailing separator, no
/// `\\?\` prefix. Refuses empty, relative and `..`-containing paths: a grant
/// is bound to one concrete folder.
pub fn normalize_folder(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("the working folder is empty".into());
    }
    if s.contains('\0') {
        return Err("the working folder contains a NUL character".into());
    }
    let mut s = s.replace('\\', "/").to_lowercase();
    if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_string();
    }
    let unc = s.starts_with("//");
    let is_drive = {
        let b = s.as_bytes();
        b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'/')
    };
    if !(unc || is_drive || s.starts_with('/')) {
        return Err(format!(
            "the working folder {raw:?} is not an absolute path"
        ));
    }
    let mut parts = Vec::new();
    for seg in s.split('/') {
        match seg {
            "" | "." => {}
            ".." => return Err(format!("the working folder {raw:?} contains '..'")),
            other => parts.push(other),
        }
    }
    if parts.is_empty() || (is_drive && parts.len() == 1) {
        return Err(format!("the working folder {raw:?} is a bare root"));
    }
    let joined = parts.join("/");
    Ok(if unc {
        format!("//{joined}")
    } else if is_drive {
        joined
    } else {
        format!("/{joined}")
    })
}

/// Resolve `value` (absolute, or relative to `folder`) and normalise it.
fn resolve(folder: &str, value: &str) -> Result<String, String> {
    let v = value.trim().replace('\\', "/");
    let absolute = v.starts_with('/') || {
        let b = v.as_bytes();
        b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
    };
    if absolute {
        normalize_folder(&v)
    } else {
        normalize_folder(&format!("{folder}/{v}"))
    }
}

fn is_within(path: &str, folder: &str) -> bool {
    path == folder || path.starts_with(&format!("{folder}/"))
}

/// A pattern for one argument.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum FieldPattern {
    /// Exactly this value.
    Equals { value: Value },
    /// A path (string) inside this folder. Stored absolute and normalised.
    PathUnder { folder: String },
}

/// A narrow argument pattern for read-only tools: the call must have exactly
/// these argument names, and each must match its pattern. Extra or missing
/// arguments never match.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArgPattern {
    pub fields: BTreeMap<String, FieldPattern>,
}

impl ArgPattern {
    /// Check the pattern and pin its paths to absolute, normalised folders
    /// inside `working_folder` (already normalised). Returns the stored form.
    pub fn validated(&self, working_folder: &str) -> Result<ArgPattern, String> {
        if self.fields.is_empty() {
            return Err("an argument pattern needs at least one argument".into());
        }
        let mut fields = BTreeMap::new();
        for (name, p) in &self.fields {
            let p = match p {
                FieldPattern::Equals { value } => FieldPattern::Equals {
                    value: value.clone(),
                },
                FieldPattern::PathUnder { folder } => {
                    let abs = resolve(working_folder, folder)
                        .map_err(|e| format!("argument {name:?}: {e}"))?;
                    if !is_within(&abs, working_folder) {
                        return Err(format!(
                            "argument {name:?}: the folder must be inside the working folder"
                        ));
                    }
                    FieldPattern::PathUnder { folder: abs }
                }
            };
            fields.insert(name.clone(), p);
        }
        Ok(ArgPattern { fields })
    }

    /// Whether `args` match. `working_folder` is normalised.
    pub fn matches(&self, args: &Value, working_folder: &str) -> bool {
        let Value::Object(map) = args else {
            return false;
        };
        if map.len() != self.fields.len() {
            return false;
        }
        self.fields.iter().all(|(name, p)| {
            let Some(v) = map.get(name) else {
                return false;
            };
            match p {
                FieldPattern::Equals { value } => fingerprint(v) == fingerprint(value),
                FieldPattern::PathUnder { folder } => match v.as_str() {
                    Some(s) => resolve(working_folder, s).is_ok_and(|abs| is_within(&abs, folder)),
                    None => false,
                },
            }
        })
    }
}
