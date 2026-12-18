//! URL normalisation and content-hash dedup keys.

use aai_researchkit::{content_hash, normalise_url};

#[test]
fn tracking_params_fragment_and_case_are_normalised() {
    let cases = [
        (
            "HTTPS://Docs.Example.COM/Guide/Intro?utm_source=x&utm_medium=y#section-2",
            "https://docs.example.com/Guide/Intro",
        ),
        (
            "https://example.com/a?id=7&fbclid=abc&gclid=1&UTM_Campaign=z",
            "https://example.com/a?id=7",
        ),
        ("https://example.com:443/a", "https://example.com/a"),
        ("http://example.com:80/", "http://example.com/"),
        ("https://user:pw@example.com/x", "https://example.com/x"),
        ("https://example.com/x?", "https://example.com/x"),
        ("  https://example.com/x#top  ", "https://example.com/x"),
        // Untouched queries keep their exact spelling and order.
        (
            "https://example.com/s?b=2&a=1&flag",
            "https://example.com/s?b=2&a=1&flag",
        ),
        // `ref` is meaningful on code hosts and is kept.
        (
            "https://github.com/o/r/blob/x?ref=main",
            "https://github.com/o/r/blob/x?ref=main",
        ),
        (
            "https://example.com/p?mc_cid=1&mc_eid=2&_ga=3&page=2",
            "https://example.com/p?page=2",
        ),
    ];
    for (input, want) in cases {
        assert_eq!(normalise_url(input).unwrap(), want, "{input}");
    }
}

#[test]
fn same_page_different_spelling_normalises_equal() {
    let a = normalise_url("https://EXAMPLE.com/doc?utm_source=newsletter#intro").unwrap();
    let b = normalise_url("https://example.com/doc?fbclid=123").unwrap();
    assert_eq!(a, b);
    // Path case is significant.
    assert_ne!(a, normalise_url("https://example.com/DOC").unwrap());
}

#[test]
fn non_web_and_malformed_urls_are_refused() {
    for bad in [
        "",
        "example.com/x",
        "/relative/path",
        "javascript:alert(1)",
        "file:///C:/secrets.txt",
        "ftp://example.com/file",
        "data:text/html,hi",
    ] {
        assert!(normalise_url(bad).is_err(), "{bad:?}");
    }
    assert!(normalise_url(&format!("https://example.com/{}", "a".repeat(5000))).is_err());
}

#[test]
fn content_hash_is_layout_insensitive() {
    let a = content_hash("Rust 1.80 was released\n\non 25 July 2024.");
    let b = content_hash("  Rust 1.80 was released on 25   July 2024.  ");
    assert_eq!(a, b);
    assert_ne!(
        a,
        content_hash("Rust 1.81 was released on 5 September 2024.")
    );
    assert_eq!(a.len(), 64);
}
