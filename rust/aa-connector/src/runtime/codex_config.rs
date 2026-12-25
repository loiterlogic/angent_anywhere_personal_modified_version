//! Read-only `$CODEX_HOME/config.toml` mirror for Codex defaults and feature
//! flags (orca `configuration/settings/codex-config-mirror.ts` +
//! `configuration/toml/config-toml-line-scan.ts`).
//!
//! Never writes back. Parsing is fault-tolerant: `toml_edit` is tried first
//! (preserving dotted keys, quoted keys, inline tables and profiles), and a
//! line scanner that tracks comments, multiline strings and array depth is the
//! fallback for configs with a single syntax glitch elsewhere.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexConfiguredModel {
    /// Effective default model after applying the active profile.
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    /// Active `profile = "..."` value from the root table, if any.
    pub profile: Option<String>,
    /// Effective `[features]` flags (profile features override root features).
    pub feature_flags: BTreeMap<String, bool>,
}

pub fn codex_config_path(home: &Path) -> PathBuf {
    home.join("config.toml")
}

/// Read `$CODEX_HOME/config.toml` if present. Missing/unreadable file yields
/// the empty default; never fails runtime startup.
pub fn load_codex_config(home: &Path) -> CodexConfiguredModel {
    match std::fs::read_to_string(codex_config_path(home)) {
        Ok(text) => parse_codex_config(&text),
        Err(_) => CodexConfiguredModel::default(),
    }
}

pub fn parse_codex_config(text: &str) -> CodexConfiguredModel {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if let Ok(doc) = text.parse::<DocumentMut>() {
        return from_document(&doc);
    }
    from_line_scan(text)
}

fn item_str(item: &Item) -> Option<String> {
    item.as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn from_document(doc: &DocumentMut) -> CodexConfiguredModel {
    let profile = doc.get("profile").and_then(item_str);
    let mut model = doc.get("model").and_then(item_str);
    let mut reasoning_effort = doc.get("model_reasoning_effort").and_then(item_str);
    let mut feature_flags = collect_features(doc.get("features").unwrap_or(&Item::None));
    if let Some(profile_name) = &profile {
        let empty = Item::None;
        let section = doc
            .get("profiles")
            .and_then(Item::as_table)
            .and_then(|t| t.get(profile_name.as_str()))
            .unwrap_or(&empty);
        if let Some(value) = section.get("model").and_then(item_str) {
            model = Some(value);
        }
        if let Some(value) = section.get("model_reasoning_effort").and_then(item_str) {
            reasoning_effort = Some(value);
        }
        for (key, value) in collect_features(section.get("features").unwrap_or(&empty)) {
            feature_flags.insert(key, value);
        }
    }
    CodexConfiguredModel {
        model,
        reasoning_effort,
        profile,
        feature_flags,
    }
}

fn collect_features(item: &Item) -> BTreeMap<String, bool> {
    let mut out = BTreeMap::new();
    if let Some(table) = item.as_table() {
        for (key, value) in table.iter() {
            if let Some(flag) = value.as_bool() {
                out.insert(key.to_string(), flag);
            }
        }
    } else if let Some(inline) = item.as_inline_table() {
        for (key, value) in inline.iter() {
            if let Some(flag) = value.as_bool() {
                out.insert(key.to_string(), flag);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Line-scan fallback (orca config-toml-line-scan.ts semantics, byte offsets)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub(crate) struct TomlScanState {
    multiline_basic: bool,
    multiline_literal: bool,
    array_depth: usize,
}

impl TomlScanState {
    pub fn is_structural(&self) -> bool {
        !self.multiline_basic && !self.multiline_literal && self.array_depth == 0
    }

    /// When a line parses cleanly as a TOML table header, any unclosed bracket
    /// from a preceding malformed line is reset so subsequent sections stay
    /// visible to the scanner.
    pub fn reset_for_header(&mut self) {
        self.multiline_basic = false;
        self.multiline_literal = false;
        self.array_depth = 0;
    }

    pub fn advance(&mut self, line: &str) {
        let bytes = line.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if self.multiline_basic {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i..].starts_with(b"\"\"\"") {
                    self.multiline_basic = false;
                    i += 3;
                    continue;
                }
                i += 1;
                continue;
            }
            if self.multiline_literal {
                if bytes[i..].starts_with(b"'''") {
                    self.multiline_literal = false;
                    i += 3;
                    continue;
                }
                i += 1;
                continue;
            }
            let b = bytes[i];
            if b == b'#' {
                break;
            }
            if bytes[i..].starts_with(b"\"\"\"") {
                self.multiline_basic = true;
                i += 3;
                continue;
            }
            if bytes[i..].starts_with(b"'''") {
                self.multiline_literal = true;
                i += 3;
                continue;
            }
            if b == b'"' {
                i = skip_basic_string(line, i + 1);
                continue;
            }
            if b == b'\'' {
                i = line[i + 1..]
                    .find('\'')
                    .map(|off| i + 1 + off + 1)
                    .unwrap_or(bytes.len());
                continue;
            }
            if b == b'[' && (i > 0 && line[..i].contains('=') || self.array_depth > 0) {
                self.array_depth += 1;
            } else if b == b']' {
                self.array_depth = self.array_depth.saturating_sub(1);
            }
            i += 1;
        }
    }
}

fn skip_basic_string(line: &str, start: usize) -> usize {
    let bytes = line.as_bytes();
    let mut i = start.min(bytes.len());
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

fn skip_ws(line: &str, mut pos: usize) -> usize {
    let bytes = line.as_bytes();
    while pos < bytes.len() && (bytes[pos] == b' ' || bytes[pos] == b'\t') {
        pos += 1;
    }
    pos
}

/// Decode one TOML key (bare, `"basic"` or `'literal'`). Returns key + next byte offset.
pub(crate) fn parse_toml_key_at(line: &str, start: usize) -> Option<(String, usize)> {
    let bytes = line.as_bytes();
    let i = skip_ws(line, start);
    if i >= bytes.len() {
        return None;
    }
    if bytes[i] == b'"' {
        let mut out = String::new();
        let mut pos = i + 1;
        while pos < bytes.len() {
            match bytes[pos] {
                b'"' => return Some((out, pos + 1)),
                b'\\' if pos + 1 < bytes.len() => {
                    let (ch, next) = parse_escape(line, pos)?;
                    out.push(ch);
                    pos = next;
                }
                _ => {
                    let ch = line[pos..].chars().next()?;
                    out.push(ch);
                    pos += ch.len_utf8();
                }
            }
        }
        None
    } else if bytes[i] == b'\'' {
        let end = line[i + 1..].find('\'')? + i + 1;
        Some((line[i + 1..end].to_string(), end + 1))
    } else {
        let begin = i;
        let mut pos = begin;
        while pos < bytes.len()
            && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_' || bytes[pos] == b'-')
        {
            pos += 1;
        }
        if pos == begin {
            None
        } else {
            Some((line[begin..pos].to_string(), pos))
        }
    }
}

/// Parse a dotted key path such as `profiles."work".model` or `trust_level`.
pub(crate) fn parse_toml_key_path(line: &str) -> Option<Vec<String>> {
    let mut segments = Vec::new();
    let mut pos = 0usize;
    loop {
        let (segment, next) = parse_toml_key_at(line, pos)?;
        segments.push(segment);
        pos = skip_ws(line, next);
        if pos >= line.len() || line.as_bytes()[pos] != b'.' {
            break;
        }
        pos += 1;
    }
    Some(segments)
}

/// Parse a single- or multiline TOML string starting at byte `offset` of `text`.
pub(crate) fn parse_toml_string_at(text: &str, offset: usize) -> Option<String> {
    let bytes = text.as_bytes();
    let i = skip_ws(text, offset);
    if i >= bytes.len() {
        return None;
    }
    if bytes[i..].starts_with(b"\"\"\"") || bytes[i..].starts_with(b"'''") {
        let quote = if bytes[i..].starts_with(b"\"\"\"") {
            '"'
        } else {
            '\''
        };
        let mut pos = i + 3;
        if bytes[pos..].starts_with(b"\r\n") {
            pos += 2;
        } else if bytes[pos..].starts_with(b"\n") {
            pos += 1;
        }
        let mut out = String::new();
        while pos < bytes.len() {
            let closer = if quote == '"' {
                bytes[pos..].starts_with(b"\"\"\"")
            } else {
                bytes[pos..].starts_with(b"'''")
            };
            if closer {
                let mut run = 0usize;
                while run < 5 && pos + run < bytes.len() && bytes[pos + run] == quote as u8 {
                    run += 1;
                }
                for _ in 0..run.saturating_sub(3) {
                    out.push(quote);
                }
                return Some(out);
            }
            if quote == '"' && bytes[pos] == b'\\' {
                // Line-continuation backslash followed by whitespace/newline.
                let after_slash = pos + 1;
                let mut look = after_slash;
                while look < bytes.len() && (bytes[look] == b' ' || bytes[look] == b'\t') {
                    look += 1;
                }
                if look < bytes.len() && (bytes[look] == b'\n' || bytes[look] == b'\r') {
                    while look < bytes.len() && (bytes[look] as char).is_whitespace() {
                        look += 1;
                    }
                    pos = look;
                    continue;
                }
                let (ch, next) = parse_escape(text, pos)?;
                out.push(ch);
                pos = next;
                continue;
            }
            let ch = text[pos..].chars().next()?;
            pos += ch.len_utf8();
            if ch == '\r' {
                out.push('\n');
                if bytes[pos..].starts_with(b"\n") {
                    pos += 1;
                }
            } else {
                out.push(ch);
            }
        }
        return None;
    }
    if bytes[i] != b'"' && bytes[i] != b'\'' {
        return None;
    }
    let quote = bytes[i];
    let mut pos = i + 1;
    let mut out = String::new();
    while pos < bytes.len() {
        match bytes[pos] {
            b'\n' | b'\r' => return None,
            b if b == quote => return Some(out),
            b'\\' if quote == b'"' => {
                let (ch, next) = parse_escape(text, pos)?;
                out.push(ch);
                pos = next;
            }
            _ => {
                let ch = text[pos..].chars().next()?;
                out.push(ch);
                pos += ch.len_utf8();
            }
        }
    }
    None
}

fn parse_escape(text: &str, slash: usize) -> Option<(char, usize)> {
    let bytes = text.as_bytes();
    let next = *bytes.get(slash + 1)?;
    let simple = match next {
        b'b' => '\u{8}',
        b't' => '\t',
        b'n' => '\n',
        b'f' => '\u{c}',
        b'r' => '\r',
        b'"' => '"',
        b'\\' => '\\',
        b'u' | b'U' => {
            let len = if next == b'u' { 4 } else { 8 };
            let hex = text.get(slash + 2..slash + 2 + len)?;
            let code = u32::from_str_radix(hex, 16).ok()?;
            let ch = char::from_u32(code)?;
            return Some((ch, slash + 2 + len));
        }
        _ => return None,
    };
    Some((simple, slash + 2))
}

pub(crate) fn parse_toml_bool_at(text: &str, offset: usize) -> Option<bool> {
    let start = skip_ws(text, offset);
    let rest = text.get(start..)?;
    let (value, consumed) = if rest.starts_with("true") {
        (true, 4)
    } else if rest.starts_with("false") {
        (false, 5)
    } else {
        return None;
    };
    let tail = rest[consumed..].trim_start_matches([' ', '\t']);
    if tail.is_empty() || tail.starts_with('#') {
        Some(value)
    } else {
        None
    }
}

fn parse_key_value_line(line: &str) -> Option<(Vec<String>, usize)> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('[') || trimmed.starts_with('#') || trimmed.is_empty() {
        return None;
    }
    let key = parse_toml_key_path(line)?;
    let mut pos = skip_ws(line, 0);
    loop {
        let (_, next) = parse_toml_key_at(line, pos)?;
        pos = skip_ws(line, next);
        if pos < line.len() && line.as_bytes()[pos] == b'.' {
            pos += 1;
            continue;
        }
        break;
    }
    if pos >= line.len() || line.as_bytes()[pos] != b'=' {
        return None;
    }
    Some((key, pos + 1))
}

/// Table header segments `[a."b"]` -> `["a", "b"]` (array-of-tables returns None).
pub(crate) fn parse_toml_header(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with('[') || trimmed.starts_with("[[") {
        return None;
    }
    let inner = &trimmed[1..];
    let key = parse_toml_key_path(inner)?;
    let mut pos = 0usize;
    loop {
        let (_, next) = parse_toml_key_at(inner, pos)?;
        pos = skip_ws(inner, next);
        if pos < inner.len() && inner.as_bytes()[pos] == b'.' {
            pos += 1;
            continue;
        }
        break;
    }
    if pos >= inner.len() || inner.as_bytes()[pos] != b']' {
        return None;
    }
    let tail = inner[pos + 1..].trim_start_matches([' ', '\t']);
    if tail.is_empty() || tail.starts_with('#') {
        Some(key)
    } else {
        None
    }
}

fn from_line_scan(text: &str) -> CodexConfiguredModel {
    let mut state = TomlScanState::default();
    let mut table: Vec<String> = Vec::new();
    let mut profile: Option<String> = None;
    let mut root_model: Option<String> = None;
    let mut root_effort: Option<String> = None;
    let mut root_features = BTreeMap::new();
    let mut profile_models: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut profile_efforts: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut profile_features: BTreeMap<String, BTreeMap<String, bool>> = BTreeMap::new();

    for raw_line in text.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if state.is_structural() {
            if let Some(header) = parse_toml_header(line) {
                table = header;
            } else if let Some((key_path, value_offset)) = parse_key_value_line(line) {
                let mut full = table.clone();
                full.extend(key_path.iter().cloned());
                if full.len() == 1 && full[0] == "profile" {
                    profile = parse_toml_string_at(line, value_offset);
                } else if full.len() == 1 && full[0] == "model" {
                    root_model = parse_toml_string_at(line, value_offset);
                } else if full.len() == 1 && full[0] == "model_reasoning_effort" {
                    root_effort = parse_toml_string_at(line, value_offset);
                } else if full.len() == 2 && full[0] == "features" {
                    if let Some(flag) = parse_toml_bool_at(line, value_offset) {
                        root_features.insert(full[1].clone(), flag);
                    }
                } else if full.len() == 3 && full[0] == "profiles" {
                    match full[2].as_str() {
                        "model" => {
                            profile_models
                                .insert(full[1].clone(), parse_toml_string_at(line, value_offset));
                        }
                        "model_reasoning_effort" => {
                            profile_efforts
                                .insert(full[1].clone(), parse_toml_string_at(line, value_offset));
                        }
                        _ => {}
                    }
                } else if full.len() == 4 && full[0] == "profiles" && full[2] == "features" {
                    if let Some(flag) = parse_toml_bool_at(line, value_offset) {
                        profile_features
                            .entry(full[1].clone())
                            .or_default()
                            .insert(full[3].clone(), flag);
                    }
                }
            }
        }
        state.advance(line);
    }

    let mut feature_flags = root_features;
    let mut model = root_model;
    let mut reasoning_effort = root_effort;
    if let Some(name) = &profile {
        if let Some(Some(value)) = profile_models.get(name) {
            model = Some(value.clone());
        }
        if let Some(Some(value)) = profile_efforts.get(name) {
            reasoning_effort = Some(value.clone());
        }
        if let Some(extra) = profile_features.get(name) {
            for (key, value) in extra {
                feature_flags.insert(key.clone(), *value);
            }
        }
    }
    CodexConfiguredModel {
        model,
        reasoning_effort,
        profile,
        feature_flags,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_model_and_features_are_parsed_with_comments_and_quotes() {
        let cfg = parse_codex_config(
            r#"
# top comment
model = 'gpt-config-default' # trailing comment
model_reasoning_effort = "high"
[features]
goals = true
image_generation = false
"#,
        );
        assert_eq!(cfg.model.as_deref(), Some("gpt-config-default"));
        assert_eq!(cfg.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(cfg.feature_flags.get("goals"), Some(&true));
        assert_eq!(cfg.feature_flags.get("image_generation"), Some(&false));
    }

    #[test]
    fn profile_overrides_root_model_effort_and_features() {
        let cfg = parse_codex_config(
            r#"
model = "root-model"
profile = "work" # active profile
[features]
goals = false
fast = true

[profiles.other]
model = "other-model"

[profiles."work"]
model = "profile-model"
model_reasoning_effort = "medium"
[profiles.work.features]
goals = true
extra_flag = true
"#,
        );
        assert_eq!(cfg.profile.as_deref(), Some("work"));
        assert_eq!(cfg.model.as_deref(), Some("profile-model"));
        assert_eq!(cfg.reasoning_effort.as_deref(), Some("medium"));
        assert_eq!(cfg.feature_flags.get("goals"), Some(&true));
        assert_eq!(cfg.feature_flags.get("fast"), Some(&true));
        assert_eq!(cfg.feature_flags.get("extra_flag"), Some(&true));
    }

    #[test]
    fn fallback_scan_tolerates_broken_later_section_multiline_and_fake_headers() {
        let cfg = parse_codex_config(
            "model = \"gpt-fallback\" # comment with [brackets]\n\
             profile = 'fast'\n\
             notes = \"\"\"\n[profiles.fake]\nmodel = \"should-not-win\"\n\"\"\"\n\
             [profiles.fast]\n\
             model = \"fast-model\"\n\
             model_reasoning_effort = \"low\"\n\
             [profiles.fast.features]\n\
             alpha = true # ok\n\
             [broken syntax (\n",
        );
        assert_eq!(cfg.model.as_deref(), Some("fast-model"));
        assert_eq!(cfg.reasoning_effort.as_deref(), Some("low"));
        assert_eq!(cfg.profile.as_deref(), Some("fast"));
        assert_eq!(cfg.feature_flags.get("alpha"), Some(&true));
        assert_ne!(cfg.model.as_deref(), Some("should-not-win"));
    }

    #[test]
    fn dotted_quoted_paths_and_missing_file_work() {
        let cfg =
            parse_codex_config("\"model\" = \"gpt-dotted\"\n[features]\n\"weird.flag\" = true\n");
        assert_eq!(cfg.model.as_deref(), Some("gpt-dotted"));
        assert_eq!(cfg.feature_flags.get("weird.flag"), Some(&true));
        let missing = tempfile::tempdir().unwrap();
        assert_eq!(
            load_codex_config(missing.path()),
            CodexConfiguredModel::default()
        );
    }
}
