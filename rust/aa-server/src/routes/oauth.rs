//! OAuth-facing metadata and the removed connector capability read.
//!
//! This module keeps only `GET /.well-known/oauth-authorization-server`; the
//! first-party authorize/token flow lives in `routes/oauth_flows.rs`.
//! `/oauth/userinfo` and the optional `tokens-anywhere` client are not migrated.

use crate::routes::shares::public_origin_for;
use crate::state::AppState;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use serde_json::{json, Value};

/// `GET /api/v2/.well-known/oauth-authorization-server` — OAuth 2.0 metadata
/// with absolute endpoints derived from the request origin (or
/// `AGENT_SERVER_PUBLIC_ORIGIN`).
pub async fn authorization_server_metadata(
    State(_state): State<AppState>,
    headers: HeaderMap,
) -> Json<Value> {
    let issuer = public_origin_for(&headers);
    Json(json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/api/v2/oauth/authorize"),
        "token_endpoint": format!("{issuer}/api/v2/oauth/token"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code"],
        "code_challenge_methods_supported": ["S256"],
    }))
}
