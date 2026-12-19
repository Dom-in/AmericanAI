//! AWS Signature Version 4 header signing.
//!
//! Follows "Create a signed AWS API request" (docs.aws.amazon.com/IAM/latest/
//! UserGuide/reference_sigv-create-signed-request.html):
//! 1. canonical request: method, canonical URI, canonical query, canonical
//!    headers, signed headers, hex SHA-256 of the payload;
//! 2. string to sign: `AWS4-HMAC-SHA256`, timestamp, credential scope, hex
//!    SHA-256 of the canonical request;
//! 3. signing key: HMAC chain over date, region, service, `aws4_request`
//!    starting from `"AWS4" + secret`;
//! 4. `Authorization: AWS4-HMAC-SHA256 Credential=..., SignedHeaders=...,
//!    Signature=...`.
//!
//! Path normalisation (`.`/`..` segments) is not done: the adapter only
//! signs paths it built itself, which have none.
//!
//! Nothing here derives `Debug`, because the values hold the secret-derived
//! key or the session token.

use super::sha256::{hex, hmac_sha256, sha256};

pub(crate) const ALGORITHM: &str = "AWS4-HMAC-SHA256";

/// IAM credentials, borrowed for one signing.
pub(crate) struct Credentials<'a> {
    pub access_key_id: &'a str,
    pub secret_access_key: &'a str,
    pub session_token: Option<&'a str>,
}

/// What is signed. `path` is the path as sent on the wire (already
/// percent-encoded where needed); `query` holds decoded pairs; `headers`
/// must include `host`.
pub(crate) struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a [(String, String)],
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
}

/// The result: headers to add to the request, plus the intermediate values
/// (kept for tests and for diagnosing signature mismatches locally).
pub(crate) struct Signed {
    /// `x-amz-date`, optional `x-amz-content-sha256`, optional
    /// `x-amz-security-token`, then `authorization`.
    pub headers: Vec<(&'static str, String)>,
    // Read only by tests outside a debugging session.
    #[cfg_attr(not(test), allow(dead_code))]
    pub canonical_request: String,
    #[cfg_attr(not(test), allow(dead_code))]
    pub string_to_sign: String,
    #[cfg_attr(not(test), allow(dead_code))]
    pub signature: String,
}

/// `YYYYMMDD'T'HHMMSS'Z'` in UTC.
pub(crate) fn amz_date(t: chrono::DateTime<chrono::Utc>) -> String {
    t.format("%Y%m%dT%H%M%SZ").to_string()
}

/// AWS `UriEncode`: every byte except `A-Z a-z 0-9 - _ . ~` becomes `%XX`
/// (uppercase hex). `/` is kept only when `keep_slash`.
pub(crate) fn uri_encode(s: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'~')
            || (keep_slash && b == b'/')
        {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Canonical URI for non-S3 services: each segment of the wire path is
/// URI-encoded once more, so an encoded `%3A` in a model id becomes `%253A`.
pub(crate) fn canonical_uri(path: &str) -> String {
    if path.is_empty() {
        return "/".into();
    }
    uri_encode(path, true)
}

/// Pairs encoded, sorted by encoded name then value, joined with `&`.
pub(crate) fn canonical_query(query: &[(String, String)]) -> String {
    let mut pairs: Vec<(String, String)> = query
        .iter()
        .map(|(k, v)| (uri_encode(k, false), uri_encode(v, false)))
        .collect();
    pairs.sort();
    pairs
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// Trim the value and collapse runs of spaces to one.
fn header_value(v: &str) -> String {
    v.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// (canonical headers block, signed header list). Names are lowercased and
/// sorted; repeated names have their values joined with `,`.
pub(crate) fn canonical_headers(headers: &[(String, String)]) -> (String, String) {
    let mut sorted: Vec<(String, String)> = headers
        .iter()
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), header_value(v)))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut merged: Vec<(String, String)> = Vec::with_capacity(sorted.len());
    for (k, v) in sorted {
        match merged.last_mut() {
            Some((lk, lv)) if *lk == k => {
                lv.push(',');
                lv.push_str(&v);
            }
            _ => merged.push((k, v)),
        }
    }
    let block: String = merged.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let names = merged
        .iter()
        .map(|(k, _)| k.as_str())
        .collect::<Vec<_>>()
        .join(";");
    (block, names)
}

/// `kSigning = HMAC(HMAC(HMAC(HMAC("AWS4" + secret, date), region), service), "aws4_request")`.
pub(crate) fn signing_key(secret: &str, date: &str, region: &str, service: &str) -> [u8; 32] {
    let k_date = hmac_sha256(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    hmac_sha256(&k_service, b"aws4_request")
}

/// Sign `req` at `amz_date` (from [`amz_date`]). Adds `x-amz-date`, the
/// session token (when set) and, if `content_sha256_header`, the
/// `x-amz-content-sha256` header to the signed set, and returns them with the
/// `authorization` header.
pub(crate) fn sign(
    req: &Request<'_>,
    creds: &Credentials<'_>,
    region: &str,
    service: &str,
    amz_date: &str,
    content_sha256_header: bool,
) -> Signed {
    let date = &amz_date[..amz_date.len().min(8)];
    let payload_hash = hex(&sha256(req.body));

    let mut added: Vec<(&'static str, String)> = vec![("x-amz-date", amz_date.to_string())];
    if content_sha256_header {
        added.push(("x-amz-content-sha256", payload_hash.clone()));
    }
    if let Some(token) = creds.session_token {
        added.push(("x-amz-security-token", token.to_string()));
    }
    let mut all: Vec<(String, String)> = req.headers.to_vec();
    all.extend(added.iter().map(|(k, v)| (k.to_string(), v.clone())));
    let (header_block, signed_headers) = canonical_headers(&all);

    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        req.method,
        canonical_uri(req.path),
        canonical_query(req.query),
        header_block,
        signed_headers,
        payload_hash
    );
    let scope = format!("{date}/{region}/{service}/aws4_request");
    let string_to_sign = format!(
        "{ALGORITHM}\n{amz_date}\n{scope}\n{}",
        hex(&sha256(canonical_request.as_bytes()))
    );
    let key = signing_key(creds.secret_access_key, date, region, service);
    let signature = hex(&hmac_sha256(&key, string_to_sign.as_bytes()));
    added.push((
        "authorization",
        format!(
            "{ALGORITHM} Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
            creds.access_key_id
        ),
    ));
    Signed {
        headers: added,
        canonical_request,
        string_to_sign,
        signature,
    }
}

#[cfg(test)]
mod tests {
    //! Vectors from the AWS SigV4 test suite as published in
    //! github.com/awslabs/aws-c-auth, tests/aws-signing-test-suite/v4/<name>/
    //! (request.txt, header-canonical-request.txt, header-string-to-sign.txt,
    //! header-signature.txt; context.json for credentials and time). All use
    //! AKIDEXAMPLE, region us-east-1, service "service", 2015-08-30T12:36:00Z.
    use super::*;

    const AKID: &str = "AKIDEXAMPLE";
    const SECRET: &str = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY";
    const DATE: &str = "20150830T123600Z";
    const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const TOKEN: &str = "AQoDYXdzEPT//////////wEXAMPLEtc764bNrC9SAPBSM22wDOk4x4HIZ8j4FZTwdQWLWsKWHGBuFqwAeMicRXmxfpSPfIeoIYRqTflfKD8YUuwthAx7mSEI/qkPpKPi/kMcGdQrmGdeehM4IC1NtBmUpp2wUE8phUZampKsburEDy0KPkyQDYwT7WZ0wq5VSXDvp75YU9HFvlRd8Tx6q6fE8YQcHNVXAkiY9q6d+xo0rKwT38xVqr7ZD0u0iPPkUL64lIZbqBAz+scqKmlzm8FDrypNC9Yjc8fPOLn9FX9KSYvKTr4rvx3iSIlTJabIQwj2ICCR/oLxBA==";

    struct Vector {
        name: &'static str,
        method: &'static str,
        path: &'static str,
        query: &'static [(&'static str, &'static str)],
        headers: &'static [(&'static str, &'static str)],
        body: &'static str,
        token: Option<&'static str>,
        sign_body: bool,
        canonical_request: String,
        string_to_sign_hash: &'static str,
        signature: &'static str,
    }

    fn check(v: Vector) {
        let query: Vec<(String, String)> = v
            .query
            .iter()
            .map(|(k, val)| (k.to_string(), val.to_string()))
            .collect();
        let headers: Vec<(String, String)> = v
            .headers
            .iter()
            .map(|(k, val)| (k.to_string(), val.to_string()))
            .collect();
        let s = sign(
            &Request {
                method: v.method,
                path: v.path,
                query: &query,
                headers: &headers,
                body: v.body.as_bytes(),
            },
            &Credentials {
                access_key_id: AKID,
                secret_access_key: SECRET,
                session_token: v.token,
            },
            "us-east-1",
            "service",
            DATE,
            v.sign_body,
        );
        assert_eq!(s.canonical_request, v.canonical_request, "{}", v.name);
        assert_eq!(
            s.string_to_sign,
            format!(
                "AWS4-HMAC-SHA256\n{DATE}\n20150830/us-east-1/service/aws4_request\n{}",
                v.string_to_sign_hash
            ),
            "{}",
            v.name
        );
        assert_eq!(s.signature, v.signature, "{}", v.name);
        let auth = &s.headers.last().unwrap();
        assert_eq!(auth.0, "authorization");
        let signed_headers = v.canonical_request.lines().nth_back(1).unwrap();
        assert_eq!(
            auth.1,
            format!(
                "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, SignedHeaders={signed_headers}, Signature={}",
                v.signature
            ),
            "{}",
            v.name
        );
    }

    const HOST: (&str, &str) = ("Host", "example.amazonaws.com");

    #[test]
    fn get_vanilla() {
        check(Vector {
            name: "get-vanilla",
            method: "GET",
            path: "/",
            query: &[],
            headers: &[HOST],
            body: "",
            token: None,
            sign_body: false,
            canonical_request: format!(
                "GET\n/\n\nhost:example.amazonaws.com\nx-amz-date:{DATE}\n\nhost;x-amz-date\n{EMPTY}"
            ),
            string_to_sign_hash: "bb579772317eb040ac9ed261061d46c1f17a8133879d6129b6e1c25292927e63",
            signature: "5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31",
        });
    }

    #[test]
    fn post_vanilla() {
        check(Vector {
            name: "post-vanilla",
            method: "POST",
            path: "/",
            query: &[],
            headers: &[HOST],
            body: "",
            token: None,
            sign_body: false,
            canonical_request: format!(
                "POST\n/\n\nhost:example.amazonaws.com\nx-amz-date:{DATE}\n\nhost;x-amz-date\n{EMPTY}"
            ),
            string_to_sign_hash: "553f88c9e4d10fc9e109e2aeb65f030801b70c2f6468faca261d401ae622fc87",
            signature: "5da7c1a2acd57cee7505fc6676e4e544621c30862966e37dddb68e92efbe5d6b",
        });
    }

    #[test]
    fn get_vanilla_query_order_key_case() {
        check(Vector {
            name: "get-vanilla-query-order-key-case",
            method: "GET",
            path: "/",
            query: &[("Param2", "value2"), ("Param1", "value1")],
            headers: &[HOST],
            body: "",
            token: None,
            sign_body: false,
            canonical_request: format!(
                "GET\n/\nParam1=value1&Param2=value2\nhost:example.amazonaws.com\nx-amz-date:{DATE}\n\nhost;x-amz-date\n{EMPTY}"
            ),
            string_to_sign_hash: "816cd5b414d056048ba4f7c5386d6e0533120fb1fcfa93762cf0fc39e2cf19e0",
            signature: "b97d918cfa904a5beff61c982a1b6f458b799221646efd99d3219ec94cdf2500",
        });
    }

    #[test]
    fn post_vanilla_query() {
        check(Vector {
            name: "post-vanilla-query",
            method: "POST",
            path: "/",
            query: &[("Param1", "value1")],
            headers: &[HOST],
            body: "",
            token: None,
            sign_body: false,
            canonical_request: format!(
                "POST\n/\nParam1=value1\nhost:example.amazonaws.com\nx-amz-date:{DATE}\n\nhost;x-amz-date\n{EMPTY}"
            ),
            string_to_sign_hash: "9d659678c1756bb3113e2ce898845a0a79dbbc57b740555917687f1b3340fbbd",
            signature: "28038455d6de14eafc1f9222cf5aa6f1a96197d7deb8263271d420d138af7f11",
        });
    }

    #[test]
    fn get_vanilla_utf8_query() {
        check(Vector {
            name: "get-vanilla-utf8-query",
            method: "GET",
            path: "/",
            query: &[("\u{1234}", "bar")],
            headers: &[HOST],
            body: "",
            token: None,
            sign_body: false,
            canonical_request: format!(
                "GET\n/\n%E1%88%B4=bar\nhost:example.amazonaws.com\nx-amz-date:{DATE}\n\nhost;x-amz-date\n{EMPTY}"
            ),
            string_to_sign_hash: "eb30c5bed55734080471a834cc727ae56beb50e5f39d1bff6d0d38cb192a7073",
            signature: "2cdec8eed098649ff3a119c94853b13c643bcf08f8b0a1d91e12c9027818dd04",
        });
    }

    #[test]
    fn get_utf8_path() {
        check(Vector {
            name: "get-utf8",
            method: "GET",
            path: "/\u{1234}",
            query: &[],
            headers: &[HOST],
            body: "",
            token: None,
            sign_body: false,
            canonical_request: format!(
                "GET\n/%E1%88%B4\n\nhost:example.amazonaws.com\nx-amz-date:{DATE}\n\nhost;x-amz-date\n{EMPTY}"
            ),
            string_to_sign_hash: "2a0a97d02205e45ce2e994789806b19270cfbbb0921b278ccf58f5249ac42102",
            signature: "8318018e0b0f223aa2bbf98705b62bb787dc9c0e678f255a891fd03141be5d85",
        });
    }

    #[test]
    fn get_space_normalized() {
        check(Vector {
            name: "get-space-normalized",
            method: "GET",
            path: "/example space/",
            query: &[],
            headers: &[HOST],
            body: "",
            token: None,
            sign_body: false,
            canonical_request: format!(
                "GET\n/example%20space/\n\nhost:example.amazonaws.com\nx-amz-date:{DATE}\n\nhost;x-amz-date\n{EMPTY}"
            ),
            string_to_sign_hash: "63ee75631ed7234ae61b5f736dfc7754cdccfedbff4b5128a915706ee9390d86",
            signature: "652487583200325589f1fba4c7e578f72c47cb61beeca81406b39ddec1366741",
        });
    }

    #[test]
    fn post_header_key_sort() {
        check(Vector {
            name: "post-header-key-sort",
            method: "POST",
            path: "/",
            query: &[],
            headers: &[HOST, ("My-Header1", "value1")],
            body: "",
            token: None,
            sign_body: false,
            canonical_request: format!(
                "POST\n/\n\nhost:example.amazonaws.com\nmy-header1:value1\nx-amz-date:{DATE}\n\nhost;my-header1;x-amz-date\n{EMPTY}"
            ),
            string_to_sign_hash: "9368318c2967cf6de74404b30c65a91e8f6253e0a8659d6d5319f1a812f87d65",
            signature: "c5410059b04c1ee005303aed430f6e6645f61f4dc9e1461ec8f8916fdf18852c",
        });
    }

    #[test]
    fn get_header_value_trim() {
        check(Vector {
            name: "get-header-value-trim",
            method: "GET",
            path: "/",
            query: &[],
            headers: &[
                HOST,
                ("My-Header1", " value1"),
                ("My-Header2", " \"a   b   c\""),
            ],
            body: "",
            token: None,
            sign_body: false,
            canonical_request: format!(
                "GET\n/\n\nhost:example.amazonaws.com\nmy-header1:value1\nmy-header2:\"a b c\"\nx-amz-date:{DATE}\n\nhost;my-header1;my-header2;x-amz-date\n{EMPTY}"
            ),
            string_to_sign_hash: "a726db9b0df21c14f559d0a978e563112acb1b9e05476f0a6a1c7d68f28605c7",
            signature: "acc3ed3afb60bb290fc8d2dd0098b9911fcaa05412b367055dee359757a9c736",
        });
    }

    #[test]
    fn post_sts_header_before_signs_the_session_token() {
        check(Vector {
            name: "post-sts-header-before",
            method: "POST",
            path: "/",
            query: &[],
            headers: &[HOST],
            body: "",
            token: Some(TOKEN),
            sign_body: false,
            canonical_request: format!(
                "POST\n/\n\nhost:example.amazonaws.com\nx-amz-date:{DATE}\nx-amz-security-token:{TOKEN}\n\nhost;x-amz-date;x-amz-security-token\n{EMPTY}"
            ),
            string_to_sign_hash: "c237e1b440d4c63c32ca95b5b99481081cb7b13c7e40434868e71567c1a882f6",
            signature: "85d96828115b5dc0cfc3bd16ad9e210dd772bbebba041836c64533a82be05ead",
        });
    }

    #[test]
    fn post_x_www_form_urlencoded_signs_the_body_hash() {
        let body_hash = "9095672bbd1f56dfc5b65f3e153adc8731a4a654192329106275f4c7b24d0b6e";
        check(Vector {
            name: "post-x-www-form-urlencoded",
            method: "POST",
            path: "/",
            query: &[],
            headers: &[
                ("Content-Type", "application/x-www-form-urlencoded"),
                HOST,
                ("Content-Length", "13"),
            ],
            body: "Param1=value1",
            token: None,
            sign_body: true,
            canonical_request: format!(
                "POST\n/\n\ncontent-length:13\ncontent-type:application/x-www-form-urlencoded\nhost:example.amazonaws.com\nx-amz-content-sha256:{body_hash}\nx-amz-date:{DATE}\n\ncontent-length;content-type;host;x-amz-content-sha256;x-amz-date\n{body_hash}"
            ),
            string_to_sign_hash: "b1edd1d03544c25390e32085d55b57acc9a3961bb59415ff86c45c3d89d16cfb",
            signature: "d3875051da38690788ef43de4db0d8f280229d82040bfac253562e56c3f20e0b",
        });
    }

    #[test]
    fn derived_signing_key_matches_the_aws_docs_example() {
        // docs.aws.amazon.com, "Examples of how to derive a signing key for
        // Signature Version 4" (date 20120215, us-east-1, iam).
        assert_eq!(
            hex(&signing_key(SECRET, "20120215", "us-east-1", "iam")),
            "f4780e2d9f65fa895f9c67b32ce1baf0b0d8a43505a000a1a9e090d414db404d"
        );
    }

    #[test]
    fn encoded_model_ids_are_double_encoded_in_the_canonical_uri() {
        assert_eq!(
            canonical_uri("/model/us.anthropic.claude-x-v1%3A0/converse"),
            "/model/us.anthropic.claude-x-v1%253A0/converse"
        );
        assert_eq!(canonical_uri(""), "/");
    }

    #[test]
    fn amz_date_format() {
        let t = chrono::DateTime::parse_from_rfc3339("2015-08-30T12:36:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert_eq!(amz_date(t), DATE);
    }
}
