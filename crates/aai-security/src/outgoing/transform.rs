//! Undoing simple disguises: pieces of a string put together again, and
//! base64, hex and percent-encoding.

use regex::Regex;
use std::sync::LazyLock;

/// Separates texts that are checked together (the fields of a tool call).
/// Nothing matches across it except a secret that was cut there.
pub const FIELD_BREAK: char = '\0';

/// `" + "`, `' '`, `","`, a backslash at the end of a line, a string that
/// goes on in the next line, invisible characters, the border of two fields.
static GLUE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        "[\"'`]\\s*(?:\\+|\\.|&|,|\\|\\|)?\\s*[\"'`]|\\\\\r?\n[ \t]*|\
         [\u{200B}-\u{200F}\u{2060}-\u{2064}\u{FEFF}\u{00AD}\u{0}]+",
    )
    .ok()
});

/// Base64 (both alphabets), also wrapped over several lines.
static BASE64_RUN: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"[A-Za-z0-9+/_-]{20,}(?:\r?\n[ \t]*[A-Za-z0-9+/_-]{4,})*={0,2}").ok()
});

static HEX_RUN: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?:[0-9A-Fa-f]{2}[ :]?){16,}").ok());

static PERCENT_RUN: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"[^\s"'<>\x00%]*(?:%[0-9A-Fa-f]{2}[^\s"'<>\x00%]*)+"#).ok());

/// Longest encoded run that is decoded; the rest of a longer one is not.
const MAX_RUN: usize = 4 * 1024 * 1024;

/// A text with parts taken out, and where each remaining byte came from.
pub(super) struct Shortened {
    pub text: String,
    /// `(position in text, position in the original)` at each cut.
    cuts: Vec<(usize, usize)>,
}

impl Shortened {
    fn at(&self, pos: usize) -> usize {
        let i = self.cuts.partition_point(|(here, _)| *here <= pos);
        match i.checked_sub(1).and_then(|i| self.cuts.get(i)) {
            Some((here, there)) => there + (pos - here),
            None => pos,
        }
    }

    pub fn original(&self, start: usize, end: usize) -> (usize, usize) {
        (self.at(start), self.at(end.saturating_sub(1)) + 1)
    }
}

/// `text` with the pieces of split strings put together; `None` when there
/// is nothing to put together.
pub(super) fn without_glue(text: &str) -> Option<Shortened> {
    let re = GLUE.as_ref()?;
    let mut out = String::with_capacity(text.len());
    let mut cuts = Vec::new();
    let mut from = 0;
    for m in re.find_iter(text) {
        out.push_str(&text[from..m.start()]);
        from = m.end();
        cuts.push((out.len(), from));
    }
    if cuts.is_empty() {
        return None;
    }
    out.push_str(&text[from..]);
    Some(Shortened { text: out, cuts })
}

pub(super) struct Decoded {
    pub text: String,
    /// The encoded run in the original text.
    pub start: usize,
    pub end: usize,
}

/// Every run of `text` that decodes to readable text.
pub(super) fn decoded_runs(text: &str) -> Vec<Decoded> {
    let mut out = Vec::new();
    let mut add = |bytes: Option<Vec<u8>>, start: usize, end: usize| {
        if let Some(text) = bytes.and_then(readable) {
            out.push(Decoded { text, start, end });
        }
    };
    if let Some(re) = BASE64_RUN.as_ref() {
        for m in re.find_iter(text) {
            let run = clip(m.as_str());
            add(base64(run), m.start(), m.end());
            // `https://host/path/<base64>`: a slash is also a base64 letter.
            if run.contains('/') {
                let mut at = m.start();
                for piece in run.split('/') {
                    if piece.len() >= 20 {
                        add(base64(piece), at, at + piece.len());
                    }
                    at += piece.len() + 1;
                }
            }
        }
    }
    if let Some(re) = HEX_RUN.as_ref() {
        for m in re.find_iter(text) {
            add(hex(clip(m.as_str())), m.start(), m.end());
        }
    }
    if let Some(re) = PERCENT_RUN.as_ref() {
        for m in re.find_iter(text) {
            add(Some(percent(clip(m.as_str()))), m.start(), m.end());
        }
    }
    out
}

/// The run, cut to the longest that is decoded. Runs are ASCII except the
/// percent-encoded ones, so a cut may have to move back.
fn clip(run: &str) -> &str {
    let mut end = run.len().min(MAX_RUN);
    while !run.is_char_boundary(end) {
        end -= 1;
    }
    &run[..end]
}

fn base64(run: &str) -> Option<Vec<u8>> {
    let mut clean: Vec<u8> = run
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .map(|b| match b {
            b'-' => b'+',
            b'_' => b'/',
            b => b,
        })
        .collect();
    // One letter too many carries no byte; bits left over are ignored.
    if clean.len() % 4 == 1 {
        clean.pop();
    }
    data_encoding::BASE64_NOPAD.decode(&clean).ok().or_else(|| {
        clean.truncate(clean.len() / 4 * 4);
        data_encoding::BASE64_NOPAD.decode(&clean).ok()
    })
}

fn hex(run: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = run
        .bytes()
        .filter(u8::is_ascii_hexdigit)
        .map(|b| b.to_ascii_lowercase())
        .collect();
    data_encoding::HEXLOWER.decode(&clean).ok()
}

fn percent(run: &str) -> Vec<u8> {
    let b = run.as_bytes();
    let digit = |i: usize| b.get(i).and_then(|c| char::from(*c).to_digit(16));
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], digit(i + 1), digit(i + 2)) {
            (b'%', Some(hi), Some(lo)) => {
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Bytes that are text. Identifiers and checksums decode to noise.
fn readable(bytes: Vec<u8>) -> Option<String> {
    let text = String::from_utf8(bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    let (mut good, mut all) = (0usize, 0usize);
    for c in text.chars() {
        all += 1;
        good += usize::from(c == ' ' || c.is_ascii_graphic() || c.is_ascii_whitespace());
    }
    (all >= 8 && good * 10 >= all * 8).then_some(text)
}
