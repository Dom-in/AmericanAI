//! What an attached file really is, decided from its bytes. The file name
//! and any type the webview claims are never trusted.

use serde::{Deserialize, Serialize};

/// Largest picture. Sent as base64 it stays under 5 MiB, the smallest
/// per-picture limit among the providers the app talks to.
pub const MAX_IMAGE_BYTES: usize = 3_932_160;
/// Largest text file: roughly 50,000 tokens.
pub const MAX_TEXT_BYTES: usize = 200 * 1024;
/// Files on one message or task.
pub const MAX_PER_TARGET: usize = 5;
/// Files one person may have picked and not sent yet, in number and size.
/// Four full messages of pictures fit; the data drive does not fill up.
pub const MAX_WAITING_FILES: usize = 20;
pub const MAX_WAITING_BYTES: usize = 40 * 1024 * 1024;
const MAX_NAME_CHARS: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    Image,
    Text,
    /// A recorded voice message. Only the app itself makes one, and it is never
    /// sent to anyone: the message's text is what was said in it.
    Voice,
}

impl AttachmentKind {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Text => "text",
            Self::Voice => "voice",
        }
    }
    pub(super) fn parse(s: &str) -> Option<Self> {
        [Self::Image, Self::Text, Self::Voice]
            .into_iter()
            .find(|k| k.as_str() == s)
    }
}

/// Why a file was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Refusal {
    Empty,
    TooLarge {
        limit_bytes: usize,
    },
    /// Neither a supported picture nor plain UTF-8 text.
    NotSupported,
    /// The person already has this many files, or this many bytes, picked
    /// and not sent. Sending or removing some makes room.
    TooManyWaiting {
        limit_files: usize,
        limit_bytes: usize,
    },
}

/// Recognise a file by content. Returns its kind and media type.
pub fn recognise(bytes: &[u8]) -> Result<(AttachmentKind, &'static str), Refusal> {
    if bytes.is_empty() {
        return Err(Refusal::Empty);
    }
    let (kind, media_type, limit) = if let Some(media_type) = image_type(bytes) {
        (AttachmentKind::Image, media_type, MAX_IMAGE_BYTES)
    } else if is_text(bytes) {
        (AttachmentKind::Text, "text/plain", MAX_TEXT_BYTES)
    } else {
        return Err(Refusal::NotSupported);
    };
    if bytes.len() > limit {
        return Err(Refusal::TooLarge { limit_bytes: limit });
    }
    Ok((kind, media_type))
}

/// The four picture formats every vision provider takes.
fn image_type(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if b.len() >= 12 && b.starts_with(b"RIFF") && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// UTF-8 without control characters other than the usual white space.
fn is_text(b: &[u8]) -> bool {
    // A PDF can be pure ASCII; as text it would be gibberish to a model.
    !b.starts_with(b"%PDF-")
        && std::str::from_utf8(b).is_ok_and(|s| {
            s.chars()
                .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t' | '\u{c}'))
        })
}

/// The name to show: the last path segment on one line, with control and
/// text-direction characters removed (they can disguise an extension).
pub fn clean_name(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
        })
        .take(MAX_NAME_CHARS)
        .collect();
    let clean = clean.trim();
    if clean.is_empty() {
        "file".into()
    } else {
        clean.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_content_decides_not_the_name() {
        let kind = |b: &[u8]| recognise(b).map(|(k, m)| (k, m.to_string()));
        for (bytes, media) in [
            (&b"\x89PNG\r\n\x1a\nrest"[..], "image/png"),
            (b"\xFF\xD8\xFF\xE0rest", "image/jpeg"),
            (b"GIF89arest", "image/gif"),
            (b"RIFF\x01\x02\x03\x04WEBPrest", "image/webp"),
        ] {
            assert_eq!(kind(bytes), Ok((AttachmentKind::Image, media.into())));
        }
        assert_eq!(
            kind("zażółć\r\n\tgęślą".as_bytes()),
            Ok((AttachmentKind::Text, "text/plain".into()))
        );
        for bytes in [
            &b"MZ\x90\x00program"[..],
            b"PK\x03\x04zip",
            b"%PDF-1.7 ascii only",
            b"caf\xe9",
            b"escape \x1b[31m",
            b"RIFF\x01\x02\x03\x04WAVEfmt",
        ] {
            assert_eq!(kind(bytes), Err(Refusal::NotSupported), "{bytes:?}");
        }
        assert_eq!(kind(b""), Err(Refusal::Empty));
    }

    #[test]
    fn each_kind_has_its_own_limit() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.resize(MAX_IMAGE_BYTES, 0);
        assert!(recognise(&png).is_ok());
        png.push(0);
        let too_large = |limit_bytes| Err(Refusal::TooLarge { limit_bytes });
        assert_eq!(recognise(&png), too_large(MAX_IMAGE_BYTES));
        assert!(recognise(&vec![b'a'; MAX_TEXT_BYTES]).is_ok());
        assert_eq!(
            recognise(&vec![b'a'; MAX_TEXT_BYTES + 1]),
            too_large(MAX_TEXT_BYTES)
        );
    }

    #[test]
    fn names_are_for_showing_only() {
        assert_eq!(clean_name(r"C:\Users\me\..\notes.txt"), "notes.txt");
        assert_eq!(clean_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_name("a\u{202E}gnp.exe\n"), "agnp.exe");
        assert_eq!(clean_name(" / "), "file");
        assert_eq!(clean_name(&"x".repeat(500)).chars().count(), 120);
    }
}
