use super::*;

#[test]
fn lenient_versions() {
    assert_eq!(lenient_version("1.0").unwrap(), Version::new(1, 0, 0));
    assert_eq!(lenient_version("v2").unwrap(), Version::new(2, 0, 0));
    assert_eq!(lenient_version("1.2.3").unwrap(), Version::new(1, 2, 3));
    assert!(lenient_version("latest").is_none());
}

#[test]
fn update_detection_follows_semver_precedence() {
    assert!(offers_update("1.0.0", "1.0.1"));
    assert!(offers_update("1.0.0-rc.1", "1.0.0"));
    assert!(!offers_update("1.0.1", "1.0.0"));
    assert!(!offers_update("1.0.0", "1.0.0"));
    // Build metadata alone is not an update...
    assert!(!offers_update("1.0.0+a", "1.0.0+b"));
    // ...except for content-derived versions of bare skill folders.
    assert!(offers_update(
        "0.0.0+sha.aaaaaaaaaaaa",
        "0.0.0+sha.bbbbbbbbbbbb"
    ));
    assert!(!offers_update(
        "0.0.0+sha.aaaaaaaaaaaa",
        "0.0.0+sha.aaaaaaaaaaaa"
    ));
    assert!(!offers_update("not-a-version", "1.0.0"));
}
