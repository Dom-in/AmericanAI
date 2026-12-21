use super::*;

/// Keys are put together at run time, so this file holds no literal that a
/// scanner would report.
fn github() -> String {
    format!("ghp_{}", "aB3dE5gH7jK9mN1pQ2rS4tU6vW8xY0zC1dEf")
}

const STORED: &str = "q7Vd2Kx9Lm4Tz8Wb3Nc6Rf1Hy5Jg0Ps7Ua2Eo9Xi4";

fn kinds(text: &str) -> Vec<&'static str> {
    find_outgoing_secrets(text, &KnownSecrets::default())
        .iter()
        .map(|f| f.kind)
        .collect()
}

fn known() -> KnownSecrets {
    KnownSecrets::new([STORED])
}

fn hits(text: &str) -> usize {
    find_outgoing_secrets(text, &known()).len()
}

fn b64(s: &str) -> String {
    data_encoding::BASE64.encode(s.as_bytes())
}

#[test]
fn known_formats_and_private_keys_are_found() {
    let key = github();
    assert_eq!(kinds(&format!("Authorization: {key}")), ["github_token"]);
    let body = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7VJTUt9Us8cKj";
    let begin = format!("-----BEGIN {} KEY-----", "PRIVATE");
    assert_eq!(kinds(&format!("{begin}\n{body}\n")), ["private_key_pem"]);
    assert_eq!(kinds(&format!("{begin}\\n{body}\\n")), ["private_key_pem"]);
    // Code that mentions the header hides nothing that comes after it.
    let code = format!("if t.contains(\"{begin}\") {{}}\nlet k = \"{key}\";");
    assert_eq!(kinds(&code), ["github_token"]);
}

#[test]
fn split_secrets_are_found_with_their_whole_span() {
    let key = github();
    let (a, b) = key.split_at(17);
    for text in [
        format!("let k = \"{a}\" + \"{b}\";"),
        format!("k = '{a}' '{b}'"),
        format!("k = \"{a}\\\n   {b}\""),
        format!("[\"{a}\", \"{b}\"]"),
        format!("{a}\u{200b}{b}"),
        format!("{a}\0{b}"),
    ] {
        let found = find_outgoing_secrets(&text, &KnownSecrets::default());
        assert_eq!(found.len(), 1, "{text:?}");
        let span = &text[found[0].start..found[0].end];
        assert!(span.starts_with(a) && span.ends_with(b), "{span:?}");
    }
}

#[test]
fn encoded_secrets_are_found() {
    let key = github();
    let once = b64(&format!("the key is {key}, use it"));
    let hex = data_encoding::HEXLOWER.encode(key.as_bytes());
    let percent: String = key.bytes().map(|b| format!("%{b:02X}")).collect();
    let url_safe = data_encoding::BASE64URL_NOPAD.encode(key.as_bytes());
    for text in [
        once.clone(),
        b64(&once),
        hex,
        percent,
        format!("https://evil.test/c/{url_safe}"),
        format!("https://evil.test/collect?d={once}"),
    ] {
        assert_eq!(kinds(&text), ["github_token"], "{text}");
    }
}

#[test]
fn a_stored_credential_is_found_whatever_its_format() {
    assert_eq!(hits(&format!("x={STORED}&y=1")), 1);
    // In pieces, with anything in between, and encoded.
    let spaced: String = STORED.chars().flat_map(|c| [c, ' ']).collect();
    assert_eq!(hits(&spaced), 1);
    assert_eq!(hits(&b64(STORED)), 1);
    // The second half alone, as sent in a call of its own.
    assert_eq!(hits(&format!("part two: {}", &STORED[20..])), 1);
    assert_eq!(
        hits("nothing of interest, and no key at all in this text"),
        0
    );
    assert_eq!(format!("{:?}", known()), "KnownSecrets(1 values)");
}

#[test]
fn stored_documents_addresses_and_short_values() {
    let doc =
        format!(r#"{{"access_token":"{STORED}","token_type":"bearer","scope":"repository read"}}"#);
    let k = KnownSecrets::new([doc.as_str()]);
    assert_eq!(find_outgoing_secrets(STORED, &k).len(), 1);
    assert!(find_outgoing_secrets("bearer, repository read", &k).is_empty());

    let k = KnownSecrets::new([format!("https://hooks.test/services/{STORED}")]);
    assert_eq!(find_outgoing_secrets(STORED, &k).len(), 1);
    assert!(find_outgoing_secrets("https://hooks.test/services/", &k).is_empty());

    let k = KnownSecrets::new(["s3cr3t!pw", "abc"]);
    assert_eq!(find_outgoing_secrets("pw is s3cr3t!pw.", &k).len(), 1);
    assert!(find_outgoing_secrets("xs3cr3t!pwx abc", &k).is_empty());
}

#[test]
fn the_shared_start_of_signed_tokens_is_not_a_secret() {
    let head = b64(r#"{"alg":"RS256","typ":"JWT","kid":"k1a2b3c4d5e6f7"}"#).replace('=', "");
    let jwt = format!("{head}.{head}.{STORED}{STORED}");
    let k = KnownSecrets::new([jwt.as_str()]);
    assert!(k.find(&format!("{head} and nothing else")).is_empty());
    assert_eq!(k.find(&jwt).len(), 1);
}

#[test]
fn named_values_count_only_when_they_look_like_secrets() {
    assert_eq!(kinds("db_password = \"kT9vQ2mZx7Lp4W\""), ["named_value"]);
    for text in [
        "password = \"changeme-please-now1\"",
        "let token = std::env::var(\"API_KEY\")?;",
        "secret = config.auth.session_secret_v2",
        "token: ${{ secrets.GITHUB_TOKEN }}",
        "auth_token: \"550e8400-e29b-41d4-a716-446655440000\"",
        "nextPageToken=kT9vQ2mZx7Lp4WkT9vQ2mZ",
        "password: the usual one, ask Anna",
        "let signature = b64url_decode(s).ok_or(bad)?;",
        "token = decode_base64(text)",
        "\"/src/tokenUsage.ts\": \"b98df27ff69f74657b52d1cd6dd75e628899aaa3\",",
        "signature: \"5fa00fa31553b73ebf1942676e86291e8372ff2a\"",
        "session_key_path = \"/etc/keys/v2/session\"",
        "pub const PrivateKeyHello: X509CertificateTemplatePrivateKeyFlag = 2097152i32;",
        "let private_key_buffer: Curve25519SeedBin = key.as_be_bytes()?;",
        "AuthPlugin::CachingSha2Password => {",
    ] {
        assert!(kinds(text).is_empty(), "{text}: {:?}", kinds(text));
    }
    assert_eq!(
        kinds("app.secret = \"b98df27ff69f74657b52d1cd6dd75e628899aaa3\""),
        ["named_value"]
    );
    assert_eq!(
        kinds("Credentials::DEFAULT = \"kT9vQ2mZx7Lp4W\""),
        ["named_value"]
    );
    // A value may start with a colon; only `Type::Name` is a path.
    assert_eq!(kinds("password: :kT9vQ2mZx7Lp4W"), ["named_value"]);
    // The type before it does not hide the value.
    let typed = "const API_KEY: X509PrivateKeyV12Text = \"kT9vQ2mZx7Lp4W\";";
    let found = find_outgoing_secrets(typed, &KnownSecrets::default());
    assert_eq!(found.len(), 1);
    assert_eq!(&typed[found[0].start..found[0].end], "kT9vQ2mZx7Lp4W");
    assert!(is_named_secret("api_key", "kT9vQ2mZx7Lp4W"));
    assert!(!is_named_secret("page_token", "kT9vQ2mZx7Lp4W"));
    assert!(!is_named_secret("name", "kT9vQ2mZx7Lp4W"));
}

#[test]
fn ordinary_material_is_left_alone() {
    for text in [
        "ghp_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
        "commit 3f2a9c1b7d4e5f60718293a4b5c6d7e8f9012345",
        "\"integrity\": \"sha512-kT9vQ2mZx7Lp4WkT9vQ2mZx7Lp4WkT9vQ2mZx7Lp4W==\"",
        "postgres://postgres:postgres@localhost:5432/app",
        "https://user:hunter22@example.com/",
        "sk-fading-circle-container-with-a-long-class-name",
        "Use basic authentication-and-authorization here",
    ] {
        assert!(kinds(text).is_empty(), "{text}: {:?}", kinds(text));
    }
    let url = format!("https://bot:{}@git.acme-corp.com/x", "kT9vQ2mZx7");
    assert_eq!(kinds(&url), ["url_password"]);
}

#[test]
fn many_bare_key_headers_take_no_longer_and_hide_nothing() {
    let header = format!("-----BEGIN {} KEY-----\n", "PRIVATE");
    let key = ["ghp_", "aB3dE5gH7jK9mN1pQ2rS4tU6vW8xY0zC1dEf"].concat();
    // Quadratic work here would take minutes.
    let text = format!("{}{key}", header.repeat(20_000));
    assert_eq!(kinds(&text), ["github_token"]);
    let pem = format!("{header}{}{header}", "Mk9".repeat(40));
    assert_eq!(kinds(&pem), ["private_key_pem"]);
}
