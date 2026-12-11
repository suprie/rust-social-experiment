use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64;
use hmac::{Hmac, Mac};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use rust_social_core::parse_id;

pub const TOKEN_LIFETIME: i64 = 24 * 60 * 60;
const PREVIOUS_TOKEN_LIFETIME: i64 = 60 * 60;
const ISSUER: &str = "rust-social";
const AUDIENCE: &str = "rust-social-api";
const FIXTURE_PASSWORD: &[u8] = b"rust-social-fixture-password";
const ARGON2_MEMORY_KIB: u32 = 64 * 1024;
const ARGON2_ITERATIONS: u32 = 3;
const ARGON2_LANES: u32 = 4;
type Signature = Hmac<Sha256>;

#[derive(Deserialize)]
struct Header {
    alg: String,
    #[serde(default)]
    crit: Option<serde_json::Value>,
}

#[derive(Serialize, Deserialize)]
struct Claims {
    iss: String,
    aud: String,
    sub: String,
    iat: i64,
    exp: i64,
}

pub fn key_from_env() -> Vec<u8> {
    let value = std::env::var("RUST_SOCIAL_TOKEN_KEY").expect("set RUST_SOCIAL_TOKEN_KEY");
    let key = BASE64
        .decode(value)
        .expect("RUST_SOCIAL_TOKEN_KEY must be unpadded base64url");
    assert!(
        key.len() >= 32,
        "RUST_SOCIAL_TOKEN_KEY must decode to at least 32 bytes"
    );
    key
}

pub fn sign(subject: i64, key: &[u8]) -> String {
    let iat = Timestamp::now().as_second();
    let claims = Claims {
        iss: ISSUER.into(),
        aud: AUDIENCE.into(),
        sub: subject.to_string(),
        iat,
        exp: iat + TOKEN_LIFETIME,
    };
    let header = BASE64.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let payload = BASE64.encode(serde_json::to_vec(&claims).expect("claims are serializable"));
    let message = format!("{header}.{payload}");
    let mut mac = Signature::new_from_slice(key).expect("valid signing key");
    mac.update(message.as_bytes());
    format!("{message}.{}", BASE64.encode(mac.finalize().into_bytes()))
}

pub fn verify(token: &str, key: &[u8]) -> Option<i64> {
    let (message, signature) = token.rsplit_once('.')?;
    let mut mac = Signature::new_from_slice(key).ok()?;
    mac.update(message.as_bytes());
    mac.verify_slice(&BASE64.decode(signature).ok()?).ok()?;
    let (header, payload) = message.split_once('.')?;
    let header: Header = serde_json::from_slice(&BASE64.decode(header).ok()?).ok()?;
    if header.alg != "HS256" || header.crit.is_some() {
        return None;
    }
    let claims: Claims = serde_json::from_slice(&BASE64.decode(payload).ok()?).ok()?;
    let now = Timestamp::now().as_second();
    let lifetime = claims.exp.checked_sub(claims.iat)?;
    if claims.iss != ISSUER
        || claims.aud != AUDIENCE
        || claims.iat > now
        || claims.exp <= now
        || !matches!(lifetime, TOKEN_LIFETIME | PREVIOUS_TOKEN_LIFETIME)
    {
        return None;
    }
    parse_id(&claims.sub)
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    use argon2::password_hash::{PasswordHash, PasswordVerifier};

    PasswordHash::new(hash).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok()
    })
}

pub fn fixture_hash() -> String {
    fixture_hash_with_iterations(ARGON2_ITERATIONS)
}

pub(crate) fn fixture_hash_with_iterations(iterations: u32) -> String {
    hash_password(b"rust-social-fx01", iterations)
}

pub fn dummy_hash() -> String {
    hash_password(b"rust-social-du01", ARGON2_ITERATIONS)
}

fn hash_password(salt: &[u8; 16], iterations: u32) -> String {
    use argon2::password_hash::{PasswordHasher, SaltString};

    let params = Params::new(ARGON2_MEMORY_KIB, iterations, ARGON2_LANES, Some(32))
        .expect("valid Argon2id parameters");
    let salt = SaltString::encode_b64(salt).expect("valid salt");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(FIXTURE_PASSWORD, &salt)
        .expect("fixture password can be hashed")
        .to_string()
}
