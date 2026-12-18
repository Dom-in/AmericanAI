//! Rewriting ids inside arbitrary text.

use std::borrow::Cow;
use std::collections::HashMap;

const UUID_LEN: usize = 36;

fn is_uuid_at(bytes: &[u8]) -> bool {
    bytes.len() >= UUID_LEN
        && bytes[..UUID_LEN].iter().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

/// `true` if `s` is exactly a hyphenated UUID.
pub(crate) fn is_uuid(s: &str) -> bool {
    s.len() == UUID_LEN && is_uuid_at(s.as_bytes())
}

/// Replace every hyphenated UUID in `text` that is a key of `map` (keys are
/// lowercase) with its mapped value. A UUID is only recognised as a whole
/// token: not when it is glued to further hex digits or letters.
pub(crate) fn remap_uuids<'a>(text: &'a str, map: &HashMap<String, String>) -> Cow<'a, str> {
    let bytes = text.as_bytes();
    if bytes.len() < UUID_LEN {
        return Cow::Borrowed(text);
    }
    let mut out: Option<String> = None;
    let mut copied_to = 0usize;
    let mut i = 0usize;
    while i + UUID_LEN <= bytes.len() {
        let boundary_before = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if boundary_before && is_uuid_at(&bytes[i..]) {
            let end = i + UUID_LEN;
            let boundary_after = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
            if boundary_after {
                // The matched range is pure ASCII, so slicing by byte offsets is valid.
                let candidate = &text[i..end];
                let replacement = map
                    .get(candidate)
                    .or_else(|| map.get(&candidate.to_ascii_lowercase()));
                if let Some(new) = replacement {
                    let buf = out.get_or_insert_with(|| String::with_capacity(text.len()));
                    buf.push_str(&text[copied_to..i]);
                    buf.push_str(new);
                    copied_to = end;
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    match out {
        Some(mut buf) => {
            buf.push_str(&text[copied_to..]);
            Cow::Owned(buf)
        }
        None => Cow::Borrowed(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
    const B: &str = "0190ffff-0000-7000-8000-00000000000b";
    const NEW_A: &str = "aaaaaaaa-aaaa-7aaa-8aaa-aaaaaaaaaaaa";

    fn map() -> HashMap<String, String> {
        HashMap::from([(A.to_string(), NEW_A.to_string())])
    }

    #[test]
    fn replaces_known_ids_everywhere_and_leaves_others() {
        let m = map();
        assert_eq!(remap_uuids(A, &m), NEW_A);
        assert_eq!(
            remap_uuids(&format!("employee:{A}"), &m),
            format!("employee:{NEW_A}")
        );
        assert_eq!(
            remap_uuids(&format!(r#"{{"tasks":["{A}","{B}"],"n":1}}"#), &m),
            format!(r#"{{"tasks":["{NEW_A}","{B}"],"n":1}}"#)
        );
        assert_eq!(
            remap_uuids(&format!("{A}|{A}"), &m),
            format!("{NEW_A}|{NEW_A}")
        );
        assert_eq!(
            remap_uuids(&A.to_uppercase(), &m),
            NEW_A,
            "ids are matched case-insensitively"
        );
        assert!(matches!(remap_uuids("no ids here", &m), Cow::Borrowed(_)));
        assert!(matches!(remap_uuids(B, &m), Cow::Borrowed(_)));
    }

    #[test]
    fn does_not_touch_ids_embedded_in_longer_tokens() {
        let m = map();
        let glued = format!("{A}ff");
        assert_eq!(remap_uuids(&glued, &m), glued);
        let prefixed = format!("x{A}");
        assert_eq!(remap_uuids(&prefixed, &m), prefixed);
    }

    #[test]
    fn handles_multibyte_text_around_ids() {
        let m = map();
        assert_eq!(
            remap_uuids(&format!("tâche «{A}» terminée ✔"), &m),
            format!("tâche «{NEW_A}» terminée ✔")
        );
    }

    #[test]
    fn recognises_uuid_shape() {
        assert!(is_uuid(A));
        assert!(!is_uuid("0190a1b2c3d47e5f8a9b0c1d2e3f4a5b"));
        assert!(!is_uuid(&format!("{A} ")));
        assert!(!is_uuid("zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz"));
    }
}
