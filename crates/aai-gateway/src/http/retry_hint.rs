//! Retry hints in provider response headers.
//!
//! Only documented headers are read (see `docs/integrations/providers/`):
//!
//! - `retry-after-ms`: milliseconds (Azure AI Foundry / Azure OpenAI, on 429).
//!   Preferred over `retry-after` because it is more precise.
//! - `retry-after`: seconds (every provider). The HTTP-date form is not read.
//! - `x-ratelimit-reset-requests` / `x-ratelimit-reset-tokens`: Go-style
//!   durations such as `1s`, `6m0s`, `20ms`, `2m59.56s` (OpenAI, Azure,
//!   Groq, LiteLLM). Used only when neither header above is present; the
//!   later of the two resets is taken, since the response does not say which
//!   limit was hit. A bare number is not read: some providers send an epoch
//!   time there, so its meaning is not certain.
//! - `x-should-retry: false`: Anthropic says the request should not be
//!   retried.

use reqwest::header::HeaderMap;
use std::time::Duration;

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
}

fn non_negative_secs(s: f64) -> Option<Duration> {
    (s.is_finite() && s >= 0.0).then(|| Duration::from_secs_f64(s))
}

/// A Go-style duration (`1h2m3.5s`, `20ms`): one or more number+unit pairs
/// with units `h`, `m`, `s` and `ms`. `None` for anything else.
pub fn parse_go_duration(text: &str) -> Option<Duration> {
    let mut rest = text.trim();
    if rest.is_empty() {
        return None;
    }
    let mut total = 0.0f64;
    while !rest.is_empty() {
        let num_len = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        if num_len == 0 {
            return None;
        }
        let value: f64 = rest[..num_len].parse().ok()?;
        rest = &rest[num_len..];
        let (scale, unit_len) = if rest.starts_with("ms") {
            (0.001, 2)
        } else if rest.starts_with('h') {
            (3600.0, 1)
        } else if rest.starts_with('m') {
            (60.0, 1)
        } else if rest.starts_with('s') {
            (1.0, 1)
        } else {
            return None;
        };
        total += value * scale;
        rest = &rest[unit_len..];
    }
    non_negative_secs(total)
}

/// How long the provider asks the caller to wait, from the headers above.
pub fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let number = |name: &str| header(headers, name).and_then(|v| v.parse::<f64>().ok());
    if let Some(d) = number("retry-after-ms").and_then(|ms| non_negative_secs(ms / 1000.0)) {
        return Some(d);
    }
    if let Some(d) = number("retry-after").and_then(non_negative_secs) {
        return Some(d);
    }
    ["x-ratelimit-reset-requests", "x-ratelimit-reset-tokens"]
        .iter()
        .filter_map(|h| header(headers, h).and_then(parse_go_duration))
        .max()
}

/// Whether the provider said this request must not be retried.
pub fn says_do_not_retry(headers: &HeaderMap) -> bool {
    header(headers, "x-should-retry").is_some_and(|v| v.eq_ignore_ascii_case("false"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderName, HeaderValue};

    fn map(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(
                HeaderName::from_static(k),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        h
    }

    #[test]
    fn go_durations() {
        let ms = Duration::from_millis;
        assert_eq!(parse_go_duration("1s"), Some(ms(1000)));
        assert_eq!(parse_go_duration("20ms"), Some(ms(20)));
        assert_eq!(parse_go_duration("6m0s"), Some(ms(360_000)));
        assert_eq!(parse_go_duration("2m59.56s"), Some(ms(179_560)));
        assert_eq!(parse_go_duration("1h2m3s"), Some(ms(3_723_000)));
        for bad in ["", "12", "1x", "s", "-1s", "1.2.3s", "1s junk"] {
            assert_eq!(parse_go_duration(bad), None, "{bad}");
        }
    }

    #[test]
    fn azure_milliseconds_win_over_seconds() {
        let h = map(&[("retry-after-ms", "1500"), ("retry-after", "2")]);
        assert_eq!(retry_after(&h), Some(Duration::from_millis(1500)));
    }

    #[test]
    fn retry_after_seconds_win_over_reset_headers() {
        let h = map(&[("retry-after", "7"), ("x-ratelimit-reset-tokens", "1m0s")]);
        assert_eq!(retry_after(&h), Some(Duration::from_secs(7)));
    }

    #[test]
    fn reset_headers_take_the_later_reset() {
        let h = map(&[
            ("x-ratelimit-reset-requests", "1s"),
            ("x-ratelimit-reset-tokens", "6m0s"),
        ]);
        assert_eq!(retry_after(&h), Some(Duration::from_secs(360)));
        let h = map(&[("x-ratelimit-reset-requests", "20ms")]);
        assert_eq!(retry_after(&h), Some(Duration::from_millis(20)));
    }

    #[test]
    fn absent_or_unreadable_headers_give_nothing() {
        assert_eq!(retry_after(&HeaderMap::new()), None);
        let h = map(&[
            ("retry-after", "Wed, 21 Oct 2026 07:28:00 GMT"),
            ("x-ratelimit-reset-requests", "1735689600"),
            ("retry-after-ms", "-5"),
        ]);
        assert_eq!(retry_after(&h), None);
    }

    #[test]
    fn should_retry_false_only() {
        assert!(says_do_not_retry(&map(&[("x-should-retry", "false")])));
        assert!(says_do_not_retry(&map(&[("x-should-retry", " FALSE ")])));
        assert!(!says_do_not_retry(&map(&[("x-should-retry", "true")])));
        assert!(!says_do_not_retry(&HeaderMap::new()));
    }
}
