//! A small `.gitignore` matcher (no dependency on the `ignore` crate, which is
//! not in the workspace's Cargo.lock).
//!
//! Supported, per gitignore(5): `#` comments, blank lines, `!` negation (the
//! last matching pattern wins), a trailing `/` for directories, anchoring by a
//! leading or inner `/`, `*`, `?`, `**` (leading, trailing and inner) and
//! `[...]` character classes with ranges and `!`/`^` negation, `\` escapes,
//! and nested `.gitignore` files that apply below their own directory.
//! As in git, a file inside an ignored directory cannot be re-included
//! (the walker never descends into it). Not read: global excludes
//! (`core.excludesFile`).

/// One parsed pattern.
#[derive(Debug, Clone)]
struct Pattern {
    /// Directory of the `.gitignore` it came from ("" for the root).
    base: String,
    tokens: Vec<Token>,
    negated: bool,
    dir_only: bool,
    /// Matched against the path below `base` instead of the basename.
    anchored: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Char(char),
    /// `?`: one character other than `/`.
    One,
    /// `*`: any run of characters other than `/`.
    Star,
    /// `**`: anything, including `/`.
    DoubleStar,
    /// `[...]`: (ranges, negated).
    Class(Vec<(char, char)>, bool),
}

/// Rules gathered from every `.gitignore` seen so far, root first.
#[derive(Debug, Clone, Default)]
pub struct IgnoreStack {
    patterns: Vec<Pattern>,
}

impl IgnoreStack {
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of patterns, so a caller can [`truncate`](Self::truncate) back
    /// after leaving the directory a `.gitignore` belongs to.
    pub fn len(&self) -> usize {
        self.patterns.len()
    }

    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    pub fn truncate(&mut self, len: usize) {
        self.patterns.truncate(len);
    }

    /// Add the patterns of a `.gitignore` located in directory `base`
    /// (root-relative, forward slashes, "" for the root).
    pub fn add(&mut self, base: &str, text: &str) {
        for raw in text.lines() {
            if let Some(p) = parse_line(base, raw) {
                self.patterns.push(p);
            }
        }
    }

    /// Whether a root-relative path (forward slashes) is ignored.
    pub fn is_ignored(&self, rel: &str, is_dir: bool) -> bool {
        let mut ignored = false;
        for p in &self.patterns {
            if p.dir_only && !is_dir {
                continue;
            }
            let sub = if p.base.is_empty() {
                rel
            } else {
                match rel
                    .strip_prefix(p.base.as_str())
                    .and_then(|r| r.strip_prefix('/'))
                {
                    Some(sub) => sub,
                    None => continue,
                }
            };
            let subject = if p.anchored {
                sub
            } else {
                sub.rsplit('/').next().unwrap_or(sub)
            };
            if matches(&p.tokens, subject) {
                ignored = !p.negated;
            }
        }
        ignored
    }
}

fn parse_line(base: &str, raw: &str) -> Option<Pattern> {
    let line = raw.trim_end_matches(['\r', ' ', '\t']);
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let (negated, line) = match line.strip_prefix('!') {
        Some(rest) => (true, rest),
        None => (false, line.strip_prefix("\\!").map_or(line, |_| &line[1..])),
    };
    let dir_only = line.ends_with('/');
    let body = line.trim_end_matches('/');
    if body.is_empty() {
        return None;
    }
    let anchored = body.contains('/');
    let body = body.strip_prefix('/').unwrap_or(body);
    let tokens = tokenize(body);
    if tokens.is_empty() {
        return None;
    }
    Some(Pattern {
        base: base.to_string(),
        tokens,
        negated,
        dir_only,
        anchored,
    })
}

fn tokenize(glob: &str) -> Vec<Token> {
    let chars: Vec<char> = glob.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' if i + 1 < chars.len() => {
                out.push(Token::Char(chars[i + 1]));
                i += 2;
            }
            '*' if chars.get(i + 1) == Some(&'*') => {
                out.push(Token::DoubleStar);
                i += 2;
                while chars.get(i) == Some(&'*') {
                    i += 1;
                }
            }
            '*' => {
                out.push(Token::Star);
                i += 1;
            }
            '?' => {
                out.push(Token::One);
                i += 1;
            }
            '[' => match parse_class(&chars, i) {
                Some((token, next)) => {
                    out.push(token);
                    i = next;
                }
                None => {
                    out.push(Token::Char('['));
                    i += 1;
                }
            },
            c => {
                out.push(Token::Char(c));
                i += 1;
            }
        }
    }
    out
}

/// Parse `[...]` starting at `start`; returns the token and the index after `]`.
fn parse_class(chars: &[char], start: usize) -> Option<(Token, usize)> {
    let mut i = start + 1;
    let negated = matches!(chars.get(i), Some('!') | Some('^'));
    if negated {
        i += 1;
    }
    let mut ranges = Vec::new();
    let mut first = true;
    while i < chars.len() {
        let c = chars[i];
        if c == ']' && !first {
            return Some((Token::Class(ranges, negated), i + 1));
        }
        first = false;
        if chars.get(i + 1) == Some(&'-') && chars.get(i + 2).is_some_and(|e| *e != ']') {
            ranges.push((c, chars[i + 2]));
            i += 3;
        } else {
            ranges.push((c, c));
            i += 1;
        }
    }
    None
}

/// Whether `text` matches a glob (`*`, `?`, `**`, `[...]`) in gitignore syntax.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    matches(&tokenize(pattern), text)
}

/// Match tokens against text. Memoised over (token, char) positions, so
/// hostile patterns cost at most O(tokens x chars).
fn matches(tokens: &[Token], text: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let width = t.len() + 1;
    let mut memo: Vec<Option<bool>> = vec![None; (tokens.len() + 1) * width];
    match_at(tokens, &t, 0, 0, width, &mut memo)
}

fn match_at(
    p: &[Token],
    t: &[char],
    pi: usize,
    ti: usize,
    width: usize,
    memo: &mut Vec<Option<bool>>,
) -> bool {
    if let Some(known) = memo[pi * width + ti] {
        return known;
    }
    let result = match p.get(pi) {
        None => ti == t.len(),
        Some(Token::DoubleStar) => {
            // `**/` may also match zero directories.
            let skip_slash = p.get(pi + 1) == Some(&Token::Char('/'));
            (skip_slash && match_at(p, t, pi + 2, ti, width, memo))
                || (ti..=t.len()).any(|k| match_at(p, t, pi + 1, k, width, memo))
        }
        Some(Token::Star) => {
            let mut k = ti;
            loop {
                if match_at(p, t, pi + 1, k, width, memo) {
                    break true;
                }
                if k >= t.len() || t[k] == '/' {
                    break false;
                }
                k += 1;
            }
        }
        Some(Token::One) => {
            t.get(ti).is_some_and(|c| *c != '/') && match_at(p, t, pi + 1, ti + 1, width, memo)
        }
        Some(Token::Class(ranges, negated)) => {
            t.get(ti).is_some_and(|c| {
                *c != '/' && ranges.iter().any(|(lo, hi)| lo <= c && c <= hi) != *negated
            }) && match_at(p, t, pi + 1, ti + 1, width, memo)
        }
        Some(Token::Char(c)) => t.get(ti) == Some(c) && match_at(p, t, pi + 1, ti + 1, width, memo),
    };
    memo[pi * width + ti] = Some(result);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(text: &str) -> IgnoreStack {
        let mut s = IgnoreStack::new();
        s.add("", text);
        s
    }

    #[test]
    fn basics_and_anchoring() {
        let s = stack("# c\n*.log\n/dist/\ndocs/gen\nbuild/\n");
        assert!(s.is_ignored("a/b/x.log", false));
        assert!(s.is_ignored("dist", true));
        assert!(!s.is_ignored("sub/dist", true));
        assert!(s.is_ignored("docs/gen", true));
        assert!(!s.is_ignored("x/docs/gen", true));
        assert!(s.is_ignored("x/build", true));
        assert!(
            !s.is_ignored("build", false),
            "dir-only pattern skips files"
        );
    }

    #[test]
    fn negation_double_star_and_classes() {
        let s = stack("*.txt\n!keep.txt\n**/cache/**\nlog[0-9].md\nfoo/**/bar\n");
        assert!(s.is_ignored("a.txt", false));
        assert!(!s.is_ignored("dir/keep.txt", false));
        assert!(s.is_ignored("x/cache/y/z.rs", false));
        assert!(s.is_ignored("log3.md", false));
        assert!(!s.is_ignored("logx.md", false));
        assert!(s.is_ignored("foo/bar", true));
        assert!(s.is_ignored("foo/a/b/bar", false));
    }

    #[test]
    fn nested_files_apply_below_their_directory() {
        let mut s = IgnoreStack::new();
        s.add("web", "*.gen.js\n/local\n");
        assert!(s.is_ignored("web/a/x.gen.js", false));
        assert!(!s.is_ignored("other/x.gen.js", false));
        assert!(s.is_ignored("web/local", true));
        assert!(!s.is_ignored("web/a/local", true));
    }

    #[test]
    fn hostile_patterns_stay_cheap() {
        let s = stack(&format!("{}x\n", "*".repeat(1) + &"a*".repeat(40)));
        let text = "a".repeat(200);
        assert!(!s.is_ignored(&text, false));
    }
}
