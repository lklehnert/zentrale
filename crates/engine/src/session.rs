//! The installation's own session cookie. External OIDC tokens are handled
//! separately. Verification only accepts the header and claims we issue.
//! The caller must also check the live receipt and account on each request.
use base64ct::{Base64UrlUnpadded as Url, Encoding};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

const HEADER: &str = r#"{"alg":"HS256","typ":"JWT"}"#;
const ISSUER: &str = "zentrale";
const MAX_TOKEN: usize = 4096;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Claims {
    iss: String,
    sub: String,
    exp: i64,
    iat: i64,
    jti: String,
}

pub fn lifetime(oidc: bool) -> i64 {
    if oidc {
        4 * 3600
    } else {
        7 * 24 * 3600
    }
}

fn signature(key: &[u8; 32], data: &str) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("fixed HS256 key size");
    mac.update(data.as_bytes());
    mac
}

pub fn issue(key: &[u8; 32], nonce: &[u8; 32], id: &str, now: i64, oidc: bool) -> Option<String> {
    if id.is_empty() || id.len() > MAX_TOKEN || id.contains('\0') {
        return None;
    }
    let claims = Claims {
        iss: ISSUER.into(),
        sub: id.into(),
        exp: now.checked_add(lifetime(oidc))?,
        iat: now,
        jti: Url::encode_string(nonce),
    };
    let body = Url::encode_string(&serde_json::to_vec(&claims).ok()?);
    let data = format!("{}.{body}", Url::encode_string(HEADER.as_bytes()));
    let tag = signature(key, &data).finalize().into_bytes();
    let token = format!("{data}.{}", Url::encode_string(&tag));
    (token.len() <= MAX_TOKEN).then_some(token)
}

pub fn subject(key: &[u8; 32], token: &str, now: i64) -> Option<String> {
    if token.len() > MAX_TOKEN {
        return None;
    }
    let (data, tag) = token.rsplit_once('.')?;
    let (header, payload) = data.split_once('.')?;
    if header != Url::encode_string(HEADER.as_bytes()) {
        return None;
    }
    signature(key, data)
        .verify_slice(&Url::decode_vec(tag).ok()?)
        .ok()?;
    let claims: Claims = serde_json::from_slice(&Url::decode_vec(payload).ok()?).ok()?;
    (claims.iss == ISSUER
        && !claims.sub.is_empty()
        && !claims.sub.contains('\0')
        && !claims.jti.is_empty()
        && claims.iat < claims.exp
        && now < claims.exp)
        .then_some(claims.sub)
}

#[cfg(test)]
mod tests {
    use super::*;
    // Captured from the previous Go issuer with fixed test inputs.
    const LEGACY: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJ6ZW50cmFsZSIsInN1YiI6ImluaXRpYWwtYWRtaW4iLCJleHAiOjE3MDA2MDQ4MDAsImlhdCI6MTcwMDAwMDAwMCwianRpIjoiQXdNREF3TURBd01EQXdNREF3TURBd01EQXdNREF3TURBd01EQXdNREF3TSJ9.ZB53W1Z3CxMSQt_pThcUpJD7GpzpIXQy4sY3HebNamg";
    #[test]
    fn legacy_cookie_is_byte_compatible_until_its_exact_deadline() {
        let key = [167; 32];
        assert_eq!(
            issue(&key, &[3; 32], "initial-admin", 1700000000, false).as_deref(),
            Some(LEGACY)
        );
        assert_eq!(
            subject(&key, LEGACY, 1700604799).as_deref(),
            Some("initial-admin")
        );
        assert_eq!(subject(&key, LEGACY, 1700604800), None);
        assert!(subject(&[9; 32], LEGACY, 1700000001).is_none());
    }
    #[test]
    fn invalid_inputs_never_yield_an_account() {
        let key = [5; 32];
        for id in ["", "a\0b", &"x".repeat(MAX_TOKEN)] {
            assert!(issue(&key, &[4; 32], id, 11, true).is_none());
        }
        let cookie = issue(&key, &[4; 32], "u", 11, true).unwrap();
        assert_eq!(subject(&key, &cookie, 11 + 4 * 3600), None);
        for invalid in [
            "",
            "a.b.c",
            &cookie[..cookie.len() - 1],
            &format!("{cookie}.extra"),
        ] {
            assert!(subject(&key, invalid, 12).is_none());
        }
    }
}
