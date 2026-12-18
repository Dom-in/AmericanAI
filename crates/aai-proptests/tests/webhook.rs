//! `aai-git::watch::webhook`: `verify_webhook_signature`, plus
//! `aai-git::untrusted::Untrusted::render_delimited`.

mod common;

use aai_git::Untrusted;
use aai_git::watch::{sign_webhook, verify_webhook_signature};
use common::*;
use proptest::prelude::*;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Strict hex: exactly two hex digits per byte, nothing else.
fn strict_unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

fn mac(secret: &[u8], body: &[u8]) -> Vec<u8> {
    let header = sign_webhook(secret, body).expect("non-empty secret");
    strict_unhex(header.strip_prefix("sha256=").expect("prefix")).expect("hex")
}

fn secret() -> impl Strategy<Value = Vec<u8>> {
    proptest::collection::vec(any::<u8>(), 1..80)
}

fn body() -> impl Strategy<Value = Vec<u8>> {
    proptest::collection::vec(any::<u8>(), 0..300)
}

proptest! {
    #![proptest_config(config())]

    /// The signature made with the secret verifies, in any letter case and
    /// with surrounding whitespace.
    #[test]
    fn the_right_signature_verifies(secret in secret(), body in body(), upper in any::<bool>()) {
        let mut header = sign_webhook(&secret, &body).unwrap();
        if upper {
            header = format!("sha256={}", header[7..].to_ascii_uppercase());
        }
        let padded = format!(" {header}\n");
        prop_assert!(verify_webhook_signature(&secret, &body, &padded));
    }

    /// A random 32-byte signature is never accepted.
    #[test]
    fn a_random_signature_is_rejected(secret in secret(), body in body(), sig in proptest::array::uniform32(any::<u8>())) {
        prop_assume!(sig.to_vec() != mac(&secret, &body));
        let header = format!("sha256={}", hex(&sig));
        prop_assert!(!verify_webhook_signature(&secret, &body, &header));
    }

    /// Flipping any bit of the right signature makes it wrong.
    #[test]
    fn a_one_bit_change_is_rejected(secret in secret(), body in body(), bit in 0usize..256) {
        let mut sig = mac(&secret, &body);
        sig[bit / 8] ^= 1 << (bit % 8);
        let header = format!("sha256={}", hex(&sig));
        prop_assert!(!verify_webhook_signature(&secret, &body, &header));
    }

    /// A signature made with another secret, or over another body, is rejected.
    #[test]
    fn another_secret_or_body_is_rejected(
        secret in secret(), other_secret in secret(), body in body(), other_body in body(),
    ) {
        prop_assume!(secret != other_secret && body != other_body);
        let header = sign_webhook(&other_secret, &body).unwrap();
        prop_assert!(!verify_webhook_signature(&secret, &body, &header));
        let header = sign_webhook(&secret, &other_body).unwrap();
        prop_assert!(!verify_webhook_signature(&secret, &body, &header));
    }

    /// Truncated, extended or prefix-less signatures are rejected.
    #[test]
    fn malformed_lengths_are_rejected(secret in secret(), body in body(), cut in 0usize..64, extra in "[0-9a-f]{1,4}") {
        let header = sign_webhook(&secret, &body).unwrap();
        let hexpart = &header[7..];
        let truncated = format!("sha256={}", &hexpart[..cut]);
        prop_assert!(!verify_webhook_signature(&secret, &body, &truncated));
        let extended = format!("{header}{extra}");
        prop_assert!(!verify_webhook_signature(&secret, &body, &extended));
        prop_assert!(!verify_webhook_signature(&secret, &body, hexpart));
    }

    /// An empty secret never verifies anything.
    #[test]
    fn an_empty_secret_never_verifies(body in body(), header in ".{0,80}") {
        prop_assert!(!verify_webhook_signature(b"", &body, &header));
        let fake = format!("sha256={}", hex(&mac(b"x", &body)));
        prop_assert!(!verify_webhook_signature(b"", &body, &fake));
    }

    /// Arbitrary header text never panics, and is accepted only if it carries
    /// the true MAC (any letter case).
    #[test]
    fn arbitrary_headers_are_accepted_only_with_the_true_mac(
        secret in secret(), body in body(), header in ".{0,80}",
    ) {
        if verify_webhook_signature(&secret, &body, &header) {
            let hexpart = header.trim().strip_prefix("sha256=");
            prop_assert_eq!(hexpart.and_then(strict_unhex), Some(mac(&secret, &body)));
        }
    }

    /// Single-character edits of the right signature are accepted only when
    /// they keep the strict hex encoding of the same bytes (a letter-case
    /// change). See findings.rs `webhook_signature_accepts_plus_sign`.
    #[test]
    fn edited_signatures_are_accepted_only_if_canonical(
        secret in secret(), body in body(), at in 0usize..64,
        with in proptest::sample::select(vec!['+', '-', 'x', ' ', 'g', '0', 'F', '_']),
    ) {
        let header = sign_webhook(&secret, &body).unwrap();
        let mut hexpart: Vec<char> = header[7..].chars().collect();
        hexpart[at] = with;
        let edited: String = hexpart.iter().collect();
        if verify_webhook_signature(&secret, &body, &format!("sha256={edited}")) {
            prop_assert_eq!(strict_unhex(&edited), Some(mac(&secret, &body)), "{}", edited);
        }
    }

    /// `render_delimited`: whatever the content and label, the real end
    /// marker appears exactly once, at the end; the label cannot inject.
    #[test]
    fn delimited_block_cannot_be_closed_by_content(
        content in prop_oneof![
            ".{0,200}",
            "(<<<END_UNTRUSTED_DATA [0-9a-f]{32}>>>|<<<UNTRUSTED_DATA [0-9a-f]{0,32}>>>|\n|.){0,8}",
        ],
        label in ".{0,40}",
    ) {
        let block = Untrusted::new(content.clone()).render_delimited(&label);
        let first = block.lines().next().unwrap();
        let boundary = first.split(' ').nth(1).unwrap();
        prop_assert_eq!(boundary.len(), 32);
        prop_assert!(boundary.bytes().all(|b| b.is_ascii_hexdigit()));
        let end = format!("<<<END_UNTRUSTED_DATA {boundary}>>>");
        prop_assert_eq!(block.matches(&end).count(), 1);
        prop_assert!(block.ends_with(&end));
        let label_part = first.split_once("label=\"").unwrap().1;
        let label_text = label_part.strip_suffix("\">>>").unwrap();
        prop_assert!(label_text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' ')));
        // A second rendering uses a different boundary.
        let again = Untrusted::new(content).render_delimited(&label);
        prop_assert_ne!(again.lines().next().unwrap(), first);
    }
}

/// The comparison is constant-time: `verify_webhook_signature` hands the
/// comparison to `Mac::verify_slice` (which uses `subtle`'s constant-time
/// equality) and does not compare MAC bytes or strings itself. Timing cannot
/// be measured reliably in a unit test, so this checks the source.
#[test]
fn verification_uses_the_constant_time_comparison() {
    let source = include_str!("../../aai-git/src/watch/webhook.rs");
    let start = source
        .find("pub fn verify_webhook_signature")
        .expect("function exists");
    let body = &source[start..];
    let end = body.find("\n}\n").expect("function end");
    let body = &body[..end];
    assert!(body.contains(".verify_slice("), "{body}");
    for forbidden in [
        "==",
        "!=",
        ".eq(",
        "finalize()",
        "into_bytes()",
        "sign_webhook",
    ] {
        assert!(
            !body.contains(forbidden),
            "verify_webhook_signature must not compare by itself ({forbidden}): {body}"
        );
    }
}
