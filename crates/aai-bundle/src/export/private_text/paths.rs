//! File paths, including folder and file names with spaces in them.

use super::shapes::file_ending;
use super::{Piece, PieceKind, piece, push_once};
use crate::scrub::PATH_REMOVED;

/// How many words after a path are searched for the rest of it.
const TAIL_WORDS: usize = 16;

/// Replace every file path of one line. When nothing shows where an unquoted
/// path ends, the words after it go to `kept`.
pub(super) fn remove(line: &str, removed: &mut Vec<Piece>, kept: &mut Vec<Piece>) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some((start, quote)) = next_path(rest) {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let (end, open) = match quote.and_then(|q| closing(tail, q)) {
            Some(end) => (end, false),
            None => path_end(tail),
        };
        push_once(removed, piece(PieceKind::Path, tail[..end].trim()));
        out.push_str(PATH_REMOVED);
        rest = &tail[end..];
        if open {
            let next: Vec<&str> = rest.split_whitespace().take(3).collect();
            let next = next.join(" ");
            if next.chars().any(char::is_alphanumeric) {
                push_once(kept, piece(PieceKind::Path, next));
            }
        }
    }
    out.push_str(rest);
    out
}

/// Where the next path starts, and the quote that closes it if one opened it.
fn next_path(s: &str) -> Option<(usize, Option<char>)> {
    let mut prev: Option<char> = None;
    let mut in_link = false;
    for (i, c) in s.char_indices() {
        let here = &s[i..];
        if c.is_whitespace() {
            in_link = false;
        } else if here.starts_with("://") {
            in_link = true;
        }
        let begins = prev.is_none_or(|p| !p.is_alphanumeric() && !matches!(p, '/' | '\\' | '.'));
        // The length of an IPv6 block ("2001:db8::/32") is no path.
        let block = c == '/' && s[..i].ends_with("::");
        if !in_link && begins && !block && starts_path(here) {
            let quote = match prev {
                Some('„') => Some('”'),
                Some('“') => Some('”'),
                Some('«') => Some('»'),
                Some('(') => Some(')'),
                Some('[') => Some(']'),
                Some('<') => Some('>'),
                Some(q @ ('"' | '\'' | '`')) => Some(q),
                _ => None,
            };
            return Some((i, quote));
        }
        // A word with a backslash in it is a path too ("shared\prices").
        if c == '\\' && !in_link && here[1..].starts_with(char::is_alphanumeric) {
            let opens = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '(' | '[' | '`');
            let start = match s[..i].char_indices().rev().find(|(_, c)| opens(*c)) {
                Some((p, c)) => p + c.len_utf8(),
                None => 0,
            };
            return Some((start, None));
        }
        prev = Some(c);
    }
    None
}

/// The closing quote: not the apostrophe in `O'Brien`.
fn closing(s: &str, quote: char) -> Option<usize> {
    s.match_indices(quote)
        .map(|(i, _)| i)
        .find(|&i| !s[i + quote.len_utf8()..].starts_with(char::is_alphanumeric))
}

pub(super) fn starts_path(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') {
        // "a://" is a link.
        return !s[1..].starts_with("://");
    }
    let named = |s: &str| s.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '.' | '_'));
    if let Some(rest) = s.strip_prefix("\\\\").or_else(|| s.strip_prefix("//")) {
        return named(rest.trim_start_matches(['?', '.', '\\']));
    }
    if let Some(rest) = s.strip_prefix('/') {
        return named(rest);
    }
    let lower = s.chars().take(8).collect::<String>().to_ascii_lowercase();
    if [
        "file:", "~/", "~\\", "./", "../", ".\\", "..\\", "$home", "${home}", "$env:",
    ]
    .iter()
    .any(|p| lower.starts_with(p))
    {
        return true;
    }
    // %USERPROFILE%\x and any other %NAME%
    s.strip_prefix('%')
        .and_then(|rest| rest.split_once('%'))
        .is_some_and(|(name, _)| {
            !name.is_empty()
                && name.len() <= 40
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

/// Punctuation that ends a word and is not part of it.
fn is_trailing(c: char) -> bool {
    !c.is_alphanumeric() && !matches!(c, '\\' | '/' | '_' | '-' | '%' | '&' | '+')
}

/// Where an unquoted path ends, and whether that is a guess. The path goes on
/// over spaces to the last word with a separator, and to the first file
/// ending after it.
fn path_end(s: &str) -> (usize, bool) {
    let words = words(s);
    let bare = |i: usize| words[i].1.trim_end_matches(is_trailing);
    let is_file = |i: usize| {
        let name = bare(i).rsplit(['\\', '/']).next().unwrap_or_default();
        file_ending(name).is_some()
    };
    // "and/or" does not continue a Windows path.
    let windows = words[0].1.contains('\\');
    let goes_on =
        |i: usize| is_file(i) || words[i].1.contains('\\') || !windows && words[i].1.contains('/');
    let end_of = |i: usize| words[i].0 + bare(i).len();
    let mut last = 0;
    loop {
        if is_file(last) {
            return (end_of(last), false);
        }
        let next = (last + 1..words.len().min(last + 1 + TAIL_WORDS))
            .take_while(|&i| !starts_path(words[i].1) && !words[i].1.contains("://"))
            .find(|&i| goes_on(i));
        match next {
            Some(i) => last = i,
            None => break,
        }
    }
    // A last folder whose name has spaces: take the capitalised words and
    // numbers that follow directly. The owner is shown what comes next.
    let closed = |i: usize| words[i].1.ends_with(is_trailing);
    while last + 1 < words.len()
        && !closed(last)
        && !starts_path(words[last + 1].1)
        && words[last + 1].1.starts_with(|c: char| {
            c.is_uppercase() || c.is_numeric() || matches!(c, '&' | '(' | '-' | '+')
        })
    {
        last += 1;
    }
    (end_of(last).max(1), !closed(last))
}

/// The words of a line with their start positions.
fn words(s: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut pos = 0;
    for part in s.split_inclusive(char::is_whitespace) {
        let word = part.trim_end_matches(char::is_whitespace);
        if !word.is_empty() {
            out.push((pos, word));
        }
        pos += part.len();
    }
    out
}
