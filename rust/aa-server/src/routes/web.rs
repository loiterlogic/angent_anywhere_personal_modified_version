//! Embedded desktop/mobile login and OAuth consent page.
//!
//! The single-file page is shared between the Python and Rust servers. It
//! handles bootstrap registration, email/password login and first-party OAuth
//! approval (`#/desktop-oauth`, `#/mobile-oauth`); there is no web console.

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

const LOGIN_HTML: &str = include_str!("../../web/index.html");

pub async fn index() -> Response {
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        )],
        LOGIN_HTML,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_page_supports_desktop_and_mobile_oauth() {
        assert!(LOGIN_HTML.contains("desktop-oauth"));
        assert!(LOGIN_HTML.contains("mobile-oauth"));
        assert!(LOGIN_HTML.contains("/oauth/authorize"));
        assert!(LOGIN_HTML.contains("/auth/password-salt"));
    }

    #[tokio::test]
    async fn root_and_login_serve_the_embedded_page() {
        use axum::body::Body;
        use axum::http::Request;
        use axum::routing::get;
        use tower::ServiceExt;

        let app = axum::Router::new()
            .route("/", get(index))
            .route("/login", get(index));
        for uri in ["/", "/login"] {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                response
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok()),
                Some("text/html; charset=utf-8")
            );
            let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                .await
                .unwrap();
            assert!(std::str::from_utf8(&body)
                .unwrap()
                .contains("desktop-oauth"));
        }
    }
}
