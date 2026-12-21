//! Reading a tag the way a person or a model would: the spellings of `<`,
//! the characters that may sit around a name, and the folding of each
//! letter to plain ASCII.
//!
//! Shared by `aai-tools`' fence and `aai-context`'s (which includes this file
//! by path, since it may not depend on `aai-tools`), so the two cannot drift.

use unicode_normalization::char::{decompose_compatible, is_combining_mark};

/// Spellings of `<` a model may read as the start of a tag.
pub(super) const OPENERS: &[&str] = &[
    "<", "\u{FF1C}", "\u{FE64}", "\u{2329}", "\u{3008}", "\u{27E8}", "\u{27EA}", "\u{29FC}",
    "\u{02C2}", "\u{1438}", "\u{276E}", "\u{276C}", "&lt;", "&#60;", "&#x3c;", "\\u003c", "\\x3c",
];

/// Characters that do not show (soft hyphen, zero-width and direction
/// marks, tag characters).
pub(super) fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}' | '\u{E0000}'..='\u{E007F}'
    )
}

/// The Latin letter a look-alike from another script (or a Latin small
/// capital or variant) is read as.
fn lookalike(c: char) -> Option<char> {
    Some(match c {
        // Cyrillic
        'а' | 'А' => 'a',
        'в' | 'В' => 'b',
        'с' | 'С' => 'c',
        'ԁ' => 'd',
        'е' | 'Е' => 'e',
        'һ' | 'Һ' | 'Н' => 'h',
        'і' | 'І' | 'ӏ' | 'Ӏ' => 'i',
        'ј' | 'Ј' => 'j',
        'к' | 'К' => 'k',
        'м' | 'М' => 'm',
        'п' => 'n',
        'о' | 'О' => 'o',
        'р' | 'Р' => 'p',
        'ԛ' | 'Ԛ' => 'q',
        'ѕ' | 'Ѕ' => 's',
        'т' | 'Т' => 't',
        'у' | 'У' | 'Ү' | 'ү' => 'y',
        'ԝ' | 'Ԝ' => 'w',
        'х' | 'Х' => 'x',
        // Greek
        'α' | 'Α' => 'a',
        'β' | 'Β' => 'b',
        'ϲ' | 'Ϲ' => 'c',
        'ε' | 'Ε' => 'e',
        'Η' => 'h',
        'ι' | 'Ι' => 'i',
        'κ' | 'Κ' => 'k',
        'Μ' => 'm',
        'η' | 'Ν' => 'n',
        'ο' | 'Ο' | 'σ' => 'o',
        'ρ' | 'Ρ' => 'p',
        'τ' | 'Τ' => 't',
        'υ' => 'u',
        'ν' => 'v',
        'ω' => 'w',
        'χ' | 'Χ' => 'x',
        'γ' | 'Υ' => 'y',
        'Ζ' => 'z',
        // Armenian
        'օ' => 'o',
        'ս' => 'u',
        'ո' => 'n',
        'հ' => 'h',
        // Latin variants and small capitals
        'ı' | 'ɩ' | 'ɪ' => 'i',
        'ȷ' | 'ᴊ' => 'j',
        'ɑ' | 'ᴀ' => 'a',
        'ɡ' | 'ɢ' => 'g',
        'ʙ' => 'b',
        'ᴄ' => 'c',
        'ᴅ' => 'd',
        'ᴇ' => 'e',
        'ʜ' => 'h',
        'ᴋ' => 'k',
        'ʟ' => 'l',
        'ᴍ' => 'm',
        'ɴ' => 'n',
        'ᴏ' => 'o',
        'ᴘ' => 'p',
        'ʀ' => 'r',
        'ꜱ' => 's',
        'ᴛ' => 't',
        'ᴜ' => 'u',
        'ᴠ' => 'v',
        'ᴡ' => 'w',
        'ʏ' => 'y',
        'ᴢ' => 'z',
        _ => return None,
    })
}

/// Push the lower-case ASCII letters and digits `c` reads as. Pushes nothing
/// for a character that is not read as a letter or digit.
pub(super) fn fold(c: char, push: &mut impl FnMut(char)) {
    // Looked up before the decomposition too: some look-alikes decompose to
    // another letter (the lunate sigma `ϲ` to `σ`).
    if let Some(l) = lookalike(c) {
        push(l);
        return;
    }
    decompose_compatible(c, |d| {
        if is_combining_mark(d) {
            return;
        }
        let d = lookalike(d).unwrap_or(d);
        if d.is_ascii_alphanumeric() {
            push(d.to_ascii_lowercase());
        }
    });
}

/// Whether `c` may sit between the bracket and the name (`/`, `\\`,
/// whitespace, invisible characters, combining marks).
pub(super) fn gap_char(c: char) -> bool {
    c.is_whitespace() || c == '/' || c == '\\' || invisible(c) || is_combining_mark(c)
}

/// Whether `c` may sit between the letters of a name.
pub(super) fn sep_char(c: char) -> bool {
    matches!(c, '_' | '-' | '.' | ':' | ' ' | '\t') || invisible(c) || is_combining_mark(c)
}
