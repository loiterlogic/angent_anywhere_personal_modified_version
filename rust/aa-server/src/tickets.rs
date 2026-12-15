//! In-memory one-shot WebSocket tickets, matching the Python manager's scope
//! and TTL semantics.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct Ticket {
    pub user_id: String,
    pub client_id: String,
    pub scope: String,
    pub expires_at: Instant,
    pub expires_at_iso: String,
}

#[derive(Debug)]
pub struct TicketManager {
    ttl: Duration,
    tickets: Mutex<HashMap<String, Ticket>>,
}

impl TicketManager {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            tickets: Mutex::new(HashMap::new()),
        }
    }

    pub fn issue(&self, user_id: &str, client_id: &str, scope: &str) -> (String, String) {
        let token = format!("wst_{}", random_token());
        let expires_at = Instant::now() + self.ttl;
        let expires_at_iso = (chrono::Utc::now()
            + chrono::Duration::from_std(self.ttl).unwrap_or_default())
        .to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
        let mut tickets = self.tickets.lock().expect("ticket lock");
        let now = Instant::now();
        tickets.retain(|_, ticket| ticket.expires_at > now);
        tickets.insert(
            hash_ticket(&token),
            Ticket {
                user_id: user_id.to_string(),
                client_id: client_id.to_string(),
                scope: scope.to_string(),
                expires_at,
                expires_at_iso: expires_at_iso.clone(),
            },
        );
        (token, expires_at_iso)
    }

    pub fn consume(&self, token: &str, scope: &str) -> Option<Ticket> {
        let mut tickets = self.tickets.lock().expect("ticket lock");
        let now = Instant::now();
        tickets.retain(|_, ticket| ticket.expires_at > now);
        let ticket = tickets.remove(&hash_ticket(token))?;
        if ticket.scope != scope || ticket.expires_at <= now {
            return None;
        }
        Some(ticket)
    }
}

fn hash_ticket(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn random_token() -> String {
    let first = uuid::Uuid::new_v4();
    let second = uuid::Uuid::new_v4();
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(first.as_bytes());
    bytes[16..].copy_from_slice(second.as_bytes());
    URL_SAFE_NO_PAD.encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticket_can_be_consumed_once_and_only_for_its_scope() {
        let manager = TicketManager::new(Duration::from_secs(60));
        let (token, _) = manager.issue("user-1", "client-1", "dashboard");
        assert!(manager.consume(&token, "sess_1").is_none());
        // The failed scope check still consumed the ticket, like the Python code
        // (it pops before comparing the scope).
        let (token, _) = manager.issue("user-1", "client-1", "dashboard");
        let ticket = manager.consume(&token, "dashboard").expect("ticket");
        assert_eq!(ticket.user_id, "user-1");
        assert!(manager.consume(&token, "dashboard").is_none());
    }
}
