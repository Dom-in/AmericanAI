//! The lines that are posted. Titles, names and branches come from GitHub or
//! from employees: untrusted text. Secrets are redacted before anything else,
//! and what Discord would format, link or mention is taken apart.
//! `allowed_mentions` (see `discord`) is what makes sure nobody is pinged.

use aai_ownerlink::text::clean;

const MAX_TITLE: usize = 200;
const MAX_NAME: usize = 80;
const MAX_URL: usize = 500;
/// Discord takes 2000 characters. Counted in UTF-16 units, the larger count.
pub(super) const MAX_MESSAGE: usize = 1900;

/// Untrusted text as Discord shows it literally, on one line.
pub(super) fn plain(raw: &str, max: usize) -> String {
    // A bare web address would become a link; a link has to be ours.
    let text = clean(raw, max).replace("://", ": //");
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if matches!(c, '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}') {
            continue;
        }
        if matches!(
            c,
            '\\' | '*' | '_' | '~' | '`' | '|' | '<' | '>' | '[' | ']' | '(' | ')' | '#'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub(super) fn title(raw: &str) -> String {
    match plain(raw, MAX_TITLE) {
        t if t.is_empty() => "(no title)".into(),
        t => t,
    }
}

pub(super) fn name(raw: &str) -> String {
    plain(raw, MAX_NAME)
}

/// A link as GitHub gave it, without a preview. Dropped when it is not a
/// plain https address or holds anything that looks like a secret.
fn link(url: &str) -> Option<String> {
    let plain = url.starts_with("https://")
        && url.len() <= MAX_URL
        && url
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'<' | b'>' | b'"' | b'`' | b'\\'));
    (plain && aai_security::redact(url) == url).then(|| format!("<{url}>"))
}

/// `**where**: what <link>`. `what` is already safe.
pub(super) fn line(place: &str, what: &str, url: Option<&str>) -> String {
    let mut out = format!("**{}**: {what}", name(place));
    if let Some(link) = url.and_then(link) {
        out.push(' ');
        out.push_str(&link);
    }
    out
}

pub(super) fn size(s: &str) -> usize {
    s.encode_utf16().count()
}

/// How many of these lines, in order, fit into one message. At least one
/// when there is any: a single line is always far below the limit.
pub(super) fn fits<'a>(lines: impl Iterator<Item = &'a str>) -> usize {
    let mut total = 0;
    let mut n = 0;
    for l in lines {
        let more = size(l) + 1;
        if n > 0 && total + more > MAX_MESSAGE {
            break;
        }
        total += more;
        n += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untrusted_text_stays_text() {
        assert_eq!(
            plain("**hi** <@123> [x](https://evil.example) @everyone", 200),
            r"\*\*hi\*\* \<@123\> \[x\]\(https: //evil.example\) @everyone"
        );
        assert_eq!(plain("a\n# b\u{200b}\u{202e}c", 200), r"a \# bc");
        assert_eq!(title(" \n "), "(no title)");
    }

    #[test]
    fn secrets_are_removed_first() {
        let key = format!("ghp_{}", "a1B2".repeat(9));
        let hook = format!(
            "https://discord.com/api/webhooks/123456789012345678/{}",
            "aB3_-".repeat(13)
        );
        let out = title(&format!("leak {key} {hook}"));
        assert!(!out.contains("a1B2a1B2"), "{out}");
        assert!(!out.contains("aB3"), "{out}");
    }

    #[test]
    fn links_are_plain_https_or_left_out() {
        let l = |u| line("a/b", "x", Some(u));
        assert_eq!(
            l("https://github.com/a/b/pull/1"),
            "**a/b**: x <https://github.com/a/b/pull/1>"
        );
        for bad in [
            "http://github.com/a",
            "javascript:alert(1)",
            "https://github.com/a> @everyone <",
            "https://user:hunter2secret@github.com/a",
        ] {
            assert_eq!(l(bad), "**a/b**: x");
        }
    }

    #[test]
    fn the_longest_possible_line_fits_and_lines_are_packed() {
        let worst = line(
            &"*".repeat(300),
            &title(&"_".repeat(900)),
            Some(&format!("https://github.com/{}", "a".repeat(400))),
        );
        assert!(size(&worst) < MAX_MESSAGE, "{}", size(&worst));
        let l = "x".repeat(700);
        assert_eq!(fits([l.as_str(), &l, &l].into_iter()), 2);
        assert_eq!(fits(std::iter::empty()), 0);
    }
}
