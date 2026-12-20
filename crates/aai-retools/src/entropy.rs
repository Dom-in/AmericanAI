//! `re.entropy`: Shannon entropy of the whole file, of fixed windows, and of
//! each section when the file is a PE, ELF or Mach-O image.

use crate::common::{
    assessment, blocking, describe, entropy, output, path_schema, round3, str_arg, u64_arg,
};
use crate::guard::Guard;
use aai_tools::{CallAssessment, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use async_trait::async_trait;
use object::{Object, ObjectSection};
use serde_json::{Value, json};

/// Most windows reported; the window grows to stay under it.
const MAX_WINDOWS: usize = 256;
const MAX_SECTIONS: usize = 96;
/// Entropy above which data is very likely compressed or encrypted.
const HIGH: f64 = 7.2;

/// (offset, length, entropy) per window. `window` grows (doubling) so that
/// at most [`MAX_WINDOWS`] are returned; the size used is returned too.
pub(crate) fn windows(data: &[u8], window: usize) -> (usize, Vec<(usize, usize, f64)>) {
    let mut w = window.max(1);
    while data.len().div_ceil(w) > MAX_WINDOWS {
        w = w.saturating_mul(2);
    }
    let rows = data
        .chunks(w)
        .enumerate()
        .map(|(i, c)| (i * w, c.len(), entropy(c)))
        .collect();
    (w, rows)
}

/// Section entropies for a parseable executable; `Err` explains why not.
fn sections(data: &[u8]) -> Result<Vec<Value>, String> {
    let file = object::File::parse(data).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for s in file.sections().take(MAX_SECTIONS) {
        let name = s
            .name_bytes()
            .map(|n| {
                String::from_utf8_lossy(n)
                    .chars()
                    .take(64)
                    .collect::<String>()
            })
            .unwrap_or_else(|e| format!("<unreadable name: {e}>"));
        if s.file_range().is_none() {
            continue;
        }
        match s.data() {
            Ok(bytes) => out.push(
                json!({"name": name, "size": bytes.len(), "entropy": round3(entropy(bytes))}),
            ),
            Err(e) => out.push(json!({"name": name, "error": e.to_string()})),
        }
    }
    Ok(out)
}

pub(crate) struct ReEntropy {
    d: ToolDescriptor,
    guard: Guard,
}

impl ReEntropy {
    pub fn new(guard: Guard) -> Self {
        Self {
            d: describe(
                "re.entropy",
                "Entropy profile",
                "Measure Shannon entropy (0 to 8 bits per byte) of a whole file, of fixed-size windows and of each \
                 executable section. Values above 7.2 suggest compressed, encrypted or packed data.",
                path_schema(json!({
                    "window": {"type": "integer", "minimum": 256, "maximum": 16_777_216, "default": 4096,
                               "description": "Window size in bytes; enlarged automatically to keep at most 256 windows."}
                })),
                "overall entropy, high-entropy ranges, per-window and per-section values",
            ),
            guard,
        }
    }
}

#[async_trait]
impl Tool for ReEntropy {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.d
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        Ok(assessment(&self.d, args))
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let window = u64_arg(&args, "window", 4096, 256, 16 * 1024 * 1024)? as usize;
        let target = self.guard.target(ctx, str_arg(&args, "path")?).await?;
        let guard = self.guard.clone();
        blocking(move || {
            let data = guard.read_all(&target)?;
            let overall = entropy(&data);
            let (used, rows) = windows(&data, window);
            let mut text = format!(
                "{} ({} bytes): overall entropy {:.3}\nwindow {used} bytes, {} windows\n",
                target.display,
                data.len(),
                overall,
                rows.len()
            );
            let high: Vec<String> = rows
                .iter()
                .filter(|r| r.2 > HIGH)
                .map(|(o, l, h)| format!("0x{o:x}-0x{:x} ({h:.2})", o + l))
                .collect();
            if !high.is_empty() {
                text.push_str(&format!("high-entropy windows (> {HIGH}): {}\n", high.join(", ")));
            }
            let sections = match sections(&data) {
                Ok(list) => {
                    for s in &list {
                        if let (Some(n), Some(h)) = (s["name"].as_str(), s["entropy"].as_f64()) {
                            text.push_str(&format!("section {n:<12} {h:.3}\n"));
                        } else if let (Some(n), Some(e)) = (s["name"].as_str(), s["error"].as_str()) {
                            text.push_str(&format!("section {n:<12} unreadable: {e}\n"));
                        }
                    }
                    json!(list)
                }
                Err(reason) => {
                    text.push_str(&format!("sections: not an executable image ({reason})\n"));
                    Value::Null
                }
            };
            text.push_str("offset      entropy\n");
            for (o, _, h) in &rows {
                text.push_str(&format!("0x{o:08x}  {h:.3}\n"));
            }
            let data = json!({
                "path": target.display, "size": data.len(), "overall": round3(overall), "window": used,
                "windows": rows.iter().map(|(o, l, h)| json!([o, l, round3(*h)])).collect::<Vec<_>>(),
                "sections": sections,
            });
            Ok(output(text, data, false))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_bounded_and_cover_the_data() {
        let data: Vec<u8> = (0..1_000_000u32).map(|i| (i % 251) as u8).collect();
        let (w, rows) = windows(&data, 256);
        assert!(rows.len() <= MAX_WINDOWS);
        assert_eq!(rows.iter().map(|r| r.1).sum::<usize>(), data.len());
        assert!(w >= 256);
        let (_, none) = windows(&[], 256);
        assert!(none.is_empty());
    }

    #[test]
    fn non_executables_have_no_sections() {
        assert!(sections(b"just text").is_err());
    }
}
