//! First-party OAuth authorization-code flow (PKCE S256).
//!
//! Mirrors `server/agent_server/api/oauth.py` for the two public first-party
//! clients (`agentary-mobile`, `agentary-desktop-app`):
//!
//! - `GET  /api/v2/oauth/authorize`
//! - `POST /api/v2/oauth/authorize` (JSON, `{redirectUrl, serverTime}`)
//! - `POST /api/v2/oauth/token` (form-encoded PKCE exchange → user access
//!   token)
//!
//! `agentary-desktop` was removed from the product.

use crate::error::ApiError;
use crate::repo::auth::UserRow;
use crate::repo::oauth::{
    consume_oauth_authorization_code, create_oauth_authorization_code, first_party_oauth_client,
    valid_code_challenge, valid_code_verifier, ConsumeCodeError, CreateCodeError,
    FirstPartyOAuthClient,
};
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{Form, Query, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Map, Value};

const PRIVATE_CACHE_CONTROL: &str = "no-store";
const PRIVATE_PRAGMA: &str = "no-cache";
const REFERRER_POLICY: &str = "referrer-policy";

// ---------------------------------------------------------------------------
// Request shapes
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct AuthorizeQuery {
    pub response_type: Option<String>,
    pub client_id: Option<String>,
    pub redirect_uri: Option<String>,
    pub code_challenge: Option<String>,
    pub code_challenge_method: Option<String>,
    pub scope: Option<String>,
    pub state: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct TokenForm {
    #[serde(default)]
    grant_type: Option<String>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    redirect_uri: Option<String>,
    #[serde(default)]
    code_verifier: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RevokeForm {
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    client_id: Option<String>,
}

#[derive(Debug, Clone)]
struct AuthorizeRequest {
    approved: bool,
    response_type: String,
    client_id: String,
    redirect_uri: String,
    code_challenge: String,
    code_challenge_method: String,
    scope: String,
    state: Option<String>,
}

fn authorize_request_from_query(query: AuthorizeQuery) -> Result<AuthorizeRequest, ApiError> {
    let response_type = query
        .response_type
        .ok_or_else(|| ApiError::unprocessable("response_type is required"))?;
    let client_id = query
        .client_id
        .ok_or_else(|| ApiError::unprocessable("client_id is required"))?;
    let redirect_uri = query
        .redirect_uri
        .ok_or_else(|| ApiError::unprocessable("redirect_uri is required"))?;
    let code_challenge = query
        .code_challenge
        .ok_or_else(|| ApiError::unprocessable("code_challenge is required"))?;
    Ok(AuthorizeRequest {
        // The GET endpoint never issues a denial; `approved` defaults to true.
        approved: true,
        response_type,
        client_id,
        redirect_uri,
        code_challenge,
        code_challenge_method: query
            .code_challenge_method
            .unwrap_or_else(|| "S256".to_string()),
        scope: query.scope.unwrap_or_default(),
        state: query.state,
    })
}

fn json_string(map: &Map<String, Value>, name: &str) -> Result<Option<String>, ApiError> {
    match map.get(name) {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(ApiError::unprocessable(format!("{name} must be a string"))),
    }
}

fn json_required_string(map: &Map<String, Value>, name: &str) -> Result<String, ApiError> {
    json_string(map, name)?.ok_or_else(|| ApiError::unprocessable(format!("{name} is required")))
}

fn parse_authorize_json(body: &Bytes) -> Result<AuthorizeRequest, ApiError> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|_| ApiError::unprocessable("request body must be valid JSON"))?;
    let map = value
        .as_object()
        .ok_or_else(|| ApiError::unprocessable("request body must be a JSON object"))?;
    let allowed = [
        "approved",
        "response_type",
        "client_id",
        "redirect_uri",
        "code_challenge",
        "code_challenge_method",
        "scope",
        "state",
    ];
    if map.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(ApiError::unprocessable("payload contains unknown fields"));
    }
    let approved = match map.get("approved") {
        None => true,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(ApiError::unprocessable("approved must be a boolean")),
    };
    let state = match map.get("state") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(value.clone()),
        Some(_) => return Err(ApiError::unprocessable("state must be a string")),
    };
    Ok(AuthorizeRequest {
        approved,
        response_type: json_required_string(map, "response_type")?,
        client_id: json_required_string(map, "client_id")?,
        redirect_uri: json_required_string(map, "redirect_uri")?,
        code_challenge: json_required_string(map, "code_challenge")?,
        code_challenge_method: json_string(map, "code_challenge_method")?
            .unwrap_or_else(|| "S256".to_string()),
        scope: json_string(map, "scope")?.unwrap_or_default(),
        state,
    })
}

// ---------------------------------------------------------------------------
// Validation helpers
// ---------------------------------------------------------------------------

/// Python `_validate_authorization` for public first-party clients.
fn validate_authorization(request: &AuthorizeRequest) -> Result<FirstPartyOAuthClient, ApiError> {
    if request.response_type != "code" {
        return Err(ApiError::unprocessable("response_type must be code"));
    }
    let client = first_party_oauth_client(&request.client_id)
        .ok_or_else(|| ApiError::not_found("oauth client not found"))?;
    if !client.allows_redirect(&request.redirect_uri) {
        return Err(ApiError::unprocessable("redirect uri is not allowed"));
    }
    if request.code_challenge_method != "S256" || !valid_code_challenge(&request.code_challenge) {
        return Err(ApiError::unprocessable(
            "a valid S256 code challenge is required",
        ));
    }
    if client.client_id == "agentary-desktop-app" {
        let state_is_valid = request
            .state
            .as_deref()
            .is_some_and(|state| !state.is_empty() && state.chars().count() <= 512);
        if !state_is_valid {
            return Err(ApiError::unprocessable(
                "state is required and must not exceed 512 characters",
            ));
        }
    }
    Ok(client)
}

/// Python `current_user`: bearer required, missing/deleted user 401, disabled 403.
async fn current_user(state: &AppState, headers: &HeaderMap) -> Result<UserRow, ApiError> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or_else(|| ApiError::unauthorized("missing user access token"))?;
    let user_id = state
        .auth
        .verify_user_access_token(token)
        .ok_or_else(|| ApiError::unauthorized("invalid user access token"))?;
    let user = crate::repo::auth::user_by_id(&state.pool, &user_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("user no longer exists"))?;
    if user.disabled {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            json!("account disabled"),
        ));
    }
    Ok(user)
}

// ---------------------------------------------------------------------------
// Response helpers
// ---------------------------------------------------------------------------

fn with_private_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(PRIVATE_CACHE_CONTROL),
    );
    headers.insert(header::PRAGMA, HeaderValue::from_static(PRIVATE_PRAGMA));
    headers.insert(
        HeaderName::from_static(REFERRER_POLICY),
        HeaderValue::from_static("no-referrer"),
    );
    response
}

fn private_error(error: ApiError) -> Response {
    with_private_headers(error.into_response())
}

fn private_json(body: Value) -> Response {
    with_private_headers(Json(body).into_response())
}

fn private_redirect(location: &str) -> Result<Response, ApiError> {
    let location =
        HeaderValue::from_str(location).map_err(|_| ApiError::internal("invalid redirect url"))?;
    // Task contract: 302 (Python `RedirectResponse` also emits 307 today).
    let mut response = StatusCode::FOUND.into_response();
    response.headers_mut().insert(header::LOCATION, location);
    Ok(with_private_headers(response))
}

// ---------------------------------------------------------------------------
// URL encoding (`urllib.parse.urlencode` / `quote_plus` semantics)
// ---------------------------------------------------------------------------

fn quote_plus(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut output = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                output.push(byte as char)
            }
            b' ' => output.push('+'),
            other => {
                output.push('%');
                output.push(HEX[(other >> 4) as usize] as char);
                output.push(HEX[(other & 0x0f) as usize] as char);
            }
        }
    }
    output
}

fn urlencode(params: &[(&str, String)]) -> String {
    params
        .iter()
        .map(|(name, value)| format!("{}={}", quote_plus(name), quote_plus(value)))
        .collect::<Vec<_>>()
        .join("&")
}

// ---------------------------------------------------------------------------
// Authorization redirect creation
// ---------------------------------------------------------------------------

async fn create_authorization_redirect(
    state: &AppState,
    client: &FirstPartyOAuthClient,
    request: &AuthorizeRequest,
    user_id: &str,
) -> Result<String, ApiError> {
    let mut params: Vec<(&str, String)> = Vec::new();
    if request.approved {
        let code = create_oauth_authorization_code(
            &state.pool,
            client,
            user_id,
            &request.redirect_uri,
            &request.scope,
            &request.code_challenge,
            &request.code_challenge_method,
        )
        .await
        .map_err(|error| match error {
            CreateCodeError::InvalidRequest => {
                ApiError::bad_request("invalid authorization request")
            }
            CreateCodeError::Database(error) => ApiError::from(error),
        })?;
        params.push(("code", code));
    } else {
        params.push(("error", "access_denied".to_string()));
    }
    if let Some(value) = &request.state {
        params.push(("state", value.clone()));
    }
    Ok(format!("{}?{}", request.redirect_uri, urlencode(&params)))
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// `GET /api/v2/oauth/authorize` — authorize with an existing user token and
/// immediately redirect to the client callback with a one-time code.
pub async fn authorize_get(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AuthorizeQuery>,
) -> Response {
    match authorize_get_inner(&state, &headers, query).await {
        Ok(response) => response,
        Err(error) => private_error(error),
    }
}

async fn authorize_get_inner(
    state: &AppState,
    headers: &HeaderMap,
    query: AuthorizeQuery,
) -> Result<Response, ApiError> {
    let request = authorize_request_from_query(query)?;
    let client = validate_authorization(&request)?;
    let user = current_user(state, headers).await?;
    let redirect_url = create_authorization_redirect(state, &client, &request, &user.id).await?;
    private_redirect(&redirect_url)
}

/// `POST /api/v2/oauth/authorize` — JSON approval/denial for the web consent
/// page. Returns `{redirectUrl, serverTime}`.
pub async fn authorize_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    match authorize_post_inner(&state, &headers, &body).await {
        Ok(response) => response,
        Err(error) => private_error(error),
    }
}

async fn authorize_post_inner(
    state: &AppState,
    headers: &HeaderMap,
    body: &Bytes,
) -> Result<Response, ApiError> {
    let user = current_user(state, headers).await?;
    let request = parse_authorize_json(body)?;
    let client = validate_authorization(&request)?;
    let redirect_url = create_authorization_redirect(state, &client, &request, &user.id).await?;
    Ok(private_json(json!({
        "redirectUrl": redirect_url,
        "serverTime": crate::time::utc_now(),
    })))
}

/// `POST /api/v2/oauth/token` — PKCE S256 exchange for a user access token.
pub async fn token(State(state): State<AppState>, Form(form): Form<TokenForm>) -> Response {
    match token_inner(&state, form).await {
        Ok(response) => response,
        Err(error) => private_error(error),
    }
}

async fn token_inner(state: &AppState, form: TokenForm) -> Result<Response, ApiError> {
    let required = |value: Option<String>, name: &str| {
        value
            .filter(|text| !text.is_empty())
            .ok_or_else(|| ApiError::unprocessable(format!("{name} is required")))
    };
    let grant_type = required(form.grant_type.clone(), "grant_type")?;
    let client_id = required(form.client_id.clone(), "client_id")?;
    let client = first_party_oauth_client(&client_id)
        .ok_or_else(|| ApiError::not_found("oauth client not found"))?;
    match grant_type.as_str() {
        "authorization_code" => authorization_code_grant(state, &client, form).await,
        "refresh_token" => refresh_token_grant(state, &client, form).await,
        _ => Err(ApiError::unprocessable(
            "grant_type must be authorization_code or refresh_token",
        )),
    }
}

async fn authorization_code_grant(
    state: &AppState,
    client: &FirstPartyOAuthClient,
    form: TokenForm,
) -> Result<Response, ApiError> {
    let required = |value: Option<String>, name: &str| {
        value
            .filter(|text| !text.is_empty())
            .ok_or_else(|| ApiError::unprocessable(format!("{name} is required")))
    };
    let code = required(form.code, "code")?;
    let redirect_uri = required(form.redirect_uri, "redirect_uri")?;
    let code_verifier = required(form.code_verifier, "code_verifier")?;
    if !client.allows_redirect(&redirect_uri) {
        return Err(ApiError::bad_request("redirect uri is not allowed"));
    }
    if !valid_code_verifier(&code_verifier) {
        return Err(ApiError::bad_request("invalid code verifier"));
    }
    let (user, scope) = consume_oauth_authorization_code(
        &state.pool,
        &code,
        client.client_id,
        &redirect_uri,
        &code_verifier,
    )
    .await
    .map_err(|error| match error {
        ConsumeCodeError::InvalidGrant => {
            tracing::info!(client = %client.client_id, "OAuth token rejected reason=invalid_grant");
            ApiError::bad_request("invalid or expired authorization code")
        }
        ConsumeCodeError::UserMissing => ApiError::internal("user not found"),
        ConsumeCodeError::Database(error) => ApiError::from(error),
    })?;
    if user.disabled {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            json!("account disabled"),
        ));
    }
    let refresh = crate::repo::oauth_tokens::issue_refresh_token(
        &state.pool,
        &user.id,
        client.client_id,
        &scope,
    )
    .await?;
    Ok(private_json(json!({
        "access_token": state.auth.create_user_access_token(&user.id),
        "token_type": "Bearer",
        "expires_in": crate::auth::DEFAULT_USER_TOKEN_TTL_SECONDS,
        "scope": scope,
        "refresh_token": refresh.token,
        "refresh_expires_in": refresh.expires_in,
    })))
}

async fn refresh_token_grant(
    state: &AppState,
    client: &FirstPartyOAuthClient,
    form: TokenForm,
) -> Result<Response, ApiError> {
    let refresh_token = form
        .refresh_token
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::unprocessable("refresh_token is required"))?;
    let record = crate::repo::oauth_tokens::verify_refresh_token(
        &state.pool,
        &refresh_token,
        client.client_id,
    )
    .await?
    .ok_or_else(|| ApiError::bad_request("invalid or expired refresh token"))?;
    let user = crate::repo::auth::user_by_id(&state.pool, &record.user_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("user no longer exists"))?;
    if user.disabled {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            json!("account disabled"),
        ));
    }
    Ok(private_json(json!({
        "access_token": state.auth.create_user_access_token(&user.id),
        "token_type": "Bearer",
        "expires_in": crate::auth::DEFAULT_USER_TOKEN_TTL_SECONDS,
        "scope": record.scope,
        "refresh_token": refresh_token,
        "refresh_expires_in": record.remaining_seconds,
    })))
}

/// `POST /api/v2/oauth/revoke` — revoke one refresh token (RFC 7009 shape).
pub async fn revoke(State(state): State<AppState>, Form(form): Form<RevokeForm>) -> Response {
    match revoke_inner(&state, form).await {
        Ok(()) => with_private_headers(StatusCode::OK.into_response()),
        Err(error) => private_error(error),
    }
}

async fn revoke_inner(state: &AppState, form: RevokeForm) -> Result<(), ApiError> {
    let token = form
        .token
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::unprocessable("token is required"))?;
    let client_id = form
        .client_id
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::unprocessable("client_id is required"))?;
    let client = first_party_oauth_client(&client_id)
        .ok_or_else(|| ApiError::not_found("oauth client not found"))?;
    let _ = crate::repo::oauth_tokens::revoke_refresh_token(&state.pool, &token, client.client_id)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_plus_matches_python_urlencode() {
        assert_eq!(quote_plus("abcXYZ019_.-~"), "abcXYZ019_.-~");
        assert_eq!(quote_plus("a b"), "a+b");
        assert_eq!(quote_plus("a/b:c"), "a%2Fb%3Ac");
        assert_eq!(quote_plus("中"), "%E4%B8%AD");
        assert_eq!(
            urlencode(&[("code", "x-y_z".to_string()), ("state", "a b!".to_string())]),
            "code=x-y_z&state=a+b%21"
        );
    }

    #[test]
    fn authorize_json_rejects_unknown_and_missing_fields() {
        let base = json!({
            "response_type": "code",
            "client_id": "agentary-mobile",
            "redirect_uri": "agentary://oauth/callback",
            "code_challenge": "a".repeat(43),
        });
        let parsed = parse_authorize_json(&Bytes::from(base.to_string())).expect("valid");
        assert!(parsed.approved);
        assert_eq!(parsed.code_challenge_method, "S256");
        assert_eq!(parsed.scope, "");
        assert!(parsed.state.is_none());

        let mut extra = base.clone();
        extra["unexpected"] = json!(true);
        let error = parse_authorize_json(&Bytes::from(extra.to_string())).unwrap_err();
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);

        let mut missing = base.clone();
        missing.as_object_mut().unwrap().remove("redirect_uri");
        let error = parse_authorize_json(&Bytes::from(missing.to_string())).unwrap_err();
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);

        let mut wrong_state = base.clone();
        wrong_state["state"] = json!(5);
        let error = parse_authorize_json(&Bytes::from(wrong_state.to_string())).unwrap_err();
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);

        let mut denied = base;
        denied["approved"] = json!(false);
        denied["state"] = json!("state-1");
        let parsed = parse_authorize_json(&Bytes::from(denied.to_string())).expect("valid");
        assert!(!parsed.approved);
        assert_eq!(parsed.state.as_deref(), Some("state-1"));
    }

    #[test]
    fn authorize_validation_enforces_clients_redirect_challenge_and_plugin_state() {
        let mut request = AuthorizeRequest {
            approved: true,
            response_type: "code".to_string(),
            client_id: "agentary-mobile".to_string(),
            redirect_uri: "agentary://oauth/callback".to_string(),
            code_challenge: "a".repeat(43),
            code_challenge_method: "S256".to_string(),
            scope: "profile".to_string(),
            state: Some("s".to_string()),
        };
        assert!(validate_authorization(&request).is_ok());

        request.response_type = "token".to_string();
        assert_eq!(
            validate_authorization(&request).unwrap_err().status,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        request.response_type = "code".to_string();

        request.client_id = "agentary-desktop".to_string();
        assert_eq!(
            validate_authorization(&request).unwrap_err().status,
            StatusCode::NOT_FOUND
        );
        request.client_id = "agentary-mobile".to_string();

        request.redirect_uri = "http://127.0.0.1:7777/callback".to_string();
        assert_eq!(
            validate_authorization(&request).unwrap_err().status,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        request.redirect_uri = "agentary://oauth/callback".to_string();

        request.code_challenge = "a".repeat(42);
        assert_eq!(
            validate_authorization(&request).unwrap_err().status,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        request.code_challenge = "a".repeat(43);
        request.code_challenge_method = "plain".to_string();
        assert_eq!(
            validate_authorization(&request).unwrap_err().status,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        request.code_challenge_method = "S256".to_string();

        request.client_id = "agentary-desktop-app".to_string();
        request.redirect_uri = "http://127.0.0.1:42189/oauth/callback".to_string();
        assert!(validate_authorization(&request).is_ok());
        request.state = None;
        assert_eq!(
            validate_authorization(&request).unwrap_err().status,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        request.state = Some(String::new());
        assert_eq!(
            validate_authorization(&request).unwrap_err().status,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        request.state = Some("s".repeat(513));
        assert_eq!(
            validate_authorization(&request).unwrap_err().status,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        request.state = Some("s".repeat(512));
        assert!(validate_authorization(&request).is_ok());
        request.redirect_uri = "http://127.0.0.1:80/oauth/callback".to_string();
        assert_eq!(
            validate_authorization(&request).unwrap_err().status,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
}
