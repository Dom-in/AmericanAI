//! `re.hexdump`: a bounded range of bytes as a classic hex + ASCII dump.
//! Only the requested range is read, so it works on files above the size cap.

use crate::common::{assessment, blocking, describe, hex, output, path_schema, str_arg, u64_arg};
use crate::guard::Guard;
use aai_tools::{CallAssessment, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use async_trait::async_trait;
use serde_json::{Value, json};

/// Largest range one call shows.
pub(crate) const MAX_LENGTH: u64 = 4096;

/// `offset  hh hh ... hh  |ascii|` lines, 16 bytes each.
pub(crate) fn dump(bytes: &[u8], base: u64) -> String {
    let mut out = String::with_capacity(bytes.len() * 5);
    for (i, row) in bytes.chunks(16).enumerate() {
        let mut hexes = String::with_capacity(16 * 3);
        for (j, b) in row.iter().enumerate() {
            if j == 8 {
                hexes.push(' ');
            }
            hexes.push_str(&hex(&[*b]));
            hexes.push(' ');
        }
        let ascii: String = row
            .iter()
            .map(|&b| {
                if (0x20..0x7f).contains(&b) {
                    b as char
                } else {
                    '.'
                }
            })
            .collect();
        out.push_str(&format!(
            "{:08x}  {hexes:<49} |{ascii}|\n",
            base + (i as u64) * 16
        ));
    }
    out
}

pub(crate) struct ReHexdump {
    d: ToolDescriptor,
    guard: Guard,
}

impl ReHexdump {
    pub fn new(guard: Guard) -> Self {
        Self {
            d: describe(
                "re.hexdump",
                "Hex dump",
                "Show a range of a file's bytes as hex and ASCII (at most 4096 bytes per call).",
                path_schema(json!({
                    "offset": {"type": "integer", "minimum": 0, "default": 0,
                               "description": "Byte offset to start at."},
                    "length": {"type": "integer", "minimum": 1, "maximum": MAX_LENGTH, "default": 256}
                })),
                "one line per 16 bytes: offset, hex bytes, printable ASCII",
            ),
            guard,
        }
    }
}

#[async_trait]
impl Tool for ReHexdump {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.d
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        Ok(assessment(&self.d, args))
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let offset = u64_arg(&args, "offset", 0, 0, u64::MAX)?;
        let length = u64_arg(&args, "length", 256, 1, MAX_LENGTH)?;
        let target = self.guard.target(ctx, str_arg(&args, "path")?).await?;
        if offset >= target.len && !(offset == 0 && target.len == 0) {
            return Err(ToolError::InvalidArguments(format!(
                "offset {offset} is past the end of {} ({} bytes)",
                target.display, target.len
            )));
        }
        let guard = self.guard.clone();
        blocking(move || {
            let bytes = guard.read_range(&target, offset, length as usize)?;
            let mut text = format!(
                "{} ({} bytes), offset 0x{offset:x}, {} bytes shown\n",
                target.display,
                target.len,
                bytes.len()
            );
            text.push_str(&dump(&bytes, offset));
            let more = offset + (bytes.len() as u64) < target.len;
            if more {
                text.push_str(&format!(
                    "[... file continues; next offset {} ...]\n",
                    offset + bytes.len() as u64
                ));
            }
            let data = json!({"path": target.display, "offset": offset, "length": bytes.len(), "file_size": target.len});
            Ok(output(text, data, false))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dump_format() {
        let out = dump(b"ABCDEFGHIJKLMNOP\x00\x01<", 0x10);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("00000010  41 42 43 44 45 46 47 48  49 4a"));
        assert!(lines[0].ends_with("|ABCDEFGHIJKLMNOP|"));
        assert!(lines[1].starts_with("00000020  00 01 3c"));
        assert!(lines[1].ends_with("|..<|"));
        assert_eq!(dump(&[], 0), "");
    }
}
