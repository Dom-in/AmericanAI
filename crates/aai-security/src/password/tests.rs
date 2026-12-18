use super::*;

#[test]
fn hash_verifies_and_rejects_wrong_password() {
    let phc = hash(PasswordParams::TEST, "correct horse battery").unwrap();
    assert!(phc.starts_with("$argon2id$v=19$m=64,t=1,p=1$"));
    assert!(!phc.contains("correct"));
    assert_eq!(
        verify(PasswordParams::TEST, &phc, "correct horse battery").unwrap(),
        Some(Verified {
            needs_rehash: false
        })
    );
    assert_eq!(
        verify(PasswordParams::TEST, &phc, "correct horse batterz").unwrap(),
        None
    );
    assert_eq!(verify(PasswordParams::TEST, &phc, "").unwrap(), None);
}

#[test]
fn every_hash_has_its_own_salt() {
    let a = hash(PasswordParams::TEST, "same password").unwrap();
    let b = hash(PasswordParams::TEST, "same password").unwrap();
    assert_ne!(a, b, "two hashes of the same password must differ");
    let salt = |phc: &str| phc.split('$').nth(4).map(str::to_string);
    assert_ne!(salt(&a), salt(&b));
}

#[test]
fn old_parameters_still_verify_and_ask_for_a_rehash() {
    let old = PasswordParams {
        m_kib: 32,
        t: 2,
        p: 1,
    };
    let phc = hash(old, "pw-under-old-params").unwrap();
    assert_eq!(
        verify(PasswordParams::TEST, &phc, "pw-under-old-params").unwrap(),
        Some(Verified { needs_rehash: true })
    );
    assert_eq!(verify(PasswordParams::TEST, &phc, "wrong").unwrap(), None);
}

#[test]
fn matches_the_reference_implementation_format() {
    // Produced by the reference `argon2` CLI:
    //   echo -n "password" | argon2 somesalt -id -m 16 -t 2 -p 1 -l 32 -e
    let phc =
        "$argon2id$v=19$m=65536,t=2,p=1$c29tZXNhbHQ$CTFhFdXPJO1aFaMaO6Mm5c8y7cJHAph8ArZWb2GRPPc";
    assert!(
        verify(PasswordParams::CURRENT, phc, "password")
            .unwrap()
            .is_some()
    );
    assert!(
        verify(PasswordParams::CURRENT, phc, "Password")
            .unwrap()
            .is_none()
    );
}

#[test]
fn malformed_or_hostile_stored_hashes_are_errors() {
    for bad in [
        "",
        "plaintext",
        "$argon2i$v=19$m=64,t=1,p=1$c29tZXNhbHQ$AAAA",
        "$argon2id$v=16$m=64,t=1,p=1$c29tZXNhbHQ$AAAA",
        "$argon2id$v=19$m=64,t=1$c29tZXNhbHQ$AAAA",
        // 4 TiB of memory: must be refused before any allocation.
        "$argon2id$v=19$m=4294967295,t=1,p=1$c29tZXNhbHQ$CTFhFdXPJO1aFaMaO6Mm5c8y7cJHAph8ArZWb2GRPPc",
        "$argon2id$v=19$m=64,t=4000000,p=1$c29tZXNhbHQ$CTFhFdXPJO1aFaMaO6Mm5c8y7cJHAph8ArZWb2GRPPc",
    ] {
        assert!(
            verify(PasswordParams::TEST, bad, "x").is_err(),
            "{bad:?} must be rejected"
        );
    }
}

#[test]
fn current_parameters_meet_the_documented_floor() {
    let p = PasswordParams::CURRENT;
    assert!(
        p.m_kib >= 19 * 1024 && p.t >= 2 && p.p >= 1,
        "never below OWASP's minimum Argon2id setting"
    );
    assert_eq!((p.m_kib, p.t, p.p), (65536, 3, 1));
}

/// Not part of the normal run (64 MiB, slow in debug builds):
/// `cargo test -p aai-security --release -- --ignored current_parameters_cost --nocapture`
#[test]
#[ignore = "measures the real Argon2id cost"]
fn current_parameters_cost() {
    let started = std::time::Instant::now();
    let phc = hash(PasswordParams::CURRENT, "correct horse battery staple").unwrap();
    let hashing = started.elapsed();
    let started = std::time::Instant::now();
    assert!(
        verify(
            PasswordParams::CURRENT,
            &phc,
            "correct horse battery staple"
        )
        .unwrap()
        .is_some()
    );
    println!(
        "argon2id m=64MiB t=3 p=1: hash {hashing:?}, verify {:?}",
        started.elapsed()
    );
}

#[test]
fn credential_rules() {
    assert!(NewCredential::password("longenough1").validate().is_ok());
    assert!(NewCredential::password("short").validate().is_err());
    assert!(NewCredential::password("aaaaaaaaaaaa").validate().is_err());
    assert!(
        NewCredential::password("x".repeat(2000))
            .validate()
            .is_err()
    );
    assert!(NewCredential::pin("407193").validate().is_ok());
    for bad in [
        "1234",
        "12345a",
        "111111",
        "123456",
        "654321",
        "1234567890123",
    ] {
        assert!(NewCredential::pin(bad).validate().is_err(), "{bad}");
    }
    let msg = NewCredential::password("short")
        .validate()
        .unwrap_err()
        .to_string();
    assert!(
        !msg.contains("short"),
        "validation errors must not echo the secret"
    );
}

#[test]
fn recovery_codes_are_random_grouped_and_normalise() {
    let a = new_recovery_code().unwrap();
    let b = new_recovery_code().unwrap();
    assert_ne!(a.expose(), b.expose());
    assert_eq!(a.expose().len(), 26 + 5);
    let loose = a.expose().to_lowercase().replace('-', " ");
    assert_eq!(
        normalize_recovery_code(&loose).expose(),
        &a.expose().replace('-', "")
    );
}
