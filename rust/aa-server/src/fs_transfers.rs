//! Ephemeral in-process relay for connector-to-client file downloads.
//!
//! Mirrors Python `agent_server/infra/fs_downloads.py` single-process mode:
//! a transfer is created by `fs.prepareDownload`, the connector PUTs the file
//! bytes to `/api/v2/connector/fs/transfers/{id}`, and the client streaming
//! response drains the same bounded channel. Transfers expire after 300 s.

use axum::body::Bytes;
use base64::Engine;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Mutex};

pub const DEFAULT_TRANSFER_TTL_SECONDS: u64 = 300;
pub const TRANSFER_QUEUE_CHUNKS: usize = 8;

pub fn random_token(bytes: usize) -> String {
    let mut raw = Vec::with_capacity(bytes);
    while raw.len() < bytes {
        let uuid = uuid::Uuid::new_v4();
        raw.extend_from_slice(uuid.as_bytes());
    }
    raw.truncate(bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw)
}

#[derive(Debug, Clone)]
pub struct FsTransferMeta {
    pub transfer_id: String,
    pub token: String,
    pub connector_id: String,
    pub root: String,
    pub path: String,
    pub name: String,
    pub size: i64,
    pub sha256: String,
    pub media_type: String,
}

pub enum TransferChunk {
    Data(Bytes),
    End,
    Error,
}

pub struct FsTransfer {
    pub meta: FsTransferMeta,
    expires_at: Instant,
    sender: Mutex<Option<mpsc::Sender<TransferChunk>>>,
    receiver: Mutex<Option<mpsc::Receiver<TransferChunk>>>,
    closed: AtomicBool,
}

impl FsTransfer {
    pub fn deadline(&self) -> Instant {
        self.expires_at
    }

    pub fn is_expired(&self) -> bool {
        Instant::now() >= self.expires_at
    }

    pub async fn send(&self, chunk: TransferChunk) -> bool {
        if self.closed.load(Ordering::Acquire) || self.is_expired() {
            return false;
        }
        let sender = self.sender.lock().await.clone();
        match sender {
            Some(sender) => sender.send(chunk).await.is_ok(),
            None => false,
        }
    }

    pub async fn take_receiver(&self) -> Option<mpsc::Receiver<TransferChunk>> {
        self.receiver.lock().await.take()
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }
}

pub struct FsTransferManager {
    transfers: Mutex<HashMap<String, Arc<FsTransfer>>>,
    ttl: Duration,
}

impl Default for FsTransferManager {
    fn default() -> Self {
        Self::new()
    }
}

impl FsTransferManager {
    pub fn new() -> Self {
        Self {
            transfers: Mutex::new(HashMap::new()),
            ttl: Duration::from_secs(DEFAULT_TRANSFER_TTL_SECONDS),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create(
        &self,
        connector_id: &str,
        root: &str,
        path: &str,
        name: &str,
        size: i64,
        sha256: &str,
        media_type: &str,
    ) -> Arc<FsTransfer> {
        self.expire().await;
        let transfer_id = format!("fsdl_{}", random_token(18));
        let token = random_token(32);
        let (sender, receiver) = mpsc::channel(TRANSFER_QUEUE_CHUNKS);
        let transfer = Arc::new(FsTransfer {
            meta: FsTransferMeta {
                transfer_id: transfer_id.clone(),
                token,
                connector_id: connector_id.to_string(),
                root: root.to_string(),
                path: path.to_string(),
                name: name.to_string(),
                size,
                sha256: sha256.to_string(),
                media_type: media_type.to_string(),
            },
            expires_at: Instant::now() + self.ttl,
            sender: Mutex::new(Some(sender)),
            receiver: Mutex::new(Some(receiver)),
            closed: AtomicBool::new(false),
        });
        self.transfers
            .lock()
            .await
            .insert(transfer_id, transfer.clone());
        transfer
    }

    pub async fn get(&self, transfer_id: &str, token: &str) -> Option<Arc<FsTransfer>> {
        self.expire().await;
        let map = self.transfers.lock().await;
        let transfer = map.get(transfer_id)?;
        if crate::auth::constant_time_eq(transfer.meta.token.as_bytes(), token.as_bytes()) {
            Some(transfer.clone())
        } else {
            None
        }
    }

    pub async fn expire(&self) {
        let now = Instant::now();
        let mut map = self.transfers.lock().await;
        let expired: Vec<String> = map
            .iter()
            .filter(|(_, transfer)| transfer.expires_at <= now)
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            if let Some(transfer) = map.remove(&id) {
                transfer.close();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_url_safe_and_sized() {
        let token = random_token(18);
        assert_eq!(token.len(), 24);
        assert!(token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    }

    #[tokio::test]
    async fn create_get_upload_and_expire() {
        let manager = FsTransferManager::new();
        let transfer = manager
            .create(
                "conn_1",
                "/repo",
                "/repo/a.txt",
                "a.txt",
                5,
                "abc",
                "text/plain",
            )
            .await;
        assert!(manager
            .get(&transfer.meta.transfer_id, "wrong")
            .await
            .is_none());
        let found = manager
            .get(&transfer.meta.transfer_id, &transfer.meta.token)
            .await
            .unwrap();
        assert_eq!(found.meta.name, "a.txt");

        let mut receiver = found.take_receiver().await.unwrap();
        assert!(
            found
                .send(TransferChunk::Data(Bytes::from_static(b"hello")))
                .await
        );
        assert!(found.send(TransferChunk::End).await);
        match receiver.recv().await {
            Some(TransferChunk::Data(bytes)) => assert_eq!(bytes, Bytes::from_static(b"hello")),
            _ => panic!("expected data"),
        }
        match receiver.recv().await {
            Some(TransferChunk::End) => {}
            _ => panic!("expected end"),
        }
    }
}
