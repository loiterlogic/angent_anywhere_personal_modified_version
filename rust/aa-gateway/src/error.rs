use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use thiserror::Error;

pub type GatewayResult<T> = Result<T, GatewayError>;

#[derive(Debug, Error)]
pub enum GatewayError {
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("model not allowed: {0}")]
    ModelNotAllowed(String),
    #[error("model not found: {0}")]
    ModelNotFound(String),
    #[error("upstream rate limited: {0}")]
    RateLimited(String),
    #[error("upstream authentication required: {0}")]
    AuthRequired(String),
    #[error("upstream error: {0}")]
    Upstream(String),
    #[error("io error: {0}")]
    Io(String),
    #[error("serialization error: {0}")]
    Serialization(String),
    #[error("internal error: {0}")]
    Internal(String),
}

impl GatewayError {
    pub fn status(&self) -> StatusCode {
        match self {
            GatewayError::BadRequest(_) => StatusCode::BAD_REQUEST,
            GatewayError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            GatewayError::ModelNotAllowed(_) => StatusCode::FORBIDDEN,
            GatewayError::ModelNotFound(_) => StatusCode::NOT_FOUND,
            GatewayError::RateLimited(_) => StatusCode::TOO_MANY_REQUESTS,
            GatewayError::AuthRequired(_) => StatusCode::UNAUTHORIZED,
            GatewayError::Upstream(_) => StatusCode::BAD_GATEWAY,
            GatewayError::Io(_) | GatewayError::Serialization(_) | GatewayError::Internal(_) => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            GatewayError::BadRequest(_) => "bad_request",
            GatewayError::Unauthorized(_) => "unauthorized",
            GatewayError::ModelNotAllowed(_) => "model_not_allowed",
            GatewayError::ModelNotFound(_) => "model_not_found",
            GatewayError::RateLimited(_) => "rate_limited",
            GatewayError::AuthRequired(_) => "auth_required",
            GatewayError::Upstream(_) => "upstream_error",
            GatewayError::Io(_) => "io_error",
            GatewayError::Serialization(_) => "serialization_error",
            GatewayError::Internal(_) => "internal_error",
        }
    }

    pub fn message(&self) -> String {
        match self {
            GatewayError::BadRequest(m)
            | GatewayError::Unauthorized(m)
            | GatewayError::ModelNotAllowed(m)
            | GatewayError::ModelNotFound(m)
            | GatewayError::RateLimited(m)
            | GatewayError::AuthRequired(m)
            | GatewayError::Upstream(m)
            | GatewayError::Io(m)
            | GatewayError::Serialization(m)
            | GatewayError::Internal(m) => m.clone(),
        }
    }

    /// OpenAI-style error envelope (`/v1/chat/completions`, `/v1/models`, ...).
    pub fn openai_body(&self) -> Value {
        json!({
            "error": {
                "message": self.message(),
                "type": self.code(),
                "code": self.code(),
            }
        })
    }

    /// Anthropic-style error envelope (`/v1/messages`, `/v1/messages/count_tokens`).
    pub fn anthropic_body(&self) -> Value {
        json!({
            "type": "error",
            "error": {
                "type": self.code(),
                "message": self.message(),
            }
        })
    }
}

impl From<std::io::Error> for GatewayError {
    fn from(value: std::io::Error) -> Self {
        GatewayError::Io(value.to_string())
    }
}

impl From<serde_json::Error> for GatewayError {
    fn from(value: serde_json::Error) -> Self {
        GatewayError::Serialization(value.to_string())
    }
}

impl IntoResponse for GatewayError {
    fn into_response(self) -> Response {
        let status = self.status();
        let use_anthropic =
            status == StatusCode::BAD_REQUEST && matches!(self, GatewayError::BadRequest(_));
        let body = if use_anthropic {
            self.anthropic_body()
        } else {
            self.openai_body()
        };
        (status, Json(body)).into_response()
    }
}
