//! Connector attachment download and runtime materialization tests.

use aa_connector::ingest::TokenSource;
use aa_connector::runtime::attachments::{
    acp_blocks, codex_attachments, parse_specs, AttachmentSource,
};
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;

const IMAGE_BYTES: &[u8] = b"\x89PNG\r\n\x1a\nfake-image-bytes";
const TEXT_BYTES: &[u8] = b"attachment text bytes";

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

async fn auth() -> impl IntoResponse {
    let expires = chrono::Utc::now().timestamp() + 900;
    Json(json!({"accessToken": format!("conn_test.{expires}.sig"), "expiresIn": 900}))
}

async fn attachment_content(
    Path((session_id, file_id)): Path<(String, String)>,
) -> impl IntoResponse {
    if session_id != "sess_attach" {
        return (StatusCode::NOT_FOUND, Vec::new());
    }
    match file_id.as_str() {
        "file_image" => (StatusCode::OK, IMAGE_BYTES.to_vec()),
        "file_text" => (StatusCode::OK, TEXT_BYTES.to_vec()),
        _ => (StatusCode::NOT_FOUND, Vec::new()),
    }
}

async fn spawn_server() -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route("/api/v2/connector/auth", post(auth))
        .route(
            "/api/v2/connector/sessions/{session_id}/attachments/{file_id}/content",
            get(attachment_content),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), task)
}

fn specs() -> Vec<Value> {
    vec![
        json!({
            "fileId": "file_image",
            "name": "photo.png",
            "mediaType": "image/png",
            "size": IMAGE_BYTES.len(),
            "sha256": sha256_hex(IMAGE_BYTES),
        }),
        json!({
            "fileId": "file_text",
            "name": "note.txt",
            "mediaType": "text/plain",
            "size": TEXT_BYTES.len(),
            "sha256": sha256_hex(TEXT_BYTES),
        }),
    ]
}

#[tokio::test]
async fn acp_blocks_inline_images_and_link_local_files() {
    let (origin, server) = spawn_server().await;
    let temp = tempfile::tempdir().unwrap();
    let tokens = TokenSource::new(&origin, "conn_test", "secret");
    let source = AttachmentSource::new(origin, tokens, temp.path().to_path_buf());
    let parsed = parse_specs(&json!({"attachments": specs()})).unwrap();
    let blocks = acp_blocks(&source, "sess_attach", "look at these", &parsed)
        .await
        .expect("acp blocks");
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[0]["type"], json!("text"));
    assert_eq!(blocks[0]["text"], json!("look at these"));
    assert_eq!(blocks[1]["type"], json!("image"));
    assert_eq!(blocks[1]["mimeType"], json!("image/png"));
    assert_eq!(
        blocks[1]["_meta"]["aa"]["attachment"]["fileId"],
        json!("file_image")
    );
    // The inline image is the base64 encoding of the downloaded bytes.
    use base64::Engine;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(blocks[1]["data"].as_str().unwrap())
        .unwrap();
    assert_eq!(decoded, IMAGE_BYTES);
    assert_eq!(blocks[2]["type"], json!("resource_link"));
    assert_eq!(blocks[2]["name"], json!("note.txt"));
    let uri = blocks[2]["uri"].as_str().unwrap();
    let path = url::Url::parse(uri).unwrap().to_file_path().unwrap();
    assert_eq!(std::fs::read(path).unwrap(), TEXT_BYTES);

    server.abort();
}

#[tokio::test]
async fn codex_attachments_materialize_images_and_append_file_notes() {
    let (origin, server) = spawn_server().await;
    let temp = tempfile::tempdir().unwrap();
    let tokens = TokenSource::new(&origin, "conn_test", "secret");
    let source = AttachmentSource::new(origin, tokens, temp.path().to_path_buf());
    let parsed = parse_specs(&json!({"attachments": specs()})).unwrap();
    let materialized = codex_attachments(&source, "sess_attach", "please review", &parsed)
        .await
        .expect("codex attachments");
    assert_eq!(materialized.input_extra.len(), 1);
    assert_eq!(materialized.input_extra[0]["type"], json!("localImage"));
    let image_path = materialized.input_extra[0]["path"].as_str().unwrap();
    assert_eq!(std::fs::read(image_path).unwrap(), IMAGE_BYTES);
    assert!(materialized.text.starts_with("please review"));
    assert!(
        materialized.text.contains(&format!(
            "[Attached file: note.txt (text/plain, {} bytes) at ",
            TEXT_BYTES.len()
        )),
        "unexpected text: {}",
        materialized.text
    );
    let note_path = materialized
        .text
        .split(" at ")
        .last()
        .unwrap()
        .trim_end_matches(']');
    assert_eq!(std::fs::read(note_path).unwrap(), TEXT_BYTES);
    assert_eq!(materialized.timeline.len(), 2);
    assert_eq!(materialized.timeline[0]["fileId"], json!("file_image"));
    assert_eq!(materialized.timeline[1]["name"], json!("note.txt"));

    server.abort();
}

#[tokio::test]
async fn attachment_checksum_and_missing_file_errors_are_reported() {
    let (origin, server) = spawn_server().await;
    let temp = tempfile::tempdir().unwrap();
    let tokens = TokenSource::new(&origin, "conn_test", "secret");
    let source = AttachmentSource::new(origin, tokens, temp.path().to_path_buf());

    let mut bad = specs();
    bad[1]["sha256"] = json!(sha256_hex(b"different"));
    let parsed = parse_specs(&json!({"attachments": bad})).unwrap();
    let error = codex_attachments(&source, "sess_attach", "x", &parsed)
        .await
        .unwrap_err();
    assert_eq!(error.code, "attachment_mismatch");

    let missing = json!({"attachments": [{
        "fileId": "file_missing",
        "name": "missing.bin",
        "mediaType": "application/octet-stream"
    }]});
    let parsed = parse_specs(&missing).unwrap();
    let error = acp_blocks(&source, "sess_attach", "", &parsed)
        .await
        .unwrap_err();
    assert_eq!(error.code, "attachment_not_found");

    server.abort();
}
