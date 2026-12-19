//! `re.diff`: byte- and section-level comparison of two files.

use crate::common::{assessment, blocking, describe, hex, output, str_arg};
use crate::guard::Guard;
use aai_tools::{CallAssessment, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use async_trait::async_trait;
use object::{Object, ObjectSection};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Most differing ranges listed.
const MAX_RANGES: usize = 200;
/// Differences closer than this are reported as one range.
const MERGE_GAP: usize = 8;
const MAX_SECTIONS: usize = 96;

/// Differing byte ranges `(start, end)` over the common length, merged when
/// closer than [`MERGE_GAP`]; also the total number of differing bytes.
pub(crate) fn ranges(a: &[u8], b: &[u8]) -> (Vec<(usize, usize)>, usize, bool) {
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut differing = 0usize;
    let mut cut = false;
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if x == y {
            continue;
        }
        differing += 1;
        let full = out.len() >= MAX_RANGES;
        match out.last_mut() {
            Some(last) if i <= last.1 + MERGE_GAP => last.1 = i + 1,
            _ if full => cut = true,
            _ => out.push((i, i + 1)),
        }
    }
    (out, differing, cut)
}

/// name -> (size, sha256) for each section with file data, or None if the
/// file is not a parseable executable.
fn section_digests(data: &[u8]) -> Option<BTreeMap<String, (usize, String)>> {
    let file = object::File::parse(data).ok()?;
    let mut map = BTreeMap::new();
    for (i, s) in file.sections().take(MAX_SECTIONS).enumerate() {
        let name = s
            .name_bytes()
            .map(|n| {
                String::from_utf8_lossy(n)
                    .chars()
                    .take(64)
                    .collect::<String>()
            })
            .unwrap_or_else(|_| format!("#{i}"));
        let entry = match s.data() {
            Ok(bytes) => (bytes.len(), hex(&Sha256::digest(bytes))),
            Err(e) => (0, format!("unreadable: {e}")),
        };
        // Duplicate names (legal in PE) are kept apart by index.
        let key = if map.contains_key(&name) {
            format!("{name}#{i}")
        } else {
            name
        };
        map.insert(key, entry);
    }
    Some(map)
}

fn section_diff(a: &[u8], b: &[u8]) -> Value {
    let (Some(sa), Some(sb)) = (section_digests(a), section_digests(b)) else {
        return Value::Null;
    };
    let mut rows = Vec::new();
    for name in sa.keys().chain(sb.keys().filter(|k| !sa.contains_key(*k))) {
        let state = match (sa.get(name), sb.get(name)) {
            (Some(x), Some(y)) if x == y => "same",
            (Some(_), Some(_)) => "changed",
            (Some(_), None) => "only in first",
            _ => "only in second",
        };
        rows.push(json!({
            "section": name, "state": state,
            "size_first": sa.get(name).map(|v| v.0), "size_second": sb.get(name).map(|v| v.0),
        }));
    }
    Value::Array(rows)
}

pub(crate) struct ReDiff {
    d: ToolDescriptor,
    guard: Guard,
}

impl ReDiff {
    pub fn new(guard: Guard) -> Self {
        let schema = json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "minLength": 1, "maxLength": 1024, "description": "First file."},
                "other": {"type": "string", "minLength": 1, "maxLength": 1024, "description": "Second file."}
            },
            "required": ["path", "other"],
            "additionalProperties": false
        });
        Self {
            d: describe(
                "re.diff",
                "Compare two files",
                "Compare two files byte by byte (sizes, hashes, differing ranges) and, when both are PE/ELF/Mach-O \
                 images, section by section. Use it to see what changed between two versions of a binary.",
                schema,
                "sizes, SHA-256 of both, differing byte ranges and a per-section comparison",
            ),
            guard,
        }
    }
}

#[async_trait]
impl Tool for ReDiff {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.d
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        Ok(assessment(&self.d, args))
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let (first, second) = self
            .guard
            .target_pair(ctx, str_arg(&args, "path")?, str_arg(&args, "other")?)
            .await?;
        let guard = self.guard.clone();
        blocking(move || {
            let a = guard.read_all(&first)?;
            let b = guard.read_all(&second)?;
            let (ha, hb) = (hex(&Sha256::digest(&a)), hex(&Sha256::digest(&b)));
            let (list, differing, cut) = ranges(&a, &b);
            let mut text = format!(
                "first:  {} ({} bytes, sha256 {ha})\nsecond: {} ({} bytes, sha256 {hb})\n",
                first.display,
                a.len(),
                second.display,
                b.len()
            );
            if ha == hb && a.len() == b.len() {
                text.push_str("identical\n");
            } else {
                let common = a.len().min(b.len());
                text.push_str(&format!(
                    "{differing} of the first {common} bytes differ in {} range(s){}\n",
                    list.len(),
                    if cut { format!(" (only the first {MAX_RANGES} ranges listed)") } else { String::new() }
                ));
                if a.len() != b.len() {
                    text.push_str(&format!("sizes differ by {} bytes\n", a.len().abs_diff(b.len())));
                }
                for (s, e) in &list {
                    text.push_str(&format!("  0x{s:08x}-0x{e:08x} ({} bytes)\n", e - s));
                }
            }
            let sections = section_diff(&a, &b);
            if sections.is_null() {
                text.push_str("sections: not compared (both files must be PE, ELF or Mach-O images)\n");
            }
            if let Value::Array(rows) = &sections {
                for r in rows {
                    text.push_str(&format!(
                        "section {:<12} {}\n",
                        r["section"].as_str().unwrap_or("?"),
                        r["state"].as_str().unwrap_or("?")
                    ));
                }
            }
            let data = json!({
                "first": first.display, "second": second.display, "identical": ha == hb && a.len() == b.len(),
                "differing_bytes": differing, "ranges": list, "sections": sections,
            });
            Ok(output(text, data, cut))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_nearby_differences() {
        let a = vec![0u8; 100];
        let mut b = a.clone();
        b[10] = 1;
        b[12] = 1;
        b[50] = 1;
        let (r, n, cut) = ranges(&a, &b);
        assert_eq!(r, vec![(10, 13), (50, 51)]);
        assert_eq!(n, 3);
        assert!(!cut);
        let (r, n, _) = ranges(&a, &a[..40]);
        assert!(r.is_empty() && n == 0);
    }

    #[test]
    fn ranges_are_capped() {
        let a = vec![0u8; 100_000];
        let b: Vec<u8> = (0..100_000).map(|i| u8::from(i % 20 == 0)).collect();
        let (r, n, cut) = ranges(&a, &b);
        assert_eq!(r.len(), MAX_RANGES);
        assert_eq!(n, 5000);
        assert!(cut);
    }
}
