//! Oversized NDJSON frame protection for `codex app-server` stdout
//! (orca `app-server/codex-app-server-frame-size-error.ts` +
//! `shared/json-stream/main-process-ndjson-framer.ts`).
//!
//! Unlike `AsyncBufReadExt::lines()`, which buffers an unbounded String in
//! memory, this reader caps the retained line prefix at `max_frame_bytes`
//! (+ a classification prefix) and drains the rest of the line to the next
//! `\n` before continuing. The connection and pending requests for *other*
//! frames stay alive.

#[cfg(test)]
use serde_json::json;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

/// Bytes of an oversized line retained for JSON-RPC id/method classification.
pub const OVERSIZED_CLASSIFY_PREFIX_BYTES: usize = 64 * 1024;

#[derive(Debug)]
pub enum FrameRead {
    /// Valid line within limit (bytes, without trailing `\n` or `\r`).
    Line(Vec<u8>),
    /// Line exceeded `max_bytes`; prefix (up to classification cap) is kept.
    Oversized {
        observed_bytes: usize,
        prefix: Vec<u8>,
    },
    Eof,
}

pub struct BoundedLineReader<R> {
    reader: BufReader<R>,
    max_bytes: usize,
    buf: Vec<u8>,
}

impl<R: AsyncRead + Unpin> BoundedLineReader<R> {
    pub fn new(reader: R, max_bytes: usize) -> Self {
        Self {
            reader: BufReader::with_capacity(16 * 1024, reader),
            max_bytes: max_bytes.max(256),
            buf: Vec::new(),
        }
    }

    pub async fn next_frame(&mut self) -> std::io::Result<FrameRead> {
        self.buf.clear();
        let mut observed = 0usize;
        let mut overflow = false;
        loop {
            let available = self.reader.fill_buf().await?;
            if available.is_empty() {
                if observed == 0 {
                    return Ok(FrameRead::Eof);
                }
                break;
            }
            match available.iter().position(|b| *b == b'\n') {
                Some(nl) => {
                    observed += nl;
                    let consumed = nl + 1;
                    if !overflow {
                        let remaining_cap = self.max_bytes.saturating_sub(self.buf.len());
                        self.buf
                            .extend_from_slice(&available[..nl.min(remaining_cap)]);
                    }
                    self.reader.consume(consumed);
                    break;
                }
                None => {
                    observed += available.len();
                    if !overflow {
                        let remaining_cap = self.max_bytes.saturating_sub(self.buf.len());
                        self.buf
                            .extend_from_slice(&available[..available.len().min(remaining_cap)]);
                    }
                    let consumed = available.len();
                    self.reader.consume(consumed);
                }
            }
            if observed > self.max_bytes {
                overflow = true;
            }
        }
        while self.buf.last() == Some(&b'\r') {
            self.buf.pop();
        }
        if overflow || observed > self.max_bytes {
            let classify_cap = self.max_bytes.max(OVERSIZED_CLASSIFY_PREFIX_BYTES);
            if self.buf.len() > classify_cap {
                self.buf.truncate(classify_cap);
            }
            return Ok(FrameRead::Oversized {
                observed_bytes: observed,
                prefix: std::mem::take(&mut self.buf),
            });
        }
        Ok(FrameRead::Line(std::mem::take(&mut self.buf)))
    }
}

/// Best-effort classification of a truncated JSON-RPC prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameOrigin {
    pub kind: FrameOriginKind,
    pub id: Option<Value>,
    pub method: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameOriginKind {
    Response,
    ServerRequest,
    Notification,
    Unknown,
}

pub fn classify_frame_prefix(prefix: &[u8]) -> FrameOrigin {
    let text = String::from_utf8_lossy(prefix);
    let trimmed = text.trim_start();
    if !trimmed.starts_with('{') {
        return FrameOrigin {
            kind: FrameOriginKind::Unknown,
            id: None,
            method: None,
        };
    }
    // Extract `"id": ...` and `"method": "..."` from top-level prefix fields
    // without relying on complete JSON.
    let id = extract_json_id(trimmed);
    let method = extract_string_field(trimmed, "method");
    let kind = if id.is_some() {
        if method.is_some() {
            FrameOriginKind::ServerRequest
        } else {
            FrameOriginKind::Response
        }
    } else if method.is_some() {
        FrameOriginKind::Notification
    } else {
        FrameOriginKind::Unknown
    };
    FrameOrigin { kind, id, method }
}

fn find_top_level_field<'a>(text: &'a str, field: &str) -> Option<&'a str> {
    let needle = format!("\"{field}\"");
    let pos = text.find(&needle)?;
    let after = &text[pos + needle.len()..];
    let trimmed = after.trim_start_matches(|c: char| c.is_whitespace());
    trimmed.strip_prefix(':').map(str::trim_start)
}

fn extract_json_id(text: &str) -> Option<Value> {
    let rest = find_top_level_field(text, "id")?;
    if rest.starts_with("null") {
        return Some(Value::Null);
    }
    if let Some(after_quote) = rest.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = after_quote.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '"' => return Some(Value::String(out)),
                '\\' => {
                    if let Some(escaped) = chars.next() {
                        out.push(match escaped {
                            'n' => '\n',
                            'r' => '\r',
                            't' => '\t',
                            other => other,
                        });
                    }
                }
                other => out.push(other),
            }
        }
        return None;
    }
    let digits: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-' || *c == '.')
        .collect();
    if digits.is_empty() {
        None
    } else {
        serde_json::from_str::<Value>(&digits).ok()
    }
}

fn extract_string_field(text: &str, key: &str) -> Option<String> {
    match extract_json_id_value(text, key) {
        Some(Value::String(s)) => Some(s),
        _ => None,
    }
}

fn extract_json_id_value(text: &str, key: &str) -> Option<Value> {
    if key == "id" {
        return extract_json_id(text);
    }
    let rest = find_top_level_field(text, key)?;
    let after_quote = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = after_quote.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(Value::String(out)),
            '\\' => {
                if let Some(escaped) = chars.next() {
                    out.push(match escaped {
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        other => other,
                    });
                }
            }
            other => out.push(other),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn oversized_line_drains_to_newline_and_keeps_connection_alive() {
        let mut big = String::from(
            "{\"jsonrpc\":\"2.0\",\"method\":\"item/agentMessage/delta\",\"params\":{\"delta\":\"",
        );
        big.push_str(&"x".repeat(20_000));
        big.push_str("\"}}");
        let stream =
            format!("{big}\n{{\"id\":7,\"result\":{{\"ok\":true}}}}\n{{\"method\":\"after\"}}\n");
        let mut reader = BoundedLineReader::new(stream.as_bytes(), 1024);
        let first = reader.next_frame().await.unwrap();
        match first {
            FrameRead::Oversized {
                observed_bytes,
                prefix,
            } => {
                assert!(observed_bytes > 20_000);
                let origin = classify_frame_prefix(&prefix);
                assert_eq!(origin.kind, FrameOriginKind::Notification);
                assert_eq!(origin.method.as_deref(), Some("item/agentMessage/delta"));
            }
            other => panic!("expected oversized, got {other:?}"),
        }
        let second = reader.next_frame().await.unwrap();
        match second {
            FrameRead::Line(bytes) => {
                let v: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(v["id"], json!(7));
            }
            other => panic!("expected line, got {other:?}"),
        }
        let third = reader.next_frame().await.unwrap();
        assert!(matches!(third, FrameRead::Line(_)));
        assert!(matches!(reader.next_frame().await.unwrap(), FrameRead::Eof));
    }

    #[test]
    fn prefix_classification_distinguishes_response_request_notification() {
        let resp = classify_frame_prefix(b"{\"jsonrpc\":\"2.0\",\"id\":12,\"res");
        assert_eq!(resp.kind, FrameOriginKind::Response);
        assert_eq!(resp.id, Some(json!(12)));

        let req = classify_frame_prefix(
            b"{\"id\":\"srv_1\",\"method\":\"item/commandExecution/requestApproval\",\"par",
        );
        assert_eq!(req.kind, FrameOriginKind::ServerRequest);
        assert_eq!(req.id, Some(json!("srv_1")));

        let note = classify_frame_prefix(
            b"{\"method\":\"item/agentMessage/delta\",\"params\":{\"delta\":\"aaa",
        );
        assert_eq!(note.kind, FrameOriginKind::Notification);

        let junk = classify_frame_prefix(b"not json at all");
        assert_eq!(junk.kind, FrameOriginKind::Unknown);
    }
}
