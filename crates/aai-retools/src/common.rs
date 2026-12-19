//! Shared plumbing: descriptors, argument accessors, output helpers and the
//! blocking-pool runner.

use crate::perm::RE_ANALYZE;
use aai_core::RiskLevel;
use aai_tools::{
    CallAssessment, Effect, ExecEnvironment, ResourceLimits, ToolDescriptor, ToolError, ToolOutput,
};
use serde_json::{Value, json};
use std::time::Duration;

/// Cap on the text a tool returns. The gatekeeper's limit is a little higher,
/// so the tool's own "cut" notice is what the model sees.
pub(crate) const OUTPUT_BUDGET: usize = 56 * 1024;

/// Descriptor shared by every `re.*` tool: Low risk, read-only, in-process.
pub(crate) fn describe(
    id: &str,
    name: &str,
    description: &str,
    input_schema: Value,
    output_description: &str,
) -> ToolDescriptor {
    ToolDescriptor {
        id: id.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        input_schema,
        output_description: output_description.to_string(),
        permission: RE_ANALYZE.to_string(),
        environment: ExecEnvironment::Workspace,
        timeout: Duration::from_secs(60),
        limits: ResourceLimits {
            max_output_bytes: 64 * 1024,
            max_input_bytes: 16 * 1024,
        },
        risk: RiskLevel::Low,
        effect: Effect::Read,
        version: "1.0.0".to_string(),
    }
}

/// Schema of a `{ "path": string }` argument with extra properties.
pub(crate) fn path_schema(extra: Value) -> Value {
    let mut props = json!({
        "path": {"type": "string", "minLength": 1, "maxLength": 1024,
                 "description": "File to analyse, relative to the workspace root."}
    });
    if let (Some(p), Some(e)) = (props.as_object_mut(), extra.as_object()) {
        for (k, v) in e {
            p.insert(k.clone(), v.clone());
        }
    }
    json!({"type": "object", "properties": props, "required": ["path"], "additionalProperties": false})
}

/// Low-risk assessment with a one-line summary (no file contents).
pub(crate) fn assessment(d: &ToolDescriptor, args: &Value) -> CallAssessment {
    let path = args.get("path").and_then(Value::as_str).unwrap_or("");
    let mut summary = format!("{} {}", d.id, path);
    if let Some(other) = args.get("other").and_then(Value::as_str) {
        summary.push_str(" vs ");
        summary.push_str(other);
    }
    let summary: String = summary
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    CallAssessment {
        risk: RiskLevel::Low,
        extra_permissions: Vec::new(),
        summary,
    }
}

pub(crate) fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::InvalidArguments(format!("missing string argument {key:?}")))
}

/// An optional non-negative integer, bounded to `[min, max]`; `default` when absent.
pub(crate) fn u64_arg(
    args: &Value,
    key: &str,
    default: u64,
    min: u64,
    max: u64,
) -> Result<u64, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => {
            let n = v.as_u64().ok_or_else(|| {
                ToolError::InvalidArguments(format!("{key} must be a non-negative integer"))
            })?;
            if n < min || n > max {
                return Err(ToolError::InvalidArguments(format!(
                    "{key} must be between {min} and {max}, got {n}"
                )));
            }
            Ok(n)
        }
    }
}

pub(crate) fn bool_arg(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

/// Every result of this crate: untrusted (fenced for the model), with data.
pub(crate) fn output(content: String, data: Value, truncated: bool) -> ToolOutput {
    ToolOutput::text(content)
        .with_data(data)
        .untrusted()
        .truncated(truncated)
}

/// Run CPU- and IO-bound analysis on the blocking pool.
pub(crate) async fn blocking<T, F>(f: F) -> Result<T, ToolError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ToolError> + Send + 'static,
{
    tokio::task::spawn_blocking(f).await.map_err(|e| {
        if e.is_panic() {
            ToolError::Panicked("analysis task panicked".into())
        } else {
            ToolError::Cancelled
        }
    })?
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 0xf) as usize] as char);
    }
    s
}

/// Shannon entropy in bits per byte (0.0 to 8.0). Empty input is 0.
pub(crate) fn entropy(data: &[u8]) -> f64 {
    if data.is_empty() {
        return 0.0;
    }
    let mut counts = [0u64; 256];
    for &b in data {
        counts[b as usize] += 1;
    }
    let len = data.len() as f64;
    counts
        .iter()
        .filter(|&&c| c > 0)
        .map(|&c| {
            let p = c as f64 / len;
            -p * p.log2()
        })
        .sum()
}

/// Entropy rounded to three decimals, for output.
pub(crate) fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Text lines that stop once `budget` bytes are used; remembers whether it cut.
pub(crate) struct Lines {
    text: String,
    budget: usize,
    cut: bool,
}

impl Lines {
    pub fn new(budget: usize) -> Self {
        Self {
            text: String::new(),
            budget,
            cut: false,
        }
    }

    /// Append a line; returns false (and appends nothing) once the budget is spent.
    pub fn push(&mut self, line: &str) -> bool {
        if self.cut || self.text.len() + line.len() + 1 > self.budget {
            self.cut = true;
            return false;
        }
        self.text.push_str(line);
        self.text.push('\n');
        true
    }

    pub fn finish(mut self, notice: &str) -> (String, bool) {
        if self.cut {
            self.text.push_str(notice);
            self.text.push('\n');
        }
        (self.text, self.cut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entropy_bounds() {
        assert_eq!(entropy(&[]), 0.0);
        assert_eq!(entropy(&[7; 100]), 0.0);
        let all: Vec<u8> = (0..=255).collect();
        assert!((entropy(&all) - 8.0).abs() < 1e-9);
    }

    #[test]
    fn hex_and_bounds() {
        assert_eq!(hex(&[0, 0xab, 0xff]), "00abff");
        let args = json!({"n": 5});
        assert_eq!(u64_arg(&args, "n", 1, 1, 10).unwrap(), 5);
        assert!(u64_arg(&args, "n", 1, 6, 10).is_err());
        assert!(u64_arg(&json!({"n": -1}), "n", 1, 0, 10).is_err());
        assert_eq!(u64_arg(&json!({}), "n", 3, 0, 10).unwrap(), 3);
    }
}
