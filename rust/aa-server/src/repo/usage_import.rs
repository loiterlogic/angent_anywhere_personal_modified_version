//! Historical model-usage snapshot import (`POST /api/v2/usage/import/{format}`).
//!
//! Mirrors `server/agent_server/services/model_usage_import.py`:
//! - `dsh-ledger`: provider/model breakdowns, session rows and day reconciliation
//! - `splitrail`: versioned cache list or bare snapshot, project path resolution
//! - `synthetic`: baseline day rows with a declared total check
//!
//! Record ids are deterministic (`origin:sha256(identity):occurrence`) using the
//! same sorted, compact, ASCII-escaped JSON identity as Python so repeated
//! imports stay idempotent across both servers.

use crate::repo::usage_ingest::UsageRecord;
use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::str::FromStr;

const LEDGER_COUNTS: [(&str, &str); 6] = [
    ("input", "inputTokens"),
    ("output", "outputTokens"),
    ("cacheRead", "cacheReadTokens"),
    ("cacheWrite", "cacheWriteTokens"),
    ("reasoning", "reasoningTokens"),
    ("calls", "calls"),
];
const SPLITRAIL_COUNTS: [(&str, &str); 9] = [
    ("inputTokens", "inputTokens"),
    ("outputTokens", "outputTokens"),
    ("cachedTokens", "cacheReadTokens"),
    ("reasoningTokens", "reasoningTokens"),
    ("messages", "replies"),
    ("toolCalls", "toolCalls"),
    ("filesRead", "fileReads"),
    ("filesEdited", "fileEdits"),
    ("terminalCommands", "shellCommands"),
];
const SYNTHETIC_COUNTS: [(&str, &str); 5] = [
    ("input", "inputTokens"),
    ("output", "outputTokens"),
    ("cached", "cacheReadTokens"),
    ("calls", "calls"),
    ("replies", "replies"),
];
const COUNT_FIELDS: [&str; 11] = [
    "inputTokens",
    "outputTokens",
    "cacheReadTokens",
    "cacheWriteTokens",
    "reasoningTokens",
    "replies",
    "calls",
    "toolCalls",
    "fileReads",
    "fileEdits",
    "shellCommands",
];
const MAX_COUNT: i64 = 1_000_000_000_000_000;

type Fields = BTreeMap<String, Value>;
type Counts = Vec<(String, i64)>;
type LedgerModel = ((String, String), Counts);
type LedgerSession<'a> = (&'a Map<String, Value>, Option<DateTime<Utc>>);

#[derive(Debug)]
pub struct ParsedImport {
    pub records: Vec<UsageRecord>,
    pub notices: Vec<String>,
}

fn object<'a>(value: Option<&'a Value>, path: &str) -> Result<&'a Map<String, Value>, String> {
    match value {
        Some(Value::Object(map)) => Ok(map),
        _ => Err(format!("{path} must be an object")),
    }
}

fn array<'a>(value: Option<&'a Value>, path: &str) -> Result<&'a Vec<Value>, String> {
    match value {
        Some(Value::Array(items)) => Ok(items),
        _ => Err(format!("{path} must be an array")),
    }
}

fn text(value: Option<&Value>, path: &str) -> Result<Option<String>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            if text.trim().is_empty() {
                Ok(None)
            } else {
                Ok(Some(text.clone()))
            }
        }
        Some(_) => Err(format!("{path} must be text")),
    }
}

fn count(value: Option<&Value>, path: &str) -> Result<Option<i64>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => {
            if number.is_i64() || number.is_u64() {
                if let Some(value) = number.as_i64() {
                    if (0..=MAX_COUNT).contains(&value) {
                        return Ok(Some(value));
                    }
                }
            }
            Err(format!(
                "{path} must be a non-negative integer no greater than 10^15"
            ))
        }
        Some(_) => Err(format!(
            "{path} must be a non-negative integer no greater than 10^15"
        )),
    }
}

fn counts_from(
    row: &Map<String, Value>,
    mapping: &[(&str, &str)],
    path: &str,
) -> Result<Counts, String> {
    let mut result = Vec::new();
    for (source, target) in mapping {
        if let Some(value) = count(row.get(*source), &format!("{path}.{source}"))? {
            result.push(((*target).to_string(), value));
        }
    }
    Ok(result)
}

/// Python `_date`: returns `None` for missing or invalid calendar keys instead
/// of raising, but still rejects non-text JSON values.
fn date_option(value: Option<&Value>, path: &str) -> Result<Option<NaiveDate>, String> {
    let Some(text) = text(value, path)? else {
        return Ok(None);
    };
    let bytes = text.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes[0..4].iter().all(u8::is_ascii_digit)
        || !bytes[5..7].iter().all(u8::is_ascii_digit)
        || !bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return Ok(None);
    }
    let Ok(year) = text[0..4].parse::<i32>() else {
        return Ok(None);
    };
    let Ok(month) = text[5..7].parse::<u32>() else {
        return Ok(None);
    };
    let Ok(day) = text[8..10].parse::<u32>() else {
        return Ok(None);
    };
    if !(2000..=2200).contains(&year) {
        return Ok(None);
    }
    let Some(date) = NaiveDate::from_ymd_opt(year, month, day) else {
        return Ok(None);
    };
    if date.format("%Y-%m-%d").to_string() == text {
        Ok(Some(date))
    } else {
        Ok(None)
    }
}

fn truncate_micros(value: DateTime<Utc>) -> DateTime<Utc> {
    let micros = value.timestamp_subsec_micros();
    let nanos = value.timestamp_subsec_nanos();
    if nanos == micros * 1000 {
        return value;
    }
    value.with_nanosecond(micros * 1000).unwrap_or(value)
}

fn parse_iso_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    let mut normalized = raw.to_string();
    let bytes = normalized.as_bytes();
    if bytes.len() > 10 && (bytes[10] == b' ' || bytes[10] == b't') {
        normalized.replace_range(10..11, "T");
    }
    if let Ok(parsed) = DateTime::parse_from_rfc3339(&normalized) {
        let local_year = parsed.year();
        let utc = parsed.with_timezone(&Utc);
        if !(2000..=2200).contains(&local_year) || !(2000..=2200).contains(&utc.year()) {
            return None;
        }
        return Some(truncate_micros(utc));
    }
    // Python `datetime.fromisoformat` also accepts offsets without a colon
    // (`+0800`, `+08`) and comma fractional separators; normalize those shapes
    // before parsing the local date-time and explicit offset separately.
    let bytes = normalized.as_bytes();
    if bytes.len() < 16 || bytes.get(10) != Some(&b'T') {
        return None;
    }
    let mut offset_start = None;
    for (index, byte) in bytes.iter().enumerate().skip(11) {
        if *byte == b'+' || *byte == b'-' {
            offset_start = Some(index);
            break;
        }
        if *byte == b'Z' || *byte == b'z' {
            offset_start = Some(index);
            break;
        }
    }
    let offset_index = offset_start?;
    let local_text = &normalized[..offset_index];
    let offset_text = &normalized[offset_index..];
    let offset_seconds = if offset_text == "Z" || offset_text == "z" {
        0i32
    } else {
        let sign = match offset_text.as_bytes()[0] {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        let body = offset_text[1..].replace(':', "");
        if !(body.len() == 2 || body.len() == 4) {
            return None;
        }
        let hours: i32 = body[0..2].parse().ok()?;
        let minutes: i32 = if body.len() == 4 {
            body[2..4].parse().ok()?
        } else {
            0
        };
        if hours > 23 || minutes > 59 {
            return None;
        }
        sign * (hours * 3600 + minutes * 60)
    };
    let local_clean = local_text.replace(',', ".");
    let naive = NaiveDateTime::parse_from_str(&local_clean, "%Y-%m-%dT%H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(&local_clean, "%Y-%m-%dT%H:%M"))
        .ok()?;
    if !(2000..=2200).contains(&naive.year()) {
        return None;
    }
    let offset = FixedOffset::east_opt(offset_seconds)?;
    let local = offset.from_local_datetime(&naive).single()?;
    let utc = local.with_timezone(&Utc);
    if !(2000..=2200).contains(&utc.year()) {
        return None;
    }
    Some(truncate_micros(utc))
}

fn timestamp(value: Option<&Value>, path: &str) -> Result<DateTime<Utc>, String> {
    let invalid =
        || format!("{path} must be a valid timestamp with a time zone or epoch milliseconds");
    match value {
        Some(Value::Number(number)) if number.is_i64() || number.is_u64() => {
            let Some(millis) = number.as_i64() else {
                return Err(invalid());
            };
            let Some(parsed) = DateTime::from_timestamp_millis(millis) else {
                return Err(invalid());
            };
            if !(2000..=2200).contains(&parsed.year()) {
                return Err(invalid());
            }
            Ok(parsed)
        }
        Some(Value::String(text)) => parse_iso_timestamp(text).ok_or_else(invalid),
        Some(Value::Object(_))
        | Some(Value::Array(_))
        | Some(Value::Bool(_))
        | None
        | Some(Value::Null) => Err(invalid()),
        Some(Value::Number(_)) => Err(invalid()),
    }
}

fn python_isoformat(value: DateTime<Utc>) -> String {
    let mut output = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        value.year(),
        value.month(),
        value.day(),
        value.hour(),
        value.minute(),
        value.second()
    );
    let micros = value.timestamp_subsec_micros();
    if micros > 0 {
        output.push_str(&format!(".{micros:06}"));
    }
    output.push_str("+00:00");
    output
}

fn day_start(day: NaiveDate, zone: Tz, path: &str) -> Result<DateTime<Utc>, String> {
    let naive = day.and_hms_opt(0, 0, 0).expect("midnight is valid");
    let local = match zone.from_local_datetime(&naive) {
        chrono::LocalResult::Single(local) => local,
        chrono::LocalResult::Ambiguous(first, _) => first,
        chrono::LocalResult::None => {
            return Err(format!("{path} does not exist in the import time zone"))
        }
    };
    let utc = local.with_timezone(&Utc);
    if utc.with_timezone(&zone).date_naive() != day {
        return Err(format!("{path} does not exist in the import time zone"));
    }
    Ok(utc)
}

fn valid_project(value: Option<&str>) -> Option<String> {
    let value = value?;
    if value.starts_with('/') || windows_absolute(value) {
        return Some(value.to_string());
    }
    None
}

fn windows_absolute(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }
    if value.starts_with("//") || value.starts_with("\\\\") {
        let mut parts = value[2..]
            .split(['/', '\\'])
            .filter(|part| !part.is_empty());
        return parts.next().is_some() && parts.next().is_some();
    }
    false
}

fn tool_from_text(value: Option<&Value>, path: &str) -> Result<String, String> {
    let name = text(value, path)?;
    let Some(name) = name else {
        return Err(format!(
            "{path} must identify Codex CLI, Antigravity CLI, DeepSeek Harness or SenseTime Raccoon"
        ));
    };
    match name.to_lowercase().as_str() {
        "codex" | "codex cli" => Ok("codex".to_string()),
        "antigravity" | "antigravity cli" => Ok("antigravity".to_string()),
        "dsh" | "deepseek harness" => Ok("dsh".to_string()),
        "raccoon" | "商汤小浣熊" => Ok("raccoon".to_string()),
        _ => Err(format!(
            "{path} must identify Codex CLI, Antigravity CLI, DeepSeek Harness or SenseTime Raccoon"
        )),
    }
}

fn json_string_ascii(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c as u32) < 0x80 => out.push(c),
            c => {
                let mut buffer = [0u16; 2];
                for unit in c.encode_utf16(&mut buffer) {
                    out.push_str(&format!("\\u{:04x}", unit));
                }
            }
        }
    }
    out.push('"');
    out
}

fn canonical_identity(identity: &Fields) -> String {
    let mut out = String::from("{");
    for (index, (key, value)) in identity.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&json_string_ascii(key));
        out.push(':');
        match value {
            Value::Null => out.push_str("null"),
            Value::Bool(true) => out.push_str("true"),
            Value::Bool(false) => out.push_str("false"),
            Value::String(text) => out.push_str(&json_string_ascii(text)),
            Value::Number(number) => out.push_str(&number.to_string()),
            _ => out.push_str("null"),
        }
    }
    out.push('}');
    out
}

struct ImportCollector {
    records: Vec<UsageRecord>,
    notices: Vec<String>,
    occurrences: HashMap<String, usize>,
}

impl ImportCollector {
    fn new() -> Self {
        Self {
            records: Vec::new(),
            notices: Vec::new(),
            occurrences: HashMap::new(),
        }
    }

    fn emit(
        &mut self,
        path: &str,
        day: Option<NaiveDate>,
        at: DateTime<Utc>,
        mut fields: Fields,
        counts: Counts,
    ) -> Result<(), String> {
        if counts.is_empty() {
            return Err(format!("{path} has no usage counts"));
        }
        for (name, value) in &counts {
            fields.insert(name.clone(), Value::Number(Number::from(*value)));
        }
        let origin = fields
            .get("origin")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let tool = fields
            .get("tool")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let precision = fields
            .get("precision")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        for (field, max) in [
            ("model", 256usize),
            ("sessionId", 256),
            ("turnId", 256),
            ("channel", 256),
            ("group", 256),
            ("project", 4096),
        ] {
            if let Some(Value::String(text)) = fields.get(field) {
                let length = text.chars().count();
                let valid = (1..=max).contains(&length)
                    && !text.chars().any(|character| {
                        let code = character as u32;
                        code <= 0x1f || code == 0x7f
                    });
                if !valid {
                    return Err(format!("{path} has an invalid {field}"));
                }
            }
        }
        if !matches!(
            origin.as_str(),
            "native" | "ledger" | "splitrail" | "synthetic"
        ) || !matches!(tool.as_str(), "codex" | "antigravity" | "dsh" | "raccoon")
            || !matches!(precision.as_str(), "call" | "bucket" | "day")
        {
            return Err(format!("{path} has an invalid usage fact"));
        }
        if !(2000..=2200).contains(&at.year()) {
            return Err(format!("{path} has an invalid at"));
        }
        let mut identity = fields.clone();
        let at_text = match day {
            Some(day) => day.format("%Y-%m-%d").to_string(),
            None => python_isoformat(at),
        };
        identity.insert("at".to_string(), Value::String(at_text));
        let encoded = canonical_identity(&identity);
        let mut hasher = Sha256::new();
        hasher.update(encoded.as_bytes());
        let digest = hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let occurrence = self.occurrences.entry(digest.clone()).or_insert(0);
        *occurrence += 1;
        let record_id = format!("{origin}:{digest}:{occurrence}");

        let optional = |name: &str| match fields.get(name) {
            Some(Value::String(text)) => Some(text.clone()),
            _ => None,
        };
        let mut values = [None; 11];
        for (index, field) in COUNT_FIELDS.iter().enumerate() {
            if let Some(value) = fields.get(*field).and_then(Value::as_i64) {
                values[index] = Some(value);
            }
        }
        self.records.push(UsageRecord {
            id: record_id,
            tool,
            origin,
            at,
            precision,
            model: optional("model"),
            project: optional("project"),
            session_id: optional("sessionId"),
            turn_id: optional("turnId"),
            channel: optional("channel"),
            group_key: optional("group"),
            counts: values,
            credits: None,
        });
        Ok(())
    }
}

fn put(fields: &mut Fields, key: &str, value: Option<String>) {
    fields.insert(
        key.to_string(),
        match value {
            Some(text) => Value::String(text),
            None => Value::Null,
        },
    );
}

fn update_counter(counter: &mut HashMap<String, i64>, counts: &Counts) {
    for (name, value) in counts {
        *counter.entry(name.clone()).or_insert(0) += *value;
    }
}

fn merge_counter(counter: &mut HashMap<String, i64>, other: &HashMap<String, i64>) {
    for (name, value) in other {
        *counter.entry(name.clone()).or_insert(0) += *value;
    }
}

fn residual(
    total: &Counts,
    attributed: &HashMap<String, i64>,
    path: &str,
) -> Result<Counts, String> {
    let mut remaining = Vec::new();
    for (name, value) in total {
        match attributed.get(name) {
            None => remaining.push((name.clone(), *value)),
            Some(attributed_value) => {
                if *value < *attributed_value {
                    return Err(format!(
                        "{path} total for {name} is smaller than its breakdown"
                    ));
                }
                if *value > *attributed_value {
                    remaining.push((name.clone(), *value - *attributed_value));
                }
            }
        }
    }
    Ok(remaining)
}

fn ledger_models(row: &Map<String, Value>, path: &str) -> Result<Vec<LedgerModel>, String> {
    let Some(provider_models_value) = row.get("byProviderModel") else {
        return Ok(Vec::new());
    };
    let provider_models = object(
        Some(provider_models_value),
        &format!("{path}.byProviderModel"),
    )?;
    let mut models: Vec<((String, String), Counts)> = Vec::new();
    for (index, (key, value)) in provider_models.iter().enumerate() {
        let item = format!("{path}.byProviderModel[{index}]");
        let Some((channel, model)) = key.split_once(':') else {
            return Err(format!("{item} needs a channel:model key"));
        };
        if channel.trim().is_empty() || model.trim().is_empty() {
            return Err(format!("{item} needs a channel:model key"));
        }
        let entry = object(Some(value), &item)?;
        let counts = counts_from(entry, &LEDGER_COUNTS, &item)?;
        if counts.is_empty() {
            return Err(format!("{item} has no usage counts"));
        }
        let key = (channel.to_string(), model.to_string());
        if let Some(existing) = models
            .iter_mut()
            .find(|(existing_key, _)| *existing_key == key)
        {
            existing.1 = counts;
        } else {
            models.push((key, counts));
        }
    }
    Ok(models)
}

fn ledger_date(
    key: &str,
    day: &Map<String, Value>,
    timestamps: &[Option<DateTime<Utc>>],
    zone: Tz,
    path: &str,
    notices: &mut Vec<String>,
) -> Result<NaiveDate, String> {
    let keyed = date_option(Some(&Value::String(key.to_string())), path)?;
    let declared = date_option(day.get("date"), &format!("{path}.date"))?;
    if let Some(keyed) = keyed {
        if let Some(declared) = declared {
            if declared != keyed {
                return Err(format!("{path}.date disagrees with its day key"));
            }
        }
        return Ok(keyed);
    }
    let mut source_days: HashSet<NaiveDate> = timestamps
        .iter()
        .flatten()
        .map(|stamp| stamp.with_timezone(&zone).date_naive())
        .collect();
    if day.get("at").is_some_and(|value| !value.is_null()) {
        let at = timestamp(day.get("at"), &format!("{path}.at"))?;
        source_days.insert(at.with_timezone(&zone).date_naive());
    }
    if let Some(declared) = declared {
        source_days.insert(declared);
    }
    if source_days.len() != 1 {
        return Err(format!(
            "{path} has an invalid date and no unambiguous local date"
        ));
    }
    let recovered = source_days.into_iter().next().expect("one date");
    let bytes = key.as_bytes();
    let date_key = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit);
    let label = if date_key {
        format!(" {key}")
    } else {
        String::new()
    };
    notices.push(format!(
        "{path} recovered invalid day key{label} as {}",
        recovered.format("%Y-%m-%d")
    ));
    Ok(recovered)
}

fn parse_ledger(collector: &mut ImportCollector, document: &Value, zone: Tz) -> Result<(), String> {
    let doc = object(Some(document), "ledger")?;
    let days = object(doc.get("days"), "ledger.days")?;
    let mut seen: HashSet<NaiveDate> = HashSet::new();
    for (index, (key, value)) in days.iter().enumerate() {
        let path = format!("ledger.days[{index}]");
        let day = object(Some(value), &path)?;
        let sessions_value = match day.get("sessions") {
            None => &Value::Array(Vec::new()),
            Some(value) => value,
        };
        let raw_sessions = array(Some(sessions_value), &format!("{path}.sessions"))?;
        let mut sessions: Vec<LedgerSession<'_>> = Vec::new();
        for (session_index, session_value) in raw_sessions.iter().enumerate() {
            let item = format!("{path}.sessions[{session_index}]");
            let session = object(Some(session_value), &item)?;
            let stamp = if session.get("at").is_some_and(|value| !value.is_null()) {
                Some(timestamp(session.get("at"), &format!("{item}.at"))?)
            } else {
                None
            };
            sessions.push((session, stamp));
        }
        let stamps: Vec<Option<DateTime<Utc>>> = sessions.iter().map(|(_, stamp)| *stamp).collect();
        let date_key = ledger_date(key, day, &stamps, zone, &path, &mut collector.notices)?;
        if !seen.insert(date_key) {
            return Err(format!("{path} resolves to a duplicate ledger day"));
        }
        let midnight = day_start(date_key, zone, &path)?;
        let mut session_models: HashMap<(String, String), HashMap<String, i64>> = HashMap::new();
        let mut session_remainder: HashMap<String, i64> = HashMap::new();
        let mut daily_attributed: HashMap<String, i64> = HashMap::new();
        let mut session_ids: HashSet<String> = HashSet::new();
        for (session_index, (session, stamp)) in sessions.iter().enumerate() {
            let item = format!("{path}.sessions[{session_index}]");
            let session_id = text(session.get("id"), &format!("{item}.id"))?;
            if let Some(session_id) = &session_id {
                if !session_ids.insert(session_id.clone()) {
                    return Err(format!("{item} repeats a session in the same ledger day"));
                }
            }
            let at = match stamp {
                Some(stamp) if stamp.with_timezone(&zone).date_naive() == date_key => *stamp,
                _ => midnight,
            };
            let mut base: Fields = BTreeMap::new();
            base.insert("origin".into(), Value::String("ledger".into()));
            base.insert("tool".into(), Value::String("dsh".into()));
            base.insert("precision".into(), Value::String("day".into()));
            put(&mut base, "sessionId", session_id);
            put(
                &mut base,
                "project",
                valid_project(text(session.get("project"), &format!("{item}.project"))?.as_deref()),
            );
            let mut per_session: HashMap<String, i64> = HashMap::new();
            for ((channel, model), counts) in ledger_models(session, &item)? {
                let mut emit_fields = base.clone();
                emit_fields.insert("channel".into(), Value::String(channel.clone()));
                emit_fields.insert("model".into(), Value::String(model.clone()));
                collector.emit(&item, Some(date_key), at, emit_fields, counts.clone())?;
                let model_counts = session_models.entry((channel, model)).or_default();
                update_counter(model_counts, &counts);
                update_counter(&mut per_session, &counts);
            }
            let total = counts_from(session, &LEDGER_COUNTS, &item)?;
            let unknown_model = residual(&total, &per_session, &item)?;
            if !unknown_model.is_empty() {
                collector.emit(&item, Some(date_key), at, base, unknown_model.clone())?;
                update_counter(&mut session_remainder, &unknown_model);
            }
            merge_counter(&mut daily_attributed, &per_session);
            update_counter(&mut daily_attributed, &unknown_model);
        }
        let mut day_base: Fields = BTreeMap::new();
        day_base.insert("origin".into(), Value::String("ledger".into()));
        day_base.insert("tool".into(), Value::String("dsh".into()));
        day_base.insert("precision".into(), Value::String("day".into()));
        let mut day_model_remainder: HashMap<String, i64> = HashMap::new();
        for ((channel, model), counts) in ledger_models(day, &path)? {
            let attributed = session_models
                .get(&(channel.clone(), model.clone()))
                .cloned()
                .unwrap_or_default();
            let remaining = residual(&counts, &attributed, &format!("{path}.byProviderModel"))?;
            if !remaining.is_empty() {
                let mut emit_fields = day_base.clone();
                emit_fields.insert("channel".into(), Value::String(channel));
                emit_fields.insert("model".into(), Value::String(model));
                collector.emit(
                    &path,
                    Some(date_key),
                    midnight,
                    emit_fields,
                    remaining.clone(),
                )?;
                update_counter(&mut daily_attributed, &remaining);
                update_counter(&mut day_model_remainder, &remaining);
            }
        }
        let declared = counts_from(day, &LEDGER_COUNTS, &path)?;
        let declared_names: HashSet<&str> =
            declared.iter().map(|(name, _)| name.as_str()).collect();
        for (name, value) in &day_model_remainder {
            if *value != 0
                && session_remainder.get(name).copied().unwrap_or(0) != 0
                && !declared_names.contains(name.as_str())
            {
                return Err(format!(
                    "{path} cannot reconcile unmodelled sessions without day totals"
                ));
            }
        }
        let unknown = residual(&declared, &daily_attributed, &path)?;
        if !unknown.is_empty() {
            collector.emit(&path, Some(date_key), midnight, day_base, unknown.clone())?;
        }
        if day_model_remainder.values().any(|value| *value != 0)
            || unknown.iter().any(|(_, value)| *value != 0)
        {
            collector.notices.push(format!(
                "{path} on {} includes usage without a session",
                date_key.format("%Y-%m-%d")
            ));
        }
    }
    Ok(())
}

fn splitrail_projects(
    snapshot: &Map<String, Value>,
) -> Result<HashMap<String, Option<String>>, String> {
    let projects_value = match snapshot.get("projects") {
        None => &Value::Array(Vec::new()),
        Some(value) => value,
    };
    let projects_array = array(Some(projects_value), "splitrail.projects")?;
    let mut projects: HashMap<String, Option<String>> = HashMap::new();
    for (index, value) in projects_array.iter().enumerate() {
        let path = format!("splitrail.projects[{index}]");
        let project = object(Some(value), &path)?;
        let key = text(project.get("id"), &format!("{path}.id"))?;
        let Some(key) = key else {
            return Err(format!("{path}.id is required"));
        };
        let paths = array(project.get("paths"), &format!("{path}.paths"))?;
        let mut candidates: HashSet<String> = HashSet::new();
        for item in paths {
            let name = text(Some(item), &format!("{path}.paths"))?;
            if let Some(name) = valid_project(name.as_deref()) {
                candidates.insert(name);
            }
        }
        let resolved = valid_project(Some(&key)).or_else(|| {
            if candidates.len() == 1 {
                candidates.into_iter().next()
            } else {
                None
            }
        });
        if let Some(existing) = projects.get(&key) {
            if *existing != resolved {
                return Err(format!("{path} has a conflicting project mapping"));
            }
        }
        projects.insert(key, resolved);
    }
    Ok(projects)
}

fn parse_splitrail(
    collector: &mut ImportCollector,
    document: &Value,
    default_zone: Tz,
) -> Result<(), String> {
    let mut zone = default_zone;
    let snapshot_value;
    if let Value::Array(items) = document {
        if items.len() != 3 || text(items.first(), "splitrail version")?.is_none() {
            return Err("splitrail cache must contain version, time zone and snapshot".into());
        }
        let name = text(items.get(1), "splitrail time zone")?;
        zone = name
            .as_deref()
            .and_then(|name| Tz::from_str(name).ok())
            .ok_or_else(|| "splitrail cache time zone must be an IANA name".to_string())?;
        snapshot_value = &items[2];
    } else {
        snapshot_value = document;
    }
    let snapshot = object(Some(snapshot_value), "splitrail snapshot")?;
    let projects = splitrail_projects(snapshot)?;
    let rows = array(snapshot.get("rows"), "splitrail.rows")?;
    let mut bad_dates = 0usize;
    let mut combined_cache = false;
    for (index, value) in rows.iter().enumerate() {
        let path = format!("splitrail.rows[{index}]");
        let row = object(Some(value), &path)?;
        let tool = tool_from_text(row.get("tool"), &format!("{path}.tool"))?;
        let stamp = timestamp(row.get("timestamp"), &format!("{path}.timestamp"))?;
        let local_date = stamp.with_timezone(&zone).date_naive();
        let declared = date_option(row.get("date"), &format!("{path}.date"))?;
        if declared != Some(local_date) {
            bad_dates += 1;
        }
        if let Some(hour) = row.get("hour") {
            if !hour.is_null() {
                let valid = hour
                    .as_i64()
                    .filter(|hour| (0..24).contains(hour))
                    .is_some();
                if !valid {
                    return Err(format!("{path}.hour must be an integer from 0 to 23"));
                }
            }
        }
        let mut counts = counts_from(row, &SPLITRAIL_COUNTS, &path)?;
        if let Some(added) = count(row.get("filesAdded"), &format!("{path}.filesAdded"))? {
            if let Some((_, file_edits)) = counts.iter_mut().find(|(name, _)| name == "fileEdits") {
                *file_edits += added;
            } else {
                counts.push(("fileEdits".to_string(), added));
            }
        }
        let cache_read = counts
            .iter()
            .find(|(name, _)| name == "cacheReadTokens")
            .map(|(_, value)| *value)
            .unwrap_or(0);
        if cache_read != 0 {
            combined_cache = true;
        }
        if tool == "antigravity" && cache_read == 0 {
            counts.retain(|(name, _)| name != "cacheReadTokens");
        }
        let project_value = text(row.get("project"), &format!("{path}.project"))?;
        let resolved_project = match project_value.as_deref() {
            Some(project) => match projects.get(project) {
                Some(mapped) => mapped.clone(),
                None => valid_project(Some(project)),
            },
            None => valid_project(None),
        };
        let model_value = text(row.get("model"), &format!("{path}.model"))?;
        let model = model_value.filter(|value| value != "Unknown model");
        let session_id = text(row.get("session"), &format!("{path}.session"))?;
        let mut fields: Fields = BTreeMap::new();
        fields.insert("origin".into(), Value::String("splitrail".into()));
        fields.insert("tool".into(), Value::String(tool));
        fields.insert("precision".into(), Value::String("bucket".into()));
        put(&mut fields, "project", resolved_project);
        put(&mut fields, "model", model);
        put(&mut fields, "sessionId", session_id);
        collector.emit(&path, None, stamp, fields, counts)?;
    }
    if bad_dates > 0 {
        collector.notices.push(format!(
            "Splitrail used epoch timestamps for {bad_dates} rows with missing or inconsistent dates"
        ));
    }
    if combined_cache {
        collector.notices.push(
            "Splitrail reports cached tokens together, so the combined counts are in cacheReadTokens"
                .into(),
        );
    }
    Ok(())
}

fn parse_synthetic(
    collector: &mut ImportCollector,
    document: &Value,
    zone: Tz,
) -> Result<(), String> {
    let doc = object(Some(document), "synthetic")?;
    if let Some(schema) = doc.get("schema") {
        if schema.as_str() != Some("agentary/usage-baseline/v1") {
            return Err("synthetic.schema is not a supported usage baseline".into());
        }
    }
    let days = array(doc.get("days"), "synthetic.days")?;
    let mut seen: HashSet<NaiveDate> = HashSet::new();
    let mut totals: HashMap<String, i64> = HashMap::new();
    for (index, value) in days.iter().enumerate() {
        let path = format!("synthetic.days[{index}]");
        let day = object(Some(value), &path)?;
        let date_key = date_option(day.get("date"), &format!("{path}.date"))?
            .ok_or_else(|| format!("{path}.date must be a valid calendar date"))?;
        if !seen.insert(date_key) {
            return Err(format!("{path} repeats a synthetic day"));
        }
        let midnight = day_start(date_key, zone, &path)?;
        let rows = array(day.get("rows"), &format!("{path}.rows"))?;
        for (row_index, value) in rows.iter().enumerate() {
            let item = format!("{path}.rows[{row_index}]");
            let row = object(Some(value), &item)?;
            if row.contains_key("date") {
                let row_date = date_option(row.get("date"), &format!("{item}.date"))?;
                if row_date != Some(date_key) {
                    return Err(format!("{item}.date disagrees with its synthetic day"));
                }
            }
            let counts = counts_from(row, &SYNTHETIC_COUNTS, &item)?;
            let model = text(row.get("model"), &format!("{item}.model"))?;
            let mut fields: Fields = BTreeMap::new();
            fields.insert("origin".into(), Value::String("synthetic".into()));
            fields.insert("tool".into(), Value::String("dsh".into()));
            fields.insert("precision".into(), Value::String("day".into()));
            put(&mut fields, "model", model);
            collector.emit(&item, Some(date_key), midnight, fields, counts.clone())?;
            update_counter(&mut totals, &counts);
        }
    }
    if let Some(declared) = count(doc.get("totalTokens"), "synthetic.totalTokens")? {
        let total: i64 = ["inputTokens", "outputTokens", "cacheReadTokens"]
            .iter()
            .map(|name| totals.get(*name).copied().unwrap_or(0))
            .sum();
        if declared != total {
            return Err("synthetic.totalTokens disagrees with the sum of daily rows".into());
        }
    }
    Ok(())
}

pub fn parse_import(format: &str, document: &Value, zone: Tz) -> Result<ParsedImport, String> {
    let mut collector = ImportCollector::new();
    match format {
        "dsh-ledger" => parse_ledger(&mut collector, document, zone)?,
        "splitrail" => parse_splitrail(&mut collector, document, zone)?,
        "synthetic" => parse_synthetic(&mut collector, document, zone)?,
        _ => return Err("unsupported usage import format".into()),
    }
    Ok(ParsedImport {
        records: collector.records,
        notices: collector.notices,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SESSION_ID: &str = "fixture-dsh-session";
    const SESSION_HASH: &str = "09d0dd884322049556286aa171dfa6fd196d070934c0d9b7eb548c771e3bf8e6";
    const LEDGER_DAY_KEY: &str = "2079-95-20";

    fn shanghai() -> Tz {
        Tz::from_str("Asia/Shanghai").unwrap()
    }

    fn synthetic() -> Value {
        json!({
            "schema": "agentary/usage-baseline/v1",
            "totalTokens": 46,
            "days": [{
                "date": "2026-02-03",
                "rows": [
                    {"model": "example-a", "input": 20, "output": 4, "cached": 12, "calls": 3},
                    {"model": "example-b", "input": 8, "output": 2, "cached": 0, "calls": 1}
                ]
            }]
        })
    }

    fn splitrail() -> Value {
        json!([
            "3.13.1",
            "Asia/Shanghai",
            {
                "projects": [{"id": "example", "paths": ["relative", "/work/example"]}],
                "rows": [{
                    "tool": "DeepSeek Harness",
                    "timestamp": 1770051600000i64,
                    "date": "2026-02-03",
                    "hour": 1,
                    "session": format!("DeepSeek Harness:{SESSION_HASH}"),
                    "model": "example-a",
                    "project": "example",
                    "inputTokens": 20,
                    "outputTokens": 8,
                    "cachedTokens": 7,
                    "reasoningTokens": 2,
                    "messages": 3,
                    "toolCalls": 4,
                    "filesRead": 5,
                    "filesEdited": 6,
                    "filesAdded": 2,
                    "terminalCommands": 1,
                    "cost": 99
                }]
            }
        ])
    }

    fn ledger() -> Value {
        json!({
            "days": {
                LEDGER_DAY_KEY: {
                    "date": LEDGER_DAY_KEY,
                    "at": "2026-12-10T01:15:00Z",
                    "input": 31,
                    "output": 12,
                    "cacheRead": 8,
                    "cacheWrite": 4,
                    "reasoning": 2,
                    "calls": 5,
                    "cost": 99,
                    "byProviderModel": {
                        "example-route:example-a": {
                            "input": 27, "output": 10, "cacheRead": 8,
                            "cacheWrite": 4, "reasoning": 2, "calls": 4
                        }
                    },
                    "sessions": [{
                        "id": SESSION_ID,
                        "at": "2026-12-10T01:15:00Z",
                        "project": "/work/example",
                        "input": 20, "output": 8, "cacheRead": 7,
                        "cacheWrite": 0, "reasoning": 2, "calls": 3,
                        "byProviderModel": {
                            "example-route:example-a": {
                                "input": 20, "output": 8, "cacheRead": 7,
                                "cacheWrite": 0, "reasoning": 2, "calls": 3
                            }
                        }
                    }]
                }
            }
        })
    }

    #[test]
    fn synthetic_uses_local_day_and_matches_python_ids() {
        let parsed = parse_import("synthetic", &synthetic(), shanghai()).unwrap();
        assert!(parsed.notices.is_empty());
        assert_eq!(parsed.records.len(), 2);
        let first = &parsed.records[0];
        assert_eq!(
            first.id,
            "synthetic:3f97c3fcc30f7f98e9b5bc482ceea641a41ab42271a310824ac05fb3a8d47039:1"
        );
        assert_eq!(first.origin, "synthetic");
        assert_eq!(first.tool, "dsh");
        assert_eq!(first.precision, "day");
        assert_eq!(python_isoformat(first.at), "2026-02-02T16:00:00+00:00");
        assert_eq!(first.model.as_deref(), Some("example-a"));
        assert_eq!(first.counts[0], Some(20));
        assert_eq!(first.counts[1], Some(4));
        assert_eq!(first.counts[2], Some(12));
        assert_eq!(first.counts[6], Some(3));
        assert_eq!(first.counts[3], None);
        assert_eq!(
            parsed.records[1].id,
            "synthetic:d5e1e9ab61bbbfe9550f7ba6914d4a6a7e67d9cf4d058c2f1bb0480a4415c0e6:1"
        );
    }

    #[test]
    fn splitrail_maps_counts_projects_and_epoch() {
        let parsed = parse_import("splitrail", &splitrail(), shanghai()).unwrap();
        assert_eq!(parsed.notices.len(), 1);
        assert!(parsed.notices[0].contains("cached tokens together"));
        let fact = &parsed.records[0];
        assert_eq!(
            fact.id,
            "splitrail:c50b01270b2ca73d00101f66b677b1a60e98b4be26a8c137a7bcaafd2c7e5d54:1"
        );
        assert_eq!(python_isoformat(fact.at), "2026-02-02T17:00:00+00:00");
        assert_eq!(fact.tool, "dsh");
        assert_eq!(fact.origin, "splitrail");
        assert_eq!(fact.precision, "bucket");
        assert_eq!(fact.project.as_deref(), Some("/work/example"));
        assert_eq!(
            fact.session_id.as_deref(),
            Some(
                "DeepSeek Harness:09d0dd884322049556286aa171dfa6fd196d070934c0d9b7eb548c771e3bf8e6"
            )
        );
        assert_eq!(fact.counts[0], Some(20));
        assert_eq!(fact.counts[1], Some(8));
        assert_eq!(fact.counts[2], Some(7));
        assert_eq!(fact.counts[3], None);
        assert_eq!(fact.counts[4], Some(2));
        assert_eq!(fact.counts[5], Some(3));
        assert_eq!(fact.counts[7], Some(4));
        assert_eq!(fact.counts[8], Some(5));
        assert_eq!(fact.counts[9], Some(8));
        assert_eq!(fact.counts[10], Some(1));
    }

    #[test]
    fn ledger_recovers_day_and_reconciles_remainders() {
        let parsed = parse_import("dsh-ledger", &ledger(), shanghai()).unwrap();
        assert_eq!(parsed.notices.len(), 2);
        assert!(parsed.notices[0].contains("recovered invalid day key 2079-95-20 as 2026-12-10"));
        assert!(parsed.notices[1].contains("includes usage without a session"));
        assert_eq!(parsed.records.len(), 3);
        assert_eq!(
            parsed.records[0].id,
            "ledger:40c4f15a5a90fc2ff13ec76a29bfd7592c215eb61a9687c0fd95816d0d9b723c:1"
        );
        assert_eq!(
            parsed.records[1].id,
            "ledger:0df8132e11e33bf0527527241c7026e3e7b444cb005ec063bee8fa56153305a6:1"
        );
        assert_eq!(
            parsed.records[2].id,
            "ledger:e394e05e56fae09b3e87eded6e7d91abc12b705540c752e12c40ec39384599f2:1"
        );
        let session = &parsed.records[0];
        assert_eq!(session.session_id.as_deref(), Some(SESSION_ID));
        assert_eq!(session.project.as_deref(), Some("/work/example"));
        assert_eq!(session.channel.as_deref(), Some("example-route"));
        assert_eq!(session.counts[3], Some(0));
        let remainder = &parsed.records[1];
        assert_eq!(python_isoformat(remainder.at), "2026-12-09T16:00:00+00:00");
        assert_eq!(remainder.counts[0], Some(7));
        assert_eq!(remainder.counts[3], Some(4));
        assert_eq!(remainder.counts[2], Some(1));
        let day = &parsed.records[2];
        assert_eq!(day.counts[0], Some(4));
        assert_eq!(day.counts[1], Some(2));
        assert_eq!(day.counts[6], Some(1));
        assert_eq!(day.model, None);
        assert_eq!(day.channel, None);
    }

    #[test]
    fn repeated_imports_have_stable_ids_and_reject_bad_counts() {
        let document = splitrail();
        let first = parse_import("splitrail", &document, shanghai()).unwrap();
        let second = parse_import("splitrail", &document, shanghai()).unwrap();
        assert_eq!(
            first
                .records
                .iter()
                .map(|record| record.id.clone())
                .collect::<Vec<_>>(),
            second
                .records
                .iter()
                .map(|record| record.id.clone())
                .collect::<Vec<_>>()
        );
        let mut broken = splitrail();
        broken[2]["rows"][0]["inputTokens"] = json!(-1);
        let error = parse_import("splitrail", &broken, shanghai()).unwrap_err();
        assert_eq!(
            error,
            "splitrail.rows[0].inputTokens must be a non-negative integer no greater than 10^15"
        );
        let mut mismatch = synthetic();
        mismatch["totalTokens"] = json!(47);
        assert_eq!(
            parse_import("synthetic", &mismatch, shanghai()).unwrap_err(),
            "synthetic.totalTokens disagrees with the sum of daily rows"
        );
    }

    #[test]
    fn ledger_rejects_totals_smaller_than_breakdown() {
        let mut document = ledger();
        document["days"][LEDGER_DAY_KEY]["input"] = json!(26);
        let error = parse_import("dsh-ledger", &document, shanghai()).unwrap_err();
        assert!(error.contains("total for inputTokens is smaller than its breakdown"));
    }

    #[test]
    fn timestamp_parser_matches_python_shapes() {
        let utc = parse_iso_timestamp("2026-12-10T01:15:00Z").unwrap();
        assert_eq!(python_isoformat(utc), "2026-12-10T01:15:00+00:00");
        let space = parse_iso_timestamp("2026-12-10 09:15:00+08:00").unwrap();
        assert_eq!(space, utc);
        let no_colon = parse_iso_timestamp("2026-12-10T01:15:00.1234567+0000").unwrap();
        assert_eq!(
            python_isoformat(no_colon),
            "2026-12-10T01:15:00.123456+00:00"
        );
        assert!(parse_iso_timestamp("2026-12-10T01:15:00").is_none());
    }
}
