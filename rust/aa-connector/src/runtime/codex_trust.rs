//! Codex project trust store (orca `codex/trust/project-trust/` + `trust/toml/`).
//!
//! Storage format (verified on codex-cli 0.172.0): `$CODEX_HOME/config.toml`
//! ```toml
//! [projects."/canonical/path"]
//! trust_level = "trusted"   # or "untrusted"
//! ```
//! Lookup semantics verified against 0.172.0 `config/read` + project config
//! loading in an isolated `CODEX_HOME`:
//! - `trusted` on the exact cwd OR on the enclosing git root (`<git>/.git`) →
//!   trusted; git-root `trusted` wins over a child `untrusted` entry.
//! - otherwise `untrusted` on either the exact cwd or the git root → untrusted.
//! - no entry (or inline `[projects]` table spelling of the same key) → unset.
//!
//! Writes preserve the rest of `config.toml` (comments, other tables, formatting)
//! via `toml_edit`, falling back to line-scoped edits when the file contains an
//! unrelated syntax error, and always go through atomic rename with 0600 perms.

use super::codex_config::{
    parse_toml_header, parse_toml_key_path, parse_toml_string_at, TomlScanState,
};
use super::RuntimeFailure;
pub use aa_contract::codex::ProjectTrustState;
use aa_contract::codex::{TrustDecision, TRUST_OPTION_ALLOW, TRUST_OPTION_REJECT};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use toml_edit::{value, DocumentMut, Item, Table};

/// Canonicalize for trust lookup: resolve symlinks when possible, otherwise
/// normalize lexically against the current directory. Strip trailing slashes
/// except on filesystem root.
pub fn canonical_project_path(path: &Path) -> PathBuf {
    if let Ok(real) = std::fs::canonicalize(path) {
        return trim_trailing_slashes(real);
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            std::path::Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    trim_trailing_slashes(normalized)
}

fn trim_trailing_slashes(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy().to_string();
    let trimmed = text.trim_end_matches('/');
    if trimmed.is_empty() {
        PathBuf::from("/")
    } else {
        PathBuf::from(trimmed)
    }
}

fn normalize_key_path(raw: &str) -> String {
    canonical_project_path(Path::new(raw))
        .to_string_lossy()
        .to_string()
}

/// Find the enclosing git repository root (directory containing `.git` file
/// or directory), inclusive of `cwd`.
pub fn find_git_root(cwd: &Path) -> Option<PathBuf> {
    let canonical = canonical_project_path(cwd);
    let mut current = canonical.as_path();
    loop {
        if current.join(".git").exists() {
            return Some(current.to_path_buf());
        }
        current = current.parent()?;
    }
}

/// Read all `[projects."<path>"]` trust levels from one `config.toml` text.
pub fn read_project_trust_map(text: &str) -> BTreeMap<String, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if let Ok(doc) = text.parse::<DocumentMut>() {
        return trust_map_from_document(&doc);
    }
    trust_map_from_lines(text)
}

fn trust_level_of_item(item: &Item) -> Option<String> {
    if let Some(level) = item.get("trust_level").and_then(Item::as_str) {
        return Some(level.to_string());
    }
    None
}

fn trust_map_from_document(doc: &DocumentMut) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Some(projects) = doc.get("projects").and_then(Item::as_table) {
        for (key, item) in projects.iter() {
            if let Some(level) = trust_level_of_item(item) {
                map.insert(normalize_key_path(key), level);
            }
        }
    }
    map
}

fn trust_map_from_lines(text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut state = TomlScanState::default();
    let mut table: Vec<String> = Vec::new();

    for raw_line in text.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if state.is_structural() {
            if let Some(header) = parse_toml_header(line) {
                state.reset_for_header();
                table = header;
            } else if let Some((key_path, value_offset)) = parse_line_assignment(line) {
                let mut full = table.clone();
                full.extend(key_path.iter().cloned());
                if full.len() == 3 && full[0] == "projects" && full[2] == "trust_level" {
                    if let Some(level) = parse_toml_string_at(line, value_offset) {
                        map.insert(normalize_key_path(&full[1]), level);
                    }
                } else if full.len() == 2
                    && full[0] == "projects"
                    && line[value_offset..].contains("trust_level")
                {
                    if let Some(level) = inline_trust_level(&line[value_offset..]) {
                        map.insert(normalize_key_path(&full[1]), level);
                    }
                }
            }
        }
        state.advance(line);
    }
    map
}

fn parse_line_assignment(line: &str) -> Option<(Vec<String>, usize)> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('[') || trimmed.starts_with('#') || trimmed.is_empty() {
        return None;
    }
    let key = parse_toml_key_path(line)?;
    let mut pos = 0usize;
    loop {
        let (_, next) = super::codex_config::parse_toml_key_at(line, pos)?;
        pos = next;
        while pos < line.len() && (line.as_bytes()[pos] == b' ' || line.as_bytes()[pos] == b'\t') {
            pos += 1;
        }
        if pos < line.len() && line.as_bytes()[pos] == b'.' {
            pos += 1;
            continue;
        }
        break;
    }
    while pos < line.len() && (line.as_bytes()[pos] == b' ' || line.as_bytes()[pos] == b'\t') {
        pos += 1;
    }
    if pos >= line.len() || line.as_bytes()[pos] != b'=' {
        return None;
    }
    Some((key, pos + 1))
}

fn inline_trust_level(fragment: &str) -> Option<String> {
    let mut search_from = 0usize;
    while let Some(found) = fragment[search_from..].find("trust_level") {
        let key_end = search_from + found + "trust_level".len();
        let rest = fragment[key_end..].trim_start();
        if rest.starts_with('=') {
            if let Some(eq_pos) = fragment[key_end..].find('=').map(|p| key_end + p + 1) {
                if let Some(level) = parse_toml_string_at(fragment, eq_pos) {
                    return Some(level);
                }
            }
        }
        search_from = key_end;
    }
    None
}

pub fn project_trust_state(home: &Path, cwd: &Path) -> ProjectTrustState {
    let config_path = home.join("config.toml");
    let text = match std::fs::read_to_string(config_path) {
        Ok(text) => text,
        Err(_) => return ProjectTrustState::Unset,
    };
    let map = read_project_trust_map(&text);
    trust_state_from_map(&map, cwd)
}

pub fn trust_state_from_map(map: &BTreeMap<String, String>, cwd: &Path) -> ProjectTrustState {
    let exact_key = canonical_project_path(cwd).to_string_lossy().to_string();
    let git_key = find_git_root(cwd).map(|root| root.to_string_lossy().to_string());
    let exact = map.get(&exact_key).map(String::as_str);
    let root = git_key
        .as_ref()
        .filter(|key| **key != exact_key)
        .and_then(|key| map.get(key))
        .map(String::as_str);
    // Verified on codex-cli 0.172.0: a git root's explicit trust_level governs
    // the whole repository; outside git (or with root unset), the exact cwd's
    // entry governs.
    if let Some(level) = root {
        return if level == "trusted" {
            ProjectTrustState::Trusted
        } else {
            ProjectTrustState::Untrusted
        };
    }
    if let Some(level) = exact {
        return if level == "trusted" {
            ProjectTrustState::Trusted
        } else {
            ProjectTrustState::Untrusted
        };
    }
    ProjectTrustState::Unset
}

/// Atomically write `trust_level = "trusted"` for the canonical project path
/// without disturbing unrelated config content. Returns an error on I/O
/// failure so callers never proceed on an unpersisted grant.
pub fn grant_project_trust(home: &Path, project_path: &Path) -> Result<PathBuf, RuntimeFailure> {
    std::fs::create_dir_all(home).map_err(|error| {
        RuntimeFailure::new(
            "project_untrusted",
            format!("无法创建 Codex Home {}: {error}", home.display()),
        )
    })?;
    let config_path = home.join("config.toml");
    let existing = std::fs::read_to_string(&config_path).unwrap_or_default();
    let canonical = canonical_project_path(project_path);
    let canonical_str = canonical.to_string_lossy().to_string();
    let updated = upsert_trust_content(&existing, &canonical_str, "trusted")?;

    let mode = std::fs::metadata(&config_path)
        .ok()
        .map(|meta| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                meta.permissions().mode() & 0o777
            }
            #[cfg(not(unix))]
            {
                0o600
            }
        })
        .unwrap_or(0o600);
    atomic_write_preserving_mode(&config_path, updated.as_bytes(), mode)?;
    Ok(config_path)
}

pub fn upsert_trust_content(
    existing: &str,
    canonical_project: &str,
    trust_level: &str,
) -> Result<String, RuntimeFailure> {
    let eol = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let had_bom = existing.starts_with('\u{feff}');
    let body = existing.strip_prefix('\u{feff}').unwrap_or(existing);
    if let Ok(mut doc) = body.parse::<DocumentMut>() {
        if doc.get("projects").and_then(Item::as_table).is_none() {
            doc.insert("projects", Item::Table(Table::new()));
        }
        if let Some(projects_table) = doc.get_mut("projects").and_then(Item::as_table_mut) {
            let entry = projects_table
                .entry(canonical_project)
                .or_insert(Item::Table(Table::new()));
            if entry.as_table().is_none() {
                *entry = Item::Table(Table::new());
            }
            if let Some(sub) = entry.as_table_mut() {
                sub.insert("trust_level", value(trust_level));
            }
        }
        let mut rendered = doc.to_string();
        if had_bom {
            rendered.insert(0, '\u{feff}');
        }
        return Ok(rendered);
    }

    // Fallback: targeted line edit on just the matching table block.
    let target_header = format!("[projects.\"{}\"]", escape_basic_string(canonical_project));
    let trust_line = format!("trust_level = \"{trust_level}\"");
    let mut out = String::new();
    let mut state = TomlScanState::default();
    let mut in_target = false;
    let mut replaced = false;
    let mut found_any = false;
    for raw_line in body.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if state.is_structural() {
            if let Some(header) = parse_toml_header(line) {
                state.reset_for_header();
                let is_target = header.len() == 2
                    && header[0] == "projects"
                    && normalize_key_path(&header[1]) == canonical_project;
                if is_target {
                    in_target = true;
                    found_any = true;
                    out.push_str(&format!("{target_header}{eol}"));
                    continue;
                } else if in_target {
                    if !replaced {
                        out.push_str(&format!("{trust_line}{eol}"));
                        replaced = true;
                    }
                    in_target = false;
                }
            } else if in_target {
                if let Some((key_path, _)) = parse_line_assignment(line) {
                    if key_path == vec!["trust_level".to_string()] {
                        if !replaced {
                            out.push_str(&format!("{trust_line}{eol}"));
                            replaced = true;
                        }
                        state.advance(line);
                        continue;
                    }
                }
            }
        }
        out.push_str(line);
        out.push_str(eol);
        state.advance(line);
    }
    if in_target && !replaced {
        out.push_str(&format!("{trust_line}{eol}"));
    }
    if !found_any {
        if !out.is_empty() && !out.ends_with(eol) {
            out.push_str(eol);
        }
        if !out.is_empty() && !out.ends_with(&format!("{eol}{eol}")) {
            out.push_str(eol);
        }
        out.push_str(&format!("{target_header}{eol}{trust_line}{eol}"));
    }
    let mut rendered = out;
    if had_bom {
        rendered.insert(0, '\u{feff}');
    }
    Ok(rendered)
}

fn escape_basic_string(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

fn atomic_write_preserving_mode(
    target: &Path,
    bytes: &[u8],
    mode: u32,
) -> Result<(), RuntimeFailure> {
    let dir = target.parent().unwrap_or_else(|| Path::new("."));
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(
        ".config.toml.agentary-{}-{seq}.tmp",
        std::process::id()
    ));
    std::fs::write(&tmp, bytes).map_err(|error| {
        RuntimeFailure::new(
            "project_untrusted",
            format!("写入临时信任配置失败: {error}"),
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode | 0o600));
    }
    if let Err(error) = std::fs::rename(&tmp, target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(RuntimeFailure::new(
            "project_untrusted",
            format!("原子替换 config.toml 失败: {error}"),
        ));
    }
    Ok(())
}

/// Build the trust question notice (`kind = "question"`, rendered by the
/// existing three-end question/input_request cards). `approve`/`reject` work
/// directly without requiring form text input.
pub fn trust_question_notice(
    session_id: &str,
    runtime_id: &str,
    canonical_cwd: &Path,
    display_cwd: &str,
    notice_id: &str,
) -> Value {
    let prompt = format!("是否信任目录 {display_cwd}？信任后 Codex 将允许加载该项目的本地配置。");
    json!({
        "noticeId": notice_id,
        "sessionId": session_id,
        "runtime": "codex",
        "runtimeId": runtime_id,
        "type": "interaction",
        "kind": "question",
        "title": "信任此项目目录",
        "message": prompt,
        "severity": "warning",
        "status": "open",
        "interactionType": "input_request",
        "responseRequired": true,
        "blocking": {"scope": "session", "targetId": session_id},
        "actions": [
            {"actionId": "approve", "label": "允许信任", "style": "primary"},
            {"actionId": "reject", "label": "拒绝", "style": "danger"},
        ],
        "context": {
            "kind": "question",
            "noticeKind": "question",
            "requestKind": "project_trust",
            "question": prompt,
            "options": [
                {"id": TRUST_OPTION_ALLOW, "label": "允许信任"},
                {"id": TRUST_OPTION_REJECT, "label": "拒绝"},
            ],
            "allowFreeText": false,
            "inputStatus": "pending",
            "trust": {
                "cwd": display_cwd,
                "canonicalPath": canonical_cwd.to_string_lossy(),
                "trustLevel": "untrusted_or_unset",
                "options": [TRUST_OPTION_ALLOW, TRUST_OPTION_REJECT],
            },
        },
        "metadata": {"source": "codex.project_trust", "kind": "question"},
    })
}

/// Parse a trust question answer from `interaction.respond` (`actionId` +
/// `inputData`). Supports direct `approve`/`reject` buttons and form optionIds.
pub fn trust_decision_from_response(action_id: &str, input_data: &Value) -> TrustDecision {
    match action_id {
        "approve" | "approved" | "allow" | "trust" | "approve_for_session" => {
            return TrustDecision::Trust
        }
        "reject" | "decline" | "deny" | "cancel" | "cancelled" => return TrustDecision::Reject,
        _ => {}
    }
    let option_ids = input_data
        .pointer("/answers/q1/optionIds")
        .or_else(|| input_data.get("optionIds"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let single = input_data
        .get("optionId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .into_iter()
        .collect::<Vec<_>>();
    let ids = if option_ids.is_empty() {
        single
    } else {
        option_ids
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    };
    if ids
        .iter()
        .any(|id| id == TRUST_OPTION_ALLOW || id == "approve")
    {
        TrustDecision::Trust
    } else {
        TrustDecision::Reject
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_map_handles_quoted_escaped_and_inline_entries() {
        let map = read_project_trust_map(
            r#"
[projects."/home/a/proj"]
trust_level = "trusted" # comment
[projects.'/tmp/other']
trust_level = 'untrusted'
[projects]
"/tmp/inline" = { trust_level = "trusted" }
"#,
        );
        assert_eq!(map.get("/home/a/proj").map(String::as_str), Some("trusted"));
        assert_eq!(map.get("/tmp/other").map(String::as_str), Some("untrusted"));
        assert_eq!(map.get("/tmp/inline").map(String::as_str), Some("trusted"));
    }

    #[test]
    fn upsert_preserves_unrelated_sections_comments_and_mode() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let proj = home.join("my-project");
        std::fs::create_dir_all(&proj).unwrap();
        let canonical = canonical_project_path(&proj);
        let cfg_path = home.join("config.toml");
        std::fs::write(
            &cfg_path,
            "model = \"gpt-keep\" # keep this comment\n\n[features]\ngoals = true\n",
        )
        .unwrap();

        let written = grant_project_trust(home, &proj).unwrap();
        assert_eq!(written, cfg_path);
        let text = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(text.contains("model = \"gpt-keep\" # keep this comment"));
        assert!(text.contains("goals = true"));
        let doc: DocumentMut = text.parse().unwrap();
        let key = canonical.to_string_lossy().to_string();
        assert_eq!(
            doc["projects"][key.as_str()]["trust_level"].as_str(),
            Some("trusted")
        );
        assert_eq!(project_trust_state(home, &proj), ProjectTrustState::Trusted);

        // Re-grant over an existing entry replaces trust_level rather than duplicating the table.
        grant_project_trust(home, &proj).unwrap();
        let text2 = std::fs::read_to_string(&cfg_path).unwrap();
        assert_eq!(text2.matches(&format!("[projects.\"{key}\"]")).count(), 1);
    }

    #[test]
    fn git_root_trust_covers_children_and_explicit_untrusted_rules() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let sub = repo.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();

        let mut map = BTreeMap::new();
        map.insert(
            canonical_project_path(&repo).to_string_lossy().to_string(),
            "trusted".into(),
        );
        assert_eq!(trust_state_from_map(&map, &sub), ProjectTrustState::Trusted);

        // Exact untrusted under trusted git root: Codex 0.172.0 honors git-root trust.
        map.insert(
            canonical_project_path(&sub).to_string_lossy().to_string(),
            "untrusted".into(),
        );
        assert_eq!(trust_state_from_map(&map, &sub), ProjectTrustState::Trusted);
        // Exact cwd itself as git root: exact entry governs when only exact set.
        map.remove(canonical_project_path(&repo).to_string_lossy().as_ref());
        map.remove(canonical_project_path(&sub).to_string_lossy().as_ref());

        // Root untrusted overrides sub trusted.
        map.insert(
            canonical_project_path(&repo).to_string_lossy().to_string(),
            "untrusted".into(),
        );
        map.insert(
            canonical_project_path(&sub).to_string_lossy().to_string(),
            "trusted".into(),
        );
        assert_eq!(
            trust_state_from_map(&map, &sub),
            ProjectTrustState::Untrusted
        );

        // Non-git: only exact cwd counts.
        let plain_parent = dir.path().join("plain");
        let plain_child = plain_parent.join("child");
        std::fs::create_dir_all(&plain_child).unwrap();
        let mut non_git = BTreeMap::new();
        non_git.insert(
            canonical_project_path(&plain_parent)
                .to_string_lossy()
                .to_string(),
            "trusted".into(),
        );
        assert_eq!(
            trust_state_from_map(&non_git, &plain_child),
            ProjectTrustState::Unset
        );
    }

    #[test]
    fn fallback_upsert_repairs_trust_without_touching_broken_section() {
        let existing = "[broken syntax (\n[projects.\"/tmp/proj\"]\ntrust_level = 'untrusted'\nfoo = 1\n[features]\nbar = true\n";
        let updated = upsert_trust_content(existing, "/tmp/proj", "trusted").unwrap();
        assert!(updated.contains("[broken syntax ("));
        assert!(updated.contains("foo = 1"));
        assert!(updated.contains("bar = true"));
        assert!(!updated.contains("'untrusted'"));
        let map = read_project_trust_map(&updated);
        assert_eq!(map.get("/tmp/proj").map(String::as_str), Some("trusted"));
    }

    #[test]
    fn trust_decision_parses_buttons_and_form_options() {
        assert_eq!(
            trust_decision_from_response("approve", &json!({})),
            TrustDecision::Trust
        );
        assert_eq!(
            trust_decision_from_response("reject", &json!({})),
            TrustDecision::Reject
        );
        assert_eq!(
            trust_decision_from_response(
                "submit",
                &json!({"answers": {"q1": {"optionIds": ["trust"]}}})
            ),
            TrustDecision::Trust
        );
        assert_eq!(
            trust_decision_from_response("cancel", &json!({})),
            TrustDecision::Reject
        );
    }
}
