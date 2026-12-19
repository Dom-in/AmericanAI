//! Shared fixtures: an in-memory database, a registry with the RE tools and
//! a temporary workspace; plus generators for small ELF and ZIP files.
#![allow(dead_code)]

use aai_core::id::{EmployeeId, RunId};
use aai_retools::{ReLimits, perm, register_re_tools_with};
use aai_storage::Db;
use aai_tools::{PermissionSet, ToolContext, ToolRegistry, ToolResult, ToolStatus, Workspace};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub struct Fixture {
    pub db: Db,
    pub registry: ToolRegistry,
    pub dir: tempfile::TempDir,
    pub workspace: Workspace,
}

impl Fixture {
    /// RE tools whose roots are `roots` (relative to the workspace; created).
    pub async fn with(roots: &[&str], limits: ReLimits) -> Self {
        let db = Db::open_in_memory().await.expect("in-memory database");
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::new(dir.path()).unwrap();
        let roots: Vec<PathBuf> = roots
            .iter()
            .map(|r| {
                let p = dir.path().join(r);
                std::fs::create_dir_all(&p).unwrap();
                p
            })
            .collect();
        let mut registry = ToolRegistry::new(db.pool().clone());
        register_re_tools_with(&mut registry, &roots, limits).expect("RE tools register");
        Self {
            db,
            registry,
            dir,
            workspace,
        }
    }

    pub async fn new() -> Self {
        Self::with(&[], ReLimits::default()).await
    }

    /// Default approval policy, holding only `re.analyze` plus `extra`.
    pub fn ctx(&self, extra: &[&str]) -> ToolContext {
        let mut permissions: PermissionSet = extra.iter().copied().collect();
        permissions.grant(perm::RE_ANALYZE);
        ToolContext::new(RunId::new(), EmployeeId::new(), self.workspace.clone())
            .with_permissions(permissions)
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    pub fn write(&self, rel: &str, bytes: &[u8]) {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, bytes).unwrap();
    }

    pub async fn call(&self, tool: &str, args: Value) -> ToolResult {
        self.registry.invoke(&self.ctx(&[]), tool, args).await
    }

    /// Call and require success; every RE result must be untrusted.
    pub async fn ok(&self, tool: &str, args: Value) -> ToolResult {
        let r = self.call(tool, args).await;
        assert_eq!(r.status, ToolStatus::Success, "{tool}: {:?}", r.error);
        assert!(r.untrusted, "{tool} output must be marked untrusted");
        r
    }

    /// Call and require a tool error with `code`.
    pub async fn fails(&self, tool: &str, args: Value, code: &str) -> ToolResult {
        let r = self.call(tool, args).await;
        assert!(r.is_error(), "{tool} should fail: {}", r.content);
        let got = r.error.as_ref().map(|e| e.code.as_str()).unwrap_or("");
        assert_eq!(got, code, "{tool}: {:?}", r.error);
        r
    }
}

/// A minimal little-endian ELF64 x86-64 executable: header, one program
/// header, a `.text` and a `.shstrtab` section.
pub fn tiny_elf() -> Vec<u8> {
    let shstrtab = b"\0.text\0.shstrtab\0";
    let text = [0x90u8, 0x90, 0xc3, 0x00]; // nop; nop; ret
    let text_off = 64 + 56;
    let str_off = text_off + text.len();
    let sh_off = (str_off + shstrtab.len()).next_multiple_of(8);
    let mut b = vec![0u8; sh_off + 3 * 64];
    b[0..4].copy_from_slice(b"\x7fELF");
    b[4] = 2; // 64-bit
    b[5] = 1; // little-endian
    b[6] = 1; // version
    put16(&mut b, 16, 2); // ET_EXEC
    put16(&mut b, 18, 0x3e); // x86-64
    put32(&mut b, 20, 1);
    put64(&mut b, 24, 0x400000 + text_off as u64); // entry
    put64(&mut b, 32, 64); // phoff
    put64(&mut b, 40, sh_off as u64); // shoff
    put16(&mut b, 52, 64); // ehsize
    put16(&mut b, 54, 56); // phentsize
    put16(&mut b, 56, 1); // phnum
    put16(&mut b, 58, 64); // shentsize
    put16(&mut b, 60, 3); // shnum
    put16(&mut b, 62, 2); // shstrndx
    // PT_LOAD r-x covering the file.
    put32(&mut b, 64, 1);
    put32(&mut b, 68, 5);
    put64(&mut b, 72 + 8, 0x400000);
    put64(&mut b, 72 + 16, 0x400000);
    let total = b.len() as u64;
    put64(&mut b, 72 + 24, total);
    put64(&mut b, 72 + 32, total);
    put64(&mut b, 72 + 40, 0x1000);
    b[text_off..text_off + text.len()].copy_from_slice(&text);
    b[str_off..str_off + shstrtab.len()].copy_from_slice(shstrtab);
    // Section 1: .text
    let s1 = sh_off + 64;
    put32(&mut b, s1, 1);
    put32(&mut b, s1 + 4, 1); // PROGBITS
    put64(&mut b, s1 + 8, 6); // ALLOC|EXEC
    put64(&mut b, s1 + 16, 0x400000 + text_off as u64);
    put64(&mut b, s1 + 24, text_off as u64);
    put64(&mut b, s1 + 32, text.len() as u64);
    put64(&mut b, s1 + 48, 1);
    // Section 2: .shstrtab
    let s2 = sh_off + 128;
    put32(&mut b, s2, 7);
    put32(&mut b, s2 + 4, 3); // STRTAB
    put64(&mut b, s2 + 24, str_off as u64);
    put64(&mut b, s2 + 32, shstrtab.len() as u64);
    put64(&mut b, s2 + 48, 1);
    b
}

/// A ZIP archive of stored (uncompressed) entries, built by hand.
pub fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let header = |sig: u32, central: bool| {
            let mut h = Vec::new();
            h.extend_from_slice(&sig.to_le_bytes());
            if central {
                h.extend_from_slice(&20u16.to_le_bytes()); // made by
            }
            h.extend_from_slice(&20u16.to_le_bytes()); // needed
            h.extend_from_slice(&0u16.to_le_bytes()); // flags
            h.extend_from_slice(&0u16.to_le_bytes()); // stored
            h.extend_from_slice(&0u16.to_le_bytes()); // time
            h.extend_from_slice(&0x21u16.to_le_bytes()); // date 1980-01-01
            h.extend_from_slice(&crc.to_le_bytes());
            h.extend_from_slice(&(data.len() as u32).to_le_bytes());
            h.extend_from_slice(&(data.len() as u32).to_le_bytes());
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes()); // extra
            if central {
                h.extend_from_slice(&[0u8; 8]); // comment len, disk, int attr, ext attr (2+2+2+... )
                h.extend_from_slice(&[0u8; 2]);
                h.extend_from_slice(&offset.to_le_bytes());
            }
            h.extend_from_slice(name.as_bytes());
            h
        };
        let local = header(0x0403_4b50, false);
        let cent = header(0x0201_4b50, true);
        out.extend_from_slice(&local);
        out.extend_from_slice(data);
        central.extend_from_slice(&cent);
    }
    let cd_offset = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn put16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_le_bytes());
}
fn put32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
fn put64(b: &mut [u8], at: usize, v: u64) {
    b[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

/// Directory junction on Windows (needs no privilege), symlink elsewhere.
/// Returns false when the link cannot be made in this environment.
pub fn make_dir_link(link: &Path, target: &Path) -> bool {
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
}

/// The running test binary: a real PE on Windows, ELF on Linux, Mach-O on macOS.
pub fn own_binary() -> Vec<u8> {
    std::fs::read(std::env::current_exe().unwrap()).unwrap()
}
