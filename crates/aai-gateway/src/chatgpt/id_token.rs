//! ID token validation: signature against OpenAI's published keys, then
//! issuer, audience, time and nonce.

use super::SignInError;
use super::crypto::{b64url_decode, same};
use aws_lc_rs::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use serde_json::Value;

/// Clock difference tolerated between this computer and OpenAI.
const LEEWAY_SECS: i64 = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Identity {
    pub subject: String,
    /// For display only: not an identity and not unique.
    pub email: Option<String>,
}

pub(super) struct Expected<'a> {
    pub issuer: &'a str,
    pub client_id: &'a str,
    pub nonce: &'a str,
    pub now: i64,
}

pub(super) fn verify(
    token: &str,
    jwks: &Value,
    expected: &Expected<'_>,
) -> Result<Identity, SignInError> {
    let bad = SignInError::BadIdentity;
    let mut parts = token.split('.');
    let (Some(h), Some(p), Some(s), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(bad("it is not a signed token"));
    };
    let json = |part: &str| -> Option<Value> { serde_json::from_slice(&b64url_decode(part)?).ok() };
    let header = json(h).ok_or(bad("its header is unreadable"))?;
    // Fixed algorithm: the token never chooses how it is checked.
    if header["alg"] != "RS256" {
        return Err(bad("it uses another signature method"));
    }
    let signature = b64url_decode(s).ok_or(bad("its signature is unreadable"))?;
    let kid = header["kid"].as_str();
    let signed = &token[..h.len() + 1 + p.len()];
    let keys = jwks["keys"]
        .as_array()
        .ok_or(bad("the published keys are unreadable"))?;
    let verified = keys
        .iter()
        .filter(|k| k["kty"] == "RSA" && k["use"].as_str().is_none_or(|u| u == "sig"))
        .filter(|k| kid.is_none_or(|kid| k["kid"] == kid))
        .any(|k| {
            let part = |name: &str| k[name].as_str().and_then(b64url_decode);
            let (Some(n), Some(e)) = (part("n"), part("e")) else {
                return false;
            };
            RsaPublicKeyComponents { n: &n, e: &e }
                .verify(&RSA_PKCS1_2048_8192_SHA256, signed.as_bytes(), &signature)
                .is_ok()
        });
    if !verified {
        return Err(bad("its signature does not match OpenAI's keys"));
    }

    let claims = json(p).ok_or(bad("its contents are unreadable"))?;
    if claims["iss"] != expected.issuer {
        return Err(bad("it was issued by someone else"));
    }
    let audience_ok = match &claims["aud"] {
        Value::String(a) => a == expected.client_id,
        Value::Array(list) => {
            list.iter().any(|a| a == expected.client_id)
                && (list.len() == 1 || claims["azp"] == expected.client_id)
        }
        _ => false,
    };
    if !audience_ok {
        return Err(bad("it was issued for another app"));
    }
    let time = |name: &str| claims[name].as_i64();
    if time("exp").is_none_or(|exp| exp <= expected.now - LEEWAY_SECS) {
        return Err(bad("it has expired; check this computer's clock"));
    }
    if ["iat", "nbf"]
        .iter()
        .filter_map(|n| time(n))
        .any(|t| t > expected.now + LEEWAY_SECS)
    {
        return Err(bad("it is not valid yet; check this computer's clock"));
    }
    if !claims["nonce"]
        .as_str()
        .is_some_and(|n| same(n, expected.nonce))
    {
        return Err(bad("it belongs to another sign-in"));
    }
    let subject = claims["sub"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(bad("it names no account"))?;
    Ok(Identity {
        subject: subject.to_string(),
        email: claims["email"].as_str().map(str::to_string),
    })
}
