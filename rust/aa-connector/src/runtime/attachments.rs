//! Download and materialize Server-stored session attachments for runtimes.
//!
//! The Server exposes every uploaded attachment to its owning Connector over
//! `GET /api/v2/connector/sessions/{sessionId}/attachments/{fileId}/content`.
//! Connector RPC params only carry metadata (`fileId`, `name`, `mediaType`,
//! `size`, `sha256`), never inline base64. Before a prompt is accepted we
//! download the complete batch, verify size and SHA-256, and cache the bytes
//! under the connector state directory.

use crate::http::HttpClient;
use crate::ingest::TokenSource;
use crate::runtime::{RuntimeFailure, RuntimeManager};
use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const MAX_ATTACHMENTS_PER_PROMPT: usize = 16;
const MAX_TOTAL_ATTACHMENT_BYTES: u64 = 160 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const IMAGE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp"];

#[derive(Clone)]
pub struct AttachmentSource {
    server_url: String,
    tokens: Arc<TokenSource>,
    http: Arc<HttpClient>,
    root: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentSpec {
    pub file_id: String,
    pub name: String,
    pub media_type: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LoadedAttachment {
    pub spec: AttachmentSpec,
    pub media_type: String,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

#[derive(Debug, Clone)]
pub struct MaterializedAttachments {
    pub text: String,
    pub input_extra: Vec<Value>,
    pub timeline: Vec<Value>,
}

impl AttachmentSource {
    pub fn new(server_url: String, tokens: Arc<TokenSource>, root: PathBuf) -> Self {
        let http = tokens.http();
        Self {
            server_url,
            tokens,
            http,
            root,
        }
    }

    async fn download_batch(
        &self,
        session_id: &str,
        specs: &[AttachmentSpec],
    ) -> Result<Vec<LoadedAttachment>, RuntimeFailure> {
        let mut loaded = Vec::with_capacity(specs.len());
        let mut total = 0u64;
        for spec in specs {
            let token = self.tokens.token(false).await.map_err(|error| {
                RuntimeFailure::new("attachment_download_failed", error.to_string())
            })?;
            let path = format!(
                "/api/v2/connector/sessions/{}/attachments/{}/content",
                session_id, spec.file_id
            );
            let authorization = format!("Bearer {token}");
            let (status, bytes) = self
                .http
                .get_bytes(&self.server_url, &path, &authorization, DOWNLOAD_TIMEOUT)
                .await
                .map_err(|error| {
                    RuntimeFailure::new("attachment_download_failed", error.to_string())
                })?;
            if status == 404 {
                return Err(RuntimeFailure::new(
                    "attachment_not_found",
                    format!("attachment not found: {}", spec.file_id),
                ));
            }
            if status != 200 {
                return Err(RuntimeFailure::new(
                    "attachment_download_failed",
                    format!("attachment download returned HTTP {status}"),
                ));
            }
            if bytes.is_empty() {
                return Err(RuntimeFailure::new(
                    "attachments_too_large",
                    "attachment is empty",
                ));
            }
            if let Some(expected) = spec.size {
                if bytes.len() as u64 != expected {
                    return Err(RuntimeFailure::new(
                        "attachment_mismatch",
                        format!("attachment {} size does not match its upload", spec.file_id),
                    ));
                }
            }
            let sha256 = sha256_hex(&bytes);
            if let Some(expected) = spec.sha256.as_deref().filter(|value| !value.is_empty()) {
                if !sha256.eq_ignore_ascii_case(expected) {
                    return Err(RuntimeFailure::new(
                        "attachment_mismatch",
                        format!(
                            "attachment {} content does not match its upload",
                            spec.file_id
                        ),
                    ));
                }
            }
            total = total.saturating_add(bytes.len() as u64);
            if total > MAX_TOTAL_ATTACHMENT_BYTES {
                return Err(RuntimeFailure::new(
                    "attachments_too_large",
                    "per-message attachment total exceeds 160 MiB",
                ));
            }
            let media_type = normalize_media_type(&spec.media_type);
            loaded.push(LoadedAttachment {
                spec: spec.clone(),
                media_type,
                bytes,
                sha256,
            });
        }
        Ok(loaded)
    }

    fn session_cache_dir(&self, session_id: &str) -> PathBuf {
        self.root.join(sha256_hex(session_id.as_bytes()))
    }

    /// Content-addressed native path used by ACP `resource_link` blocks.
    fn store_content_addressed(
        &self,
        session_id: &str,
        attachment: &LoadedAttachment,
    ) -> Result<PathBuf, RuntimeFailure> {
        let directory = self.session_cache_dir(session_id);
        create_private_dir(&directory)?;
        let path = directory.join(&attachment.sha256);
        write_verified_file(&path, &attachment.bytes, &attachment.sha256)?;
        Ok(path)
    }

    /// Readable local filename used for Codex image/file inputs.
    fn store_named(
        &self,
        session_id: &str,
        attachment: &LoadedAttachment,
    ) -> Result<PathBuf, RuntimeFailure> {
        let directory = self.session_cache_dir(session_id);
        create_private_dir(&directory)?;
        let safe_name = sanitize_filename(&attachment.spec.name)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| sanitize_filename(&attachment.spec.file_id).unwrap_or_default());
        let path = directory.join(format!("{}-{safe_name}", attachment.spec.file_id));
        write_verified_file(&path, &attachment.bytes, &attachment.sha256)?;
        Ok(path)
    }
}

fn normalize_media_type(media_type: &str) -> String {
    let normalized = media_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if normalized.is_empty() {
        "application/octet-stream".to_string()
    } else {
        normalized
    }
}

fn valid_file_id(value: &str) -> bool {
    value.starts_with("file_")
        && value.len() <= 128
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
}

fn sanitize_filename(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let sanitized: String = base
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | '+') {
                character
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = sanitized.trim_matches('.').to_string();
    (!trimmed.is_empty()).then(|| trimmed.chars().take(120).collect())
}

fn create_private_dir(path: &Path) -> Result<(), RuntimeFailure> {
    std::fs::create_dir_all(path).map_err(|error| {
        RuntimeFailure::new(
            "attachment_cache_invalid",
            format!("failed to create attachment cache directory: {error}"),
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn write_verified_file(path: &Path, bytes: &[u8], sha256: &str) -> Result<(), RuntimeFailure> {
    if path.exists() {
        if let Ok(existing) = std::fs::read(path) {
            if existing.len() == bytes.len() && sha256_hex(&existing) == sha256 {
                return Ok(());
            }
        }
        return Err(RuntimeFailure::new(
            "attachment_cache_invalid",
            "本机附件缓存校验失败。",
        ));
    }
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let temporary = path.with_extension(format!("tmp-{nonce}"));
    std::fs::write(&temporary, bytes).map_err(|error| {
        RuntimeFailure::new(
            "attachment_cache_invalid",
            format!("failed to write attachment cache: {error}"),
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600));
    }
    match std::fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(_) if path.exists() => {
            let _ = std::fs::remove_file(&temporary);
            let existing = std::fs::read(path).map_err(|error| {
                RuntimeFailure::new("attachment_cache_invalid", error.to_string())
            })?;
            if existing.len() == bytes.len() && sha256_hex(&existing) == sha256 {
                Ok(())
            } else {
                Err(RuntimeFailure::new(
                    "attachment_cache_invalid",
                    "本机附件缓存校验失败。",
                ))
            }
        }
        Err(error) => {
            let _ = std::fs::remove_file(&temporary);
            Err(RuntimeFailure::new(
                "attachment_cache_invalid",
                format!("failed to publish attachment cache: {error}"),
            ))
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(digest.len() * 2);
    for byte in digest {
        output.push_str(&format!("{byte:02x}"));
    }
    output
}

fn spec_from_value(value: &Value) -> Result<AttachmentSpec, RuntimeFailure> {
    let file_id = value.get("fileId").and_then(Value::as_str).unwrap_or("");
    if !valid_file_id(file_id) {
        return Err(RuntimeFailure::new(
            "invalid_attachment",
            "附件身份无效或重复。",
        ));
    }
    if value.get("contentBase64").is_some() {
        return Err(RuntimeFailure::new(
            "invalid_attachment",
            "attachment content must be referenced by fileId, not sent as base64",
        ));
    }
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .unwrap_or(file_id)
        .to_string();
    let media_type = value
        .get("mediaType")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let size = value.get("size").and_then(Value::as_u64);
    let sha256 = value
        .get("sha256")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    Ok(AttachmentSpec {
        file_id: file_id.to_string(),
        name,
        media_type,
        size,
        sha256,
    })
}

pub fn parse_specs(params: &Value) -> Result<Vec<AttachmentSpec>, RuntimeFailure> {
    let Some(raw) = params.get("attachments") else {
        return Ok(Vec::new());
    };
    if raw.is_null() {
        return Ok(Vec::new());
    }
    let Some(items) = raw.as_array() else {
        return Err(RuntimeFailure::new(
            "invalid_attachment",
            "attachments must be a list",
        ));
    };
    if items.len() > MAX_ATTACHMENTS_PER_PROMPT {
        return Err(RuntimeFailure::new(
            "attachments_too_large",
            "每条消息最多 16 个附件。",
        ));
    }
    let mut seen = HashSet::new();
    let mut specs = Vec::with_capacity(items.len());
    for item in items {
        let spec = spec_from_value(item)?;
        if !seen.insert(spec.file_id.clone()) {
            return Err(RuntimeFailure::new(
                "invalid_attachment",
                "附件身份无效或重复。",
            ));
        }
        specs.push(spec);
    }
    Ok(specs)
}

fn timeline_entry(attachment: &LoadedAttachment) -> Value {
    json!({
        "fileId": attachment.spec.file_id,
        "name": attachment.spec.name,
        "mediaType": attachment.media_type,
        "size": attachment.bytes.len() as u64,
        "sha256": attachment.sha256,
    })
}

/// Materialize ACP `session/prompt` content blocks (text first, then images as
/// inline base64 blocks and other files as local `resource_link` blocks).
pub async fn acp_blocks(
    source: &AttachmentSource,
    session_id: &str,
    content: &str,
    specs: &[AttachmentSpec],
) -> Result<Vec<Value>, RuntimeFailure> {
    let loaded = source.download_batch(session_id, specs).await?;
    let mut blocks = Vec::new();
    if !content.is_empty() {
        blocks.push(json!({"type": "text", "text": content}));
    }
    for attachment in &loaded {
        let metadata = json!({
            "aa": {
                "attachment": {
                    "fileId": attachment.spec.file_id,
                    "name": attachment.spec.name,
                    "mediaType": attachment.media_type,
                    "size": attachment.bytes.len() as u64,
                    "sha256": attachment.sha256,
                }
            }
        });
        if IMAGE_TYPES.contains(&attachment.media_type.as_str()) {
            blocks.push(json!({
                "type": "image",
                "data": base64::engine::general_purpose::STANDARD.encode(&attachment.bytes),
                "mimeType": attachment.media_type,
                "_meta": metadata,
            }));
        } else {
            let path = source.store_content_addressed(session_id, attachment)?;
            let uri = url::Url::from_file_path(&path)
                .map_err(|_| {
                    RuntimeFailure::new(
                        "attachment_cache_invalid",
                        "failed to build file URI for attachment",
                    )
                })?
                .to_string();
            blocks.push(json!({
                "type": "resource_link",
                "uri": uri,
                "name": attachment.spec.name,
                "mimeType": attachment.media_type,
                "size": attachment.bytes.len() as u64,
                "_meta": metadata,
            }));
        }
    }
    Ok(blocks)
}

/// Materialize Codex `turn/start` input extras: images become `localImage`
/// items, other files are written locally and appended as path notes to text.
pub async fn codex_attachments(
    source: &AttachmentSource,
    session_id: &str,
    content: &str,
    specs: &[AttachmentSpec],
) -> Result<MaterializedAttachments, RuntimeFailure> {
    let loaded = source.download_batch(session_id, specs).await?;
    let mut text = content.to_string();
    let mut input_extra = Vec::new();
    let mut timeline = Vec::with_capacity(loaded.len());
    for attachment in &loaded {
        let path = source.store_named(session_id, attachment)?;
        let path_string = path.to_string_lossy().to_string();
        if attachment.media_type.starts_with("image/") {
            input_extra.push(json!({"type": "localImage", "path": path_string}));
        } else {
            text.push_str(&format!(
                "\n\n[Attached file: {} ({}, {} bytes) at {}]",
                attachment.spec.name,
                attachment.media_type,
                attachment.bytes.len(),
                path_string
            ));
        }
        timeline.push(timeline_entry(attachment));
    }
    Ok(MaterializedAttachments {
        text,
        input_extra,
        timeline,
    })
}

impl RuntimeManager {
    /// Download and materialize attachments for an ACP runtime prompt.
    pub(crate) async fn acp_prompt_input(
        &self,
        runtime_type: &str,
        params: &Value,
        session_id: &str,
        content: &str,
    ) -> Result<Vec<Value>, RuntimeFailure> {
        let specs = parse_specs(params)?;
        if specs.is_empty() {
            let blocks = if content.is_empty() {
                Vec::new()
            } else {
                vec![json!({"type": "text", "text": content})]
            };
            return Ok(blocks);
        }
        if runtime_type == "dsh" {
            return Err(RuntimeFailure::new(
                "attachments_unsupported",
                "DSH 运行时暂不支持附件。",
            ));
        }
        let source = self.attachment_source().await.ok_or_else(|| {
            RuntimeFailure::new(
                "attachment_download_failed",
                "attachment downloader is not configured",
            )
        })?;
        acp_blocks(&source, session_id, content, &specs).await
    }

    /// Download and materialize attachments for a Codex turn.
    pub(crate) async fn codex_prompt_input(
        &self,
        params: &Value,
        session_id: &str,
        content: &str,
    ) -> Result<MaterializedAttachments, RuntimeFailure> {
        let specs = parse_specs(params)?;
        if specs.is_empty() {
            return Ok(MaterializedAttachments {
                text: content.to_string(),
                input_extra: Vec::new(),
                timeline: Vec::new(),
            });
        }
        let source = self.attachment_source().await.ok_or_else(|| {
            RuntimeFailure::new(
                "attachment_download_failed",
                "attachment downloader is not configured",
            )
        })?;
        codex_attachments(&source, session_id, content, &specs).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_rejects_duplicate_attachment_ids() {
        let params = json!({
            "attachments": [
                {"fileId": "file_abc123", "name": "a.png", "mediaType": "image/png", "size": 3, "sha256": "aa"}
            ]
        });
        let specs = parse_specs(&params).unwrap();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].file_id, "file_abc123");
        let duplicate = json!({
            "attachments": [
                {"fileId": "file_abc123"}, {"fileId": "file_abc123"}
            ]
        });
        assert_eq!(
            parse_specs(&duplicate).unwrap_err().code,
            "invalid_attachment"
        );
        let base64 = json!({"attachments": [{"fileId": "file_abc123", "contentBase64": "eA=="}]});
        assert_eq!(parse_specs(&base64).unwrap_err().code, "invalid_attachment");
    }

    #[test]
    fn sanitize_filename_strips_separators() {
        assert_eq!(
            sanitize_filename("../../etc/passwd").as_deref(),
            Some("passwd")
        );
        assert_eq!(
            sanitize_filename("report final.pdf").as_deref(),
            Some("report_final.pdf")
        );
        assert!(sanitize_filename("...").is_none());
    }

    #[test]
    fn normalize_media_type_lowercases_and_defaults() {
        assert_eq!(
            normalize_media_type("Image/PNG; charset=binary"),
            "image/png"
        );
        assert_eq!(normalize_media_type(""), "application/octet-stream");
    }
}
