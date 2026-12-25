//! Approval notice display fields for Codex: command args tokenizer and
//! fileChange diff summaries (orca `acp-simple-command-tokenizer` semantics,
//! adapted to approval display rather than fail-closed auto-approval).

use aa_contract::codex::APPROVAL_DIFF_MAX_CHARS;
use serde_json::{json, Map, Value};

const MAX_TOKENIZE_CHARS: usize = 32_768;

/// Shell-like argv tokenizer for display (`context.args`).
///
/// Handles single/double quotes, backslash escapes and `--flag="value"`.
/// Returns `(args, fully_parsed)`; when the command contains shell control
/// operators (`|`, `&&`, `;`, `$(...)`, backticks, redirections), it still
/// splits respecting simple quotes for display, but sets `fully_parsed = false`
/// so clients know `context.command` is the authoritative source.
pub fn tokenize_command_for_display(command: &str) -> (Vec<String>, bool) {
    if command.is_empty() || command.len() > MAX_TOKENIZE_CHARS {
        return (Vec::new(), false);
    }
    let chars: Vec<char> = command.chars().collect();
    let n = chars.len();
    let mut args: Vec<String> = Vec::new();
    let mut simple = true;
    let mut i = 0usize;
    while i < n {
        while i < n && (chars[i] == ' ' || chars[i] == '\t' || chars[i] == '\n') {
            i += 1;
        }
        if i >= n {
            break;
        }
        if matches!(chars[i], '|' | '&' | ';' | '>' | '<' | '(' | ')') {
            simple = false;
            let op = chars[i];
            args.push(op.to_string());
            i += 1;
            if i < n && chars[i] == op && matches!(op, '|' | '&' | '>' | '<') {
                args.last_mut().unwrap().push(op);
                i += 1;
            }
            continue;
        }
        if chars[i] == '`' || (chars[i] == '$' && chars.get(i + 1) == Some(&'(')) {
            simple = false;
        }
        let mut token = String::new();
        let mut started = false;
        while i < n {
            let ch = chars[i];
            if ch == ' ' || ch == '\t' || ch == '\n' {
                break;
            }
            if matches!(ch, '|' | '&' | ';' | '>' | '<' | '(' | ')') && !token.is_empty() {
                break;
            }
            started = true;
            match ch {
                '\'' => {
                    i += 1;
                    let mut closed = false;
                    while i < n {
                        if chars[i] == '\'' {
                            i += 1;
                            closed = true;
                            break;
                        }
                        token.push(chars[i]);
                        i += 1;
                    }
                    if !closed {
                        simple = false;
                    }
                    continue;
                }
                '"' => {
                    i += 1;
                    let mut closed = false;
                    while i < n {
                        if chars[i] == '"' {
                            i += 1;
                            closed = true;
                            break;
                        }
                        if chars[i] == '\\'
                            && i + 1 < n
                            && matches!(chars[i + 1], '"' | '\\' | '$' | '`')
                        {
                            token.push(chars[i + 1]);
                            i += 2;
                            continue;
                        }
                        if chars[i] == '$' || chars[i] == '`' {
                            simple = false;
                        }
                        token.push(chars[i]);
                        i += 1;
                    }
                    if !closed {
                        simple = false;
                    }
                    continue;
                }
                '\\' => {
                    if i + 1 < n {
                        token.push(chars[i + 1]);
                        i += 2;
                    } else {
                        simple = false;
                        i += 1;
                    }
                    continue;
                }
                '$' | '`' => simple = false,
                _ => {}
            }
            token.push(ch);
            i += 1;
        }
        if started {
            args.push(token);
        }
    }
    let simple_non_empty = simple && !args.is_empty();
    (args, simple_non_empty)
}

/// Extract display command, args and actions from Codex approval params.
/// Codex also supplies `parsedCmd` (`CommandAction[]`: read/list_files/search/
/// unknown) with `cmd` and/or `command` fields.
pub fn command_fields_from_params(params: &Value) -> (Option<String>, Vec<String>, bool, Value) {
    let raw_command = params
        .get("command")
        .or_else(|| params.get("cmd"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string);

    let parsed_actions: Vec<Value> = params
        .get("parsedCmd")
        .or_else(|| params.get("commandActions"))
        .or_else(|| params.get("actions"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|action| {
                    if let Some(obj) = action.as_object() {
                        let kind = obj.get("type").and_then(Value::as_str).unwrap_or("unknown");
                        let cmd = obj
                            .get("cmd")
                            .or_else(|| obj.get("command"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let (args, _) = tokenize_command_for_display(cmd);
                        json!({
                            "type": kind,
                            "cmd": cmd,
                            "path": obj.get("path").cloned().unwrap_or(Value::Null),
                            "args": args,
                        })
                    } else {
                        json!({"type": "unknown", "cmd": action.as_str().unwrap_or("")})
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    if let Some(command) = raw_command {
        let (args, parsed) = tokenize_command_for_display(&command);
        return (Some(command), args, parsed, Value::Array(parsed_actions));
    }

    if !parsed_actions.is_empty() {
        let mut joined = Vec::new();
        let mut all_args = Vec::new();
        for action in &parsed_actions {
            if let Some(cmd) = action
                .get("cmd")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                joined.push(cmd.to_string());
                if let Some(args) = action.get("args").and_then(Value::as_array) {
                    for a in args {
                        if let Some(s) = a.as_str() {
                            all_args.push(s.to_string());
                        }
                    }
                }
            }
        }
        let command = if joined.is_empty() {
            None
        } else {
            Some(joined.join(" && "))
        };
        let parsed_ok = !all_args.is_empty();
        return (command, all_args, parsed_ok, Value::Array(parsed_actions));
    }

    (None, Vec::new(), false, Value::Array(parsed_actions))
}

fn count_diff_lines(diff: &str) -> (i64, i64) {
    let mut additions = 0i64;
    let mut deletions = 0i64;
    for line in diff.lines() {
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if line.starts_with('+') {
            additions += 1;
        } else if line.starts_with('-') {
            deletions += 1;
        }
    }
    (additions, deletions)
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push_str("\n… [diff truncated]");
    out
}

/// Normalize Codex file changes (map or array, `unified_diff` / `diff` /
/// `patch` / `content`) into `{files, filesChanged, additions, deletions, diff}`.
pub fn summarize_file_changes(params: &Value, live_file_item: Option<&Value>) -> Option<Value> {
    // Gather candidate sources in priority order: explicit params first, then
    // the cached live `fileChange` item from `item/started` (Codex's
    // `item/fileChange/requestApproval` only carries itemId/threadId).
    let mut raw_changes: Vec<(String, String, String)> = Vec::new(); // (path, kind, diff_or_content)
    let mut explicit_diff: Option<String> = None;

    for source in [Some(params), live_file_item].into_iter().flatten() {
        let changes_val = source.get("changes").or_else(|| source.get("fileChanges"));
        if let Some(changes) = changes_val {
            collect_changes(changes, &mut raw_changes);
        }
        if let Some(diff) = source
            .get("diff")
            .or_else(|| source.get("patch"))
            .or_else(|| source.get("unifiedDiff"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            if explicit_diff.is_none() {
                explicit_diff = Some(diff.to_string());
            }
        }
        if !raw_changes.is_empty() || explicit_diff.is_some() {
            // params 优先；若 params 已给出有效 changes/diff 就不混入 live item 的不同快照。
            break;
        }
    }

    // Fallback: pull `patch` out of a cached live item's `content` envelope
    // (CodexItem::content for fileChange is `{kind:"file_change", patch, changes}`).
    if raw_changes.is_empty() && explicit_diff.is_none() {
        if let Some(content) = live_file_item.and_then(|item| item.get("content")) {
            if let Some(changes) = content.get("changes") {
                collect_changes(changes, &mut raw_changes);
            }
            if let Some(patch) = content
                .get("patch")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                explicit_diff = Some(patch.to_string());
            }
        }
    }

    if raw_changes.is_empty() && explicit_diff.is_none() {
        return None;
    }

    let mut files = Vec::new();
    let mut total_add = 0i64;
    let mut total_del = 0i64;
    let mut combined_diff = String::new();

    for (path, kind, body) in &raw_changes {
        let (add, del) = count_diff_lines(body);
        total_add += add;
        total_del += del;
        files.push(json!({
            "path": path,
            "kind": kind,
            "additions": add,
            "deletions": del,
            "diff": truncate_chars(body, 8 * 1024),
        }));
        if !combined_diff.is_empty() {
            combined_diff.push('\n');
        }
        if body.starts_with("--- ") || body.starts_with("diff --git") {
            combined_diff.push_str(body);
        } else {
            combined_diff.push_str(&format!("--- /dev/null\n+++ b/{path}\n{body}"));
        }
    }
    if !combined_diff.is_empty() {
        let body = combined_diff;
        combined_diff = truncate_chars(&body, APPROVAL_DIFF_MAX_CHARS);
    } else if let Some(diff) = &explicit_diff {
        let (add, del) = count_diff_lines(diff);
        total_add = add;
        total_del = del;
        // Try `*** Update File: path` or `diff --git a/x b/x` header for summary path.
        let guessed_path = diff
            .lines()
            .find_map(|line| {
                line.strip_prefix("*** Update File: ")
                    .or_else(|| line.strip_prefix("*** Add File: "))
                    .or_else(|| {
                        line.strip_prefix("diff --git a/")
                            .and_then(|rest| rest.split(" b/").next())
                    })
            })
            .unwrap_or("workspace files");
        files.push(json!({
            "path": guessed_path,
            "kind": "update",
            "additions": add,
            "deletions": del,
        }));
        combined_diff = truncate_chars(diff, APPROVAL_DIFF_MAX_CHARS);
    }

    Some(json!({
        "filesChanged": files.len(),
        "additions": total_add,
        "deletions": total_del,
        "files": files,
        "diff": combined_diff,
        "source": if live_file_item.is_some() && params.get("changes").is_none() { "cached_item" } else { "request" },
    }))
}

fn collect_changes(value: &Value, out: &mut Vec<(String, String, String)>) {
    match value {
        Value::Object(map) => {
            for (path, change) in map {
                if let Some(obj) = change.as_object() {
                    let kind = obj
                        .get("type")
                        .or_else(|| obj.get("kind"))
                        .or_else(|| obj.get("action"))
                        .and_then(Value::as_str)
                        .unwrap_or("update")
                        .to_string();
                    let body = obj
                        .get("unified_diff")
                        .or_else(|| obj.get("diff"))
                        .or_else(|| obj.get("patch"))
                        .or_else(|| obj.get("content"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    out.push((path.clone(), kind, body));
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                let path = obj
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let kind = obj
                    .get("kind")
                    .or_else(|| obj.get("type"))
                    .or_else(|| obj.get("action"))
                    .and_then(Value::as_str)
                    .unwrap_or("update")
                    .to_string();
                let body = obj
                    .get("unified_diff")
                    .or_else(|| obj.get("diff"))
                    .or_else(|| obj.get("patch"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                out.push((path, kind, body));
            }
        }
        _ => {}
    }
}

/// Build the display fields added to `approval_notice.context` without
/// clobbering base fields. `live_item_lookup` resolves a cached live item
/// value by native item id for fileChange summaries.
pub fn approval_display_fields(
    params: &Value,
    live_item_lookup: &dyn Fn(&str) -> Option<Value>,
) -> Map<String, Value> {
    let mut out = Map::new();
    let (command, args, parsed, actions) = command_fields_from_params(params);
    if let Some(command) = &command {
        out.insert("command".into(), json!(command));
    }
    if !args.is_empty() {
        out.insert("args".into(), json!(args));
        out.insert("commandParsed".into(), json!(parsed));
    }
    if params
        .get("parsedCmd")
        .or_else(|| params.get("actions"))
        .is_some()
    {
        out.insert("commandActions".into(), actions);
    }
    if let Some(cwd) = params
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        out.insert("cwd".into(), json!(cwd));
    }
    let item_id = params
        .get("itemId")
        .or_else(|| params.get("item_id"))
        .and_then(Value::as_str);
    let live_item = item_id.and_then(live_item_lookup);
    if let Some(summary) = summarize_file_changes(params, live_item.as_ref()) {
        if let Some(diff) = summary
            .get("diff")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            out.insert("diff".into(), json!(diff));
        }
        if let Some(changes) = summary.get("files").filter(|v| v.is_array()) {
            out.insert("changes".into(), changes.clone());
        }
        let mut summary_clean = summary.clone();
        if let Some(obj) = summary_clean.as_object_mut() {
            obj.remove("diff");
            obj.insert("message".into(), json!(diff_summary_line(&summary)));
        }
        out.insert("diffSummary".into(), summary_clean);
    }
    out
}

fn diff_summary_line(summary: &Value) -> String {
    format!(
        "{} 个文件变更 (+{}/-{})",
        summary["filesChanged"].as_i64().unwrap_or(0),
        summary["additions"].as_i64().unwrap_or(0),
        summary["deletions"].as_i64().unwrap_or(0)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_commands_tokenize_quotes_and_flags() {
        let (args, ok) = tokenize_command_for_display("ls -la \"my dir\" 'single quoted'");
        assert_eq!(args, vec!["ls", "-la", "my dir", "single quoted"]);
        assert!(ok);

        let (args, ok) =
            tokenize_command_for_display("cargo test --package aa-connector -- --nocapture");
        assert_eq!(args[0], "cargo");
        assert_eq!(args[1], "test");
        assert_eq!(args[2], "--package");
        assert_eq!(args[3], "aa-connector");
        assert!(ok);

        let (args, ok) = tokenize_command_for_display(r#"rg --glob="*.rs" pattern"#);
        assert_eq!(args, vec!["rg", "--glob=*.rs", "pattern"]);
        assert!(ok);
    }

    #[test]
    fn compound_shell_commands_keep_raw_command_and_mark_partial_parse() {
        let (args, ok) = tokenize_command_for_display("echo hello && rm -rf /tmp/x | tee /tmp/log");
        assert!(!ok);
        assert!(args.contains(&"echo".to_string()));
        assert!(args.contains(&"hello".to_string()));
        assert!(args.contains(&"&&".to_string()));
        assert!(args.contains(&"rm".to_string()));
    }

    #[test]
    fn file_change_summary_pulls_cached_item_diff_when_params_only_have_item_id() {
        let live = json!({
            "id": "fc_1",
            "type": "fileChange",
            "changes": [
                {"path": "src/a.rs", "kind": "update", "patch": "@@ -1 +1,2 @@\n-old\n+new\n+added\n"},
                {"path": "src/b.rs", "kind": "add", "patch": "@@ -0,0 +1 @@\n+hello\n"}
            ]
        });
        let params = json!({"itemId": "fc_1", "threadId": "t1", "turnId": "turn1"});
        let fields = approval_display_fields(&params, &|id| (id == "fc_1").then(|| live.clone()));
        assert_eq!(fields["diffSummary"]["filesChanged"], json!(2));
        assert_eq!(fields["diffSummary"]["additions"], json!(3));
        assert_eq!(fields["diffSummary"]["deletions"], json!(1));
        assert!(fields["diff"].as_str().unwrap().contains("+added"));
        assert_eq!(fields["changes"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn codex_command_actions_supply_args_when_command_absent() {
        let params = json!({
            "actions": [
                {"type": "read", "cmd": "cat README.md", "path": "README.md"},
                {"type": "list_files", "cmd": "ls src"}
            ]
        });
        let fields = approval_display_fields(&params, &|_| None);
        assert_eq!(fields["command"], json!("cat README.md && ls src"));
        assert_eq!(fields["args"], json!(["cat", "README.md", "ls", "src"]));
        assert_eq!(fields["commandActions"].as_array().unwrap().len(), 2);
    }
}
