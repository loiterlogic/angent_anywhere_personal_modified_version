//! First-party OAuth authorization-code repository.
//!
//! Mirrors `server/agent_server/core/oauth_clients.py` and the
//! `OAuthRepositoryMixin` authorization-code methods for the two public
//! first-party clients:
//!
//! - `agents-anywhere-mobile` (`agents-anywhere://oauth/callback`)
//! - `agents-anywhere-dsh-plugin` (`http://127.0.0.1:<port>/oauth/callback`)
//!
//! `agents-anywhere-desktop` was removed from the product. `tokens-anywhere`
//! is the optional confidential integration and is not migrated: it resolves
//! to "unknown client" (404) here.

use crate::repo::auth::{sha256_hex, UserRow};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use sqlx::{PgPool, Row};

const AUTHORIZATION_CODE_TTL_MINUTES: i64 = 5;
const DSH_PLUGIN_CLIENT_ID: &str = "agents-anywhere-dsh-plugin";
const MOBILE_REDIRECT_URI: &str = "agents-anywhere://oauth/callback";
const DSH_PLUGIN_REDIRECT_URI: &str = "http://127.0.0.1:{port}/oauth/callback";

#[derive(Debug, Clone, Copy)]
pub struct FirstPartyOAuthClient {
    pub client_id: &'static str,
    pub name: &'static str,
    pub redirect_uri: &'static str,
}

impl FirstPartyOAuthClient {
    /// Same redirect boundary as Python `FirstPartyOAuthClient.allows_redirect`.
    pub fn allows_redirect(&self, uri: &str) -> bool {
        if self.client_id != DSH_PLUGIN_CLIENT_ID {
            return uri == self.redirect_uri;
        }
        // Native loopback ports are allocated by the OS. Keep the host, path
        // and scheme exact; no credentials, queries, fragments or DNS names.
        let Some(port) = uri
            .strip_prefix("http://127.0.0.1:")
            .and_then(|rest| rest.strip_suffix("/oauth/callback"))
        else {
            return false;
        };
        if port.is_empty()
            || port.len() > 5
            || !port.as_bytes()[0].is_ascii_digit()
            || port.as_bytes()[0] == b'0'
            || !port.bytes().all(|byte| byte.is_ascii_digit())
        {
            return false;
        }
        match port.parse::<u32>() {
            Ok(port) => (1024..=65535).contains(&port),
            Err(_) => false,
        }
    }
}

pub const MOBILE_OAUTH_CLIENT: FirstPartyOAuthClient = FirstPartyOAuthClient {
    client_id: "agents-anywhere-mobile",
    name: "Agents Anywhere Mobile",
    redirect_uri: MOBILE_REDIRECT_URI,
};

pub const DSH_PLUGIN_OAUTH_CLIENT: FirstPartyOAuthClient = FirstPartyOAuthClient {
    client_id: DSH_PLUGIN_CLIENT_ID,
    name: "Agents Anywhere DSH Plugin",
    redirect_uri: DSH_PLUGIN_REDIRECT_URI,
};

/// Resolve a public first-party client. Unknown ids, `agents-anywhere-desktop`
/// and the unmigrated `tokens-anywhere` confidential client return `None`.
pub fn first_party_oauth_client(client_id: &str) -> Option<FirstPartyOAuthClient> {
    match client_id {
        "agents-anywhere-mobile" => Some(MOBILE_OAUTH_CLIENT),
        DSH_PLUGIN_CLIENT_ID => Some(DSH_PLUGIN_OAUTH_CLIENT),
        _ => None,
    }
}

/// Python `_normalize_redirect_uri`: trim, then require an absolute URI.
pub fn normalize_redirect_uri(value: &str) -> Result<String, &'static str> {
    let uri = value.trim();
    if uri.is_empty() {
        return Err("redirect uri is required");
    }
    if !uri.contains("://") {
        return Err("redirect uri must be absolute");
    }
    Ok(uri.to_string())
}

/// `[A-Za-z0-9_-]{43}` — exactly one S256 code challenge.
pub fn valid_code_challenge(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// `[A-Za-z0-9._~-]{43,128}` — RFC 7636 code verifier.
pub fn valid_code_verifier(value: &str) -> bool {
    (43..=128).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-'))
}

/// Python `_pkce_challenge`.
pub fn pkce_challenge(code_verifier: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(code_verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

/// Python `_oauth_code_hash`.
pub fn oauth_code_hash(code: &str) -> String {
    sha256_hex(code.as_bytes())
}

/// URL-safe 32 random bytes without padding, matching
/// `secrets.token_urlsafe(32)` shape (43 characters).
fn new_authorization_code() -> String {
    // Two v4 UUIDs give 32 random bytes, the same construction used for
    // connector tokens; 244 random bits are plenty for a 5-minute grant.
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    URL_SAFE_NO_PAD.encode(bytes)
}

#[derive(Debug)]
pub enum CreateCodeError {
    /// Python `ValueError`/`KeyError`, surfaced as 400 "invalid authorization request".
    InvalidRequest,
    Database(sqlx::Error),
}

impl From<sqlx::Error> for CreateCodeError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

/// Issue an authorization code for a validated first-party public client.
///
/// Mirrors Python `OAuthRepositoryMixin.create_oauth_authorization_code`:
/// normalize and re-check the redirect URI, S256 challenge, existing user,
/// upsert the first-party `oauth_clients` row when missing, store the SHA-256
/// hash of the code with a five-minute expiry.
pub async fn create_oauth_authorization_code(
    pool: &PgPool,
    client: &FirstPartyOAuthClient,
    user_id: &str,
    redirect_uri: &str,
    scope: &str,
    code_challenge: &str,
    code_challenge_method: &str,
) -> Result<String, CreateCodeError> {
    let redirect_uri =
        normalize_redirect_uri(redirect_uri).map_err(|_| CreateCodeError::InvalidRequest)?;
    if !client.allows_redirect(&redirect_uri) {
        return Err(CreateCodeError::InvalidRequest);
    }
    if code_challenge_method != "S256" || code_challenge.is_empty() {
        return Err(CreateCodeError::InvalidRequest);
    }
    let user_exists = sqlx::query_scalar::<_, String>("SELECT id FROM users WHERE id = $1 LIMIT 1")
        .bind(user_id)
        .fetch_optional(pool)
        .await?
        .is_some();
    if !user_exists {
        return Err(CreateCodeError::InvalidRequest);
    }

    let code = new_authorization_code();
    let now_dt = chrono::Utc::now();
    let now = crate::time::format_utc(now_dt);
    let expires_at =
        crate::time::format_utc(now_dt + chrono::Duration::minutes(AUTHORIZATION_CODE_TTL_MINUTES));
    let redirect_uris_json =
        serde_json::to_string(&[client.redirect_uri]).unwrap_or_else(|_| "[]".to_string());

    let mut tx = pool.begin().await?;
    // Public first-party clients are registered lazily so the client table
    // stays inspectable. The stored redirect list is the client template,
    // matching Python `first_party_client.redirect_uri`.
    sqlx::query(
        "INSERT INTO oauth_clients (id, name, redirect_uris_json, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $4) ON CONFLICT (id) DO NOTHING",
    )
    .bind(client.client_id)
    .bind(client.name)
    .bind(&redirect_uris_json)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO oauth_authorization_codes \
         (code_hash, client_id, user_id, redirect_uri, scope, code_challenge, \
          code_challenge_method, expires_at, consumed_at, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, NULL, $9)",
    )
    .bind(oauth_code_hash(&code))
    .bind(client.client_id)
    .bind(user_id)
    .bind(&redirect_uri)
    .bind(scope)
    .bind(code_challenge)
    .bind(code_challenge_method)
    .bind(&expires_at)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(code)
}

#[derive(Debug)]
pub enum ConsumeCodeError {
    /// Python `ValueError`, surfaced as 400 "invalid or expired authorization code".
    InvalidGrant,
    /// The grant referenced a user that vanished (Python `KeyError` → 500).
    UserMissing,
    Database(sqlx::Error),
}

impl From<sqlx::Error> for ConsumeCodeError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

/// Consume an authorization code exactly once.
///
/// Mirrors Python `OAuthRepositoryMixin.consume_oauth_authorization_code`:
/// lookup by hash + client, exact normalized redirect match, S256 challenge
/// check, one-time consumption marked in a transaction, five-minute expiry.
/// Replays always fail; public first-party clients keep the consumed row
/// (only the unmigrated confidential `tokens-anywhere` client deletes it).
pub async fn consume_oauth_authorization_code(
    pool: &PgPool,
    code: &str,
    client_id: &str,
    redirect_uri: &str,
    code_verifier: &str,
) -> Result<(UserRow, String), ConsumeCodeError> {
    let code_hash = oauth_code_hash(code);
    let normalized_redirect =
        normalize_redirect_uri(redirect_uri).map_err(|_| ConsumeCodeError::InvalidGrant)?;
    let now_dt = chrono::Utc::now();
    let now = crate::time::format_utc(now_dt);

    let mut tx = pool.begin().await?;
    let row = sqlx::query(
        "SELECT redirect_uri, code_challenge, code_challenge_method, expires_at, \
                consumed_at, user_id, scope \
         FROM oauth_authorization_codes WHERE code_hash = $1 AND client_id = $2",
    )
    .bind(&code_hash)
    .bind(client_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return Err(ConsumeCodeError::InvalidGrant);
    };
    let stored_redirect: String = row.get("redirect_uri");
    if stored_redirect != normalized_redirect {
        return Err(ConsumeCodeError::InvalidGrant);
    }
    let challenge_method: String = row.get("code_challenge_method");
    if challenge_method != "S256" {
        return Err(ConsumeCodeError::InvalidGrant);
    }
    let challenge: String = row.get("code_challenge");
    if pkce_challenge(code_verifier) != challenge {
        return Err(ConsumeCodeError::InvalidGrant);
    }
    let consumed_at: Option<String> = row.get("consumed_at");
    let mut replayed = consumed_at.is_some();
    if !replayed {
        let expires_text: String = row.get("expires_at");
        let expired = match chrono::DateTime::parse_from_rfc3339(&expires_text) {
            Ok(expires) => expires.with_timezone(&chrono::Utc) <= now_dt,
            // Unparseable expiry is treated as expired instead of trusting text.
            Err(_) => true,
        };
        if expired {
            return Err(ConsumeCodeError::InvalidGrant);
        }
        let consumed = sqlx::query(
            "UPDATE oauth_authorization_codes SET consumed_at = $2 \
             WHERE code_hash = $1 AND consumed_at IS NULL",
        )
        .bind(&code_hash)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        replayed = consumed.rows_affected() != 1;
    }
    let user_id: String = row.get("user_id");
    let scope: String = row.get("scope");
    // Public first-party clients do not delete the consumed row on replay.
    tx.commit().await?;
    if replayed {
        return Err(ConsumeCodeError::InvalidGrant);
    }
    let user = crate::repo::auth::user_by_id(pool, &user_id)
        .await?
        .ok_or(ConsumeCodeError::UserMissing)?;
    Ok((user, scope))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_registry_keeps_only_two_first_party_clients() {
        assert!(first_party_oauth_client("agents-anywhere-mobile").is_some());
        assert!(first_party_oauth_client("agents-anywhere-dsh-plugin").is_some());
        assert!(first_party_oauth_client("agents-anywhere-desktop").is_none());
        assert!(first_party_oauth_client("tokens-anywhere").is_none());
        assert!(first_party_oauth_client("unknown").is_none());
    }

    #[test]
    fn mobile_redirect_must_match_exactly() {
        let client = MOBILE_OAUTH_CLIENT;
        assert!(client.allows_redirect("agents-anywhere://oauth/callback"));
        assert!(!client.allows_redirect("agents-anywhere://oauth/callback?x=1"));
        assert!(!client.allows_redirect("agents-anywhere://oauth/callback#fragment"));
        assert!(!client.allows_redirect("agents-anywhere://oauth/callback "));
        assert!(!client.allows_redirect("http://127.0.0.1:5000/oauth/callback"));
    }

    #[test]
    fn plugin_redirect_has_exact_loopback_boundary() {
        let client = DSH_PLUGIN_OAUTH_CLIENT;
        assert!(client.allows_redirect("http://127.0.0.1:1024/oauth/callback"));
        assert!(client.allows_redirect("http://127.0.0.1:42189/oauth/callback"));
        assert!(client.allows_redirect("http://127.0.0.1:65535/oauth/callback"));
        for uri in [
            "http://127.0.0.1:1023/oauth/callback",
            "http://127.0.0.1:80/oauth/callback",
            "http://127.0.0.1:0/oauth/callback",
            "http://127.0.0.1:01024/oauth/callback",
            "http://127.0.0.1:65536/oauth/callback",
            "http://127.0.0.1:999999/oauth/callback",
            "https://127.0.0.1:5000/oauth/callback",
            "http://localhost:5000/oauth/callback",
            "http://127.0.0.1:5000/callback",
            "http://127.0.0.1:5000/oauth/callback?next=https://evil.test",
            "http://127.0.0.1:5000/oauth/callback#fragment",
            "http://127.0.0.1.evil.test:5000/oauth/callback",
            "http://user@127.0.0.1:5000/oauth/callback",
            "http://127.1:5000/oauth/callback",
            "http://127.0.0.1:5000/oauth/callback\n",
            "file:///oauth/callback",
        ] {
            assert!(!client.allows_redirect(uri), "{uri}");
        }
    }

    #[test]
    fn code_challenge_and_verifier_shapes() {
        assert!(valid_code_challenge(&"a".repeat(43)));
        assert!(valid_code_challenge(
            "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQ"
        ));
        assert!(!valid_code_challenge(&"a".repeat(42)));
        assert!(!valid_code_challenge(&"a".repeat(44)));
        assert!(!valid_code_challenge(&format!("{}+", "a".repeat(42))));
        assert!(valid_code_verifier(&"a".repeat(43)));
        assert!(valid_code_verifier(&"a".repeat(128)));
        assert!(!valid_code_verifier(&"a".repeat(42)));
        assert!(!valid_code_verifier(&"a".repeat(129)));
        assert!(!valid_code_verifier(&format!("{}!", "a".repeat(42))));
        assert_eq!(
            pkce_challenge("v".repeat(43).as_str()),
            "7w_YNF9DSfIdPf_pRjSq646_kPr-2-o9NAl16JGghdM"
        );
        assert_eq!(
            oauth_code_hash("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn redirect_normalization_matches_python() {
        assert_eq!(
            normalize_redirect_uri("  agents-anywhere://oauth/callback ").as_deref(),
            Ok("agents-anywhere://oauth/callback")
        );
        assert!(normalize_redirect_uri("").is_err());
        assert!(normalize_redirect_uri("   ").is_err());
        assert!(normalize_redirect_uri("agents-anywhere/oauth").is_err());
    }
}
