//! First-run bootstrap token, matching the Python server's `SetupToken`.
//!
//! When the `users` table is empty, `/auth/register` requires this token so a
//! public deployment cannot be claimed by the first visitor. The token is
//! printed to stderr lazily and regenerated after its TTL.

use chrono::{DateTime, Duration, Utc};
use std::sync::Mutex;

pub const DEFAULT_TTL_SECONDS: i64 = 15 * 60;
pub const MIN_TTL_SECONDS: i64 = 60;

pub struct SetupToken {
    ttl_seconds: i64,
    state: Mutex<Option<(String, DateTime<Utc>)>>,
}

impl SetupToken {
    pub fn new(ttl_seconds: i64) -> Self {
        Self {
            ttl_seconds: ttl_seconds.max(MIN_TTL_SECONDS),
            state: Mutex::new(None),
        }
    }

    pub fn from_env() -> Self {
        let ttl = std::env::var("AGENT_SERVER_SETUP_TOKEN_TTL")
            .ok()
            .and_then(|raw| raw.parse::<i64>().ok())
            .unwrap_or(DEFAULT_TTL_SECONDS);
        Self::new(ttl)
    }

    /// Return the current valid token, generating and announcing one if needed.
    pub fn snapshot(&self) -> (String, DateTime<Utc>) {
        let mut state = self.state.lock().expect("setup token lock");
        self.ensure_fresh(&mut state);
        state.clone().expect("snapshot fills state")
    }

    pub fn expires_at_iso(&self) -> String {
        let (_, expires_at) = self.snapshot();
        crate::time::format_utc(expires_at)
    }

    pub fn verify(&self, candidate: Option<&str>) -> bool {
        let Some(candidate) = candidate.filter(|value| !value.is_empty()) else {
            return false;
        };
        let (current, _) = self.snapshot();
        constant_time_eq(candidate.as_bytes(), current.as_bytes())
    }

    pub fn consume(&self) {
        if let Ok(mut state) = self.state.lock() {
            *state = None;
        }
    }

    fn ensure_fresh(&self, state: &mut Option<(String, DateTime<Utc>)>) {
        let now = Utc::now();
        let stale = match state {
            Some((_, expires_at)) => *expires_at <= now,
            None => true,
        };
        if stale {
            let value = token_value();
            let expires_at = now + Duration::seconds(self.ttl_seconds);
            let banner = format!(
                "\n============================================================\n\
                 \x20 AGENT SERVER  ·  first-run setup required\n\n\
                 \x20 Paste this token into the setup page to create the admin:\n\n\
                 \x20   setup-token: {value}\n\n\
                 \x20 Expires at:  {}  (in ~{} min)\n\
                 \x20 Expired? A new token is generated automatically — re-check this log.\n\
                 ============================================================\n",
                crate::time::format_utc(expires_at),
                (self.ttl_seconds / 60).max(1),
            );
            eprintln!("{banner}");
            *state = Some((value, expires_at));
        }
    }
}

impl Default for SetupToken {
    fn default() -> Self {
        Self::from_env()
    }
}

fn token_value() -> String {
    let mut bytes = [0u8; 18];
    bytes[..8].copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..8]);
    bytes[8..16].copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..8]);
    bytes[16..].copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..2]);
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    URL_SAFE_NO_PAD.encode(bytes)
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_is_stable_until_consumed_and_verifies() {
        let token = SetupToken::new(600);
        let (first, _) = token.snapshot();
        let (second, _) = token.snapshot();
        assert_eq!(first, second);
        assert!(token.verify(Some(&first)));
        assert!(!token.verify(Some("wrong")));
        assert!(!token.verify(None));
        token.consume();
        let (third, _) = token.snapshot();
        assert_ne!(first, third);
    }
}
