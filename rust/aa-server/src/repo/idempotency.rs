//! Request idempotency backed by PostgreSQL advisory locks and a small table.

use crate::error::ApiError;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::pool::PoolConnection;
use sqlx::{PgPool, Postgres, Row};

#[derive(Debug, Clone)]
pub struct IdempotencyHit {
    pub status: u16,
    pub body: Value,
}

pub struct IdempotencyGuard {
    connection: PoolConnection<Postgres>,
    lock_id: i64,
    scope: String,
    key: String,
}

impl IdempotencyGuard {
    pub async fn acquire(pool: &PgPool, scope: &str, key: &str) -> Result<Self, ApiError> {
        let mut connection = pool.acquire().await?;
        let lock_id = hash64(&format!("{scope}:{key}"));
        sqlx::query("SELECT pg_advisory_lock($1)")
            .bind(lock_id)
            .execute(&mut *connection)
            .await?;
        Ok(Self {
            connection,
            lock_id,
            scope: scope.to_string(),
            key: key.to_string(),
        })
    }

    pub async fn lookup(&mut self, request_hash: &str) -> Result<Option<IdempotencyHit>, ApiError> {
        let row = sqlx::query(
            "SELECT request_hash, status_code, response_json FROM aa_request_idempotency \
             WHERE scope = $1 AND idempotency_key = $2",
        )
        .bind(&self.scope)
        .bind(&self.key)
        .fetch_optional(&mut *self.connection)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let stored_hash: String = row.get("request_hash");
        if stored_hash != request_hash {
            return Err(ApiError::coded(
                axum::http::StatusCode::CONFLICT,
                "idempotency_key_conflict",
                "the idempotency key was already used with a different request",
            ));
        }
        let status: i32 = row.get("status_code");
        let body: String = row.get("response_json");
        let body = serde_json::from_str(&body)
            .map_err(|_| ApiError::internal("stored idempotency response is invalid"))?;
        Ok(Some(IdempotencyHit {
            status: status as u16,
            body,
        }))
    }

    pub async fn store(
        &mut self,
        request_hash: &str,
        status: u16,
        body: &Value,
    ) -> Result<(), ApiError> {
        let encoded = serde_json::to_string(body).unwrap_or_else(|_| "null".to_string());
        sqlx::query(
            "INSERT INTO aa_request_idempotency \
             (scope, idempotency_key, request_hash, status_code, response_json, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6) \
             ON CONFLICT (scope, idempotency_key) DO NOTHING",
        )
        .bind(&self.scope)
        .bind(&self.key)
        .bind(request_hash)
        .bind(status as i32)
        .bind(encoded)
        .bind(crate::time::utc_now())
        .execute(&mut *self.connection)
        .await?;
        Ok(())
    }

    pub async fn release(mut self) {
        let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(self.lock_id)
            .execute(&mut *self.connection)
            .await;
    }
}

pub fn request_hash(body: &[u8]) -> String {
    let digest = Sha256::digest(body);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn hash64(value: &str) -> i64 {
    let digest = Sha256::digest(value.as_bytes());
    i64::from_be_bytes(digest[..8].try_into().expect("sha256 is 32 bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_hash_is_stable() {
        assert_eq!(request_hash(b"{}"), request_hash(b"{}"));
        assert_ne!(request_hash(b"{}"), request_hash(b"[]"));
    }
}
