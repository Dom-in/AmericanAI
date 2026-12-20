//! Words of a sentence with their place in it.

/// One word. `start..end` covers its punctuation too, so that cutting a
/// schedule out of a sentence takes the comma along.
#[derive(Debug, Clone)]
pub(super) struct Token<'a> {
    /// The word as written, without surrounding punctuation.
    pub raw: &'a str,
    /// Lowercase, without Polish accents. A dash on its own is `-`.
    pub word: String,
    pub start: usize,
    pub end: usize,
    /// Followed by punctuation that ends a clause.
    pub stop: bool,
}

pub(super) fn tokens(text: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut from = None;
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (c.is_whitespace(), from) {
            (false, None) => from = Some(i),
            (true, Some(start)) => {
                from = None;
                let whole = &text[start..i];
                let raw = if matches!(whole, "-" | "–") {
                    whole
                } else {
                    whole.trim_matches(|c: char| !c.is_alphanumeric() && c != '@' && c != '&')
                };
                if !raw.is_empty() {
                    out.push(Token {
                        raw,
                        word: raw.chars().flat_map(char::to_lowercase).map(fold).collect(),
                        start,
                        end: i,
                        stop: whole.ends_with([',', ';', ':', '.', '!', '?', ')']),
                    });
                }
            }
            _ => {}
        }
    }
    out
}

fn fold(c: char) -> char {
    match c {
        'ą' => 'a',
        'ć' => 'c',
        'ę' => 'e',
        'ł' => 'l',
        'ń' => 'n',
        'ó' => 'o',
        'ś' => 's',
        'ź' | 'ż' => 'z',
        '’' => '\'',
        '–' => '-',
        c => c,
    }
}
