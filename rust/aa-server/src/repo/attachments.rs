//! Attachment metadata and persistence helpers shared by message send, session
//! creation and queue dispatch.
//!
//! Android uploads files through `POST /sessions/{id}/attachments` (existing
//! sessions) or `POST /attachment-uploads` (new sessions, claimed by
//! `create-and-start`). Message requests only reference uploaded `fileId`s;
//! the Server resolves their metadata from the session file store and forwards
//! both the Connector download payload and the timeline attachment projection.

use crate::error::ApiError;
use crate::state::AppState;
use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::{PgPool, Row};

pub const MAX_ATTACHMENTS_PER_MESSAGE: usize = 10;
pub const MAX_ATTACHMENT_BYTES: u64 = 25 * 1024 * 1024;
pub const MAX_ATTACHMENTS_PER_UPLOAD: usize = 6;
pub const UPLOAD_TTL_SECONDS: i64 = 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentRecord {
    pub file_id: String,
    pub name: String,
    pub media_type: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentRefInput {
    pub file_id: String,
}

pub fn validate_file_id(file_id: &str) -> bool {
    file_id.starts_with("file_")
        && file_id.len() <= 128
        && file_id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
}

fn invalid_attachment(message: impl Into<String>) -> ApiError {
    ApiError::coded(
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_attachment",
        &message.into(),
    )
}

fn attachment_not_found(file_id: &str) -> ApiError {
    ApiError::coded(
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "attachment_not_found",
        &format!("attachment not found: {file_id}"),
    )
}

fn record_from_metadata(file_id: &str, metadata: &Value) -> Result<AttachmentRecord, ApiError> {
    let name = metadata
        .get("name")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(file_id)
        .to_string();
    let media_type = metadata
        .get("mediaType")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or("application/octet-stream")
        .to_string();
    let size = metadata.get("size").and_then(Value::as_u64).unwrap_or(0);
    let sha256 = metadata
        .get("sha256")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    Ok(AttachmentRecord {
        file_id: file_id.to_string(),
        name,
        media_type,
        size,
        sha256,
    })
}

/// Resolve uploaded attachment IDs for one session, enforcing ordering, count
/// and uniqueness. Every referenced file must exist in the session store.
pub async fn resolve(
    state: &AppState,
    session_id: &str,
    file_ids: &[String],
) -> Result<Vec<AttachmentRecord>, ApiError> {
    if file_ids.len() > MAX_ATTACHMENTS_PER_MESSAGE {
        return Err(invalid_attachment(format!(
            "at most {MAX_ATTACHMENTS_PER_MESSAGE} attachments are allowed"
        )));
    }
    let mut seen = std::collections::HashSet::new();
    let mut records = Vec::with_capacity(file_ids.len());
    for file_id in file_ids {
        if !validate_file_id(file_id) {
            return Err(attachment_not_found(file_id));
        }
        if !seen.insert(file_id.as_str()) {
            return Err(invalid_attachment(format!(
                "duplicate attachment: {file_id}"
            )));
        }
        let metadata = match state.files.metadata(session_id, file_id).await {
            Ok(metadata) => metadata,
            Err(crate::files::FileError::NotFound) => return Err(attachment_not_found(file_id)),
            Err(error) => return Err(ApiError::internal(error.to_string())),
        };
        if state.files.local_path(session_id, file_id).await.is_err() {
            return Err(attachment_not_found(file_id));
        }
        records.push(record_from_metadata(file_id, &metadata)?);
    }
    Ok(records)
}

/// Connector RPC attachment descriptors (`attachments`).
pub fn connector_payloads(session_id: &str, records: &[AttachmentRecord]) -> Vec<Value> {
    records
        .iter()
        .map(|record| {
            json!({
                "fileId": record.file_id,
                "name": record.name,
                "mediaType": record.media_type,
                "size": record.size,
                "sha256": record.sha256,
                "downloadUrl": format!(
                    "/api/v2/connector/sessions/{session_id}/attachments/{}/content",
                    record.file_id
                ),
                "platformOpenUrl": format!(
                    "/api/v2/sessions/{session_id}/attachments/{}/open",
                    record.file_id
                ),
            })
        })
        .collect()
}

/// Timeline/queue attachment projection (`attachments` stored in queue rows
/// and returned in queue snapshots).
pub fn timeline_payloads(records: &[AttachmentRecord]) -> Vec<Value> {
    records
        .iter()
        .map(|record| {
            json!({
                "fileId": record.file_id,
                "name": record.name,
                "mediaType": record.media_type,
                "size": record.size,
                "sha256": record.sha256,
            })
        })
        .collect()
}

pub fn file_ids_from_payloads(payloads: &[Value]) -> Vec<String> {
    payloads
        .iter()
        .filter_map(|payload| {
            payload
                .get("fileId")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        })
        .collect()
}

fn metadata_for(
    file_id: &str,
    session_id: &str,
    name: &str,
    media_type: &str,
    size: u64,
    sha256: &str,
) -> Value {
    let created_at = crate::time::utc_now();
    let mut metadata = crate::files::file_metadata(
        file_id,
        session_id,
        name,
        if media_type.is_empty() {
            "application/octet-stream"
        } else {
            media_type
        },
        "user",
        &created_at,
    );
    metadata.insert("size".into(), json!(size));
    metadata.insert("sha256".into(), json!(sha256));
    Value::Object(metadata)
}

/// Persist an inline `contentBase64` attachment for create-and-start.
pub async fn persist_inline(
    state: &AppState,
    session_id: &str,
    attachment: &Value,
) -> Result<AttachmentRecord, ApiError> {
    let encoded = attachment
        .get("contentBase64")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid_attachment("contentBase64 is required for inline attachments"))?;
    let data = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| invalid_attachment("attachment contentBase64 is invalid"))?;
    if data.is_empty() {
        return Err(invalid_attachment("attachment content must not be empty"));
    }
    if data.len() as u64 > MAX_ATTACHMENT_BYTES {
        return Err(ApiError::coded(
            axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            "attachment_too_large",
            &format!("attachment exceeds {MAX_ATTACHMENT_BYTES} bytes"),
        ));
    }
    if let Some(expected_size) = attachment.get("size").and_then(Value::as_u64) {
        if expected_size != data.len() as u64 {
            return Err(invalid_attachment("attachment size does not match content"));
        }
    }
    let actual_sha256 = crate::files::sha256_hex(&data);
    if let Some(expected) = attachment
        .get("sha256")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    {
        if !expected.eq_ignore_ascii_case(&actual_sha256) {
            return Err(invalid_attachment(
                "attachment sha256 does not match content",
            ));
        }
    }
    let name = attachment
        .get("name")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or("attachment")
        .to_string();
    let media_type = attachment
        .get("mediaType")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let file_id = crate::files::new_file_id();
    let metadata = metadata_for(
        &file_id,
        session_id,
        &name,
        &media_type,
        data.len() as u64,
        &actual_sha256,
    );
    state
        .files
        .write(session_id, &file_id, &data, &metadata)
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?;
    Ok(AttachmentRecord {
        file_id,
        name,
        media_type: if media_type.is_empty() {
            "application/octet-stream".to_string()
        } else {
            media_type
        },
        size: data.len() as u64,
        sha256: actual_sha256,
    })
}

/// Validate an upload reference before the session row is created.
pub async fn validate_upload_ref(
    pool: &PgPool,
    user_id: &str,
    upload_id: &str,
    file_id: &str,
) -> Result<(), ApiError> {
    let exists: Option<String> = sqlx::query_scalar(
        "SELECT file_id FROM session_attachment_uploads \
         WHERE upload_id = $1 AND file_id = $2 AND user_id = $3 LIMIT 1",
    )
    .bind(upload_id)
    .bind(file_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await?;
    exists
        .map(|_| ())
        .ok_or_else(|| attachment_not_found(file_id))
}

/// Copy a previously uploaded draft attachment into the new session store.
pub async fn claim_upload(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    upload_id: &str,
    file_id: &str,
) -> Result<AttachmentRecord, ApiError> {
    let row = sqlx::query(
        "SELECT name, media_type, size, sha256 FROM session_attachment_uploads \
         WHERE upload_id = $1 AND file_id = $2 AND user_id = $3 LIMIT 1",
    )
    .bind(upload_id)
    .bind(file_id)
    .bind(user_id)
    .fetch_optional(&state.pool)
    .await?;
    let Some(row) = row else {
        return Err(attachment_not_found(file_id));
    };
    let name: String = row.get("name");
    let media_type: String = row.get("media_type");
    let size: u64 = row.get::<i64, _>("size").max(0) as u64;
    let sha256: String = row.get("sha256");
    let namespace = format!("upload_{upload_id}");
    let (data, metadata) = state
        .files
        .read(&namespace, file_id)
        .await
        .map_err(|_| attachment_not_found(file_id))?;
    if data.len() as u64 != size {
        return Err(invalid_attachment("uploaded attachment size mismatch"));
    }
    if metadata.get("ownerId").and_then(Value::as_str) != Some(user_id) {
        return Err(attachment_not_found(file_id));
    }
    if crate::files::sha256_hex(&data) != sha256 {
        return Err(invalid_attachment(
            "uploaded attachment integrity check failed",
        ));
    }
    let metadata = metadata_for(
        file_id,
        session_id,
        &name,
        &media_type,
        data.len() as u64,
        &sha256,
    );
    state
        .files
        .write(session_id, file_id, &data, &metadata)
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?;
    Ok(AttachmentRecord {
        file_id: file_id.to_string(),
        name,
        media_type,
        size: data.len() as u64,
        sha256,
    })
}

pub async fn insert_upload_rows(
    pool: &PgPool,
    upload_id: &str,
    user_id: &str,
    rows: &[(String, String, String, u64, String)],
) -> Result<(), ApiError> {
    let now = crate::time::utc_now();
    let mut tx = pool.begin().await?;
    for (file_id, name, media_type, size, sha256) in rows {
        sqlx::query(
            "INSERT INTO session_attachment_uploads \
             (upload_id, file_id, user_id, name, media_type, size, sha256, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(upload_id)
        .bind(file_id)
        .bind(user_id)
        .bind(name)
        .bind(media_type)
        .bind(*size as i64)
        .bind(sha256)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Remove draft uploads older than the TTL. Staging blobs live until then so a
/// create-and-start retry after a network failure can still claim them.
pub async fn prune_expired_uploads(state: &AppState) -> Result<usize, ApiError> {
    let cutoff =
        crate::time::format_utc(chrono::Utc::now() - chrono::Duration::seconds(UPLOAD_TTL_SECONDS));
    let uploads: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT upload_id FROM session_attachment_uploads \
         WHERE created_at < $1 ORDER BY upload_id LIMIT 100",
    )
    .bind(&cutoff)
    .fetch_all(&state.pool)
    .await?;
    if uploads.is_empty() {
        return Ok(0);
    }
    let mut tx = state.pool.begin().await?;
    for upload_id in &uploads {
        sqlx::query("DELETE FROM session_attachment_uploads WHERE upload_id = $1")
            .bind(upload_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    for upload_id in &uploads {
        let _ = state
            .files
            .delete_session(&format!("upload_{upload_id}"))
            .await;
    }
    Ok(uploads.len())
}

/// Build metadata for a newly uploaded draft blob.
pub fn draft_metadata(
    file_id: &str,
    namespace: &str,
    name: &str,
    media_type: &str,
    owner_id: &str,
) -> Map<String, Value> {
    let created_at = crate::time::utc_now();
    let mut metadata = crate::files::file_metadata(
        file_id,
        namespace,
        name,
        if media_type.is_empty() {
            "application/octet-stream"
        } else {
            media_type
        },
        "user",
        &created_at,
    );
    metadata.insert("ownerId".into(), json!(owner_id));
    metadata
}

/// How long an uploaded attachment without any message reference may live in
/// an existing session before the maintenance sweep reclaims it.
pub const UNREFERENCED_FILE_TTL_SECONDS: i64 = 24 * 60 * 60;
/// Upper bound of file deletions per maintenance sweep so one tick never
/// scans an unbounded store.
const UNREFERENCED_DELETE_LIMIT: usize = 200;

/// True when any Server-owned projection still mentions `file_id`: timeline
/// rows, queued messages, planning/goal state, runtime projections or stored
/// plan documents. The raw ID is matched inside JSON text, which is safe for
/// random `file_*` tokens.
async fn file_is_referenced(
    pool: &PgPool,
    session_id: &str,
    file_id: &str,
) -> Result<bool, sqlx::Error> {
    let pattern = format!("%{file_id}%");
    let found: bool = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM timeline_items \
              WHERE session_id = $1 AND payload_json LIKE $2 \
         ) OR EXISTS ( \
             SELECT 1 FROM session_queued_messages \
              WHERE session_id = $1 AND attachments_json LIKE $2 \
         ) OR EXISTS ( \
             SELECT 1 FROM session_planning \
              WHERE session_id = $1 AND payload LIKE $2 \
         ) OR EXISTS ( \
             SELECT 1 FROM plan_documents \
              WHERE session_id = $1 AND payload LIKE $2 \
         ) OR EXISTS ( \
             SELECT 1 FROM session_goal_state \
              WHERE session_id = $1 AND payload LIKE $2 \
         ) OR EXISTS ( \
             SELECT 1 FROM session_goals \
              WHERE session_id = $1 AND payload LIKE $2 \
         ) OR EXISTS ( \
             SELECT 1 FROM session_runtime_projections \
              WHERE session_id = $1 AND payload_json LIKE $2 \
         )",
    )
    .bind(session_id)
    .bind(&pattern)
    .fetch_one(pool)
    .await?;
    Ok(found)
}

/// Reclaim uploaded files in existing sessions that are older than the TTL
/// and no longer referenced by any timeline item, queued message, planning or
/// goal state. Files still referenced by a draft/in-flight message are kept;
/// draft uploads (`upload_*` namespaces) have their own TTL cleanup.
pub async fn prune_unreferenced_files(state: &AppState) -> Result<usize, ApiError> {
    let cutoff = chrono::Utc::now() - chrono::Duration::seconds(UNREFERENCED_FILE_TTL_SECONDS);
    let mut removed = 0usize;
    for session_id in state.files.list_session_dirs().await {
        if removed >= UNREFERENCED_DELETE_LIMIT {
            break;
        }
        if session_id.starts_with("upload_") {
            continue;
        }
        // Only sessions known to the database are swept; orphans from a
        // failed creation are cleaned by the creation rollback.
        let known: Option<String> =
            sqlx::query_scalar("SELECT id FROM sessions WHERE id = $1 LIMIT 1")
                .bind(&session_id)
                .fetch_optional(&state.pool)
                .await?;
        if known.is_none() {
            continue;
        }
        let files = state.files.list_session_files(&session_id).await;
        for file_id in files {
            if removed >= UNREFERENCED_DELETE_LIMIT {
                break;
            }
            let metadata = match state.files.metadata(&session_id, &file_id).await {
                Ok(metadata) => metadata,
                Err(_) => continue,
            };
            let Some(created_at) = metadata
                .get("createdAt")
                .and_then(Value::as_str)
                .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
            else {
                continue;
            };
            if created_at.with_timezone(&chrono::Utc) > cutoff {
                continue;
            }
            if file_is_referenced(&state.pool, &session_id, &file_id).await? {
                continue;
            }
            if state.files.delete(&session_id, &file_id).await.is_ok() {
                removed += 1;
            }
        }
    }
    Ok(removed)
}
