//! `re.identify`: file type from magic bytes, size and hashes.

use crate::common::{assessment, blocking, describe, hex, output, path_schema, str_arg};
use crate::guard::Guard;
use aai_tools::{CallAssessment, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use async_trait::async_trait;
use md5::Md5;
use serde_json::{Value, json};
use sha1::Sha1;
use sha2::{Digest, Sha256};

/// What the leading bytes say a file is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Kind {
    /// Short machine-friendly id, such as `pe`, `elf`, `zip`.
    pub id: &'static str,
    /// Human-readable description.
    pub detail: String,
}

fn kind(id: &'static str, detail: impl Into<String>) -> Kind {
    Kind {
        id,
        detail: detail.into(),
    }
}

fn u32_le(data: &[u8], at: usize) -> Option<u32> {
    let b = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn u32_be(data: &[u8], at: usize) -> Option<u32> {
    let b = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// Simple signatures at offset 0: (magic, id, description).
const SIGNATURES: &[(&[u8], &str, &str)] = &[
    (b"\x7fELF", "elf", "ELF executable or object"),
    (b"\xfe\xed\xfa\xce", "macho", "Mach-O 32-bit (big-endian)"),
    (
        b"\xce\xfa\xed\xfe",
        "macho",
        "Mach-O 32-bit (little-endian)",
    ),
    (b"\xfe\xed\xfa\xcf", "macho", "Mach-O 64-bit (big-endian)"),
    (
        b"\xcf\xfa\xed\xfe",
        "macho",
        "Mach-O 64-bit (little-endian)",
    ),
    (
        b"PK\x03\x04",
        "zip",
        "ZIP archive (also JAR, APK, DOCX/XLSX, NuGet, VSIX)",
    ),
    (b"PK\x05\x06", "zip", "ZIP archive (empty)"),
    (b"%PDF-", "pdf", "PDF document"),
    (b"\x89PNG\r\n\x1a\n", "png", "PNG image"),
    (b"\xff\xd8\xff", "jpeg", "JPEG image"),
    (b"GIF87a", "gif", "GIF image"),
    (b"GIF89a", "gif", "GIF image"),
    (b"7z\xbc\xaf\x27\x1c", "7z", "7-Zip archive"),
    (b"Rar!\x1a\x07", "rar", "RAR archive"),
    (b"\x1f\x8b", "gzip", "gzip compressed data"),
    (b"BZh", "bzip2", "bzip2 compressed data"),
    (b"\xfd7zXZ\x00", "xz", "xz compressed data"),
    (b"\x28\xb5\x2f\xfd", "zstd", "Zstandard compressed data"),
    (b"MSCF", "cab", "Microsoft Cabinet archive"),
    (b"SQLite format 3\x00", "sqlite", "SQLite 3 database"),
    (b"\x00asm", "wasm", "WebAssembly module"),
    (b"dex\n", "dex", "Android Dalvik executable (DEX)"),
    (
        b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1",
        "ole",
        "OLE compound file (MSI, legacy Office)",
    ),
    (
        b"L\x00\x00\x00\x01\x14\x02\x00",
        "lnk",
        "Windows shortcut (LNK)",
    ),
    (b"!<arch>\n", "ar", "Unix ar archive (static library, .deb)"),
    (b"\xca\xfe\xd0\x0d", "pack200", "Java Pack200 archive"),
    (b"#!", "script", "script with an interpreter line"),
    (b"\xef\xbb\xbf", "text", "UTF-8 text with byte-order mark"),
    (b"\xff\xfe", "text", "UTF-16LE text with byte-order mark"),
    (b"\xfe\xff", "text", "UTF-16BE text with byte-order mark"),
];

/// Identify `data` from its leading bytes. Never panics on short input.
pub(crate) fn identify(data: &[u8]) -> Kind {
    if data.is_empty() {
        return kind("empty", "empty file");
    }
    if data.starts_with(b"MZ") {
        return identify_mz(data);
    }
    if data.starts_with(b"\xca\xfe\xba\xbe") {
        // Shared by universal Mach-O and Java class files: a fat header has a
        // small architecture count where a class file has its version.
        return match u32_be(data, 4) {
            Some(n) if n > 0 && n < 40 => kind(
                "macho_fat",
                format!("Mach-O universal binary ({n} architectures)"),
            ),
            Some(_) => kind("java_class", "Java class file"),
            None => kind("data", "truncated (CAFEBABE magic only)"),
        };
    }
    if let Some((_, id, detail)) = SIGNATURES.iter().find(|(m, _, _)| data.starts_with(m)) {
        return kind(id, *detail);
    }
    if data.get(257..262) == Some(b"ustar") {
        return kind("tar", "POSIX tar archive");
    }
    let sample = &data[..data.len().min(4096)];
    if let Ok(text) = std::str::from_utf8(sample) {
        let printable = text
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
            .count();
        if printable * 100 >= text.chars().count() * 95 {
            return kind("text", "text (UTF-8)");
        }
    }
    kind("data", "unrecognised binary data")
}

fn identify_mz(data: &[u8]) -> Kind {
    let Some(pe_at) = u32_le(data, 0x3c) else {
        return kind("mz", "DOS MZ executable (truncated header)");
    };
    let pe_at = pe_at as usize;
    if data.get(pe_at..pe_at.saturating_add(4)) != Some(b"PE\0\0") {
        return kind("mz", "DOS MZ executable (no PE header)");
    }
    let chars = data
        .get(pe_at + 22..pe_at + 24)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .unwrap_or(0);
    let magic = data
        .get(pe_at + 24..pe_at + 26)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .unwrap_or(0);
    let bits = match magic {
        0x10b => "PE32",
        0x20b => "PE32+",
        _ => "PE (unknown optional header)",
    };
    let role = if chars & 0x2000 != 0 {
        "DLL"
    } else {
        "executable"
    };
    kind("pe", format!("Windows {bits} {role}"))
}

/// MD5, SHA-1 and SHA-256 of `data`, lowercase hex.
pub(crate) fn hashes(data: &[u8]) -> (String, String, String) {
    (
        hex(&Md5::digest(data)),
        hex(&Sha1::digest(data)),
        hex(&Sha256::digest(data)),
    )
}

pub(crate) struct ReIdentify {
    d: ToolDescriptor,
    guard: Guard,
}

impl ReIdentify {
    pub fn new(guard: Guard) -> Self {
        Self {
            d: describe(
                "re.identify",
                "Identify file",
                "Identify a file in the workspace from its magic bytes and report its size and MD5, SHA-1 and \
                 SHA-256 hashes. Read-only; the file is never run or opened by another program.",
                path_schema(json!({})),
                "file type, size in bytes and hashes",
            ),
            guard,
        }
    }
}

#[async_trait]
impl Tool for ReIdentify {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.d
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        Ok(assessment(&self.d, args))
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let target = self.guard.target(ctx, str_arg(&args, "path")?).await?;
        let guard = self.guard.clone();
        blocking(move || {
            let data = guard.read_all(&target)?;
            let k = identify(&data);
            let (md5, sha1, sha256) = hashes(&data);
            let content = format!(
                "file: {}\ntype: {} ({})\nsize: {} bytes\nmd5: {md5}\nsha1: {sha1}\nsha256: {sha256}\n",
                target.display,
                k.id,
                k.detail,
                data.len()
            );
            let data = json!({
                "path": target.display, "type": k.id, "description": k.detail, "size": data.len(),
                "md5": md5, "sha1": sha1, "sha256": sha256,
            });
            Ok(output(content, data, false))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_magics() {
        assert_eq!(identify(b"").id, "empty");
        assert_eq!(identify(b"\x7fELF\x02\x01").id, "elf");
        assert_eq!(identify(b"PK\x03\x04rest").id, "zip");
        assert_eq!(
            identify(b"\xca\xfe\xba\xbe\x00\x00\x00\x02").id,
            "macho_fat"
        );
        assert_eq!(
            identify(b"\xca\xfe\xba\xbe\x00\x00\x00\x34").id,
            "java_class"
        );
        assert_eq!(identify(b"\xca\xfe\xba").id, "data");
        assert_eq!(identify(b"hello world\n").id, "text");
        assert_eq!(identify(&[0u8, 1, 2, 3, 0xff, 0xfe, 0x80]).id, "data");
    }

    #[test]
    fn mz_variants_and_truncation() {
        assert_eq!(identify(b"MZ").id, "mz");
        let mut pe = vec![0u8; 0x100];
        pe[0..2].copy_from_slice(b"MZ");
        pe[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        assert_eq!(identify(&pe).id, "mz");
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        pe[0x98..0x9a].copy_from_slice(&0x20bu16.to_le_bytes());
        let k = identify(&pe);
        assert_eq!(k.id, "pe");
        assert!(k.detail.contains("PE32+"), "{}", k.detail);
        // e_lfanew pointing past the end, or at usize overflow, is not a panic.
        pe[0x3c..0x40].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(identify(&pe).id, "mz");
    }

    #[test]
    fn hashes_of_abc() {
        let (m, s1, s256) = hashes(b"abc");
        assert_eq!(m, "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(s1, "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            s256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
