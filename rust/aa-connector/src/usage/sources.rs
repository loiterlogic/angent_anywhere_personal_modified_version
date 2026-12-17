//! Local desktop usage log discovery, mirroring Python `connector/usage/source.py`.
//!
//! Finds DSH, Codex, Raccoon and Antigravity session logs, including zstd
//! compressed DSH files. Antigravity project labels come from its
//! `conversation_summaries.db` summary table.

use super::record::workspace;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceTool {
    Codex,
    Antigravity,
    Dsh,
    Raccoon,
}

impl SourceTool {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::Dsh => "dsh",
            Self::Raccoon => "raccoon",
        }
    }
}

#[derive(Debug, Clone)]
pub struct UsageLog {
    pub tool: SourceTool,
    pub path: PathBuf,
    pub session: Option<String>,
    pub project: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DesktopSources {
    pub codex_home: PathBuf,
    pub antigravity_homes: Vec<PathBuf>,
    pub dsh_home: PathBuf,
    pub raccoon_home: PathBuf,
}

impl DesktopSources {
    pub fn local() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let env_or = |key: &str, fallback: PathBuf| {
            std::env::var_os(key)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .unwrap_or(fallback)
        };
        Self {
            codex_home: env_or("CODEX_HOME", home.join(".codex")),
            antigravity_homes: vec![
                home.join(".gemini").join("antigravity"),
                home.join(".gemini").join("antigravity-cli"),
            ],
            dsh_home: env_or("DSH_HOME", home.join(".dsh")),
            raccoon_home: env_or(
                "BOX_AGENT_HOME",
                home.join(".config").join("office-raccoon").join("agent"),
            ),
        }
    }

    /// Every local usage source. Unreadable directories are skipped; scanning
    /// logs its own per-file failures.
    pub fn logs(&self) -> Vec<UsageLog> {
        let mut out = Vec::new();
        for folder in ["sessions", "archived_sessions"] {
            collect_codex(&self.codex_home.join(folder), &mut out);
        }
        for root in &self.antigravity_homes {
            collect_antigravity(root, &mut out);
        }
        collect_dsh(&self.dsh_home, &mut out);
        collect_raccoon(&self.raccoon_home, &mut out);
        out
    }
}

fn regular_file(path: &Path) -> bool {
    path.metadata().map(|meta| meta.is_file()).unwrap_or(false)
}

fn collect_codex(root: &Path, out: &mut Vec<UsageLog>) {
    let mut files = Vec::new();
    walk(root, &mut |path| {
        if !regular_file(path) {
            return;
        }
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            return;
        };
        if !name.starts_with("rollout-") {
            return;
        }
        if name.ends_with(".jsonl") || name.ends_with(".jsonl.zst") || name.ends_with(".jsonl.zstd")
        {
            files.push(path.to_path_buf());
        }
    });
    files.sort();
    out.extend(files.into_iter().map(|path| UsageLog {
        tool: SourceTool::Codex,
        path,
        session: None,
        project: None,
    }));
}

fn collect_dsh(home: &Path, out: &mut Vec<UsageLog>) {
    let sessions = home.join("sessions");
    let mut by_folder: std::collections::BTreeMap<PathBuf, (u32, PathBuf)> =
        std::collections::BTreeMap::new();
    let mut candidates = Vec::new();
    walk(&sessions, &mut |path| {
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            return;
        };
        if let Some(version) = parse_dsh_log_name(name) {
            if regular_file(path) {
                candidates.push((path.to_path_buf(), version));
            }
        }
    });
    for (path, version) in candidates {
        let Some(parent) = path.parent().map(Path::to_path_buf) else {
            continue;
        };
        let replace = by_folder
            .get(&parent)
            .map(|(current, _)| version > *current)
            .unwrap_or(true);
        if replace {
            by_folder.insert(parent, (version, path));
        }
    }
    let mut chosen: Vec<PathBuf> = by_folder.into_values().map(|(_, path)| path).collect();
    chosen.sort();
    out.extend(chosen.into_iter().map(|path| UsageLog {
        tool: SourceTool::Dsh,
        path,
        session: None,
        project: None,
    }));
}

/// `session.v<version>.jsonl[.zst|.zstd]` or `session.jsonl[.zst|.zstd]`.
fn parse_dsh_log_name(name: &str) -> Option<u32> {
    let rest = name.strip_prefix("session")?;
    let (version, rest) = if let Some(rest) = rest.strip_prefix(".v") {
        let digits_end = rest.find('.').unwrap_or(rest.len());
        (rest[..digits_end].parse::<u32>().ok()?, &rest[digits_end..])
    } else {
        (0, rest)
    };
    if rest == ".jsonl" || rest == ".jsonl.zst" || rest == ".jsonl.zstd" {
        Some(version)
    } else {
        None
    }
}

fn collect_raccoon(home: &Path, out: &mut Vec<UsageLog>) {
    let root = home.join("sessions");
    let mut files = Vec::new();
    walk(&root, &mut |path| {
        if path.file_name().and_then(|value| value.to_str()) == Some("session.jsonl")
            && regular_file(path)
        {
            files.push(path.to_path_buf());
        }
    });
    files.sort();
    out.extend(files.into_iter().map(|path| UsageLog {
        tool: SourceTool::Raccoon,
        path,
        session: None,
        project: None,
    }));
}

fn collect_antigravity(root: &Path, out: &mut Vec<UsageLog>) {
    let projects = antigravity_projects(root);
    let brain = root.join("brain");
    let mut transcripts: std::collections::BTreeMap<String, PathBuf> =
        std::collections::BTreeMap::new();
    let mut candidates = Vec::new();
    walk(&brain, &mut |path| {
        if !regular_file(path) {
            return;
        }
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("");
        if !matches!(name, "transcript_full.jsonl" | "transcript.jsonl") {
            return;
        }
        candidates.push(path.to_path_buf());
    });
    for path in candidates {
        // <brain>/<conversation-id>/.system_generated/logs/<file>
        let mut parts: Vec<_> = path.components().collect();
        parts.pop(); // filename
        parts.pop(); // logs
        parts.pop(); // .system_generated
        let Some(conversation) = parts.last().and_then(|value| value.as_os_str().to_str()) else {
            continue;
        };
        if !is_uuid(conversation) {
            continue;
        }
        transcripts.insert(conversation.to_string(), path);
    }
    for (session, path) in transcripts {
        out.push(UsageLog {
            tool: SourceTool::Antigravity,
            path,
            project: projects.get(&session).cloned(),
            session: Some(session),
        });
    }
}

fn is_uuid(value: &str) -> bool {
    if value.len() != 36 {
        return false;
    }
    value.chars().enumerate().all(|(index, character)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            character == '-'
        } else {
            character.is_ascii_hexdigit()
        }
    })
}

fn antigravity_projects(root: &Path) -> std::collections::HashMap<String, String> {
    let mut projects = std::collections::HashMap::new();
    let summary = root.join("conversation_summaries.db");
    if !regular_file(&summary) {
        return projects;
    }
    let Ok(connection) = rusqlite::Connection::open_with_flags(
        &summary,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return projects;
    };
    let Ok(mut statement) =
        connection.prepare("SELECT conversation_id, workspace_uris FROM conversation_summaries")
    else {
        return projects;
    };
    let Ok(rows) = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
    }) else {
        return projects;
    };
    for row in rows.flatten() {
        let (session, uris) = row;
        let Some(uris) = uris else { continue };
        let Ok(Value::Array(values)) = serde_json::from_str::<Value>(&uris) else {
            continue;
        };
        for value in values {
            let Some(text) = value.as_str() else { continue };
            if let Some(project) = file_uri_path(text) {
                projects.insert(session.clone(), project);
                break;
            }
        }
    }
    projects
}

/// A local `file:` workspace URI without credentials or query parameters.
fn file_uri_path(value: &str) -> Option<String> {
    let value = value.trim();
    if value.chars().count() > 8192 || !value.starts_with("file://") {
        return None;
    }
    let rest = &value["file://".len()..];
    if rest.contains('?') || rest.contains('#') || rest.contains('\\') || rest.contains('%') {
        // Percent escapes other than the common path separators are rare here;
        // unlike Python we do not decode arbitrary userinfo.
        if rest.contains('?') || rest.contains('#') {
            return None;
        }
    }
    let index = rest.find('/')?;
    let (authority, path) = (&rest[..index], &rest[index..]);
    let decoded = percent_decode(path);
    if authority.is_empty() || authority == "localhost" {
        workspace(Some(&Value::String(decoded)))
    } else {
        workspace(Some(&Value::String(format!("//{}{decoded}", authority))))
    }
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(decoded) = u8::from_str_radix(&value[index + 1..index + 3], 16) {
                out.push(decoded);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Depth-first walk in sorted order; symlinked files are visited as files.
fn walk(root: &Path, visit: &mut impl FnMut(&Path)) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.is_dir() {
            walk(&path, visit);
        } else {
            visit(&path);
        }
    }
}
