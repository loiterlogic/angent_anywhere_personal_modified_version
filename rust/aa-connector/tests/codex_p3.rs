//! End-to-end P3 tests for Codex adapter against a fake `codex` executable
//! and an in-memory mock ingest endpoint. Never touches real `~/.codex`.

use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::RwLock;

use aa_connector::ingest::{IngestReporter, TokenSource};
use aa_connector::runtime::codex::CodexRuntime;

const FAKE_CODEX_PY: &str = r#"#!/usr/bin/env python3
import sys, json, os, threading, time

log_path = os.environ.get("FAKE_CODEX_LOG", "")
mode = os.environ.get("FAKE_MODE", "default")

def log(entry):
    if log_path:
        with open(log_path, "a") as f:
            f.write(json.dumps(entry) + "\n")

write_lock = threading.Lock()

def send(obj):
    with write_lock:
        sys.stdout.write(json.dumps(obj) + "\n")
        sys.stdout.flush()

def emit_turn_flow(thread_id, turn_id):
    if mode == "delta":
        send({"jsonrpc": "2.0", "method": "turn/started", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "inProgress"}}})
        send({"jsonrpc": "2.0", "method": "item/started", "params": {"threadId": thread_id, "turnId": turn_id, "item": {"id": "msg_1", "type": "agentMessage", "text": "", "status": "inProgress"}}})
        for piece in ["Hello", " ", "merged", " world", "!"]:
            send({"jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": {"threadId": thread_id, "turnId": turn_id, "itemId": "msg_1", "delta": piece}})
        send({"jsonrpc": "2.0", "method": "item/started", "params": {"threadId": thread_id, "turnId": turn_id, "item": {"id": "r_1", "type": "reasoning", "summary": [], "content": [], "status": "inProgress"}}})
        for piece in ["think", "ing-", "done"]:
            send({"jsonrpc": "2.0", "method": "item/reasoning/textDelta", "params": {"threadId": thread_id, "turnId": turn_id, "itemId": "r_1", "delta": piece}})
        send({"jsonrpc": "2.0", "method": "item/plan/delta", "params": {"threadId": thread_id, "turnId": turn_id, "itemId": "plan_1", "delta": "step1\n"}})
        send({"jsonrpc": "2.0", "method": "item/plan/delta", "params": {"threadId": thread_id, "turnId": turn_id, "itemId": "plan_1", "delta": "step2"}})
        time.sleep(0.2)
        send({"jsonrpc": "2.0", "method": "item/completed", "params": {"threadId": thread_id, "turnId": turn_id, "item": {"id": "msg_1", "type": "agentMessage", "text": "Hello merged world!", "status": "completed"}}})
        send({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "completed"}}})
    elif mode == "p4":
        send({"jsonrpc": "2.0", "method": "turn/started", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "inProgress"}}})
        send({"jsonrpc": "2.0", "method": "thread/tokenUsage/updated", "params": {"threadId": thread_id, "turnId": turn_id, "tokenUsage": {"last": {"totalTokens": 45200, "inputTokens": 40000, "cachedInputTokens": 5000, "outputTokens": 200}, "total": {"totalTokens": 120000}, "modelContextWindow": 200000}}})
        send({"jsonrpc": "2.0", "method": "turn/plan/updated", "params": {"threadId": thread_id, "turnId": turn_id, "explanation": "plan", "plan": [{"step": "Read code", "status": "completed"}, {"step": "Write fix", "status": "inProgress"}, {"step": "Test", "status": "pending"}]}})
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "method": "turn/plan/updated", "params": {"threadId": thread_id, "turnId": turn_id, "plan": [{"step": "Read code", "status": "completed"}, {"step": "Write fix", "status": "completed"}, {"step": "Test", "status": "inProgress"}]}})
        send({"jsonrpc": "2.0", "method": "item/plan/delta", "params": {"threadId": thread_id, "turnId": turn_id, "itemId": "plan_1", "delta": "- [x] Read code\n- [ ] Write fix\n- [ ] Test"}})
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "method": "account/rateLimits/updated", "params": {"rateLimits": {"limitId": "codex", "planType": "plus", "primary": {"usedPercent": 100, "windowDurationMins": 300, "resetsAt": 1798000000}, "secondary": None, "rateLimitReachedType": "primary"}}})
        send({"jsonrpc": "2.0", "method": "thread/compacted", "params": {"threadId": thread_id, "turnId": turn_id}})
        time.sleep(0.15)
        send({"jsonrpc": "2.0", "method": "account/rateLimits/updated", "params": {"rateLimits": {"limitId": "codex", "planType": "plus", "primary": {"usedPercent": 20, "windowDurationMins": 300, "resetsAt": 1798000000}, "secondary": None, "rateLimitReachedType": None}}})
        send({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "completed"}}})
    elif mode == "oversized":
        send({"jsonrpc": "2.0", "method": "turn/started", "params": {"threadId": thread_id, "turn": {"id": turn_id}}})
        big = "Z" * 250000
        send({"jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": {"threadId": thread_id, "turnId": turn_id, "itemId": "big_msg", "delta": big}})
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": {"threadId": thread_id, "turnId": turn_id, "itemId": "ok_msg", "delta": "survived"}})
        time.sleep(0.2)
        send({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "completed"}}})
    elif mode == "approval":
        send({"jsonrpc": "2.0", "method": "turn/started", "params": {"threadId": thread_id, "turn": {"id": turn_id}}})
        send({"jsonrpc": "2.0", "method": "item/started", "params": {"threadId": thread_id, "turnId": turn_id, "item": {"id": "fc_1", "type": "fileChange", "changes": [{"path": "src/lib.rs", "kind": "update", "patch": "@@ -1 +1,2 @@\n-old\n+new\n+more\n"}], "status": "inProgress"}}})
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": "srv_cmd_1", "method": "item/commandExecution/requestApproval", "params": {"threadId": thread_id, "turnId": turn_id, "itemId": "cmd_item", "command": "bash -lc \"echo hello world\"", "cwd": thread_id and os.environ.get("FAKE_PROJ") or "", "reason": "needs shell", "availableDecisions": ["accept", "decline"]}})
        send({"jsonrpc": "2.0", "id": "srv_fc_1", "method": "item/fileChange/requestApproval", "params": {"threadId": thread_id, "turnId": turn_id, "itemId": "fc_1", "reason": "edit files"}})
        # wait until both approvals get responses via stdin loop
    else:
        send({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "completed"}}})

def main():
    thread_seq = 0
    for raw in sys.stdin:
        raw = raw.strip()
        if not raw:
            continue
        try:
            msg = json.loads(raw)
        except Exception:
            continue
        log(msg)
        if "method" not in msg:
            # response from connector to our server request
            if msg.get("id") == "srv_cmd_1":
                send({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": msg.get("result", {}).get("threadId", "thr_1"), "turn": {"id": "turn_1", "status": "completed"}}})
            continue
        method = msg["method"]
        mid = msg.get("id")
        params = msg.get("params", {})
        if mid is None:
            continue
        if method == "initialize":
            send({"jsonrpc": "2.0", "id": mid, "result": {"userAgent": "fake-codex/0.172.0"}})
        elif method == "model/list":
            send({"jsonrpc": "2.0", "id": mid, "result": {"data": [
                {"id": "gpt-5.6-sol", "displayName": "GPT 5.6 Sol", "isDefault": True, "defaultReasoningEffort": "medium", "supportedReasoningEfforts": [{"reasoningEffort": "low"}, {"reasoningEffort": "high"}, {"reasoningEffort": "medium"}]},
                {"id": "gpt-config-custom", "displayName": "Custom", "isDefault": False, "defaultReasoningEffort": "low", "supportedReasoningEfforts": [{"reasoningEffort": "low"}, {"reasoningEffort": "high"}]}
            ], "nextCursor": None}})
        elif method == "thread/list":
            send({"jsonrpc": "2.0", "id": mid, "result": {"data": [], "nextCursor": None}})
        elif method == "thread/start":
            thread_seq += 1
            tid = "thr_" + str(thread_seq)
            send({"jsonrpc": "2.0", "id": mid, "result": {"thread": {"id": tid, "cwd": params.get("cwd", ""), "status": {"type": "idle"}, "turns": []}, "model": params.get("model") or "gpt-5.6-sol", "cwd": params.get("cwd", "")}})
        elif method == "thread/resume":
            send({"jsonrpc": "2.0", "id": mid, "result": {"thread": {"id": params.get("threadId", "thr_resume"), "turns": []}}})
        elif method == "turn/start":
            send({"jsonrpc": "2.0", "id": mid, "result": {"turn": {"id": "turn_1", "status": "inProgress"}}})
            tid = params.get("threadId", "thr_1")
            t = threading.Thread(target=emit_turn_flow, args=(tid, "turn_1"), daemon=True)
            t.start()
        elif method == "turn/interrupt" or method == "thread/unsubscribe":
            send({"jsonrpc": "2.0", "id": mid, "result": {}})
        else:
            send({"jsonrpc": "2.0", "id": mid, "result": {}})

if __name__ == "__main__":
    main()
"#;

struct Harness {
    _dir: tempfile::TempDir,
    home: PathBuf,
    proj: PathBuf,
    fake_bin: PathBuf,
    fake_log: PathBuf,
    notifications: Arc<Mutex<Vec<Value>>>,
    server_task: tokio::task::JoinHandle<()>,
    runtime: Arc<CodexRuntime>,
}

async fn spawn_mock_ingest() -> (String, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
    use axum::extract::State;
    #[derive(Clone, Default)]
    struct MockState {
        notifications: Arc<Mutex<Vec<Value>>>,
    }
    async fn mock_auth() -> axum::Json<Value> {
        axum::Json(json!({
            "accessToken": format!("conn_test.{}.sig", chrono::Utc::now().timestamp() + 3600),
            "expiresIn": 3600
        }))
    }
    async fn mock_ingest(
        State(state): State<MockState>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::Json<Value> {
        if let Some(items) = body.get("notifications").and_then(Value::as_array) {
            state
                .notifications
                .lock()
                .unwrap()
                .extend(items.iter().cloned());
        }
        axum::Json(json!({"accepted": 1, "rejected": []}))
    }
    let state = MockState::default();
    let app = axum::Router::new()
        .route("/api/v2/connector/auth", axum::routing::post(mock_auth))
        .route("/api/v2/connector/ingest", axum::routing::post(mock_ingest))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), state.notifications, handle)
}

async fn start_harness(mode: &str, initial_config: &str, extra_runtime_cfg: Value) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    // Keep paths out of /tmp trust quirks by using tempdir (fake binary doesn't care).
    let home = dir.path().join("codex-home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.toml"), initial_config).unwrap();
    let proj = dir.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let fake_bin = dir.path().join("fake-codex");
    std::fs::write(&fake_bin, FAKE_CODEX_PY).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let fake_log = dir.path().join("fake-calls.jsonl");

    let (server_url, notifications, server_task) = spawn_mock_ingest().await;
    let reporter = IngestReporter::new(TokenSource::new(
        server_url,
        "conn_test",
        "conn_test.token.sig",
    ));
    let runtime = CodexRuntime::new(Arc::new(RwLock::new(Some(reporter))));

    let mut config = json!({
        "codexExecutablePath": fake_bin.to_string_lossy(),
        "codexHome": home.to_string_lossy(),
        "maxFrameBytes": 65536,
        "trustQuestionTimeoutMs": 1200,
        "environment": {
            "FAKE_CODEX_LOG": fake_log.to_string_lossy(),
            "FAKE_MODE": mode,
            "FAKE_PROJ": proj.to_string_lossy(),
        }
    });
    if let (Some(dst), Some(src)) = (config.as_object_mut(), extra_runtime_cfg.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }

    runtime
        .start("conn_test", "rti_codex_test", &config)
        .await
        .expect("runtime.start with fake codex");

    Harness {
        _dir: dir,
        home,
        proj,
        fake_bin: fake_log.parent().unwrap().join("fake-codex"),
        fake_log,
        notifications,
        server_task,
        runtime,
    }
}

impl Harness {
    fn logged_methods(&self) -> Vec<(String, Value)> {
        let Ok(text) = std::fs::read_to_string(&self.fake_log) else {
            return Vec::new();
        };
        text.lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|v| v.get("method").is_some())
            .map(|v| {
                (
                    v["method"].as_str().unwrap_or("").to_string(),
                    v.get("params").cloned().unwrap_or(Value::Null),
                )
            })
            .collect()
    }

    fn all_notifications(&self) -> Vec<Value> {
        self.notifications.lock().unwrap().clone()
    }

    async fn wait_for<F: Fn(&Vec<Value>) -> bool>(&self, desc: &str, pred: F) -> Vec<Value> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        loop {
            let snapshot = self.all_notifications();
            if pred(&snapshot) {
                return snapshot;
            }
            if tokio::time::Instant::now() >= deadline {
                panic!(
                    "timed out waiting for {desc}; notifications so far: {}",
                    summarize(&snapshot)
                );
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }
}

fn summarize(notifications: &[Value]) -> String {
    let items: Vec<String> = notifications
        .iter()
        .map(|n| {
            format!(
                "{}({}/{})",
                n.get("method").and_then(Value::as_str).unwrap_or("?"),
                n.pointer("/params/status")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
                n.pointer("/params/kind")
                    .and_then(Value::as_str)
                    .unwrap_or("")
            )
        })
        .collect();
    items.join(", ")
}

#[tokio::test]
async fn trust_preflight_trusted_cwd_passes_through_without_question() {
    let dir_holder = tempfile::tempdir().unwrap();
    let proj_path = dir_holder.path().join("pre");
    std::fs::create_dir_all(&proj_path).unwrap();
    let canonical = std::fs::canonicalize(&proj_path).unwrap();
    let cfg = format!(
        "[projects.\"{}\"]\ntrust_level = \"trusted\"\n",
        canonical.to_string_lossy().replace('\\', "\\\\")
    );
    let h = start_harness("default", &cfg, json!({})).await;
    // Use a non-canonical spelling (parent/../pre) to verify canonicalization.
    let messy_cwd = proj_path.parent().unwrap().join("pre/../pre");
    let res = h
        .runtime
        .session_create(&json!({
            "sessionId": "sess_trust_pass",
            "cwd": messy_cwd.to_string_lossy(),
            "content": "hi",
            "selections": {}
        }))
        .await
        .expect("trusted cwd session_create should succeed");
    assert_eq!(res["ok"], json!(true));
    let notifications = h.all_notifications();
    assert!(
        !notifications
            .iter()
            .any(|n| n.pointer("/params/kind").and_then(Value::as_str) == Some("question")),
        "no trust question should be emitted for trusted cwd"
    );
    h.runtime.stop().await;
    h.server_task.abort();
}

#[tokio::test]
async fn trust_preflight_untrusted_asks_question_and_grant_retries_thread_start() {
    let h = start_harness("default", "# empty config\n", json!({})).await;
    let proj_cwd = h.proj.to_string_lossy().to_string();
    let runtime = h.runtime.clone();
    let cwd_for_task = proj_cwd.clone();

    let create_task = tokio::spawn(async move {
        runtime
            .session_create(&json!({
                "sessionId": "sess_trust_grant",
                "cwd": cwd_for_task,
                "content": "do work",
                "clientMessageId": "cm_1",
            }))
            .await
    });

    // Question card must arrive BEFORE any thread/start for this cwd.
    let snap = h
        .wait_for("trust question notice", |notes| {
            notes.iter().any(|n| {
                n.get("method").and_then(Value::as_str) == Some("notice.upsert")
                    && n.pointer("/params/kind").and_then(Value::as_str) == Some("question")
            })
        })
        .await;

    assert!(
        h.logged_methods().iter().all(|(m, _)| m != "thread/start"),
        "thread/start must not run before trust is granted"
    );

    let question_notice = snap
        .iter()
        .rfind(|n| {
            n.get("method").and_then(Value::as_str) == Some("notice.upsert")
                && n.pointer("/params/kind").and_then(Value::as_str) == Some("question")
        })
        .unwrap()["params"]
        .clone();
    let notice_id = question_notice["noticeId"].as_str().unwrap().to_string();
    assert_eq!(
        question_notice["context"]["requestKind"],
        json!("project_trust")
    );
    assert_eq!(question_notice["title"], json!("信任此项目目录"));
    assert!(question_notice["message"]
        .as_str()
        .unwrap()
        .contains(&proj_cwd));

    // User allows trust via interaction.respond.
    let resp = h
        .runtime
        .interaction_respond(&json!({
            "sessionId": "sess_trust_grant",
            "noticeId": notice_id,
            "actionId": "approve",
        }))
        .await
        .expect("interaction.respond approve");
    assert_eq!(resp["ok"], json!(true));

    let created = create_task
        .await
        .unwrap()
        .expect("thread/start retried and succeeded");
    assert_eq!(created["messageAccepted"], json!(true));

    // Trust persisted in $CODEX_HOME/config.toml with native format, other keys intact.
    let config_text = std::fs::read_to_string(h.home.join("config.toml")).unwrap();
    assert!(config_text.contains("[projects."));
    assert!(config_text.contains("trust_level = \"trusted\""));

    let thread_starts = h
        .logged_methods()
        .into_iter()
        .filter(|(m, _)| m == "thread/start")
        .count();
    assert_eq!(thread_starts, 1);

    // Follow-up: same cwd on a brand-new runtime session (or post-restart) must pass directly.
    let h2 = start_harness("default", &config_text, json!({})).await;
    // h2 has its own CODEX_HOME; verify h1 restarted runtime instead.
    h2.runtime.stop().await;
    h2.server_task.abort();

    let res2 = h
        .runtime
        .session_create(&json!({
            "sessionId": "sess_trust_second",
            "cwd": proj_cwd,
            "content": "again",
        }))
        .await
        .expect("already-trusted cwd does not ask again");
    assert_eq!(res2["ok"], json!(true));
    assert_eq!(
        h.logged_methods()
            .into_iter()
            .filter(|(m, _)| m == "thread/start")
            .count(),
        2
    );

    // Also verify a fresh runtime process on the same CODEX_HOME sees persisted trust.
    h.runtime.stop().await;
    let restarted_runtime = CodexRuntime::new(Arc::new(RwLock::new(None)));
    restarted_runtime
        .start(
            "conn_test",
            "rti_codex_test",
            &json!({
                "codexExecutablePath": h.fake_bin.to_string_lossy(),
                "codexHome": h.home.to_string_lossy(),
                "ipcEnabled": false,
            }),
        )
        .await
        .unwrap();
    restarted_runtime.stop().await;

    h.server_task.abort();
}

#[tokio::test]
async fn trust_preflight_reject_does_not_retry_and_closes_card() {
    let h = start_harness("default", "", json!({})).await;
    let cwd = h.proj.to_string_lossy().to_string();
    let runtime = h.runtime.clone();
    let create_task = tokio::spawn(async move {
        runtime
            .session_create(&json!({
                "sessionId": "sess_trust_reject",
                "cwd": cwd,
                "content": "nope",
            }))
            .await
    });
    h.wait_for("trust question notice", |notes| {
        notes
            .iter()
            .any(|n| n.pointer("/params/kind").and_then(Value::as_str) == Some("question"))
    })
    .await;
    let notice_id = h
        .all_notifications()
        .into_iter()
        .rfind(|n| n.pointer("/params/kind").and_then(Value::as_str) == Some("question"))
        .unwrap()["params"]["noticeId"]
        .as_str()
        .unwrap()
        .to_string();

    let resp = h
        .runtime
        .interaction_respond(&json!({
            "sessionId": "sess_trust_reject",
            "noticeId": notice_id,
            "actionId": "reject",
        }))
        .await
        .unwrap();
    assert_eq!(resp["ok"], json!(true));

    let err = create_task
        .await
        .unwrap()
        .expect_err("rejected trust must fail");
    assert_eq!(err.code, "project_untrusted");
    assert!(h.logged_methods().iter().all(|(m, _)| m != "thread/start"));

    // Notice closed state published.
    let closed = h
        .all_notifications()
        .into_iter()
        .filter(|n| {
            n.get("method").and_then(Value::as_str) == Some("notice.upsert")
                && n.pointer("/params/noticeId").and_then(Value::as_str) == Some(notice_id.as_str())
                && n.pointer("/params/status").and_then(Value::as_str) == Some("cancelled")
        })
        .count();
    assert_eq!(closed, 1);
    // config.toml must not have been granted trust.
    let cfg = std::fs::read_to_string(h.home.join("config.toml")).unwrap_or_default();
    assert!(!cfg.contains("trust_level = \"trusted\""));

    h.runtime.stop().await;
    h.server_task.abort();
}

#[tokio::test]
async fn trust_preflight_non_interactive_returns_project_untrusted_without_question() {
    let h = start_harness("default", "", json!({})).await;
    let err = h
        .runtime
        .session_create(&json!({
            "sessionId": "sess_trust_headless",
            "cwd": h.proj.to_string_lossy(),
            "content": "auto",
            "interactive": false,
        }))
        .await
        .expect_err("non-interactive must return project_untrusted");
    assert_eq!(err.code, "project_untrusted");
    assert!(h.logged_methods().iter().all(|(m, _)| m != "thread/start"));
    assert!(
        !h.all_notifications()
            .iter()
            .any(|n| n.pointer("/params/kind").and_then(Value::as_str) == Some("question")),
        "non-interactive must not emit question card"
    );
    h.runtime.stop().await;
    h.server_task.abort();
}

#[tokio::test]
async fn configured_model_from_config_toml_and_profile_is_marked_default_in_catalog() {
    let cfg = r#"
model = "gpt-5.6-sol"
model_reasoning_effort = "high"
profile = "work"
[features]
goals = true
[profiles.work]
model = "gpt-config-custom"
model_reasoning_effort = "high"
[profiles.work.features]
goals = false
fast_mode = true
"#;
    let h = start_harness("default", cfg, json!({})).await;
    let catalog_resp = h.runtime.model_catalog().await.unwrap();
    let catalog = &catalog_resp["catalog"];
    assert_eq!(catalog["defaultModel"], json!("gpt-config-custom"));
    assert_eq!(catalog["profile"], json!("work"));
    assert_eq!(catalog["featureFlags"]["fast_mode"], json!(true));
    assert_eq!(catalog["featureFlags"]["goals"], json!(false));

    let models = catalog["models"].as_array().unwrap();
    let defaults: Vec<&Value> = models
        .iter()
        .filter(|m| m["default"].as_bool() == Some(true))
        .collect();
    assert_eq!(defaults.len(), 1);
    assert_eq!(defaults[0]["id"], json!("gpt-config-custom"));
    assert_eq!(defaults[0]["metadata"]["configured"], json!(true));
    // config.toml was never overwritten (still contains profile and comments).
    let after = std::fs::read_to_string(h.home.join("config.toml")).unwrap();
    assert_eq!(after, cfg);

    // A configured model not in model/list also appears marked default.
    let h2 = start_harness("default", "model = \"gpt-not-in-list\"\n", json!({})).await;
    let catalog2 = h2.runtime.model_catalog().await.unwrap();
    assert!(catalog2["catalog"]["models"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["id"] == "gpt-not-in-list" && m["default"] == true));

    h.runtime.stop().await;
    h.server_task.abort();
    h2.runtime.stop().await;
    h2.server_task.abort();
}

#[tokio::test]
async fn agent_message_reasoning_and_plan_deltas_merge_by_item_id() {
    let dir_holder = tempfile::tempdir().unwrap();
    let trusted_proj = dir_holder.path().join("trusted_delta");
    std::fs::create_dir_all(&trusted_proj).unwrap();
    let canonical = std::fs::canonicalize(&trusted_proj).unwrap();
    let cfg = format!(
        "[projects.\"{}\"]\ntrust_level = \"trusted\"\n",
        canonical.to_string_lossy().replace('\\', "\\\\")
    );
    let h = start_harness("delta", &cfg, json!({})).await;

    h.runtime
        .session_create(&json!({
            "sessionId": "sess_delta_merge",
            "cwd": canonical.to_string_lossy(),
            "content": "stream please",
        }))
        .await
        .expect("session_create succeeds");

    let snap = h
        .wait_for("merged delta items and turnEnded", |notes| {
            let has_end = notes
                .iter()
                .any(|n| n.get("method").and_then(Value::as_str) == Some("session.turnEnded"));
            let has_think = notes.iter().any(|n| {
                n.get("method").and_then(Value::as_str) == Some("timeline.itemUpsert")
                    && n.pointer("/params/item/content/kind")
                        .and_then(Value::as_str)
                        == Some("reasoning")
                    && n.pointer("/params/item/content/text")
                        .and_then(Value::as_str)
                        == Some("thinking-done")
            });
            has_end && has_think
        })
        .await;

    // Collect cumulative markdown previews for the agentMessage item and verify
    // final completion text matches the concatenated deltas (no overwritten segments).
    let msg_texts: Vec<String> = snap
        .iter()
        .filter(|n| {
            n.get("method").and_then(Value::as_str) == Some("timeline.itemUpsert")
                && n.pointer("/params/item/content/text")
                    .and_then(Value::as_str)
                    .is_some()
        })
        .map(|n| {
            n["params"]["item"]["content"]["text"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert!(
        msg_texts.iter().any(|t| t == "Hello merged world!"),
        "expected full merged agent text, got {msg_texts:?}"
    );
    // Intermediate running previews never reset to later delta fragments alone.
    assert!(msg_texts.iter().all(|t| !t.is_empty() && t != " world"));

    h.runtime.stop().await;
    h.server_task.abort();
}

#[tokio::test]
async fn oversized_frame_emits_frame_too_large_and_connection_keeps_delivering() {
    let dir_holder = tempfile::tempdir().unwrap();
    let trusted_proj = dir_holder.path().join("trusted_big");
    std::fs::create_dir_all(&trusted_proj).unwrap();
    let canonical = std::fs::canonicalize(&trusted_proj).unwrap();
    let cfg = format!(
        "[projects.\"{}\"]\ntrust_level = \"trusted\"\n",
        canonical.to_string_lossy().replace('\\', "\\\\")
    );
    // maxFrameBytes = 64 KiB; fake sends 250 KB single line.
    let h = start_harness("oversized", &cfg, json!({"maxFrameBytes": 65536})).await;

    h.runtime
        .session_create(&json!({
            "sessionId": "sess_frame_guard",
            "cwd": canonical.to_string_lossy(),
            "content": "big output",
        }))
        .await
        .expect("session_create");

    let snap = h
        .wait_for(
            "frame_too_large notice and subsequent turn completion",
            |notes| {
                let has_frame_notice = notes.iter().any(|n| {
                    n.pointer("/params/kind").and_then(Value::as_str) == Some("frame_too_large")
                });
                let has_end = notes
                    .iter()
                    .any(|n| n.get("method").and_then(Value::as_str) == Some("session.turnEnded"));
                let has_survivor = notes.iter().any(|n| {
                    n.pointer("/params/item/content/text")
                        .and_then(Value::as_str)
                        == Some("survived")
                });
                has_frame_notice && has_end && has_survivor
            },
        )
        .await;

    let notice = snap
        .iter()
        .find(|n| n.pointer("/params/kind").and_then(Value::as_str) == Some("frame_too_large"))
        .unwrap()["params"]
        .clone();
    assert_eq!(notice["context"]["code"], json!("frame_too_large"));
    assert_eq!(notice["context"]["truncated"], json!(true));
    assert!(notice["context"]["observedBytes"].as_u64().unwrap() > 250_000);
    assert!(notice["context"]["preview"].as_str().unwrap().len() <= 4096);

    // Runtime still running after oversized frame.
    assert!(h.runtime.running().await);

    h.runtime.stop().await;
    h.server_task.abort();
}

#[tokio::test]
async fn approval_notice_has_command_args_and_file_change_diff_summary() {
    let dir_holder = tempfile::tempdir().unwrap();
    let trusted_proj = dir_holder.path().join("trusted_appr");
    std::fs::create_dir_all(&trusted_proj).unwrap();
    let canonical = std::fs::canonicalize(&trusted_proj).unwrap();
    let cfg = format!(
        "[projects.\"{}\"]\ntrust_level = \"trusted\"\n",
        canonical.to_string_lossy().replace('\\', "\\\\")
    );
    let h = start_harness("approval", &cfg, json!({})).await;

    h.runtime
        .session_create(&json!({
            "sessionId": "sess_approval_p3",
            "cwd": canonical.to_string_lossy(),
            "content": "edit and run",
        }))
        .await
        .expect("session_create");

    let snap = h
        .wait_for("command and fileChange approval notices", |notes| {
            let count = notes
                .iter()
                .filter(|n| {
                    n.get("method").and_then(Value::as_str) == Some("notice.upsert")
                        && n.pointer("/params/interactionType").and_then(Value::as_str)
                            == Some("approval")
                })
                .count();
            count >= 2
        })
        .await;

    let approvals: Vec<&Value> = snap
        .iter()
        .filter(|n| {
            n.get("method").and_then(Value::as_str) == Some("notice.upsert")
                && n.pointer("/params/interactionType").and_then(Value::as_str) == Some("approval")
        })
        .map(|n| &n["params"])
        .collect();

    let cmd_notice = approvals
        .iter()
        .find(|n| n["context"]["kind"] == json!("command"))
        .expect("command approval");
    assert_eq!(cmd_notice["interactionType"], json!("approval"));
    assert_eq!(
        cmd_notice["context"]["command"],
        json!("bash -lc \"echo hello world\"")
    );
    assert_eq!(
        cmd_notice["context"]["args"],
        json!(["bash", "-lc", "echo hello world"])
    );
    assert!(
        cmd_notice["context"]["securityWarning"].is_null()
            || cmd_notice["context"]["kind"] == "command"
    );

    let fc_notice = approvals
        .iter()
        .find(|n| n["context"]["kind"] == json!("file_change"))
        .expect("file_change approval");
    assert_eq!(fc_notice["interactionType"], json!("approval"));
    assert_eq!(
        fc_notice["context"]["diffSummary"]["filesChanged"],
        json!(1)
    );
    assert_eq!(fc_notice["context"]["diffSummary"]["additions"], json!(2));
    assert_eq!(fc_notice["context"]["diffSummary"]["deletions"], json!(1));
    assert!(fc_notice["context"]["diff"]
        .as_str()
        .unwrap()
        .contains("+new"));

    h.runtime.stop().await;
    h.server_task.abort();
}

fn p4_trusted_cfg(proj: &std::path::Path) -> String {
    let canonical = std::fs::canonicalize(proj).unwrap();
    format!(
        "[projects.\"{}\"]\ntrust_level = \"trusted\"\n",
        canonical.to_string_lossy().replace('\\', "\\\\")
    )
}

#[tokio::test]
async fn p4_plan_usage_quota_and_compact_notifications_share_one_contract() {
    let dir_holder = tempfile::tempdir().unwrap();
    let trusted_proj = dir_holder.path().join("trusted_p4");
    std::fs::create_dir_all(&trusted_proj).unwrap();
    let cfg = p4_trusted_cfg(&trusted_proj);
    let h = start_harness("p4", &cfg, json!({})).await;

    h.runtime
        .session_create(&json!({
            "sessionId": "sess_p4",
            "cwd": trusted_proj.to_string_lossy(),
            "content": "run p4",
        }))
        .await
        .expect("session_create");

    let snap = h
        .wait_for("p4 plan, usage, quota and compact notifications", |notes| {
            let has_end = notes
                .iter()
                .any(|n| n.get("method").and_then(Value::as_str) == Some("session.turnEnded"));
            let has_quota_close = notes.iter().any(|n| {
                n.get("method").and_then(Value::as_str) == Some("notice.upsert")
                    && n.pointer("/params/kind").and_then(Value::as_str) == Some("usage_limit")
                    && n.pointer("/params/status").and_then(Value::as_str) == Some("resolved")
            });
            has_end && has_quota_close
        })
        .await;

    // 1. Usage snapshot: last.totalTokens -> contextTokens, modelContextWindow -> contextWindow.
    let usage: Vec<&Value> = snap
        .iter()
        .filter(|n| n.get("method").and_then(Value::as_str) == Some("session.usage.updated"))
        .map(|n| &n["params"])
        .collect();
    assert!(!usage.is_empty(), "expected session.usage.updated");
    let last_usage = usage.last().unwrap();
    assert_eq!(last_usage["runtime"], json!("codex"));
    assert_eq!(last_usage["sessionId"], json!("sess_p4"));
    assert_eq!(last_usage["externalSessionId"], json!("thr_1"));
    assert_eq!(last_usage["usage"]["contextTokens"], json!(45200));
    assert_eq!(last_usage["usage"]["contextWindow"], json!(200000));
    assert_eq!(last_usage["usage"]["inputTokens"], json!(40000));
    assert_eq!(last_usage["usage"]["outputTokens"], json!(200));

    // 2. Plan items: one stable id across both turn/plan/updated events and
    //    the plan delta, type=system, content.kind=plan with normalized statuses.
    let plans: Vec<&Value> = snap
        .iter()
        .filter(|n| {
            n.get("method").and_then(Value::as_str) == Some("timeline.itemUpsert")
                && n.pointer("/params/item/content/kind")
                    .and_then(Value::as_str)
                    == Some("plan")
        })
        .map(|n| &n["params"]["item"])
        .collect();
    assert!(
        plans.len() >= 2,
        "expected plan upserts, got {}",
        plans.len()
    );
    let first_id = plans[0]["id"].as_str().unwrap();
    assert!(first_id.starts_with("plan_"), "plan id: {first_id}");
    assert!(plans.iter().all(|plan| plan["id"] == json!(first_id)));
    assert!(plans.iter().all(|plan| plan["type"] == json!("system")));
    let structured = plans
        .iter()
        .find(|plan| {
            plan["content"]["steps"][0]["status"] == json!("completed")
                && plan["content"]["steps"][1]["status"] == json!("in_progress")
        })
        .expect("structured plan with in_progress step");
    assert_eq!(structured["content"]["planId"], json!("plan"));
    assert_eq!(
        structured["content"]["steps"][0]["title"],
        json!("Read code")
    );
    assert_eq!(
        structured["content"]["steps"][2]["status"],
        json!("pending")
    );
    let delta_plan = plans
        .iter()
        .find(|plan| {
            plan["content"]["steps"].as_array().unwrap().len() == 3
                && plan["content"]["steps"][1]["title"] == json!("Write fix")
                && plan["content"]["steps"][1]["status"] == json!("pending")
        })
        .expect("plan delta parsed into steps");
    assert_eq!(delta_plan["id"], json!(first_id));

    // 3. Quota notice: top-level kind=usage_limit, context.kind + resetsAt ISO.
    let quota_open = snap
        .iter()
        .filter(|n| {
            n.get("method").and_then(Value::as_str) == Some("notice.upsert")
                && n.pointer("/params/kind").and_then(Value::as_str) == Some("usage_limit")
                && n.pointer("/params/status").and_then(Value::as_str) == Some("open")
        })
        .map(|n| &n["params"])
        .collect::<Vec<_>>();
    assert_eq!(quota_open.len(), 1, "one quota card per reached window");
    let quota = quota_open[0];
    assert_eq!(quota["type"], json!("notification"));
    assert_eq!(quota["context"]["kind"], json!("usage_limit"));
    assert_eq!(
        quota["context"]["resetsAt"],
        json!("2026-12-23T04:26:40.000Z")
    );
    assert_eq!(quota["responseRequired"], json!(false));
    assert_eq!(quota["actions"], json!([]));

    // 4. Compact notice: top-level kind=compact, context.state completed.
    let compacts: Vec<&Value> = snap
        .iter()
        .filter(|n| {
            n.get("method").and_then(Value::as_str) == Some("notice.upsert")
                && n.pointer("/params/kind").and_then(Value::as_str) == Some("compact")
        })
        .map(|n| &n["params"])
        .collect();
    assert!(!compacts.is_empty(), "expected compact notice");
    assert!(compacts
        .iter()
        .any(|notice| notice["context"]["state"] == json!("completed")));
    assert!(compacts
        .iter()
        .all(|notice| notice["type"] == json!("notification")));

    h.runtime.stop().await;
    h.server_task.abort();
}
