//! The `WWW-Authenticate` header of a refused request (RFC 6750, RFC 9728).

use reqwest::header::{HeaderMap, WWW_AUTHENTICATE};

const MAX_SCOPES: usize = 100;

/// What a server's `Bearer` challenge says. Untrusted.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Challenge {
    pub resource_metadata: Option<String>,
    pub error: Option<String>,
    pub scopes: Vec<String>,
}

/// The scopes in a space-separated list, without anything RFC 6749 does not
/// allow in one.
pub(crate) fn scopes(list: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for scope in list.split(' ') {
        let valid = !scope.is_empty()
            && scope.len() <= 200
            && scope
                .chars()
                .all(|c| matches!(c, '!'..='~') && !matches!(c, '"' | '\\'));
        if valid && out.len() < MAX_SCOPES && !out.iter().any(|s| s == scope) {
            out.push(scope.to_string());
        }
    }
    out
}

/// Split at commas that are not inside a quoted string.
fn items(value: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut quoted, mut escaped) = (0, false, false);
    for (i, c) in value.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ',' if !quoted => {
                out.push(&value[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&value[start..]);
    out
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
        return value.to_string();
    };
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.extend(chars.next()),
            c => out.push(c),
        }
    }
    out
}

impl Challenge {
    /// The first `Bearer` challenge; empty when there is none.
    pub fn from_headers(headers: &HeaderMap) -> Self {
        let mut found = Self::default();
        let mut seen_bearer = false;
        let mut in_bearer = false;
        for value in headers.get_all(WWW_AUTHENTICATE) {
            let Ok(value) = value.to_str() else { continue };
            for item in items(value) {
                let mut item = item.trim();
                // `Scheme name=value` starts a challenge, `name=value` continues it.
                let word_end = item
                    .find(|c: char| c.is_whitespace() || c == '=')
                    .unwrap_or(item.len());
                let (word, rest) = item.split_at(word_end);
                if !word.is_empty() && !rest.trim_start().starts_with('=') {
                    in_bearer = !seen_bearer && word.eq_ignore_ascii_case("bearer");
                    seen_bearer |= in_bearer;
                    item = rest.trim_start();
                }
                let Some((name, value)) = item.split_once('=').filter(|_| in_bearer) else {
                    continue;
                };
                let value = unquote(value);
                match name.trim().to_ascii_lowercase().as_str() {
                    "resource_metadata" => {
                        found.resource_metadata.get_or_insert(value);
                    }
                    "error" => {
                        found.error.get_or_insert(value);
                    }
                    "scope" if found.scopes.is_empty() => found.scopes = scopes(&value),
                    _ => {}
                }
            }
            in_bearer = false;
        }
        found
    }

    pub fn asks_for_more_scope(&self) -> bool {
        self.error.as_deref() == Some("insufficient_scope")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    fn parse(values: &[&str]) -> Challenge {
        let mut headers = HeaderMap::new();
        for v in values {
            headers.append(WWW_AUTHENTICATE, HeaderValue::from_str(v).unwrap());
        }
        Challenge::from_headers(&headers)
    }

    #[test]
    fn reads_the_specifications_examples() {
        let c = parse(&[
            r#"Bearer resource_metadata="https://mcp.example.com/.well-known/oauth-protected-resource", scope="files:read""#,
        ]);
        assert_eq!(
            c.resource_metadata.as_deref(),
            Some("https://mcp.example.com/.well-known/oauth-protected-resource")
        );
        assert_eq!(c.scopes, ["files:read"]);
        let c = parse(&[
            r#"Bearer error="insufficient_scope", scope="files:write files:read files:write", error_description="Commas, and \"quotes\"""#,
        ]);
        assert!(c.asks_for_more_scope());
        assert_eq!(c.scopes, ["files:write", "files:read"]);
    }

    #[test]
    fn finds_bearer_among_other_schemes() {
        for values in [
            vec![r#"Basic realm="a, scope=\"x\"", Bearer error=invalid_token, scope="s""#],
            vec![
                r#"Basic realm="x""#,
                r#"bearer  error = "invalid_token" , scope="s""#,
            ],
            vec![r#"Bearer error="invalid_token", scope="s", DPoP error="other", scope="t""#],
            vec![r#"Negotiate abc==, Bearer error="invalid_token", scope="s""#],
        ] {
            let c = parse(&values);
            assert_eq!(c.error.as_deref(), Some("invalid_token"), "{values:?}");
            assert_eq!(c.scopes, ["s"], "{values:?}");
        }
        for none in [vec![], vec!["Basic"], vec!["Bearer"], vec![",,=,\"", "="]] {
            assert_eq!(parse(&none), Challenge::default(), "{none:?}");
        }
    }

    #[test]
    fn scopes_keep_only_what_the_standard_allows() {
        assert_eq!(scopes("a  b\\c d\"e ż f"), ["a", "f"]);
        let many: Vec<String> = (0..500).map(|i| format!("s{i}")).collect();
        assert_eq!(scopes(&many.join(" ")).len(), MAX_SCOPES);
    }
}
