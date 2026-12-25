//! Local blob storage for uploaded attachments.
//!
//! Mirrors Python `agent_server/infra/files/local.py`: one directory per
//! session containing a `<file_id>.bin` blob and a `<file_id>.json` metadata
//! sidecar. Writes go to temporary names first and are renamed into place so a
//! concurrent reader can never observe a half-written blob or metadata file.
//! Only the local backend is implemented; the Python S3 backend is rejected at
//! configuration time rather than silently ignored.

use base64::Engine;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;

#[derive(Debug)]
pub enum FileError {
    /// Equivalent of Python `KeyError`: missing blob or sidecar (404).
    NotFound,
    /// Invalid storage identifier or corrupted metadata (ValueError).
    Invalid(String),
    /// Streamed upload held no bytes.
    Empty,
    /// Streamed upload exceeded the caller's byte limit.
    TooLarge(u64),
    Io(String),
}

impl std::fmt::Display for FileError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(formatter, "file not found"),
            Self::Invalid(message) => write!(formatter, "{message}"),
            Self::Empty => write!(formatter, "upload is empty"),
            Self::TooLarge(limit) => write!(formatter, "upload exceeds {limit} bytes"),
            Self::Io(message) => write!(formatter, "{message}"),
        }
    }
}

#[derive(Clone)]
pub struct FileStore {
    root: PathBuf,
}

fn validate_segment(value: &str) -> Result<(), FileError> {
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.contains('/')
        || value.contains('\\')
        || value.contains('\0')
    {
        return Err(FileError::Invalid(format!(
            "invalid file storage path segment: {value}"
        )));
    }
    Ok(())
}

fn validate_file_id(file_id: &str) -> Result<(), FileError> {
    validate_segment(file_id)
}

impl FileStore {
    pub fn new(root: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&root);
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn session_dir(&self, session_id: &str) -> Result<PathBuf, FileError> {
        validate_segment(session_id)?;
        Ok(self.root.join(session_id))
    }

    /// Path of the `.bin` blob. Missing blob is `NotFound`.
    pub async fn local_path(&self, session_id: &str, file_id: &str) -> Result<PathBuf, FileError> {
        validate_file_id(file_id)?;
        let path = self.session_dir(session_id)?.join(format!("{file_id}.bin"));
        if tokio::fs::metadata(&path).await.is_ok() {
            Ok(path)
        } else {
            Err(FileError::NotFound)
        }
    }

    pub async fn metadata(&self, session_id: &str, file_id: &str) -> Result<Value, FileError> {
        validate_file_id(file_id)?;
        let path = self
            .session_dir(session_id)?
            .join(format!("{file_id}.json"));
        let text = match tokio::fs::read_to_string(&path).await {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(FileError::NotFound)
            }
            Err(error) => return Err(FileError::Io(error.to_string())),
        };
        serde_json::from_str(&text).map_err(|_| FileError::Invalid("invalid file metadata".into()))
    }

    pub async fn exists(&self, session_id: &str, file_id: &str) -> bool {
        match self.local_path(session_id, file_id).await {
            Ok(path) => {
                let meta = path.with_extension("json");
                tokio::fs::metadata(meta).await.is_ok()
            }
            Err(_) => false,
        }
    }

    pub async fn read(
        &self,
        session_id: &str,
        file_id: &str,
    ) -> Result<(Vec<u8>, Value), FileError> {
        let metadata = self.metadata(session_id, file_id).await?;
        validate_file_id(file_id)?;
        let path = self.session_dir(session_id)?.join(format!("{file_id}.bin"));
        let data = match tokio::fs::read(&path).await {
            Ok(data) => data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(FileError::NotFound)
            }
            Err(error) => return Err(FileError::Io(error.to_string())),
        };
        Ok((data, metadata))
    }

    /// Atomically publish an in-memory blob and its metadata sidecar.
    pub async fn write(
        &self,
        session_id: &str,
        file_id: &str,
        data: &[u8],
        metadata: &Value,
    ) -> Result<(), FileError> {
        validate_file_id(file_id)?;
        let dir = self.session_dir(session_id)?;
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|error| FileError::Io(error.to_string()))?;
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let temporary_blob = dir.join(format!(".{file_id}.{nonce}.bin"));
        let temporary_meta = dir.join(format!(".{file_id}.{nonce}.json"));
        tokio::fs::write(&temporary_blob, data)
            .await
            .map_err(|error| FileError::Io(error.to_string()))?;
        self.write_sidecar(&temporary_meta, metadata).await?;
        publish(&temporary_blob, &dir.join(format!("{file_id}.bin"))).await?;
        publish(&temporary_meta, &dir.join(format!("{file_id}.json"))).await?;
        Ok(())
    }

    async fn write_sidecar(&self, path: &Path, metadata: &Value) -> Result<(), FileError> {
        let body = serde_json::to_string_pretty(metadata)
            .map(|text| format!("{text}\n"))
            .map_err(|error| FileError::Io(error.to_string()))?;
        tokio::fs::write(path, body)
            .await
            .map_err(|error| FileError::Io(error.to_string()))
    }

    /// Start a streaming upload: bytes go to `<file_id>.bin.part` while being
    /// hashed; only `finish` moves the completed blob into place.
    pub async fn start_stream(
        &self,
        session_id: &str,
        file_id: &str,
        max_bytes: Option<u64>,
    ) -> Result<BlobWriter, FileError> {
        validate_file_id(file_id)?;
        let dir = self.session_dir(session_id)?;
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|error| FileError::Io(error.to_string()))?;
        let part = dir.join(format!("{file_id}.bin.part"));
        let file = tokio::fs::File::create(&part)
            .await
            .map_err(|error| FileError::Io(error.to_string()))?;
        Ok(BlobWriter {
            session_dir: dir,
            file_id: file_id.to_string(),
            part,
            file: Some(file),
            hasher: Sha256::new(),
            total: 0,
            max_bytes,
        })
    }

    pub async fn delete(&self, session_id: &str, file_id: &str) -> Result<(), FileError> {
        validate_file_id(file_id)?;
        let dir = self.session_dir(session_id)?;
        for suffix in [".bin", ".json"] {
            let _ = tokio::fs::remove_file(dir.join(format!("{file_id}{suffix}"))).await;
        }
        // Derived previews live beside the blob.
        let prefix = format!("{file_id}.thumb-");
        if let Ok(mut entries) = tokio::fs::read_dir(&dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                if entry.file_name().to_string_lossy().starts_with(&prefix) {
                    let _ = tokio::fs::remove_file(entry.path()).await;
                }
            }
        }
        Ok(())
    }

    pub async fn delete_session(&self, session_id: &str) -> Result<(), FileError> {
        let dir = self.session_dir(session_id)?;
        match tokio::fs::remove_dir_all(&dir).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(FileError::Io(error.to_string())),
        }
    }

    /// Every session directory currently on disk (including draft upload
    /// namespaces `upload_*`). Unreadable entries are skipped.
    pub async fn list_session_dirs(&self) -> Vec<String> {
        let mut sessions = Vec::new();
        let Ok(mut entries) = tokio::fs::read_dir(&self.root).await else {
            return sessions;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            if !entry
                .file_type()
                .await
                .map(|kind| kind.is_dir())
                .unwrap_or(false)
            {
                continue;
            }
            if let Some(name) = entry.file_name().to_str() {
                sessions.push(name.to_string());
            }
        }
        sessions.sort();
        sessions
    }

    /// File IDs (`file_*` blobs with a metadata sidecar) stored for one session.
    pub async fn list_session_files(&self, session_id: &str) -> Vec<String> {
        let Ok(dir) = self.session_dir(session_id) else {
            return Vec::new();
        };
        let mut ids = Vec::new();
        let Ok(mut entries) = tokio::fs::read_dir(&dir).await else {
            return ids;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(file_id) = name.strip_suffix(".json") else {
                continue;
            };
            if !file_id.starts_with("file_") || file_id.contains('.') {
                continue;
            }
            let blob = dir.join(format!("{file_id}.bin"));
            if tokio::fs::metadata(&blob).await.is_ok() {
                ids.push(file_id.to_string());
            }
        }
        ids.sort();
        ids
    }
}

/// A complete metadata object with the same keys Python writes.
pub fn file_metadata(
    file_id: &str,
    session_id: &str,
    name: &str,
    media_type: &str,
    origin: &str,
    created_at: &str,
) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("fileId".into(), Value::String(file_id.to_string()));
    map.insert("sessionId".into(), Value::String(session_id.to_string()));
    map.insert("path".into(), Value::String(String::new()));
    map.insert("name".into(), Value::String(name.to_string()));
    map.insert("size".into(), Value::from(0u64));
    map.insert("sha256".into(), Value::String(String::new()));
    map.insert("mediaType".into(), Value::String(media_type.to_string()));
    map.insert("origin".into(), Value::String(origin.to_string()));
    map.insert("createdAt".into(), Value::String(created_at.to_string()));
    map
}

/// `file_` + 16 url-safe characters, like Python `secrets.token_urlsafe(12)`.
pub fn new_file_id() -> String {
    let uuid = uuid::Uuid::new_v4();
    let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&uuid.as_bytes()[..12]);
    format!("file_{token}")
}

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut output = String::with_capacity(digest.len() * 2);
    for byte in digest {
        output.push_str(&format!("{byte:02x}"));
    }
    output
}

async fn publish(source: &Path, destination: &Path) -> Result<(), FileError> {
    match tokio::fs::rename(source, destination).await {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = tokio::fs::remove_file(source).await;
            Err(FileError::Io(error.to_string()))
        }
    }
}

pub struct BlobWriter {
    session_dir: PathBuf,
    file_id: String,
    part: PathBuf,
    file: Option<tokio::fs::File>,
    hasher: Sha256,
    total: u64,
    max_bytes: Option<u64>,
}

impl BlobWriter {
    pub async fn push(&mut self, chunk: &[u8]) -> Result<(), FileError> {
        if chunk.is_empty() {
            return Ok(());
        }
        self.total += chunk.len() as u64;
        if let Some(limit) = self.max_bytes {
            if self.total > limit {
                self.cleanup().await;
                return Err(FileError::TooLarge(limit));
            }
        }
        self.hasher.update(chunk);
        if let Some(file) = self.file.as_mut() {
            file.write_all(chunk)
                .await
                .map_err(|error| FileError::Io(error.to_string()))?;
        }
        Ok(())
    }

    /// Flush the streamed blob into place, write the sidecar with the measured
    /// size/sha256, and return the completed metadata.
    pub async fn finish(mut self, metadata: Map<String, Value>) -> Result<Value, FileError> {
        if self.total == 0 {
            self.cleanup().await;
            return Err(FileError::Empty);
        }
        if let Some(mut file) = self.file.take() {
            file.flush()
                .await
                .map_err(|error| FileError::Io(error.to_string()))?;
            drop(file);
        }
        let sha = {
            let digest = self.hasher.clone().finalize();
            let mut output = String::with_capacity(digest.len() * 2);
            for byte in digest {
                output.push_str(&format!("{byte:02x}"));
            }
            output
        };
        let mut metadata = metadata;
        metadata.insert("size".into(), Value::from(self.total));
        metadata.insert("sha256".into(), Value::String(sha));
        let metadata = Value::Object(metadata);
        publish(
            &self.part,
            &self.session_dir.join(format!("{}.bin", self.file_id)),
        )
        .await?;
        let body = serde_json::to_string_pretty(&metadata)
            .map(|text| format!("{text}\n"))
            .map_err(|error| FileError::Io(error.to_string()))?;
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let temporary_meta = self
            .session_dir
            .join(format!(".{}.{nonce}.json", self.file_id));
        if let Err(error) = tokio::fs::write(&temporary_meta, body).await {
            return Err(FileError::Io(error.to_string()));
        }
        publish(
            &temporary_meta,
            &self.session_dir.join(format!("{}.json", self.file_id)),
        )
        .await?;
        Ok(metadata)
    }

    pub async fn abort(mut self) {
        self.cleanup().await;
    }

    async fn cleanup(&mut self) {
        self.file.take();
        let _ = tokio::fs::remove_file(&self.part).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn file_ids_resemble_python_tokens() {
        let id = new_file_id();
        assert!(id.starts_with("file_"));
        assert_eq!(id.len(), "file_".len() + 16);
        assert!(id
            .trim_start_matches("file_")
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn rejects_path_traversal_segments() {
        let store = FileStore::new(std::env::temp_dir().join("aa-files-test-unused"));
        assert!(matches!(
            store.session_dir("../escape"),
            Err(FileError::Invalid(_))
        ));
        assert!(matches!(
            store.session_dir(".."),
            Err(FileError::Invalid(_))
        ));
    }

    #[tokio::test]
    async fn stream_round_trip_and_atomic_replace() {
        let root = tempfile::tempdir().unwrap();
        let store = FileStore::new(root.path().to_path_buf());
        let mut writer = store
            .start_stream("sess_1", "file_x", Some(1024))
            .await
            .unwrap();
        writer.push(b"hello ").await.unwrap();
        writer.push(b"world").await.unwrap();
        let meta = file_metadata("file_x", "sess_1", "a.txt", "text/plain", "user", "t");
        let saved = writer.finish(meta).await.unwrap();
        assert_eq!(saved["size"], json!(11));
        assert_eq!(saved["sha256"], json!(sha256_hex(b"hello world")));
        assert!(store.exists("sess_1", "file_x").await);
        let (data, metadata) = store.read("sess_1", "file_x").await.unwrap();
        assert_eq!(data, b"hello world");
        assert_eq!(metadata["name"], json!("a.txt"));

        // A second write replaces the blob atomically.
        store
            .write(
                "sess_1",
                "file_x",
                b"new",
                &json!({"fileId": "file_x", "size": 3, "sha256": sha256_hex(b"new")}),
            )
            .await
            .unwrap();
        assert_eq!(store.read("sess_1", "file_x").await.unwrap().0, b"new");
    }

    #[tokio::test]
    async fn stream_rejects_empty_and_oversized() {
        let root = tempfile::tempdir().unwrap();
        let store = FileStore::new(root.path().to_path_buf());
        let writer = store
            .start_stream("sess_1", "file_empty", None)
            .await
            .unwrap();
        assert!(matches!(
            writer.finish(Map::new()).await,
            Err(FileError::Empty)
        ));
        let mut writer = store
            .start_stream("sess_1", "file_big", Some(4))
            .await
            .unwrap();
        assert!(matches!(
            writer.push(b"12345").await,
            Err(FileError::TooLarge(4))
        ));
        assert!(!store.exists("sess_1", "file_big").await);
    }
}
