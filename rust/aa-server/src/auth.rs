//! Authentication compatible with the Python server's token and password formats.
//!
//! - User access token: HS256 JWT `{"sub": userId, "exp": epoch}` with a sorted-key
//!   JSON payload and the `AGENT_SERVER_SECRET` HMAC key.
//! - Connector access token: `connectorId.expiresAt.base64url(HMAC(payload))`.
//! - Passwords: `pbkdf2_sha256$<salt>$<base64url(pbkdf2-sha256)>`.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

pub const DEFAULT_USER_TOKEN_TTL_SECONDS: i64 = 60 * 60 * 24 * 7;
pub const DEFAULT_CONNECTOR_TOKEN_TTL_SECONDS: i64 = 900;

#[derive(Debug, Clone)]
pub struct AuthConfig {
    secret: Vec<u8>,
    password_iterations: u32,
}

impl AuthConfig {
    pub fn new(secret: impl Into<String>, password_iterations: u32) -> Self {
        Self {
            secret: secret.into().into_bytes(),
            password_iterations,
        }
    }

    pub fn create_user_access_token(&self, user_id: &str) -> String {
        self.create_user_access_token_with_ttl(user_id, DEFAULT_USER_TOKEN_TTL_SECONDS)
    }

    pub fn create_user_access_token_with_ttl(&self, user_id: &str, ttl: i64) -> String {
        let expires_at = chrono::Utc::now().timestamp() + ttl;
        let header = r#"{"alg":"HS256","typ":"JWT"}"#;
        // Python serializes the payload with sort_keys=True, separators=(",", ":"):
        // `exp` sorts before `sub`.
        let payload = format!(
            "{{\"exp\":{},\"sub\":{}}}",
            expires_at,
            json_string_ascii(user_id)
        );
        let signing_input = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header),
            URL_SAFE_NO_PAD.encode(payload)
        );
        let signature = self.sign_bytes(signing_input.as_bytes());
        format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(signature))
    }

    /// Returns the subject when the signature is valid and the token has not expired.
    pub fn verify_user_access_token(&self, token: &str) -> Option<String> {
        let mut parts = token.split('.');
        let header = parts.next()?;
        let payload = parts.next()?;
        let signature = parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        let signing_input = format!("{header}.{payload}");
        let expected = self.sign_bytes(signing_input.as_bytes());
        let received = URL_SAFE_NO_PAD.decode(signature).ok()?;
        if !constant_time_eq(&expected, &received) {
            return None;
        }
        let decoded = URL_SAFE_NO_PAD.decode(payload).ok()?;
        let document: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
        let expires = document.get("exp")?.as_i64()?;
        if expires < chrono::Utc::now().timestamp() {
            return None;
        }
        let subject = document.get("sub")?.as_str()?;
        if subject.is_empty() {
            return None;
        }
        Some(subject.to_string())
    }

    pub fn create_connector_access_token(
        &self,
        connector_id: &str,
        credential_hash: &str,
    ) -> String {
        self.create_connector_access_token_with_ttl(
            connector_id,
            credential_hash,
            DEFAULT_CONNECTOR_TOKEN_TTL_SECONDS,
        )
    }

    pub fn create_connector_access_token_with_ttl(
        &self,
        connector_id: &str,
        credential_hash: &str,
        ttl: i64,
    ) -> String {
        let expires_at = chrono::Utc::now().timestamp() + ttl;
        let payload = format!("{connector_id}:{expires_at}:{credential_hash}");
        let signature = self.sign_bytes(payload.as_bytes());
        format!(
            "{connector_id}.{expires_at}.{}",
            URL_SAFE_NO_PAD.encode(signature)
        )
    }

    /// Validate a connector access token against the stored `token_hash`.
    pub fn verify_connector_access_token(
        &self,
        token: &str,
        credential_hash: &str,
    ) -> Option<String> {
        let mut parts = token.split('.');
        let connector_id = parts.next()?;
        let expires_text = parts.next()?;
        let received_signature = parts.next()?;
        if parts.next().is_some() || connector_id.is_empty() {
            return None;
        }
        let expires_at: i64 = expires_text.parse().ok()?;
        if expires_at < chrono::Utc::now().timestamp() {
            return None;
        }
        let payload = format!("{connector_id}:{expires_at}:{credential_hash}");
        let expected = self.sign_bytes(payload.as_bytes());
        let received = URL_SAFE_NO_PAD.decode(received_signature).ok()?;
        if !constant_time_eq(&expected, &received) {
            return None;
        }
        Some(connector_id.to_string())
    }

    /// Read only the lookup key from a connector access token.
    pub fn connector_access_token_id(token: &str) -> Option<&str> {
        let mut parts = token.split('.');
        let connector_id = parts.next()?;
        let expires = parts.next()?;
        let signature = parts.next()?;
        if parts.next().is_some()
            || connector_id.is_empty()
            || expires.is_empty()
            || signature.is_empty()
        {
            return None;
        }
        Some(connector_id)
    }

    /// Read the expiry timestamp from a connector access token.
    pub fn connector_access_token_expiry(token: &str) -> Option<i64> {
        let mut parts = token.split('.');
        let connector_id = parts.next()?;
        let expires_text = parts.next()?;
        let signature = parts.next()?;
        if parts.next().is_some()
            || connector_id.is_empty()
            || expires_text.is_empty()
            || signature.is_empty()
        {
            return None;
        }
        expires_text.parse().ok()
    }

    pub fn hash_password(&self, password: &str, salt: &str) -> String {
        let digest = self.pbkdf2_digest(password.as_bytes(), salt.as_bytes());
        format!("pbkdf2_sha256${salt}${}", URL_SAFE_NO_PAD.encode(digest))
    }

    pub fn verify_password(&self, password: &str, stored: &str) -> bool {
        let Some((algorithm, salt, expected)) = split_stored_password(stored) else {
            return false;
        };
        if algorithm != "pbkdf2_sha256" {
            return false;
        }
        let actual = self.hash_password(password, salt);
        let actual = actual.rsplit('$').next().unwrap_or_default();
        constant_time_eq(actual.as_bytes(), expected.as_bytes())
    }

    /// The browser computes PBKDF2 and sends the base64url verifier directly.
    pub fn verify_password_verifier(verifier: &str, stored: &str) -> bool {
        let Some((algorithm, _salt, expected)) = split_stored_password(stored) else {
            return false;
        };
        if algorithm != "pbkdf2_sha256" {
            return false;
        }
        constant_time_eq(verifier.as_bytes(), expected.as_bytes())
    }

    pub fn password_salt(stored: &str) -> Option<&str> {
        split_stored_password(stored)
            .filter(|(algorithm, _, _)| *algorithm == "pbkdf2_sha256")
            .map(|(_, salt, _)| salt)
            .filter(|salt| !salt.is_empty())
    }

    fn pbkdf2_digest(&self, password: &[u8], salt: &[u8]) -> [u8; 32] {
        let mut output = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<Sha256>(password, salt, self.password_iterations.max(1), &mut output);
        output
    }

    pub fn sign_bytes(&self, data: &[u8]) -> Vec<u8> {
        let mut mac =
            HmacSha256::new_from_slice(&self.secret).expect("HMAC accepts any key length");
        mac.update(data);
        mac.finalize().into_bytes().to_vec()
    }
}

fn split_stored_password(stored: &str) -> Option<(&str, &str, &str)> {
    let mut parts = stored.splitn(3, '$');
    let algorithm = parts.next()?;
    let salt = parts.next()?;
    let expected = parts.next()?;
    if algorithm.is_empty() || salt.is_empty() || expected.is_empty() {
        return None;
    }
    Some((algorithm, salt, expected))
}

pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

/// JSON string encoding matching Python's `json.dumps(..., ensure_ascii=True)`.
fn json_string_ascii(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c as u32) < 0x80 => out.push(c),
            c => {
                let mut buffer = [0u16; 2];
                for unit in c.encode_utf16(&mut buffer) {
                    out.push_str(&format!("\\u{:04x}", unit));
                }
            }
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_token_round_trips_and_rejects_tampering() {
        let auth = AuthConfig::new("secret", 1_000);
        let token = auth.create_user_access_token("user-1");
        assert_eq!(
            auth.verify_user_access_token(&token).as_deref(),
            Some("user-1")
        );
        let mut tampered = token.clone();
        tampered.push('x');
        assert!(auth.verify_user_access_token(&tampered).is_none());
        assert!(AuthConfig::new("other", 1_000)
            .verify_user_access_token(&token)
            .is_none());
    }

    #[test]
    fn connector_token_round_trips() {
        let auth = AuthConfig::new("secret", 1_000);
        let credential_hash = "abc123";
        let token = auth.create_connector_access_token("conn_1", credential_hash);
        assert_eq!(
            auth.verify_connector_access_token(&token, credential_hash)
                .as_deref(),
            Some("conn_1")
        );
        assert!(auth
            .verify_connector_access_token(&token, "different")
            .is_none());
        assert_eq!(
            AuthConfig::connector_access_token_id(&token),
            Some("conn_1")
        );
        assert!(AuthConfig::connector_access_token_expiry(&token).is_some());
    }

    #[test]
    fn connector_token_expiry_parsing() {
        assert_eq!(
            AuthConfig::connector_access_token_expiry("conn_1.4102444800.sig"),
            Some(4_102_444_800)
        );
        assert_eq!(
            AuthConfig::connector_access_token_expiry("conn_1.123.sig"),
            Some(123)
        );
        for invalid in [
            "",
            "conn_1",
            "conn_1.4102444800",
            "conn_1.4102444800.sig.extra",
            ".4102444800.sig",
            "conn_1..sig",
            "conn_1.4102444800.",
            "conn_1.not-a-number.sig",
        ] {
            assert!(
                AuthConfig::connector_access_token_expiry(invalid).is_none(),
                "expected invalid token: {invalid:?}"
            );
        }
    }

    #[test]
    fn pbkdf2_password_matches_python_format() {
        let auth = AuthConfig::new("secret", 1_000);
        let stored = auth.hash_password("hunter2", "salt-123");
        assert!(stored.starts_with("pbkdf2_sha256$salt-123$"));
        assert!(auth.verify_password("hunter2", &stored));
        assert!(!auth.verify_password("wrong", &stored));
        let verifier = stored.rsplit('$').next().unwrap();
        assert!(AuthConfig::verify_password_verifier(verifier, &stored));
        assert!(!AuthConfig::verify_password_verifier("nope", &stored));
        assert_eq!(AuthConfig::password_salt(&stored), Some("salt-123"));
    }

    #[test]
    fn python_style_json_escapes_non_ascii() {
        assert_eq!(json_string_ascii("a中"), "\"a\\u4e2d\"");
    }
    #[test]
    fn verifies_python_generated_tokens() {
        let auth = AuthConfig::new("test-secret", 1_000);
        let user_token = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJleHAiOjQxMDI0NDQ4MDAsInN1YiI6InVzZXItMSJ9.KHtgajBIy_9Txsiz6BpjfVHAFbXGFvEGDnF7fg25yTI";
        assert_eq!(
            auth.verify_user_access_token(user_token).as_deref(),
            Some("user-1")
        );
        let connector_token = "conn_1.4102444800.Elw24nqp--Q0GimeRzdEKGy44eBityAcTyqpDD2vA9E";
        assert_eq!(
            auth.verify_connector_access_token(connector_token, "abc123")
                .as_deref(),
            Some("conn_1")
        );
    }
}
