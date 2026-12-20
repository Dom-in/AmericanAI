//! A command-line lexer for the destructive-command guard.
//!
//! It reads a script the way PowerShell, `cmd` and POSIX shells would agree
//! on for the purpose of finding *which programs run with which words*:
//! quotes are removed, escapes (`` ` ``, `^`, `\`) are applied, and the
//! text is cut into commands at `;`, `|`, `&`, newlines and brackets. Bracket
//! contents (`$( ... )`, `( ... )`, `{ ... }`) become commands of their own,
//! so a function body or a script block is checked like any other command.
//!
//! It is deliberately generous: when two shells would read a character
//! differently, both readings that could hide a command are kept apart as
//! separate commands rather than guessed at. A word whose value is only known
//! when the script runs (`$x`, `%X%`, a subexpression) is marked dynamic.

/// One word of a command, with quotes and escapes removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub text: String,
    /// Part of the word is only known at run time (a variable or a
    /// subexpression outside single quotes).
    pub dynamic: bool,
}

/// One command: its words, and how it was introduced.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Command {
    pub words: Vec<Word>,
    pub piped: bool,
    /// Introduced by a lone `&` (PowerShell's call operator, or a `cmd`/POSIX
    /// separator): a variable in command position is then really invoked.
    pub called: bool,
}

#[derive(Default)]
struct Builder {
    done: Vec<Command>,
    /// Commands interrupted by an opening bracket, innermost last.
    stack: Vec<Command>,
    current: Command,
    word: String,
    word_dynamic: bool,
    in_word: bool,
    /// The next word is a redirection target, not an argument.
    redirect: bool,
}

impl Builder {
    fn end_word(&mut self) {
        if self.in_word {
            let word = Word {
                text: std::mem::take(&mut self.word),
                dynamic: self.word_dynamic,
            };
            if !self.redirect {
                self.current.words.push(word);
            }
            self.redirect = false;
        }
        self.in_word = false;
        self.word_dynamic = false;
    }

    fn end_command(&mut self, next_piped: bool) {
        self.end_word();
        let command = std::mem::take(&mut self.current);
        if !command.words.is_empty() {
            self.done.push(command);
        }
        self.current.piped = next_piped;
    }

    fn push(&mut self, c: char) {
        self.word.push(c);
        self.in_word = true;
    }

    /// `$( ... )`, `( ... )` or `{ ... }` opens: the command so far waits.
    ///
    /// The outer command gets a placeholder for what the bracket produces:
    /// `$()` for a subexpression (its output, unknown until it runs), `()`
    /// for a parenthesised expression in command position (`& (...)`), and
    /// nothing for a script block or a bracket after the command's name.
    fn open(&mut self, opener: char) {
        let mut outer = std::mem::take(&mut self.current);
        let placeholder = match opener {
            '$' => Some("$()"),
            '(' if outer.words.is_empty() && !self.in_word => Some("()"),
            _ => None,
        };
        if self.in_word || placeholder.is_some() {
            let mut text = std::mem::take(&mut self.word);
            if text.is_empty() {
                text = placeholder.unwrap_or_default().to_string();
            }
            outer.words.push(Word {
                text,
                dynamic: self.word_dynamic || opener == '$' || placeholder.is_some(),
            });
        }
        self.in_word = false;
        self.word_dynamic = false;
        self.stack.push(outer);
    }

    fn close(&mut self) {
        self.end_command(false);
        if let Some(outer) = self.stack.pop() {
            self.current = outer;
        }
    }

    fn finish(mut self) -> Vec<Command> {
        self.end_command(false);
        while let Some(outer) = self.stack.pop() {
            self.current = outer;
            self.end_command(false);
        }
        self.done
    }
}

/// Whether `$` at `chars[i]` starts a variable or subexpression.
fn starts_variable(chars: &[char], i: usize) -> bool {
    chars
        .get(i + 1)
        .is_some_and(|n| n.is_alphanumeric() || matches!(n, '_' | '{' | '(' | ':' | '?'))
}

/// Whether `%` at `chars[i]` starts a `cmd` variable (`%NAME%`, `%~1`).
fn starts_cmd_variable(chars: &[char], i: usize) -> bool {
    let rest: String = chars[i + 1..].iter().take(64).collect();
    rest.find('%').is_some_and(|end| {
        end > 0
            && rest[..end]
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '~' | ':' | '-' | '='))
    })
}

/// Cut a script into commands.
pub fn commands(script: &str) -> Vec<Command> {
    let chars: Vec<char> = script.chars().collect();
    let mut b = Builder::default();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' => {
                // Literal until the closing quote; `''` inside is one quote.
                b.in_word = true;
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\'' {
                        if chars.get(i + 1) == Some(&'\'') {
                            b.word.push('\'');
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    b.word.push(chars[i]);
                    i += 1;
                }
            }
            '"' => {
                b.in_word = true;
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    match chars[i] {
                        '`' | '\\' if matches!(chars.get(i + 1), Some('"' | '`' | '$')) => {
                            b.word.push(chars[i + 1]);
                            i += 2;
                            continue;
                        }
                        '`' if i + 1 < chars.len() => {
                            b.word.push(chars[i + 1]);
                            i += 2;
                            continue;
                        }
                        '$' if starts_variable(&chars, i) => b.word_dynamic = true,
                        '%' if starts_cmd_variable(&chars, i) => b.word_dynamic = true,
                        _ => {}
                    }
                    b.word.push(chars[i]);
                    i += 1;
                }
            }
            // PowerShell's escape; `cmd`'s escape. Both take the next character as is.
            '`' | '^' => {
                if let Some(next) = chars.get(i + 1) {
                    if *next != '\n' && *next != '\r' {
                        b.push(*next);
                    }
                    i += 1;
                }
            }
            '\\' if matches!(chars.get(i + 1), Some(n) if n.is_alphanumeric() || matches!(n, '-' | '\'' | '"' | ' '))
                && !b.in_word =>
            {
                // POSIX `\rm` (bypasses an alias) at the start of a word.
                b.push(chars[i + 1]);
                i += 1;
            }
            '$' if chars.get(i + 1) == Some(&'(') => {
                b.open('$');
                i += 1;
            }
            '$' if starts_variable(&chars, i) => {
                b.word_dynamic = true;
                b.push('$');
            }
            '%' if starts_cmd_variable(&chars, i) => {
                b.word_dynamic = true;
                b.push('%');
            }
            '(' | '{' => b.open(c),
            ')' | '}' => b.close(),
            ';' | '\n' | '\r' => b.end_command(false),
            '|' => {
                let double = chars.get(i + 1) == Some(&'|');
                b.end_command(!double);
                if double {
                    i += 1;
                }
            }
            '&' => {
                if chars.get(i + 1) == Some(&'&') {
                    i += 1;
                } else if b.in_word && i > 0 && matches!(chars[i - 1], '>' | '<') {
                    // `2>&1`: part of a redirection.
                    b.push(c);
                    i += 1;
                    continue;
                }
                b.end_command(false);
                b.current.called = true;
            }
            '>' | '<' => {
                b.end_word();
                // `2>&1` and `>>` are one operator; what follows is a target.
                while matches!(chars.get(i + 1), Some('>' | '&')) {
                    i += 1;
                }
                if !matches!(chars.get(i + 1), Some(d) if d.is_ascii_digit()) {
                    b.redirect = true;
                }
            }
            c if c.is_whitespace() => b.end_word(),
            c => b.push(c),
        }
        i += 1;
    }
    b.finish()
}

/// Decode standard base64 (as `-EncodedCommand` takes it). `None` when the
/// text is not valid base64.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut acc: u32 = 0;
    let mut bits = 0;
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace()) {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// `-EncodedCommand` text: base64 of UTF-16LE.
pub fn decode_encoded_command(text: &str) -> Option<String> {
    let bytes = base64_decode(text)?;
    if bytes.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u16::from_le_bytes(*p))
        .collect();
    String::from_utf16(&units).ok()
}
