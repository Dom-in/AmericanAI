//! File classification: which language a file is, and which files are
//! never worth indexing (binaries and assets).

use serde::{Deserialize, Serialize};

/// Languages with a symbol extractor. Every other text file is still indexed
/// (for `code.grep` and the per-folder counts) under its [`language_name`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    Rust,
    Lua,
    CSharp,
    JavaScript,
    TypeScript,
    Python,
    PowerShell,
}

impl Lang {
    /// The language of a path by its extension, if it has an extractor.
    pub fn of_path(path: &str) -> Option<Self> {
        Some(match extension(path).as_str() {
            "rs" => Self::Rust,
            "lua" => Self::Lua,
            "cs" => Self::CSharp,
            "js" | "mjs" | "cjs" | "jsx" => Self::JavaScript,
            "ts" | "mts" | "cts" | "tsx" => Self::TypeScript,
            "py" | "pyi" => Self::Python,
            "ps1" | "psm1" => Self::PowerShell,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Lua => "lua",
            Self::CSharp => "csharp",
            Self::JavaScript => "javascript",
            Self::TypeScript => "typescript",
            Self::Python => "python",
            Self::PowerShell => "powershell",
        }
    }
}

/// Lowercased extension of the last path component ("" when there is none).
pub fn extension(path: &str) -> String {
    let base = path.rsplit('/').next().unwrap_or(path);
    match base.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext.to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Display language for the per-folder counts of the repo map.
pub fn language_name(path: &str) -> &'static str {
    if let Some(lang) = Lang::of_path(path) {
        return lang.name();
    }
    match extension(path).as_str() {
        "html" | "htm" => "html",
        "css" => "css",
        "scss" | "sass" | "less" => "scss",
        "json" | "jsonc" => "json",
        "toml" => "toml",
        "yml" | "yaml" => "yaml",
        "md" | "markdown" => "markdown",
        "xml" | "csproj" | "props" | "targets" | "resx" | "xaml" => "xml",
        "sql" => "sql",
        "sh" | "bash" => "shell",
        "bat" | "cmd" => "batch",
        "c" | "h" => "c",
        "cpp" | "cc" | "hpp" | "cxx" => "cpp",
        "go" => "go",
        "java" | "kt" => "jvm",
        "txt" => "text",
        "sln" => "solution",
        "vue" | "svelte" => "web-component",
        _ => "other",
    }
}

/// Extensions of binary and asset files, skipped without being opened.
/// Includes GTA V / FiveM stream assets, which game-mod repositories carry.
const BINARY_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "bmp", "ico", "webp", "tga", "dds", "psd", "svgz", "exe", "dll",
    "pdb", "so", "dylib", "a", "lib", "o", "obj", "class", "jar", "wasm", "rlib", "rmeta", "zip",
    "gz", "tgz", "bz2", "xz", "7z", "rar", "zst", "pdf", "doc", "docx", "xls", "xlsx", "ppt",
    "pptx", "ttf", "otf", "woff", "woff2", "eot", "mp3", "ogg", "wav", "flac", "mp4", "webm",
    "mov", "avi", "mkv", "db", "sqlite", "sqlite3", "bin", "dat", "pak", "nupkg", "msi", "cab",
    "iso", "ytd", "ydr", "yft", "ymap", "ytyp", "ybn", "ynv", "ycd", "awc", "rpf", "gfx",
];

/// Whether a path is a binary or asset by its extension.
pub fn is_binary_extension(path: &str) -> bool {
    let ext = extension(path);
    !ext.is_empty() && BINARY_EXTENSIONS.contains(&ext.as_str())
}

/// Whether file content looks binary (a NUL byte in the first 8 KiB).
pub fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|b| *b == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification() {
        assert_eq!(Lang::of_path("src/lib.rs"), Some(Lang::Rust));
        assert_eq!(Lang::of_path("a/B.CS"), Some(Lang::CSharp));
        assert_eq!(Lang::of_path("x.tsx"), Some(Lang::TypeScript));
        assert_eq!(Lang::of_path("Makefile"), None);
        assert_eq!(extension(".gitignore"), "");
        assert_eq!(language_name("web/style.css"), "css");
        assert_eq!(language_name("README"), "other");
        assert!(is_binary_extension("stream/car.ytd"));
        assert!(!is_binary_extension("client.lua"));
        assert!(looks_binary(b"ab\0c"));
    }
}
