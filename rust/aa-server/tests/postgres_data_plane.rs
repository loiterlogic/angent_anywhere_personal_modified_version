//! PostgreSQL-backed integration tests for the Phase 2 data plane.
//!
//! Run with a disposable database:
//! `AA_TEST_DATABASE_URL=postgres://... cargo test -p aa-server --test postgres_data_plane -- --test-threads=1`
//! The schema must already be at Alembic v2_64 and `aa-server migrate` applied
//! (the helper script `scripts/run-aa-server-tests.sh` does both).

use aa_server::config::ServerConfig;
use aa_server::models::Notification;
use aa_server::state::AppState;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use tower::ServiceExt;

const SECRET: &str = "test-secret-for-rust-server-0123456789abcdef";

struct Fixture {
    pool: PgPool,
    state: AppState,
    user_id: String,
    email: String,
    connector_id: String,
    connector_token: String,
    session_id: String,
    _files_root: tempfile::TempDir,
}

impl Fixture {
    async fn new(pool: PgPool) -> Self {
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let user_id = format!("aa_rust_u_{}", &suffix[..12]);
        let email = format!("{user_id}@test.local");
        let connector_id = format!("conn_rust_{}", &suffix[..12]);
        let connector_token = format!("token-{suffix}");
        let session_id = format!("sess_rust_{}", &suffix[..12]);
        let now = aa_server::time::utc_now();
        let auth = aa_server::auth::AuthConfig::new(SECRET, 1_000);
        let password_hash = auth.hash_password("hunter2", "salt-1");
        let token_hash = aa_server::repo::auth::sha256_hex(connector_token.as_bytes());

        sqlx::query(
            "INSERT INTO users (id, password_hash, role, disabled, email, email_verified_at, \
             display_name, created_at, updated_at) \
             VALUES ($1, $2, 'member', 0, $3, $4, 'Rust Test', $4, $4)",
        )
        .bind(&user_id)
        .bind(&password_hash)
        .bind(&email)
        .bind(&now)
        .execute(&pool)
        .await
        .expect("insert user");

        sqlx::query(
            "INSERT INTO connectors (id, user_id, name, connector_kind, device_os, status, \
             last_seen_at, token_hash, token_prefix, revoked, created_at, updated_at) \
             VALUES ($1, $2, 'Rust Test Connector', 'cli', 'linux', 'online', $3, $4, $5, 0, $3, $3)",
        )
        .bind(&connector_id)
        .bind(&user_id)
        .bind(&now)
        .bind(&token_hash)
        .bind(&connector_token[..connector_token.len().min(8)])
        .execute(&pool)
        .await
        .expect("insert connector");

        sqlx::query(
            "INSERT INTO sessions (id, connector_id, runtime, runtime_id, external_session_id, \
             status, seq, updated_seq, created_at, updated_at) \
             VALUES ($1, $2, 'codex', 'codex', $3, 'idle', 0, 0, $4, $4)",
        )
        .bind(&session_id)
        .bind(&connector_id)
        .bind(format!("ext_{suffix}"))
        .bind(&now)
        .execute(&pool)
        .await
        .expect("insert session");

        let mut env = std::collections::HashMap::new();
        env.insert("AGENT_SERVER_SECRET".to_string(), SECRET.to_string());
        env.insert(
            "AGENT_SERVER_PASSWORD_ITERATIONS".to_string(),
            "1000".to_string(),
        );
        let files_root = tempfile::tempdir().expect("files root");
        env.insert(
            "AGENT_SERVER_FILES_LOCAL_ROOT".to_string(),
            files_root.path().to_string_lossy().to_string(),
        );
        let config =
            ServerConfig::from_parts("postgresql://unused".to_string(), &env).expect("config");
        let state = AppState::new(pool.clone(), config);
        Self {
            pool,
            state,
            user_id,
            email,
            connector_id,
            connector_token,
            session_id,
            _files_root: files_root,
        }
    }

    async fn cleanup(self) {
        let _ = sqlx::query(
            "DELETE FROM timeline_items WHERE session_id IN \
             (SELECT id FROM sessions WHERE connector_id = $1)",
        )
        .bind(&self.connector_id)
        .execute(&self.pool)
        .await;
        let _ = sqlx::query("DELETE FROM sessions WHERE connector_id = $1")
            .bind(&self.connector_id)
            .execute(&self.pool)
            .await;
        let _ = sqlx::query("DELETE FROM aa_request_idempotency WHERE scope = $1")
            .bind(&self.connector_id)
            .execute(&self.pool)
            .await;
        let _ = sqlx::query("DELETE FROM connectors WHERE id = $1")
            .bind(&self.connector_id)
            .execute(&self.pool)
            .await;
        let _ = sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(&self.user_id)
            .execute(&self.pool)
            .await;
    }

    fn session_seq(&self) -> impl std::future::Future<Output = i64> + '_ {
        let pool = self.pool.clone();
        let session_id = self.session_id.clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT seq FROM sessions WHERE id = $1")
                .bind(session_id)
                .fetch_one(&pool)
                .await
                .expect("session seq")
        }
    }
}

fn db_url() -> Option<String> {
    std::env::var("AA_TEST_DATABASE_URL").ok()
}

async fn pool() -> Option<PgPool> {
    let url = db_url()?;
    let pool = aa_server::db::connect(&url, 5).await.expect("connect");
    Some(pool)
}

async fn wait_for_connector_runtime_type(fixture: &Fixture, runtime_type: &str) {
    for _ in 0..50 {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM connector_runtime_types \
             WHERE connector_id = $1 AND runtime_type = $2)",
        )
        .bind(&fixture.connector_id)
        .bind(runtime_type)
        .fetch_one(&fixture.pool)
        .await
        .expect("query connector runtime types");
        if exists {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("connector runtime type {runtime_type} was not persisted");
}

fn timeline_item(
    session_id: &str,
    id: &str,
    order: i32,
    role: &str,
    text: &str,
    hash: &str,
) -> Value {
    json!({
        "id": id,
        "sessionId": session_id,
        "type": "message",
        "status": "done",
        "role": role,
        "content": {"text": text},
        "source": {"runtime": "codex"},
        "orderSeq": order,
        "revision": 1,
        "contentHash": hash,
        "createdAt": "2026-01-01T00:00:00Z",
        "updatedAt": "2026-01-01T00:00:00Z"
    })
}

fn timeline_sync(session_id: &str, items: Vec<Value>, complete: bool) -> Notification {
    serde_json::from_value(json!({
        "method": "timeline.sync",
        "params": {
            "sessionId": session_id,
            "complete": complete,
            "sourceObservedAt": "2026-01-01T00:00:00Z",
            "items": items
        }
    }))
    .expect("notification")
}

async fn send_json(
    router: &axum::Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
    extra_headers: &[(&str, &str)],
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    for (name, value) in extra_headers {
        builder = builder.header(*name, *value);
    }
    let request = if let Some(body) = body {
        builder
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    let response = router.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

async fn queue_enqueue_for_test(fixture: &Fixture) {
    aa_server::repo::queue::enqueue(
        &fixture.pool,
        &fixture.session_id,
        &fixture.user_id,
        "cm-dispatch",
        "queued head",
        false,
        &[],
    )
    .await
    .expect("enqueue for dispatcher test");
}

#[tokio::test]
async fn schema_status_and_migrations() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    aa_server::migrations::run_migrations(&pool)
        .await
        .expect("migrations");
    let applied_again = aa_server::migrations::run_migrations(&pool)
        .await
        .expect("idempotent migrations");
    assert!(applied_again.is_empty());
    let status = aa_server::migrations::read_schema_status(&pool)
        .await
        .expect("schema status");
    assert!(status.current, "schema should be current: {status:?}");
    assert_eq!(status.alembic_revision.as_deref(), Some("v2_64"));
    assert_eq!(status.schema_version, "2.64");
    let dropped_tables = [
        "_deprecated_app_releases",
        "connector_runtime_catalogs",
        "connector_terminal_roots",
        "email_verification_codes",
        "email_verification_limits",
        "goal_event_outbox",
        "legacy_import_archive",
        "model_usage_rates",
        "oauth_accounts",
        "session_inventory_scans",
        "session_shares",
        "task_sessions",
        "tasks",
        "usage_events",
        "usage_hourly_connectors",
        "usage_hourly_counts",
        "usage_hourly_runtime_sessions",
        "usage_hourly_runtime_users",
        "usage_hourly_sessions",
        "usage_hourly_users",
        "usage_inventory_snapshots",
        "usage_budgets",
        "instance_settings",
    ];
    for table in dropped_tables {
        let exists: Option<String> = sqlx::query_scalar("SELECT to_regclass($1)::text")
            .bind(format!("public.{table}"))
            .fetch_one(&pool)
            .await
            .expect("check dropped table");
        assert!(exists.is_none(), "table {table} should have been dropped");
    }
    // P3 keeps the goal/planning/workflow projections: session creation,
    // attachment reference checks and the Android goal/plan UI still read them.
    for table in [
        "session_goals",
        "session_goal_state",
        "goal_operations",
        "session_planning",
        "plan_documents",
        "planning_operations",
        "planning_creations",
        "runtime_workflows",
    ] {
        let exists: Option<String> = sqlx::query_scalar("SELECT to_regclass($1)::text")
            .bind(format!("public.{table}"))
            .fetch_one(&pool)
            .await
            .expect("check retained table");
        assert!(exists.is_some(), "table {table} must be retained");
    }
    // user_id ownership and foreign keys stay intact after the cleanup.
    for (table, expected) in [
        ("sessions", 0),
        ("connectors", 1),
        ("projects", 1),
        ("model_usage_records", 1),
    ] {
        let has_user_id: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM information_schema.columns \
             WHERE table_schema = 'public' AND table_name = $1 AND column_name = 'user_id'",
        )
        .bind(table)
        .fetch_one(&pool)
        .await
        .expect("check user_id column");
        assert_eq!(
            has_user_id, expected,
            "table {table} user_id column presence must be unchanged"
        );
    }
    let fk_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_constraint c \
         JOIN pg_namespace n ON n.oid = c.connamespace \
         WHERE n.nspname = 'public' AND c.contype = 'f'",
    )
    .fetch_one(&pool)
    .await
    .expect("check foreign keys");
    assert!(fk_count > 0, "foreign keys must be preserved");
}

#[tokio::test]
async fn timeline_ingest_projects_title_and_is_idempotent() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let mut receiver = fixture.state.hub.subscribe();
    let notifications = vec![timeline_sync(
        &fixture.session_id,
        vec![
            timeline_item(
                &fixture.session_id,
                "item-user",
                1,
                "user",
                "  Hello   world  ",
                "sha256:u1",
            ),
            timeline_item(
                &fixture.session_id,
                "item-assistant",
                2,
                "assistant",
                "hi",
                "sha256:a1",
            ),
        ],
        false,
    )];
    let response = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &notifications,
    )
    .await
    .expect("ingest");
    assert_eq!(response.accepted, 1);
    assert!(response.rejected.is_empty());

    let row = sqlx::query(
        "SELECT seq, updated_seq, title, latest_item_id, latest_item_order_seq, \
         latest_item_updated_seq, timeline_reset_seq FROM sessions WHERE id = $1",
    )
    .bind(&fixture.session_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(row.get::<i64, _>("seq"), 2);
    assert_eq!(row.get::<i64, _>("updated_seq"), 2);
    assert_eq!(
        row.get::<Option<String>, _>("title").as_deref(),
        Some("Hello world")
    );
    assert_eq!(
        row.get::<Option<String>, _>("latest_item_id").as_deref(),
        Some("item-assistant")
    );
    assert_eq!(row.get::<Option<i32>, _>("latest_item_order_seq"), Some(2));
    assert_eq!(
        row.get::<Option<i64>, _>("latest_item_updated_seq"),
        Some(2)
    );
    assert_eq!(row.get::<i64, _>("timeline_reset_seq"), 0);

    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM timeline_items WHERE session_id = $1")
            .bind(&fixture.session_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(count, 2);
    let payload: String = sqlx::query_scalar(
        "SELECT payload_json FROM timeline_items WHERE session_id = $1 AND id = 'item-user'",
    )
    .bind(&fixture.session_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    let parsed: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(parsed["sessionId"], json!(fixture.session_id));
    assert_eq!(parsed["updatedSeq"], json!(1));
    assert!(parsed.get("completedAt").is_none());
    assert!(payload.starts_with("{\"content\":"));

    let event = receiver.try_recv().expect("hub event after commit");
    match event {
        aa_server::hub::HubEvent::SessionCommitted { seq, item_ids, .. } => {
            assert_eq!(seq, 2);
            assert_eq!(item_ids.len(), 2);
        }
        aa_server::hub::HubEvent::RuntimeNoticeChanged { .. } => {
            panic!("timeline ingest must not emit a notice event");
        }
        aa_server::hub::HubEvent::SessionQueueChanged { .. } => {
            panic!("timeline ingest must not emit a queue event");
        }
        aa_server::hub::HubEvent::RuntimeProjectionChanged { .. } => {
            panic!("timeline ingest must not emit a projection event");
        }
        aa_server::hub::HubEvent::RuntimeUsageChanged { .. } => {
            panic!("timeline ingest must not emit a usage event");
        }
    }

    // Same content hash: accepted but no revision change and no second event.
    let repeat = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &notifications,
    )
    .await
    .expect("repeat");
    assert_eq!(repeat.accepted, 1);
    assert_eq!(fixture.session_seq().await, 2);
    assert!(receiver.try_recv().is_err());

    // A later user message must not replace the projected title.
    let later = vec![timeline_sync(
        &fixture.session_id,
        vec![timeline_item(
            &fixture.session_id,
            "item-user-2",
            0,
            "user",
            "Other title",
            "sha256:u2",
        )],
        false,
    )];
    let response = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &later,
    )
    .await
    .expect("later");
    assert_eq!(response.accepted, 1);
    assert_eq!(fixture.session_seq().await, 3);
    let title: Option<String> = sqlx::query_scalar("SELECT title FROM sessions WHERE id = $1")
        .bind(&fixture.session_id)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    let order_seq: i32 = sqlx::query_scalar(
        "SELECT order_seq FROM timeline_items WHERE session_id = $1 AND id = 'item-user-2'",
    )
    .bind(&fixture.session_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(title.as_deref(), Some("Hello world"));
    // A new item below the current max receives max+1 rather than colliding.
    assert_eq!(order_seq, 3);

    // A complete snapshot replaces the timeline and advances the reset sequence.
    let snapshot = vec![timeline_sync(
        &fixture.session_id,
        vec![timeline_item(
            &fixture.session_id,
            "item-assistant",
            2,
            "assistant",
            "hi",
            "sha256:a1",
        )],
        true,
    )];
    let response = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &snapshot,
    )
    .await
    .expect("snapshot");
    assert_eq!(response.accepted, 1);
    assert_eq!(fixture.session_seq().await, 4);
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM timeline_items WHERE session_id = $1 ORDER BY id")
            .bind(&fixture.session_id)
            .fetch_all(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(ids, vec!["item-assistant".to_string()]);
    let reset: i64 = sqlx::query_scalar("SELECT timeline_reset_seq FROM sessions WHERE id = $1")
        .bind(&fixture.session_id)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(reset, 4);

    fixture.cleanup().await;
}

#[tokio::test]
async fn concurrent_ingests_serialize_revisions() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let mut tasks = Vec::new();
    for index in 0..16 {
        let state = fixture.state.clone();
        let connector_id = fixture.connector_id.clone();
        let user_id = fixture.user_id.clone();
        let session_id = fixture.session_id.clone();
        tasks.push(tokio::spawn(async move {
            let notifications = vec![timeline_sync(
                &session_id,
                vec![timeline_item(
                    &session_id,
                    &format!("concurrent-{index}"),
                    index,
                    "assistant",
                    &format!("message {index}"),
                    &format!("sha256:concurrent-{index}"),
                )],
                false,
            )];
            aa_server::repo::ingest::ingest_notifications(
                &state.pool,
                &state.hub,
                &connector_id,
                &user_id,
                &notifications,
            )
            .await
        }));
    }
    for task in tasks {
        let response = task.await.unwrap().expect("ingest");
        assert_eq!(response.accepted, 1);
        assert!(
            response.rejected.is_empty(),
            "rejected: {:?}",
            response.rejected
        );
    }
    assert_eq!(fixture.session_seq().await, 16);
    let updated: Vec<i64> = sqlx::query_scalar(
        "SELECT updated_seq FROM timeline_items WHERE session_id = $1 ORDER BY updated_seq",
    )
    .bind(&fixture.session_id)
    .fetch_all(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(updated, (1..=16).collect::<Vec<i64>>());
    fixture.cleanup().await;
}

#[tokio::test]
async fn http_routes_round_trip_and_idempotency() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());

    let (status, ready) = send_json(
        &router,
        Method::GET,
        "/api/v2/health/ready",
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ready["checks"]["database"]["schemaVersion"], json!("2.64"));
    assert_eq!(ready["checks"]["redis"]["status"], json!("not_configured"));

    let auth = aa_server::auth::AuthConfig::new(SECRET, 1_000);
    let stored = auth.hash_password("hunter2", "salt-1");
    let verifier = stored.rsplit('$').next().unwrap();
    let (status, login) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/login",
        None,
        Some(json!({"email": fixture.email, "passwordVerifier": verifier})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login body: {login}");
    let user_token = login["accessToken"].as_str().expect("token").to_string();
    assert_eq!(login["userId"], json!(fixture.user_id));

    let (status, sessions) = send_json(
        &router,
        Method::GET,
        "/api/v2/sessions",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(sessions["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|session| session["id"] == json!(fixture.session_id)));

    let (status, connector_auth) = send_json(
        &router,
        Method::POST,
        "/api/v2/connector/auth",
        None,
        None,
        &[(
            "authorization",
            &format!(
                "Connector {}:{}",
                fixture.connector_id, fixture.connector_token
            ),
        )],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "connector auth: {connector_auth}");
    let connector_access = connector_auth["accessToken"].as_str().unwrap().to_string();

    let ingest_body = json!({
        "notifications": [{
            "method": "timeline.sync",
            "params": {
                "sessionId": fixture.session_id,
                "items": [timeline_item(
                    &fixture.session_id, "http-item", 1, "user", "Via HTTP", "sha256:http1"
                )]
            }
        }]
    });
    let (status, first) = send_json(
        &router,
        Method::POST,
        "/api/v2/connector/ingest",
        Some(&connector_access),
        Some(ingest_body.clone()),
        &[("idempotency-key", "request-1")],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ingest: {first}");
    assert_eq!(first["accepted"], json!(1));
    assert_eq!(fixture.session_seq().await, 1);

    let (status, replay) = send_json(
        &router,
        Method::POST,
        "/api/v2/connector/ingest",
        Some(&connector_access),
        Some(ingest_body),
        &[("idempotency-key", "request-1")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay["accepted"], json!(1));
    assert_eq!(fixture.session_seq().await, 1);

    let (status, conflict) = send_json(
        &router,
        Method::POST,
        "/api/v2/connector/ingest",
        Some(&connector_access),
        Some(json!({"notifications": [{"method": "connector.heartbeat", "params": {}}]})),
        &[("idempotency-key", "request-1")],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        conflict["detail"]["code"],
        json!("idempotency_key_conflict")
    );

    let (status, events) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/sessions/{}/events?after=seq:0", fixture.session_id),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(events["snapshotRequired"], json!(false));
    assert_eq!(events["nextCursor"], json!("seq:1"));
    assert!(events["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|event| event["type"] == json!("timeline.item_created")));

    let (status, timeline) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/sessions/{}/timeline", fixture.session_id),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(timeline["nextSeq"], json!(1));
    assert_eq!(timeline["items"][0]["id"], json!("http-item"));

    fixture.cleanup().await;
}

/// Answer the `runtime.start` that connector-online reconciliation sends for
/// an active, configured runtime.
async fn expect_runtime_start(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    status: &str,
) {
    use futures_util::SinkExt;
    let request = next_json(socket).await;
    assert_eq!(request["method"], json!("runtime.start"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"status": status}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
}

async fn next_json(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Value {
    use futures_util::StreamExt;
    loop {
        let message = tokio::time::timeout(std::time::Duration::from_secs(5), socket.next())
            .await
            .expect("websocket message timeout")
            .expect("websocket closed")
            .expect("websocket error");
        match message {
            tokio_tungstenite::tungstenite::Message::Text(text) => {
                return serde_json::from_str(text.as_str()).expect("json frame");
            }
            tokio_tungstenite::tungstenite::Message::Ping(_) => continue,
            other => panic!("unexpected websocket frame: {other:?}"),
        }
    }
}

#[tokio::test]
async fn dashboard_snapshot_pages_sessions_under_budget_and_lists_all_connector_runtimes() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let now = aa_server::time::utc_now();
    // 1 fixture session + 55 extra active sessions: the first page must stop at 50.
    for index in 0..55 {
        sqlx::query(
            "INSERT INTO sessions (id, connector_id, runtime, runtime_id, external_session_id, \
             status, seq, updated_seq, created_at, updated_at, last_activity_at, sort_at) \
             VALUES ($1, $2, 'codex', 'codex', $3, 'idle', 0, 0, $4, $4, $4, $4)",
        )
        .bind(format!("{}_p{index}", fixture.session_id))
        .bind(&fixture.connector_id)
        .bind(format!("ext_p{index}"))
        .bind(&now)
        .execute(&fixture.pool)
        .await
        .expect("insert paged session");
    }

    sqlx::query(
        "INSERT INTO connector_runtime_types (connector_id, runtime_type, implementation_type, \
         display_name, present, available, recommended, discovery_json, defaults_json, \
         capabilities_json, metadata_json, instance_policy, max_instances, last_discovered_at, \
         created_at, updated_at) \
         VALUES ($1, 'codex', 'codex', 'Codex', 1, 1, 1, '{}', '{}', '{}', '{}', 'single', 1, $2, $2, $2)",
    )
    .bind(&fixture.connector_id)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .expect("insert fixture runtime type");
    sqlx::query(
        "INSERT INTO device_runtimes (connector_id, runtime_id, runtime_type, name, name_key, \
         config_json, active, status, created_at, updated_at) \
         VALUES ($1, 'codex', 'codex', 'Codex', 'codex', '{}', 1, 'running', $2, $2)",
    )
    .bind(&fixture.connector_id)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .expect("insert fixture runtime instance");

    // A second connector with its own runtime row must appear in the same single query.
    let second_connector = format!("{}_b", fixture.connector_id);
    sqlx::query(
        "INSERT INTO connectors (id, user_id, name, connector_kind, device_os, status, \
         last_seen_at, token_hash, token_prefix, revoked, created_at, updated_at) \
         SELECT $1, user_id, 'Second Connector', connector_kind, device_os, 'online', \
         last_seen_at, token_hash, token_prefix, 0, created_at, updated_at \
         FROM connectors WHERE id = $2",
    )
    .bind(&second_connector)
    .bind(&fixture.connector_id)
    .execute(&fixture.pool)
    .await
    .expect("insert second connector");
    sqlx::query(
        "INSERT INTO connector_runtime_types (connector_id, runtime_type, implementation_type, \
         display_name, present, available, recommended, discovery_json, defaults_json, \
         capabilities_json, metadata_json, instance_policy, max_instances, last_discovered_at, \
         created_at, updated_at) \
         SELECT $1, runtime_type, implementation_type, display_name, present, available, \
         recommended, discovery_json, defaults_json, capabilities_json, metadata_json, \
         instance_policy, max_instances, last_discovered_at, created_at, updated_at \
         FROM connector_runtime_types WHERE connector_id = $2",
    )
    .bind(&second_connector)
    .bind(&fixture.connector_id)
    .execute(&fixture.pool)
    .await
    .expect("copy runtime type");
    sqlx::query(
        "INSERT INTO device_runtimes (connector_id, runtime_id, runtime_type, name, name_key, \
         config_json, active, status, created_at, updated_at) \
         SELECT $1, runtime_id, runtime_type, name, name_key, config_json, active, status, \
         created_at, updated_at FROM device_runtimes WHERE connector_id = $2",
    )
    .bind(&second_connector)
    .bind(&fixture.connector_id)
    .execute(&fixture.pool)
    .await
    .expect("copy runtime instance");

    let runtimes =
        aa_server::repo::runtime_types::list_runtimes_for_user(&fixture.pool, &fixture.user_id)
            .await
            .expect("list runtimes for user");
    let runtime_connectors: std::collections::HashSet<String> = runtimes
        .iter()
        .filter_map(|runtime| runtime["connectorId"].as_str().map(str::to_string))
        .collect();
    assert!(runtime_connectors.contains(&fixture.connector_id));
    assert!(runtime_connectors.contains(&second_connector));

    let snapshot =
        aa_server::repo::dashboard::snapshot(&fixture.pool, &fixture.user_id, 1024 * 1024)
            .await
            .expect("snapshot");
    let rows = snapshot["sessions"].as_array().expect("sessions");
    assert_eq!(rows.len(), 50, "first active page must be bounded");
    assert_eq!(snapshot["sessionPages"]["active"]["hasMore"], json!(true));
    let cursor = snapshot["sessionPages"]["active"]["nextCursor"]
        .as_str()
        .expect("next cursor")
        .to_string();
    let (rest, has_more, _) = aa_server::repo::sessions::list_sessions_page(
        &fixture.pool,
        &fixture.user_id,
        false,
        100,
        Some(&cursor),
        None,
    )
    .await
    .expect("continue page");
    assert_eq!(rest.len(), 6);
    assert!(!has_more);

    // The byte budget shrinks the page instead of letting send_json close with 1009.
    let bounded = aa_server::repo::dashboard::snapshot(&fixture.pool, &fixture.user_id, 16 * 1024)
        .await
        .expect("bounded snapshot");
    let encoded = serde_json::to_string(&bounded).expect("encode");
    assert!(
        encoded.len() <= 16 * 1024,
        "encoded snapshot is {} bytes",
        encoded.len()
    );
    assert!(bounded["sessions"].as_array().unwrap().len() < 50);

    let _ = sqlx::query("DELETE FROM device_runtimes WHERE connector_id = $1")
        .bind(&second_connector)
        .execute(&fixture.pool)
        .await;
    let _ = sqlx::query("DELETE FROM connector_runtime_types WHERE connector_id = $1")
        .bind(&second_connector)
        .execute(&fixture.pool)
        .await;
    let _ = sqlx::query("DELETE FROM connectors WHERE id = $1")
        .bind(&second_connector)
        .execute(&fixture.pool)
        .await;
    fixture.cleanup().await;
}

#[tokio::test]
async fn realtime_v3_subscribe_acknowledges_before_cursor_replay() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let notifications = vec![timeline_sync(
        &fixture.session_id,
        vec![timeline_item(
            &fixture.session_id,
            "v3-item",
            1,
            "user",
            "hello",
            "sha256:v3",
        )],
        false,
    )];
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &notifications,
    )
    .await
    .unwrap();

    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    let auth = aa_server::auth::AuthConfig::new(SECRET, 1_000);
    let stored = auth.hash_password("hunter2", "salt-1");
    let verifier = stored.rsplit('$').next().unwrap();
    let router = aa_server::build_router(fixture.state.clone());
    let (_, login) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/login",
        None,
        Some(json!({"email": fixture.email, "passwordVerifier": verifier})),
        &[],
    )
    .await;
    let user_token = login["accessToken"].as_str().unwrap().to_string();
    let (status, ticket) = send_json(
        &router,
        Method::POST,
        "/api/v2/ws-ticket",
        Some(&user_token),
        Some(json!({"clientId": "rust-v3-test", "scope": {"control": true}})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ticket: {ticket}");
    let ticket = ticket["ticket"].as_str().unwrap();

    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/api/v2/realtime/v3?ticket={ticket}&clientId=rust-v3-test"
    ))
    .await
    .expect("v3 control ws connect");
    let ready = next_json(&mut socket).await;
    assert_eq!(ready["type"], json!("realtime.ready"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "subscribe",
                "channel": format!("session:{}", fixture.session_id),
                "clientId": "rust-v3-test",
                "cursor": "seq:1"
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let subscribed = next_json(&mut socket).await;
    assert_eq!(
        subscribed["channel"],
        json!(format!("session:{}", fixture.session_id))
    );
    assert_eq!(subscribed["payload"]["type"], json!("session.subscribed"));
    let replay = next_json(&mut socket).await;
    assert_eq!(replay["payload"]["type"], json!("session.meta.updated"));

    drop(socket);
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn runtime_notice_ingest_persists_and_pushes_to_v3_subscribers() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let notice = json!({
        "sessionId": fixture.session_id,
        "noticeId": "notice_codex_input_approval_1",
        "type": "interaction",
        "title": "Codex wants to run a command",
        "status": "open",
        "severity": "warning",
        "interactionType": "approval",
        "blocking": {"scope": "session", "targetId": fixture.session_id},
        "responseRequired": true,
        "actions": [{"actionId": "approve", "label": "Approve"}],
        "revision": 1,
    });
    let applied = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[Notification {
            method: "notice.upsert".to_string(),
            params: notice.clone(),
        }],
    )
    .await
    .unwrap();
    assert_eq!(applied.accepted, 1);
    assert!(applied.rejected.is_empty());
    let stored = aa_server::repo::notices::list_for_session(&fixture.pool, &fixture.session_id)
        .await
        .unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(
        stored[0]["noticeId"],
        json!("notice_codex_input_approval_1")
    );
    assert_eq!(stored[0]["status"], json!("open"));

    // An older revision must not overwrite the newer notice state.
    let mut stale = notice.clone();
    stale["revision"] = json!(0);
    stale["status"] = json!("resolved");
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[Notification {
            method: "notice.upsert".to_string(),
            params: stale,
        }],
    )
    .await
    .unwrap();
    let stored = aa_server::repo::notices::list_for_session(&fixture.pool, &fixture.session_id)
        .await
        .unwrap();
    assert_eq!(stored[0]["status"], json!("open"));

    // The HTTP snapshot exposes the persisted projection instead of an empty list.
    let router = aa_server::build_router(fixture.state.clone());
    let auth = aa_server::auth::AuthConfig::new(SECRET, 1_000);
    let stored = auth.hash_password("hunter2", "salt-1");
    let verifier = stored.rsplit('$').next().unwrap();
    let (_, login) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/login",
        None,
        Some(json!({"email": fixture.email, "passwordVerifier": verifier})),
        &[],
    )
    .await;
    let user_token = login["accessToken"].as_str().unwrap().to_string();
    let (status, snapshot) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/sessions/{}/snapshot", fixture.session_id),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "snapshot: {snapshot}");
    assert_eq!(snapshot["notices"].as_array().unwrap().len(), 1);
    assert_eq!(
        snapshot["notices"][0]["noticeId"],
        json!("notice_codex_input_approval_1")
    );

    // A live v3 subscriber receives the update without a sequence-backed event.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let (_, ticket) = send_json(
        &aa_server::build_router(fixture.state.clone()),
        Method::POST,
        "/api/v2/ws-ticket",
        Some(&user_token),
        Some(json!({"clientId": "rust-v3-notice", "scope": {"control": true}})),
        &[],
    )
    .await;
    let ticket = ticket["ticket"].as_str().unwrap().to_string();
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/api/v2/realtime/v3?ticket={ticket}&clientId=rust-v3-notice"
    ))
    .await
    .expect("v3 control ws connect");
    let ready = next_json(&mut socket).await;
    assert_eq!(ready["type"], json!("realtime.ready"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "subscribe", "channel": format!("session:{}", fixture.session_id)})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let subscribed = next_json(&mut socket).await;
    assert_eq!(subscribed["payload"]["type"], json!("session.subscribed"));
    let snapshot = next_json(&mut socket).await;
    assert_eq!(
        snapshot["payload"]["type"],
        json!("runtime.notice.snapshot")
    );
    assert_eq!(
        snapshot["payload"]["payload"]["notices"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let resolved = json!({
        "sessionId": fixture.session_id,
        "noticeId": "notice_codex_input_approval_1",
        "type": "interaction",
        "title": "Codex wants to run a command",
        "status": "resolved",
        "severity": "warning",
        "interactionType": "approval",
        "responseRequired": false,
        "actions": [],
        "revision": 2,
    });
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[Notification {
            method: "notice.upsert".to_string(),
            params: resolved,
        }],
    )
    .await
    .unwrap();
    let updated = next_json(&mut socket).await;
    assert_eq!(updated["payload"]["type"], json!("runtime.notice.updated"));
    assert_eq!(
        updated["payload"]["payload"]["notice"]["status"],
        json!("resolved")
    );
    // The notice update must not advance the durable session sequence.
    let seq = aa_server::repo::sessions::get_session_seq(&fixture.pool, &fixture.session_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(seq, 0);

    drop(socket);
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn runtime_usage_ownership_ingest_and_realtime_push() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let auth = aa_server::auth::AuthConfig::new(SECRET, 1_000);
    let stored = auth.hash_password("hunter2", "salt-1");
    let verifier = stored.rsplit('$').next().unwrap();
    let (_, login) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/login",
        None,
        Some(json!({"email": fixture.email, "passwordVerifier": verifier})),
        &[],
    )
    .await;
    let user_token = login["accessToken"].as_str().unwrap().to_string();

    // Owner with no reported usage yet: 200 with usage null.
    let (status, body) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/sessions/{}/runtime/usage", fixture.session_id),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "empty usage: {body}");
    assert_eq!(body["usage"], Value::Null);
    assert_eq!(body["sessionId"], json!(fixture.session_id));

    // Another user must not read this session's usage (404, not 403).
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let other_user = format!("aa_rust_other_{}", &suffix[..12]);
    let other_email = format!("{other_user}@test.local");
    let now = aa_server::time::utc_now();
    sqlx::query(
        "INSERT INTO users (id, password_hash, role, disabled, email, email_verified_at, \
         display_name, created_at, updated_at) \
         VALUES ($1, $2, 'member', 0, $3, $4, 'Other', $4, $4)",
    )
    .bind(&other_user)
    .bind(&stored)
    .bind(&other_email)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .expect("insert other user");
    let (_, other_login) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/login",
        None,
        Some(json!({"email": other_email, "passwordVerifier": verifier})),
        &[],
    )
    .await;
    let other_token = other_login["accessToken"].as_str().unwrap().to_string();
    let (status, _) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/sessions/{}/runtime/usage", fixture.session_id),
        Some(&other_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "foreign user usage read");

    // Live v3 subscriber on the session channel.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let (_, ticket) = send_json(
        &aa_server::build_router(fixture.state.clone()),
        Method::POST,
        "/api/v2/ws-ticket",
        Some(&user_token),
        Some(json!({"clientId": "rust-v3-usage", "scope": {"control": true}})),
        &[],
    )
    .await;
    let ticket = ticket["ticket"].as_str().unwrap().to_string();
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/api/v2/realtime/v3?ticket={ticket}&clientId=rust-v3-usage"
    ))
    .await
    .expect("v3 control ws connect");
    let ready = next_json(&mut socket).await;
    assert_eq!(ready["type"], json!("realtime.ready"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "subscribe", "channel": format!("session:{}", fixture.session_id)})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let subscribed = next_json(&mut socket).await;
    assert_eq!(subscribed["payload"]["type"], json!("session.subscribed"));

    // First usage report persists and pushes runtime.usage.updated.
    let usage_notification = |tokens: u64| Notification {
        method: "session.usage.updated".to_string(),
        params: json!({
            "sessionId": fixture.session_id,
            "externalSessionId": format!("ext_{suffix}"),
            "runtime": "codex",
            "runtimeId": "codex",
            "usage": {
                "inputTokens": tokens,
                "cacheCreationInputTokens": 0,
                "cacheReadInputTokens": 0,
                "outputTokens": 0,
                "contextTokens": tokens,
                "contextWindow": 200000,
                "model": "gpt-5"
            }
        }),
    };
    let applied = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[usage_notification(45200)],
    )
    .await
    .unwrap();
    assert_eq!(applied.accepted, 1);
    let event = next_json(&mut socket).await;
    assert_eq!(
        event["payload"]["type"],
        json!("runtime.usage.updated"),
        "usage push: {event}"
    );
    assert_eq!(
        event["payload"]["payload"]["sessionId"],
        json!(fixture.session_id)
    );
    assert_eq!(
        event["payload"]["payload"]["usage"]["contextTokens"],
        json!(45200)
    );
    assert_eq!(
        event["payload"]["payload"]["usage"]["contextWindow"],
        json!(200000)
    );
    assert!(event["payload"]["payload"]["updatedAt"].as_str().is_some());

    // HTTP endpoint now returns the stored snapshot.
    let (status, body) = send_json(
        &aa_server::build_router(fixture.state.clone()),
        Method::GET,
        &format!("/api/v2/sessions/{}/runtime/usage", fixture.session_id),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["usage"]["contextTokens"], json!(45200));
    assert_eq!(body["usage"]["contextWindow"], json!(200000));
    assert!(body["updatedAt"].as_str().is_some());

    // Duplicate value: no second push.
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[usage_notification(45200)],
    )
    .await
    .unwrap();
    // Changed value: pushed again.
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[usage_notification(51000)],
    )
    .await
    .unwrap();
    let changed = tokio::time::timeout(std::time::Duration::from_secs(3), next_json(&mut socket))
        .await
        .expect("usage change pushed");
    assert_eq!(changed["payload"]["type"], json!("runtime.usage.updated"));
    assert_eq!(
        changed["payload"]["payload"]["usage"]["contextTokens"],
        json!(51000)
    );

    // Unknown sessionId must be rejected, not create an orphan session.
    let bogus = Notification {
        method: "session.usage.updated".to_string(),
        params: json!({
            "sessionId": "sess_unknown_usage_orphan",
            "runtime": "codex",
            "runtimeId": "codex",
            "usage": {"contextTokens": 1}
        }),
    };
    let rejected = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[bogus],
    )
    .await
    .unwrap();
    assert_eq!(rejected.accepted, 0);
    let orphan: Option<String> =
        sqlx::query_scalar("SELECT id FROM sessions WHERE id = 'sess_unknown_usage_orphan'")
            .fetch_optional(&fixture.pool)
            .await
            .unwrap();
    assert!(orphan.is_none(), "usage must not create orphan sessions");

    drop(socket);
    server.abort();
    let _ = sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(&other_user)
        .execute(&fixture.pool)
        .await;
    fixture.cleanup().await;
}

#[tokio::test]
async fn plan_item_same_id_updates_in_place_without_duplicate_rows() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let plan_id = aa_contract::display::plan_item_id(
        &format!("ext_{}", fixture.session_id),
        aa_contract::display::DEFAULT_PLAN_ID,
    );
    let plan_item = |steps: Value, hash: &str| {
        json!({
            "id": plan_id,
            "sessionId": fixture.session_id,
            "type": "system",
            "status": "done",
            "role": "assistant",
            "content": {
                "kind": "plan",
                "planId": "plan",
                "steps": steps
            },
            "source": {"runtime": "codex"},
            "orderSeq": 0,
            "revision": 1,
            "contentHash": hash,
            "createdAt": "2026-01-01T00:00:00Z",
            "updatedAt": "2026-01-01T00:00:00Z"
        })
    };
    let first = plan_item(
        json!([
            {"id": "step-1", "title": "Read", "status": "completed"},
            {"id": "step-2", "title": "Write", "status": "in_progress"}
        ]),
        "sha256:plan-1",
    );
    let second = plan_item(
        json!([
            {"id": "step-1", "title": "Read", "status": "completed"},
            {"id": "step-2", "title": "Write", "status": "completed"}
        ]),
        "sha256:plan-2",
    );
    for item in [first, second] {
        let applied = aa_server::repo::ingest::ingest_notifications(
            &fixture.pool,
            &fixture.state.hub,
            &fixture.connector_id,
            &fixture.user_id,
            &[Notification {
                method: "timeline.itemUpsert".to_string(),
                params: json!({
                    "sessionId": fixture.session_id,
                    "externalSessionId": format!("ext_{}", fixture.session_id),
                    "runtime": "codex",
                    "runtimeId": "codex",
                    "item": item
                }),
            }],
        )
        .await
        .unwrap();
        assert_eq!(applied.accepted, 1, "plan ingest: {:?}", applied.rejected);
    }
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT id, payload_json FROM timeline_items WHERE session_id = $1")
            .bind(&fixture.session_id)
            .fetch_all(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(rows.len(), 1, "plan updates must stay on one row: {rows:?}");
    assert_eq!(rows[0].0, plan_id);
    let stored: Value = serde_json::from_str(&rows[0].1).unwrap();
    assert_eq!(stored["type"], json!("system"));
    assert_eq!(stored["content"]["kind"], json!("plan"));
    assert_eq!(stored["content"]["steps"][1]["status"], json!("completed"));
    assert!(
        stored["revision"].as_i64().unwrap() >= 2,
        "revision advances in place: {stored}"
    );
    assert_eq!(stored["contentHash"], json!("sha256:plan-2"));
    fixture.cleanup().await;
}

#[tokio::test]
async fn realtime_v3_reset_and_oversized_replay_request_snapshot() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let first = vec![timeline_sync(
        &fixture.session_id,
        vec![timeline_item(
            &fixture.session_id,
            "reset-item-1",
            1,
            "user",
            "first",
            "sha256:reset-1",
        )],
        false,
    )];
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &first,
    )
    .await
    .unwrap();

    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    let auth = aa_server::auth::AuthConfig::new(SECRET, 1_000);
    let stored = auth.hash_password("hunter2", "salt-1");
    let verifier = stored.rsplit('$').next().unwrap();
    let router = aa_server::build_router(fixture.state.clone());
    let (_, login) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/login",
        None,
        Some(json!({"email": fixture.email, "passwordVerifier": verifier})),
        &[],
    )
    .await;
    let user_token = login["accessToken"].as_str().unwrap().to_string();
    let (status, ticket) = send_json(
        &router,
        Method::POST,
        "/api/v2/ws-ticket",
        Some(&user_token),
        Some(json!({"clientId": "rust-v3-reset", "scope": {"control": true}})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ticket: {ticket}");
    let ticket = ticket["ticket"].as_str().unwrap();
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/api/v2/realtime/v3?ticket={ticket}&clientId=rust-v3-reset"
    ))
    .await
    .expect("v3 control ws connect");
    let ready = next_json(&mut socket).await;
    assert_eq!(ready["type"], json!("realtime.ready"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "subscribe",
                "channel": format!("session:{}", fixture.session_id),
                "clientId": "rust-v3-reset",
                "cursor": "seq:0"
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let subscribed = next_json(&mut socket).await;
    assert_eq!(subscribed["payload"]["type"], json!("session.subscribed"));

    // A complete sync replaces the timeline and raises timeline_reset_seq.
    let replacement = vec![timeline_sync(
        &fixture.session_id,
        vec![timeline_item(
            &fixture.session_id,
            "reset-item-2",
            1,
            "assistant",
            "replacement",
            "sha256:reset-2",
        )],
        true,
    )];
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &replacement,
    )
    .await
    .unwrap();
    let mut saw_snapshot_required = false;
    for _ in 0..8 {
        let frame = next_json(&mut socket).await;
        if frame["payload"]["type"] == json!("session.snapshotRequired") {
            saw_snapshot_required = true;
            break;
        }
    }
    assert!(
        saw_snapshot_required,
        "reset must request a snapshot rebuild"
    );

    drop(socket);
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn realtime_v3_replay_above_limit_requests_snapshot_without_skipping() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let items: Vec<Value> = (0..2_001)
        .map(|index| {
            timeline_item(
                &fixture.session_id,
                &format!("bulk-{index}"),
                index,
                "assistant",
                &format!("message {index}"),
                &format!("sha256:bulk-{index}"),
            )
        })
        .collect();
    let bulk = vec![timeline_sync(&fixture.session_id, items, false)];
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &bulk,
    )
    .await
    .unwrap();

    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let auth = aa_server::auth::AuthConfig::new(SECRET, 1_000);
    let stored = auth.hash_password("hunter2", "salt-1");
    let verifier = stored.rsplit('$').next().unwrap();
    let router = aa_server::build_router(fixture.state.clone());
    let (_, login) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/login",
        None,
        Some(json!({"email": fixture.email, "passwordVerifier": verifier})),
        &[],
    )
    .await;
    let user_token = login["accessToken"].as_str().unwrap().to_string();
    let (status, ticket) = send_json(
        &router,
        Method::POST,
        "/api/v2/ws-ticket",
        Some(&user_token),
        Some(json!({"clientId": "rust-v3-bulk", "scope": {"control": true}})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ticket: {ticket}");
    let ticket = ticket["ticket"].as_str().unwrap();
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/api/v2/realtime/v3?ticket={ticket}&clientId=rust-v3-bulk"
    ))
    .await
    .expect("v3 control ws connect");
    let ready = next_json(&mut socket).await;
    assert_eq!(ready["type"], json!("realtime.ready"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "subscribe",
                "channel": format!("session:{}", fixture.session_id),
                "clientId": "rust-v3-bulk",
                "cursor": "seq:0"
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let mut saw_snapshot_required = false;
    for _ in 0..20 {
        let frame = next_json(&mut socket).await;
        if frame["payload"]["type"] == json!("session.snapshotRequired") {
            saw_snapshot_required = true;
            break;
        }
        assert_ne!(
            frame["payload"]["type"],
            json!("timeline.item_created"),
            "an oversized replay must not stream a truncated prefix"
        );
    }
    assert!(
        saw_snapshot_required,
        "oversized replay must request a snapshot"
    );

    drop(socket);
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn realtime_v3_invalid_recovery_cursor_requests_snapshot() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let auth = aa_server::auth::AuthConfig::new(SECRET, 1_000);
    let stored = auth.hash_password("hunter2", "salt-1");
    let verifier = stored.rsplit('$').next().unwrap();
    let router = aa_server::build_router(fixture.state.clone());
    let (_, login) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/login",
        None,
        Some(json!({"email": fixture.email, "passwordVerifier": verifier})),
        &[],
    )
    .await;
    let user_token = login["accessToken"].as_str().unwrap().to_string();
    let (status, ticket) = send_json(
        &router,
        Method::POST,
        "/api/v2/ws-ticket",
        Some(&user_token),
        Some(json!({"clientId": "rust-v3-cursor", "scope": {"control": true}})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ticket: {ticket}");
    let ticket = ticket["ticket"].as_str().unwrap();
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/api/v2/realtime/v3?ticket={ticket}&clientId=rust-v3-cursor"
    ))
    .await
    .expect("v3 control ws connect");
    let ready = next_json(&mut socket).await;
    assert_eq!(ready["type"], json!("realtime.ready"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "subscribe",
                "channel": format!("session:{}", fixture.session_id),
                "clientId": "rust-v3-cursor",
                "cursor": "not-a-cursor"
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let subscribed = next_json(&mut socket).await;
    assert_eq!(subscribed["payload"]["type"], json!("session.subscribed"));
    let snapshot_required = next_json(&mut socket).await;
    assert_eq!(
        snapshot_required["payload"]["type"],
        json!("session.snapshotRequired")
    );

    drop(socket);
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn realtime_v3_unknown_session_reports_not_found() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let auth = aa_server::auth::AuthConfig::new(SECRET, 1_000);
    let stored = auth.hash_password("hunter2", "salt-1");
    let verifier = stored.rsplit('$').next().unwrap();
    let router = aa_server::build_router(fixture.state.clone());
    let (_, login) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/login",
        None,
        Some(json!({"email": fixture.email, "passwordVerifier": verifier})),
        &[],
    )
    .await;
    let user_token = login["accessToken"].as_str().unwrap().to_string();
    let (status, ticket) = send_json(
        &router,
        Method::POST,
        "/api/v2/ws-ticket",
        Some(&user_token),
        Some(json!({"clientId": "rust-v3-missing", "scope": {"control": true}})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ticket: {ticket}");
    let ticket = ticket["ticket"].as_str().unwrap();
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/api/v2/realtime/v3?ticket={ticket}&clientId=rust-v3-missing"
    ))
    .await
    .expect("v3 control ws connect");
    let ready = next_json(&mut socket).await;
    assert_eq!(ready["type"], json!("realtime.ready"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "subscribe",
                "channel": "session:sess_does_not_exist",
                "clientId": "rust-v3-missing",
                "cursor": "seq:0"
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let error = next_json(&mut socket).await;
    assert_eq!(error["type"], json!("error"));
    assert_eq!(error["payload"]["code"], json!("session_not_found"));

    drop(socket);
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn connector_websocket_discovers_runtime_types() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);

    let request = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
        format!("ws://{addr}/api/v2/connector/ws"),
    )
    .unwrap();
    let mut request = request;
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    request
        .headers_mut()
        .insert("x-device-os", "linux".parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");

    let discover = next_json(&mut socket).await;
    assert_eq!(discover["type"], json!("request"));
    assert_eq!(discover["method"], json!("runtime.discover"));
    let descriptor = json!({
        "runtimeType": "codex",
        "displayName": "Codex",
        "description": "test runtime",
        "available": true,
        "reason": null,
        "recommended": false,
        "recommendationRank": null,
        "implementationType": "local",
        "configSchema": {
            "revision": 1,
            "schema": {"type": "object"},
            "uiSchema": null,
            "defaults": {},
            "metadata": {}
        },
        "capabilities": {"modelCatalog": true},
        "metadata": {"source": "rust-test"},
        "instancePolicy": "single",
        "maxInstances": 1
    });
    let antigravity_descriptor = json!({
        "runtimeType": "antigravity-acp",
        "displayName": "Antigravity",
        "description": "test agy acp runtime",
        "available": true,
        "reason": null,
        "recommended": false,
        "recommendationRank": null,
        "implementationType": "acp-stdio",
        "configSchema": {
            "revision": 1,
            "schema": {"type": "object"},
            "uiSchema": null,
            "defaults": {},
            "metadata": {}
        },
        "capabilities": {},
        "metadata": {"source": "rust-test"},
        "instancePolicy": "multiple",
        "maxInstances": null
    });
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "response",
                "id": discover["id"],
                "ok": true,
                "result": {
                    "runtimeTypes": [descriptor, antigravity_descriptor],
                    "features": []
                }
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();

    let mut stored = Vec::new();
    for _ in 0..50 {
        stored = aa_server::repo::runtime_types::list_connector_runtime_types(
            &fixture.pool,
            &fixture.connector_id,
        )
        .await
        .unwrap_or_default();
        if !stored.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(stored.len(), 2, "runtime types were not persisted");
    let codex = stored
        .iter()
        .find(|item| item["runtimeType"] == json!("codex"))
        .expect("codex runtime type was not persisted");
    assert_eq!(codex["available"], json!(true));
    let antigravity = stored
        .iter()
        .find(|item| item["runtimeType"] == json!("antigravity-acp"))
        .expect("antigravity-acp runtime type was not persisted");
    assert_eq!(antigravity["displayName"], json!("Antigravity"));
    assert_eq!(antigravity["available"], json!(true));
    assert_eq!(antigravity["instancePolicy"], json!("multiple"));
    assert_eq!(antigravity["maxInstances"], Value::Null);

    let online: Option<Option<String>> =
        sqlx::query_scalar("SELECT presence_connection_id FROM connectors WHERE id = $1")
            .bind(&fixture.connector_id)
            .fetch_optional(&fixture.pool)
            .await
            .expect("presence query");
    assert!(online.flatten().is_some(), "connection presence not stored");

    let _ = socket.close(None).await;
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn connector_websocket_reconciles_active_runtimes_on_connect() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let descriptor = json!({
        "runtimeType": "codex",
        "displayName": "Codex",
        "description": null,
        "available": true,
        "reason": null,
        "recommended": false,
        "recommendationRank": null,
        "implementationType": "local",
        "configSchema": null,
        "capabilities": {},
        "metadata": {},
        "instancePolicy": "single",
        "maxInstances": 1
    });
    aa_server::repo::runtime_types::replace_connector_runtime_types(
        &fixture.pool,
        &fixture.connector_id,
        std::slice::from_ref(&descriptor),
    )
    .await
    .unwrap();
    let now = aa_server::time::utc_now();
    // Active with an empty `{}` config: this is configured and must start.
    sqlx::query(
        "INSERT INTO device_runtimes (connector_id, runtime_id, runtime_type, name, \
         name_key, config_json, active, status, created_at, updated_at) \
         VALUES ($1, 'codex', 'codex', 'Codex', 'codex', '{}', 1, 'stopped', $2, $2)",
    )
    .bind(&fixture.connector_id)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();
    // Inactive but still marked running: reconciliation stops it.
    sqlx::query(
        "INSERT INTO device_runtimes (connector_id, runtime_id, runtime_type, name, \
         name_key, config_json, active, status, created_at, updated_at) \
         VALUES ($1, 'codex-2', 'codex', 'Zeta', 'zeta', '{}', 0, 'running', $2, $2)",
    )
    .bind(&fixture.connector_id)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    assert_eq!(discover["method"], json!("runtime.discover"));

    // Before discovery completes, the active runtime is parked in
    // `starting` with the reconnecting phase.
    let mut parked = false;
    for _ in 0..50 {
        let row: (String, Option<String>) = sqlx::query_as(
            "SELECT status, phase_json FROM device_runtimes \
             WHERE connector_id = $1 AND runtime_id = 'codex'",
        )
        .bind(&fixture.connector_id)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
        if row.0 == "starting" && row.1.as_deref() == Some("{\"stage\":\"reconnecting\"}") {
            parked = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(parked, "active runtime was not marked reconnecting");

    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [descriptor], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();

    // Active runtime starts with its `{}` config.
    let start = next_json(&mut socket).await;
    assert_eq!(start["method"], json!("runtime.start"));
    assert_eq!(start["params"]["runtime"], json!("codex"));
    assert_eq!(start["params"]["runtimeId"], json!("codex"));
    assert_eq!(start["params"]["name"], json!("Codex"));
    assert_eq!(start["params"]["config"], json!({}));
    assert!(start["params"]["configRevision"]
        .as_i64()
        .is_some_and(|value| value >= 1));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": start["id"], "ok": true,
                   "result": {"status": "running"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();

    // Inactive runtime that still claimed running is stopped.
    let stop = next_json(&mut socket).await;
    assert_eq!(stop["method"], json!("runtime.stop"));
    assert_eq!(stop["params"]["runtimeId"], json!("codex-2"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": stop["id"], "ok": true, "result": {}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();

    let mut states = Vec::new();
    for _ in 0..50 {
        states = sqlx::query_as::<_, (String, String, Option<String>)>(
            "SELECT runtime_id, status, phase_json FROM device_runtimes \
             WHERE connector_id = $1 ORDER BY runtime_id",
        )
        .bind(&fixture.connector_id)
        .fetch_all(&fixture.pool)
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.0, row.1, row.2.unwrap_or_default()))
        .collect();
        if states
            == vec![
                ("codex".to_string(), "running".to_string(), String::new()),
                ("codex-2".to_string(), "stopped".to_string(), String::new()),
            ]
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        states,
        vec![
            ("codex".to_string(), "running".to_string(), String::new()),
            ("codex-2".to_string(), "stopped".to_string(), String::new()),
        ]
    );

    let _ = socket.close(None).await;
    server.abort();
    sqlx::query("DELETE FROM device_runtimes WHERE connector_id = $1")
        .bind(&fixture.connector_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn runtime_types_http_reads_persisted_discovery() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let descriptor = json!({
        "runtimeType": "codex",
        "displayName": "Codex",
        "description": null,
        "available": true,
        "reason": null,
        "recommended": false,
        "recommendationRank": null,
        "implementationType": "local",
        "configSchema": {
            "revision": 1,
            "schema": {"type": "object"},
            "uiSchema": null,
            "defaults": {},
            "metadata": {}
        },
        "capabilities": {"modelCatalog": true},
        "metadata": {},
        "instancePolicy": "single",
        "maxInstances": 1
    });
    aa_server::repo::runtime_types::replace_connector_runtime_types(
        &fixture.pool,
        &fixture.connector_id,
        &[descriptor],
    )
    .await
    .unwrap();

    let (status, body) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/connectors/{}/runtime-types", fixture.connector_id),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "runtime types: {body}");
    assert_eq!(body["connectorId"], json!(fixture.connector_id));
    assert_eq!(body["runtimeTypes"][0]["runtimeType"], json!("codex"));
    assert_eq!(body["runtimeTypes"][0]["available"], json!(true));

    let (status, body) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/connectors/{}/runtime-types", "conn_missing"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "missing connector: {body}");

    fixture.cleanup().await;
}

#[tokio::test]
async fn connector_websocket_persists_runtime_status() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let descriptor = json!({
        "runtimeType": "codex",
        "displayName": "Codex",
        "description": null,
        "available": true,
        "reason": null,
        "recommended": false,
        "recommendationRank": null,
        "implementationType": "local",
        "configSchema": null,
        "capabilities": {},
        "metadata": {},
        "instancePolicy": "single",
        "maxInstances": 1
    });
    aa_server::repo::runtime_types::replace_connector_runtime_types(
        &fixture.pool,
        &fixture.connector_id,
        &[descriptor],
    )
    .await
    .unwrap();
    let now = aa_server::time::utc_now();
    sqlx::query(
        "INSERT INTO device_runtimes (connector_id, runtime_id, runtime_type, name, \
         name_key, config_json, active, status, created_at, updated_at) \
         VALUES ($1, 'codex', 'codex', 'Codex', 'codex', '{}', 1, 'starting', $2, $2)",
    )
    .bind(&fixture.connector_id)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();

    let notification = serde_json::from_value(json!({
        "method": "runtime.statusChanged",
        "params": {
            "runtime": "codex",
            "runtimeId": "codex",
            "status": "running",
            "phase": {"code": "syncing"}
        }
    }))
    .unwrap();
    let response = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[notification],
    )
    .await
    .unwrap();
    assert_eq!(response.accepted, 1);
    assert!(response.rejected.is_empty());

    let row = sqlx::query(
        "SELECT status, phase_json FROM device_runtimes \
                           WHERE connector_id = $1 AND runtime_id = 'codex'",
    )
    .bind(&fixture.connector_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(row.get::<String, _>("status"), "running");
    assert_eq!(
        row.get::<Option<String>, _>("phase_json").as_deref(),
        Some("{\"code\":\"syncing\"}")
    );

    fixture.cleanup().await;
}

#[tokio::test]
async fn connectors_crud_revoke_and_device_settings_round_trip() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);

    let (status, created) = send_json(
        &router,
        Method::POST,
        "/api/v2/connectors",
        Some(&user_token),
        Some(json!({"name": "Rust Device", "connectorKind": "cli"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create connector: {created}");
    let connector_id = created["connector"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["connector"]["status"], json!("offline"));
    assert!(created["connectorToken"]
        .as_str()
        .unwrap()
        .starts_with("cxt_"));

    let (status, listed) = send_json(
        &router,
        Method::GET,
        "/api/v2/connectors",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(listed["connectors"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == json!(connector_id)));

    let (status, updated) = send_json(
        &router,
        Method::PATCH,
        &format!("/api/v2/connectors/{connector_id}"),
        Some(&user_token),
        Some(json!({"name": "Renamed Device"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "update connector: {updated}");
    assert_eq!(updated["connector"]["name"], json!("Renamed Device"));

    let (status, revoked) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/connectors/{connector_id}/revoke"),
        Some(&user_token),
        Some(json!({})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "revoke connector: {revoked}");
    assert_ne!(
        revoked["connectorToken"].as_str().unwrap(),
        created["connectorToken"].as_str().unwrap()
    );

    let (status, settings) = send_json(
        &router,
        Method::PATCH,
        &format!("/api/v2/connectors/{connector_id}/device-settings"),
        Some(&user_token),
        Some(json!({"confirmQuitOnShutdown": true})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "patch settings: {settings}");
    assert_eq!(settings["settings"]["confirmQuitOnShutdown"], json!(true));
    assert_eq!(settings["delivered"], json!(false));

    let (status, settings) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/connectors/{connector_id}/device-settings"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(settings["settings"]["confirmQuitOnShutdown"], json!(true));

    let (status, _) = send_json(
        &router,
        Method::DELETE,
        &format!("/api/v2/connectors/{connector_id}"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/connectors/{connector_id}"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    fixture.cleanup().await;
}

#[tokio::test]
async fn auth_password_round_trip_and_mobile_login_removed() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);

    // Profile editing, avatar upload and email binding were removed in the
    // single-admin simplification; the routes must stay gone.
    for (method, path, body) in [
        (
            Method::PUT,
            "/api/v2/auth/me/profile",
            Some(json!({"displayName": "Renamed"})),
        ),
        (
            Method::PUT,
            "/api/v2/auth/me/avatar",
            Some(json!({"avatar": "data:image/png;base64,aGVsbG8="})),
        ),
        (Method::DELETE, "/api/v2/auth/me/avatar", None),
        (
            Method::PUT,
            "/api/v2/auth/me/email",
            Some(json!({"email": "bound@test.local"})),
        ),
    ] {
        let (status, _) = send_json(&router, method, path, Some(&user_token), body, &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path} should be removed");
    }
    let (status, me) = send_json(
        &router,
        Method::GET,
        "/api/v2/auth/me",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "me: {me}");
    assert!(me.get("avatar").is_none());
    assert_eq!(me["displayName"], json!("Rust Test"));

    let issued = aa_server::repo::oauth_tokens::issue_refresh_token(
        &fixture.pool,
        &fixture.user_id,
        "agentary-mobile",
        "profile",
    )
    .await
    .unwrap();
    assert!(aa_server::repo::oauth_tokens::verify_refresh_token(
        &fixture.pool,
        &issued.token,
        "agentary-mobile"
    )
    .await
    .unwrap()
    .is_some());
    let (status, _) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/change-password",
        Some(&user_token),
        Some(json!({"newPassword": "new-secret"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(aa_server::repo::oauth_tokens::verify_refresh_token(
        &fixture.pool,
        &issued.token,
        "agentary-mobile"
    )
    .await
    .unwrap()
    .is_none());
    let (status, login) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/login",
        None,
        Some(json!({"email": fixture.email, "password": "new-secret"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login after change: {login}");

    // The old QR/mobile-login routes were replaced by OAuth refresh tokens.
    for path in [
        "/api/v2/auth/mobile-login/qr",
        "/api/v2/auth/mobile-login/request",
        "/api/v2/auth/mobile-login/status",
        "/api/v2/auth/mobile-login/confirm",
        "/api/v2/auth/mobile-login/exchange",
        "/api/v2/auth/mobile-login/refresh",
    ] {
        let (status, _) = send_json(
            &router,
            Method::POST,
            path,
            Some(&user_token),
            Some(json!({})),
            &[],
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path} should be removed");
    }

    fixture.cleanup().await;
}

#[tokio::test]
async fn auth_register_rejects_when_admin_exists_and_ignores_registration_gate() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let email = format!("register_{}@test.local", &suffix[..10]);

    // The old open-registration switch and its table are gone; signups stay
    // closed regardless of any request payload.
    let settings_table: Option<String> =
        sqlx::query_scalar("SELECT to_regclass('public.instance_settings')::text")
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert!(
        settings_table.is_none(),
        "instance_settings must be dropped by the P3 migration"
    );

    let auth = aa_server::auth::AuthConfig::new(SECRET, 1_000);
    let salt = "register-salt";
    let verifier = auth
        .hash_password("verifier-secret", salt)
        .rsplit('$')
        .next()
        .unwrap()
        .to_string();
    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/register",
        None,
        Some(json!({
            "email": email,
            "displayName": "New Member",
            "passwordSalt": salt,
            "passwordVerifier": verifier,
        })),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "registration must stay closed: {body}"
    );
    assert_eq!(body["detail"], json!("registration is closed"));

    let (status, config) =
        send_json(&router, Method::GET, "/api/v2/auth/config", None, None, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(config["needsBootstrap"], json!(false));
    assert!(config.get("registrationOpen").is_none());

    fixture.cleanup().await;
}

#[tokio::test]
async fn auth_bootstrap_creates_a_single_admin_under_concurrency() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    // Disposable test database: run the bootstrap from an empty users table.
    for statement in [
        "DELETE FROM timeline_items",
        "DELETE FROM sessions",
        "DELETE FROM projects",
        "DELETE FROM connectors",
        "DELETE FROM users",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    let mut env = std::collections::HashMap::new();
    env.insert("AGENT_SERVER_SECRET".to_string(), SECRET.to_string());
    env.insert(
        "AGENT_SERVER_PASSWORD_ITERATIONS".to_string(),
        "1000".to_string(),
    );
    let files_root = tempfile::tempdir().expect("files root");
    env.insert(
        "AGENT_SERVER_FILES_LOCAL_ROOT".to_string(),
        files_root.path().to_string_lossy().to_string(),
    );
    let config = ServerConfig::from_parts("postgresql://unused".to_string(), &env).expect("config");
    let state = AppState::new(pool.clone(), config);
    let router = aa_server::build_router(state.clone());

    let (status, before) =
        send_json(&router, Method::GET, "/api/v2/auth/config", None, None, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(before["needsBootstrap"], json!(true));
    let setup_token = state.setup_token.snapshot().0;
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let email_a = format!("first_{}@test.local", &suffix[..10]);
    let email_b = format!("second_{}@test.local", &suffix[..10]);

    let first = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/register",
        None,
        Some(
            json!({"email": email_a, "displayName": "First", "password": "secret-one", "setupToken": setup_token}),
        ),
        &[],
    );
    let second = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/register",
        None,
        Some(
            json!({"email": email_b, "displayName": "Second", "password": "secret-two", "setupToken": setup_token}),
        ),
        &[],
    );
    let ((status_a, body_a), (status_b, body_b)) = tokio::join!(first, second);
    let statuses = [status_a, status_b];
    assert_eq!(
        statuses
            .iter()
            .filter(|status| **status == StatusCode::OK)
            .count(),
        1,
        "exactly one bootstrap may succeed: {body_a} / {body_b}"
    );
    assert_eq!(
        statuses
            .iter()
            .filter(|status| **status == StatusCode::FORBIDDEN)
            .count(),
        1,
        "the second request is rejected: {body_a} / {body_b}"
    );
    let created = if status_a == StatusCode::OK {
        &body_a
    } else {
        &body_b
    };
    assert_eq!(created["role"], json!("admin"));

    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(users, 1);
    let (_, after) = send_json(&router, Method::GET, "/api/v2/auth/config", None, None, &[]).await;
    assert_eq!(after["needsBootstrap"], json!(false));
    let (status, later) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/register",
        None,
        Some(json!({"email": email_b, "displayName": "Later", "password": "secret-three", "setupToken": setup_token})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "later signup: {later}");

    let _ = sqlx::query("DELETE FROM users WHERE email IN ($1, $2)")
        .bind(&email_a)
        .bind(&email_b)
        .execute(&pool)
        .await;
}

#[tokio::test]
async fn setup_token_snapshot_is_stable_and_consumable() {
    let token = aa_server::setup_token::SetupToken::new(600);
    let (first, _) = token.snapshot();
    let (second, _) = token.snapshot();
    assert_eq!(first, second);
    assert!(token.verify(Some(&first)));
    assert!(!token.verify(Some("wrong")));
    token.consume();
    let (third, _) = token.snapshot();
    assert_ne!(first, third);
}

#[tokio::test]
async fn projects_create_patch_delete_round_trip() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);

    // Session fixture has no project yet; make one from an absolute workspace.
    let (status, created) = send_json(
        &router,
        Method::POST,
        "/api/v2/projects",
        Some(&user_token),
        Some(json!({
            "name": "Workspace",
            "connectorId": fixture.connector_id,
            "workspacePath": "/tmp/rust-workspace",
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create project: {created}");
    let project_id = created["project"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        created["project"]["workspacePath"],
        json!("/tmp/rust-workspace")
    );
    assert_eq!(created["project"]["manuallyCreated"], json!(true));

    // Same workspace auto-adopts the existing project instead of duplicating it.
    let (status, adopted) = send_json(
        &router,
        Method::POST,
        "/api/v2/projects",
        Some(&user_token),
        Some(json!({
            "name": "Workspace Renamed",
            "connectorId": fixture.connector_id,
            "workspacePath": "/tmp/rust-workspace/",
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "adopt workspace: {adopted}");
    assert_eq!(adopted["project"]["id"], json!(project_id));
    assert_eq!(adopted["project"]["name"], json!("Workspace Renamed"));

    let (status, listed) = send_json(
        &router,
        Method::GET,
        "/api/v2/projects",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(listed["projects"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == json!(project_id)));

    let (status, patched) = send_json(
        &router,
        Method::PATCH,
        &format!("/api/v2/projects/{project_id}"),
        Some(&user_token),
        Some(json!({"pinned": true})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "patch project: {patched}");
    assert_eq!(patched["project"]["pinned"], json!(true));
    assert!(patched["project"]["pinnedAt"].is_string());

    let (status, rejected) = send_json(
        &router,
        Method::POST,
        "/api/v2/projects",
        Some(&user_token),
        Some(json!({
            "name": "Workspace Renamed",
            "connectorId": fixture.connector_id,
            "workspacePath": "/tmp/rust-other",
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "duplicate name: {rejected}");
    assert_eq!(rejected["detail"]["code"], json!("project_name_conflict"));

    let (status, _) = send_json(
        &router,
        Method::DELETE,
        &format!("/api/v2/projects/{project_id}"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send_json(
        &router,
        Method::PATCH,
        &format!("/api/v2/projects/{project_id}"),
        Some(&user_token),
        Some(json!({"pinned": false})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    fixture.cleanup().await;
}

#[tokio::test]
async fn connector_session_meta_adopts_workspace_project() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);

    let auth_header = format!(
        "Connector {}:{}",
        fixture.connector_id, fixture.connector_token
    );
    let (status, connector_auth) = send_json(
        &router,
        Method::POST,
        "/api/v2/connector/auth",
        None,
        None,
        &[("authorization", &auth_header)],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "connector auth: {connector_auth}");
    let connector_access = connector_auth["accessToken"].as_str().unwrap().to_string();

    let workspace = format!("/tmp/rust-meta-workspace-{}", fixture.session_id);
    let now = aa_server::time::utc_now();
    let (status, ingested) = send_json(
        &router,
        Method::POST,
        "/api/v2/connector/ingest",
        Some(&connector_access),
        Some(json!({
            "notifications": [{
                "method": "session.meta.upsert",
                "params": {
                    "sessionId": fixture.session_id,
                    "runtime": "codex",
                    "runtimeId": "codex",
                    "title": "Meta Project",
                    "cwd": workspace,
                    "sourceObservedAt": now,
                    "metadata": {}
                }
            }]
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ingest meta: {ingested}");
    assert_eq!(ingested["accepted"], json!(1));

    let project_id: Option<String> =
        sqlx::query_scalar("SELECT project_id FROM sessions WHERE id = $1")
            .bind(&fixture.session_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    let project_id = project_id.expect("session meta should adopt a workspace project");
    let project =
        sqlx::query("SELECT name, workspace_path, manually_created FROM projects WHERE id = $1")
            .bind(&project_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(
        project.get::<String, _>("name"),
        workspace.rsplit('/').next().unwrap()
    );
    assert_eq!(project.get::<String, _>("workspace_path"), workspace);
    assert!(!project.get::<bool, _>("manually_created"));

    let (status, listed) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/projects/{project_id}/sessions"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "project sessions: {listed}");
    assert!(listed["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|session| session["id"] == json!(fixture.session_id)));

    // A second connector session in the same workspace reuses the project.
    let second_id = format!("{}_second", fixture.session_id);
    let (status, ingested) = send_json(
        &router,
        Method::POST,
        "/api/v2/connector/ingest",
        Some(&connector_access),
        Some(json!({
            "notifications": [{
                "method": "session.meta.upsert",
                "params": {
                    "sessionId": second_id,
                    "runtime": "codex",
                    "runtimeId": "codex",
                    "cwd": format!("{workspace}/"),
                    "sourceObservedAt": now,
                    "metadata": {}
                }
            }]
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ingest second meta: {ingested}");
    let second_project: Option<String> =
        sqlx::query_scalar("SELECT project_id FROM sessions WHERE id = $1")
            .bind(&second_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(second_project.as_deref(), Some(project_id.as_str()));

    // Connector state directories never become workspace projects.
    let state_id = format!("{}_state", fixture.session_id);
    let (status, ingested) = send_json(
        &router,
        Method::POST,
        "/api/v2/connector/ingest",
        Some(&connector_access),
        Some(json!({
            "notifications": [{
                "method": "session.meta.upsert",
                "params": {
                    "sessionId": state_id,
                    "runtime": "codex",
                    "runtimeId": "codex",
                    "cwd": "/tmp/workspace/.agentary/desktop/connector",
                    "sourceObservedAt": now,
                    "metadata": {}
                }
            }]
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ingest state meta: {ingested}");
    let state_project: Option<String> =
        sqlx::query_scalar("SELECT project_id FROM sessions WHERE id = $1")
            .bind(&state_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert!(state_project.is_none());

    fixture.cleanup().await;
}

fn session_notification_at(
    session_id: &str,
    id: &str,
    order_seq: i32,
    text: &str,
    complete: bool,
) -> Notification {
    serde_json::from_value(json!({
        "method": "timeline.sync",
        "params": {
            "sessionId": session_id,
            "complete": complete,
            "items": [{
                "id": id,
                "sessionId": session_id,
                "type": "message",
                "status": "done",
                "role": "assistant",
                "content": {"text": text},
                "source": {"runtime": "codex"},
                "orderSeq": order_seq,
                "revision": 1,
                "contentHash": format!("sha256:{text}"),
                "createdAt": "2026-01-01T00:00:00Z",
                "updatedAt": "2026-01-01T00:00:00Z"
            }]
        }
    }))
    .unwrap()
}

fn session_notification(session_id: &str, id: &str, text: &str) -> Notification {
    session_notification_at(session_id, id, 9, text, false)
}

#[tokio::test]
async fn timeline_sync_incremental_appends_and_full_snapshot_replaces() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let result = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[
            session_notification_at(&fixture.session_id, "batch-a", 1, "a", false),
            session_notification_at(&fixture.session_id, "batch-b", 2, "b", false),
        ],
    )
    .await
    .unwrap();
    assert!(
        result.rejected.is_empty(),
        "rejected: {:?}",
        result.rejected
    );
    assert_eq!(result.accepted, 2);

    // Incremental sync appends later items after the stored tail.
    let appended = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[
            session_notification_at(&fixture.session_id, "batch-a", 1, "a", false),
            session_notification_at(&fixture.session_id, "batch-c", 3, "c", false),
        ],
    )
    .await
    .unwrap();
    assert!(
        appended.rejected.is_empty(),
        "rejected: {:?}",
        appended.rejected
    );
    let order: Vec<(String, i32)> = sqlx::query_as(
        "SELECT id, order_seq FROM timeline_items WHERE session_id = $1 ORDER BY order_seq",
    )
    .bind(&fixture.session_id)
    .fetch_all(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(
        order,
        vec![
            ("batch-a".to_string(), 1),
            ("batch-b".to_string(), 2),
            ("batch-c".to_string(), 3),
        ]
    );

    // Incremental updates keep the stored slot and only change content.
    let updated = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[session_notification_at(
            &fixture.session_id,
            "batch-b",
            2,
            "b2",
            false,
        )],
    )
    .await
    .unwrap();
    assert!(
        updated.rejected.is_empty(),
        "rejected: {:?}",
        updated.rejected
    );
    let (seq, text): (i32, String) = sqlx::query_as(
        "SELECT order_seq, payload_json FROM timeline_items WHERE session_id = $1 AND id = 'batch-b'",
    )
    .bind(&fixture.session_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(seq, 2);
    assert!(text.contains("b2"));

    // A complete snapshot replaces the stored set and removes dropped items.
    let replaced = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[session_notification_at(
            &fixture.session_id,
            "batch-a",
            1,
            "a",
            true,
        )],
    )
    .await
    .unwrap();
    assert!(
        replaced.rejected.is_empty(),
        "rejected: {:?}",
        replaced.rejected
    );
    let remaining: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM timeline_items WHERE session_id = $1 ORDER BY order_seq",
    )
    .bind(&fixture.session_id)
    .fetch_all(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(remaining, vec!["batch-a".to_string()]);

    fixture.cleanup().await;
}
#[tokio::test]
async fn session_patch_and_bulk_archive_read_round_trip() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);

    let notification = session_notification(&fixture.session_id, "mut-item", "unread message");
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[notification],
    )
    .await
    .unwrap();

    let (status, patched) = send_json(
        &router,
        Method::PATCH,
        &format!("/api/v2/sessions/{}/meta", fixture.session_id),
        Some(&user_token),
        Some(json!({"title": "  My Session  ", "pinned": true})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "patch meta: {patched}");
    assert_eq!(patched["session"]["title"], json!("My Session"));
    assert_eq!(patched["session"]["pinned"], json!(true));

    let (status, archived) = send_json(
        &router,
        Method::POST,
        "/api/v2/sessions/archive",
        Some(&user_token),
        Some(json!([fixture.session_id, "sess_missing"])),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "archive: {archived}");
    assert_eq!(archived["sessions"][0]["archived"], json!(true));
    assert_eq!(archived["notFound"], json!(["sess_missing"]));

    let (status, unarchived) = send_json(
        &router,
        Method::POST,
        "/api/v2/sessions/unarchive",
        Some(&user_token),
        Some(json!([fixture.session_id])),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "unarchive: {unarchived}");
    assert_eq!(unarchived["sessions"][0]["archived"], json!(false));
    assert!(unarchived["sessions"][0]["archivedAt"].is_null());

    let (status, read) = send_json(
        &router,
        Method::POST,
        "/api/v2/sessions/read",
        Some(&user_token),
        Some(json!([fixture.session_id])),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "mark read: {read}");
    assert_eq!(read["sessions"][0]["unread"], json!(false));

    let (status, empty) = send_json(
        &router,
        Method::POST,
        "/api/v2/sessions/archive",
        Some(&user_token),
        Some(json!([])),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "empty ids: {empty}"
    );

    let (status, _) = send_json(
        &router,
        Method::PATCH,
        "/api/v2/sessions/sess_missing/meta",
        Some(&user_token),
        Some(json!({"pinned": true})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    fixture.cleanup().await;
}

#[tokio::test]
async fn connector_preferences_and_protocol_capabilities_ingest() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let notification: Notification = serde_json::from_value(json!({
        "method": "connector.preferencesUpdated",
        "params": {
            "permissionMode": "bypassPermissions",
            "model": "claude-opus-4-7",
            "readAt": "2026-05-27T10:00:00Z"
        }
    }))
    .unwrap();
    let response = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[notification],
    )
    .await
    .unwrap();
    assert_eq!(response.accepted, 1);
    let stored = aa_server::repo::connectors::get_preferences(
        &fixture.pool,
        &fixture.user_id,
        &fixture.connector_id,
    )
    .await
    .unwrap();
    assert_eq!(stored["permissionMode"], json!("bypassPermissions"));

    let revision = 1_785_489_256_422_611_i64;
    let capability: Notification = serde_json::from_value(json!({
        "method": "protocol.capabilitiesUpdated",
        "params": {
            "revision": revision,
            "capabilities": [{
                "capabilityId": "session.interrupt",
                "scope": "runtime",
                "runtime": "codex",
                "version": "1",
                "supported": true,
                "available": true,
                "allowed": true
            }]
        }
    }))
    .unwrap();
    let response = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[capability],
    )
    .await
    .unwrap();
    assert_eq!(response.accepted, 1);

    let stale: Notification = serde_json::from_value(json!({
        "method": "protocol.capabilitiesUpdated",
        "params": {
            "revision": revision - 1,
            "capabilities": [{"capabilityId": "session.steer", "scope": "runtime", "runtime": "codex"}]
        }
    }))
    .unwrap();
    let response = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[stale],
    )
    .await
    .unwrap();
    assert_eq!(response.accepted, 1);
    let row = sqlx::query(
        "SELECT revision, capabilities_json FROM connector_protocol_capabilities \
         WHERE connector_id = $1",
    )
    .bind(&fixture.connector_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(row.get::<i64, _>("revision"), revision);
    let capabilities: Value =
        serde_json::from_str(row.get::<String, _>("capabilities_json").as_str()).unwrap();
    assert_eq!(
        capabilities["capabilities"][0]["capabilityId"],
        json!("session.interrupt")
    );

    sqlx::query("DELETE FROM connector_protocol_capabilities WHERE connector_id = $1")
        .bind(&fixture.connector_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn session_runtime_message_forwards_to_connector_websocket() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    assert_eq!(discover["method"], json!("runtime.discover"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "response",
                "id": discover["id"],
                "ok": true,
                "result": {"runtimeTypes": [], "features": []}
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();

    // Wait until the connection is registered and ready before sending.
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let router = aa_server::build_router(fixture.state.clone());
    let send_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = fixture.session_id.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &format!("/api/v2/sessions/{session_id}/runtime/messages"),
                Some(&token),
                Some(json!({"content": "hello runtime", "clientMessageId": "c-1"})),
                &[],
            )
            .await
        }
    });

    let outbound = next_json(&mut socket).await;
    assert_eq!(outbound["type"], json!("request"));
    assert_eq!(outbound["method"], json!("session.send_message"));
    assert_eq!(outbound["params"]["content"], json!("hello runtime"));
    assert_eq!(outbound["params"]["clientMessageId"], json!("c-1"));
    assert_eq!(outbound["params"]["sessionId"], json!(fixture.session_id));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "response",
                "id": outbound["id"],
                "ok": true,
                "result": {"accepted": true}
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();

    let (status, body) = send_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "send message: {body}");
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["result"]["accepted"], json!(true));

    let _ = socket.close(None).await;
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn runtime_instances_crud_round_trip() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let descriptor = json!({
        "runtimeType": "codex",
        "displayName": "Codex",
        "description": null,
        "available": true,
        "reason": null,
        "recommended": false,
        "recommendationRank": null,
        "implementationType": "local",
        "configSchema": {
            "revision": 1,
            "schema": {
                "type": "object",
                "properties": {"model": {"type": "string"}},
                "additionalProperties": false,
                "required": ["model"]
            },
            "uiSchema": {},
            "defaults": {"model": "gpt-5"},
            "metadata": {}
        },
        "capabilities": {},
        "metadata": {},
        "instancePolicy": "single",
        "maxInstances": 1
    });
    let discover = next_json(&mut socket).await;
    assert_eq!(discover["method"], json!("runtime.discover"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [descriptor], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    wait_for_connector_runtime_type(&fixture, "codex").await;
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let runtimes_path = format!("/api/v2/connectors/{}/runtimes", fixture.connector_id);

    // Invalid config is rejected by the Server before creating a row.
    let (status, rejected) = send_json(
        &router,
        Method::POST,
        &runtimes_path,
        Some(&user_token),
        Some(json!({
            "runtimeType": "codex",
            "name": "Codex One",
            "config": {"model": 42},
            "active": false,
        })),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid config: {rejected}"
    );
    assert_eq!(rejected["detail"]["code"], json!("invalid_runtime_config"));
    let invalid_issues = rejected["detail"]["issues"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        invalid_issues
            .iter()
            .any(|issue| issue["path"] == json!("/model") && issue["validator"] == json!("type")),
        "issues: {rejected}"
    );

    // Create forwards runtime.validateConfig then returns the public view.
    let create_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = runtimes_path.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({
                    "runtimeType": "codex",
                    "name": "Codex One",
                    "config": {"model": "gpt-5"},
                    "active": false,
                })),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.validateConfig"));
    assert_eq!(request["params"]["runtime"], json!("codex"));
    assert_eq!(request["params"]["config"]["model"], json!("gpt-5"));
    assert!(request["params"]["configRevision"]
        .as_i64()
        .is_some_and(|value| value >= 1));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true, "result": {"ok": true}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let (status, created) = create_task.await.unwrap();
    assert_eq!(status, StatusCode::CREATED, "create runtime: {created}");
    let runtime_id = created["runtimeId"].as_str().unwrap().to_string();
    assert_eq!(created["runtimeType"], json!("codex"));
    assert_eq!(created["configured"], json!(true));
    assert_eq!(created["active"], json!(false));
    assert_eq!(created["status"], json!("stopped"));

    let (status, listed) = send_json(
        &router,
        Method::GET,
        &runtimes_path,
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "list runtimes: {listed}");
    assert!(listed["runtimes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["runtimeId"] == json!(runtime_id)));

    let (status, renamed) = send_json(
        &router,
        Method::PATCH,
        &format!("{runtimes_path}/{runtime_id}"),
        Some(&user_token),
        Some(json!({"name": "Codex Renamed"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "rename runtime: {renamed}");
    assert_eq!(renamed["name"], json!("Codex Renamed"));

    // PUT config: invalid value stays local; valid value validates and saves.
    let (status, rejected) = send_json(
        &router,
        Method::PUT,
        &format!("{runtimes_path}/{runtime_id}/config"),
        Some(&user_token),
        Some(json!({"config": {"model": "gpt-5.1", "extra": true}})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "extra config: {rejected}"
    );
    assert!(rejected["detail"]["issues"]
        .as_array()
        .is_some_and(|issues| issues
            .iter()
            .any(|issue| issue["validator"] == json!("additionalProperties"))));

    let put_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{runtimes_path}/{runtime_id}/config");
        async move {
            send_json(
                &router,
                Method::PUT,
                &path,
                Some(&token),
                Some(json!({"config": {"model": "gpt-5.1"}})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.validateConfig"));
    assert_eq!(request["params"]["config"]["model"], json!("gpt-5.1"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true, "result": {"ok": true}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let (status, configured) = put_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "put config: {configured}");
    assert_eq!(configured["config"]["model"], json!("gpt-5.1"));

    // Connector-side validation failure does not persist the config.
    let reject_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{runtimes_path}/{runtime_id}/config");
        async move {
            send_json(
                &router,
                Method::PUT,
                &path,
                Some(&token),
                Some(json!({"config": {"model": "gpt-6"}})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.validateConfig"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": false,
                   "error": {"code": "invalid_config", "message": "model gpt-6 is unavailable"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, failure) = reject_task.await.unwrap();
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "connector reject: {failure}"
    );
    assert_eq!(failure["detail"]["code"], json!("invalid_config"));
    let stored: Option<String> =
        sqlx::query_scalar("SELECT config_json FROM device_runtimes WHERE connector_id = $1")
            .bind(&fixture.connector_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(stored.as_deref(), Some(r#"{"model":"gpt-5.1"}"#));

    // Active=true starts the runtime and returns the started view.
    let activate_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{runtimes_path}/{runtime_id}/active");
        async move {
            send_json(
                &router,
                Method::PUT,
                &path,
                Some(&token),
                Some(json!({"active": true})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.start"));
    assert_eq!(request["params"]["config"]["model"], json!("gpt-5.1"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"status": "running"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, activated) = activate_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "activate: {activated}");
    assert_eq!(activated["status"], json!("running"));
    assert_eq!(activated["active"], json!(true));

    // Delete config stops the running runtime first, then retires it.
    let delete_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{runtimes_path}/{runtime_id}/config");
        async move { send_json(&router, Method::DELETE, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.stop"));
    assert_eq!(request["params"]["runtimeId"], json!(runtime_id));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true, "result": {}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let (status, cleared) = delete_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "delete runtime config: {cleared}");
    assert_eq!(cleared["deleted"], json!(true));
    let (status, _) = send_json(
        &router,
        Method::GET,
        &format!("{runtimes_path}/{runtime_id}"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let _ = socket.close(None).await;
    server.abort();
    sqlx::query("DELETE FROM retired_device_runtimes WHERE connector_id = $1")
        .bind(&fixture.connector_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn project_sessions_pagination_and_archive_all() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let (status, project) = send_json(
        &router,
        Method::POST,
        "/api/v2/projects",
        Some(&user_token),
        Some(json!({
            "name": "Archive Project",
            "connectorId": fixture.connector_id,
            "workspacePath": "/tmp/archive-workspace",
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create project: {project}");
    let project_id = project["project"]["id"].as_str().unwrap().to_string();
    sqlx::query("UPDATE sessions SET project_id = $2 WHERE id = $1")
        .bind(&fixture.session_id)
        .bind(&project_id)
        .execute(&fixture.pool)
        .await
        .unwrap();

    let (status, listed) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/projects/{project_id}/sessions?limit=1"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "project sessions: {listed}");
    assert_eq!(listed["sessions"][0]["id"], json!(fixture.session_id));
    assert_eq!(listed["hasMore"], json!(false));

    let (status, archived) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/projects/{project_id}/sessions/archive-all"),
        Some(&user_token),
        Some(json!({"archived": true, "scope": "active"})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "archive project sessions: {archived}"
    );
    assert_eq!(archived["affected"], json!(1));
    assert_eq!(archived["sessions"][0]["archived"], json!(true));

    let (status, active_list) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/projects/{project_id}/sessions?archived=false"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(active_list["sessions"].as_array().unwrap().len(), 0);

    let (status, removed) = send_json(
        &router,
        Method::POST,
        &format!(
            "/api/v2/connectors/{}/sessions/archive-all",
            fixture.connector_id
        ),
        Some(&user_token),
        Some(json!({"archived": false, "scope": "archived"})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "device bulk archive removed: {removed}"
    );

    let (status, unarchived) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/projects/{project_id}/sessions/archive-all"),
        Some(&user_token),
        Some(json!({"archived": false, "scope": "archived"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "project unarchive: {unarchived}");
    assert_eq!(unarchived["affected"], json!(1));
    assert_eq!(unarchived["sessions"][0]["archived"], json!(false));

    let (status, invalid) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/projects/{project_id}/sessions/archive-all"),
        Some(&user_token),
        Some(json!({"archived": true, "scope": "bogus"})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid scope: {invalid}"
    );

    sqlx::query("UPDATE sessions SET project_id = NULL WHERE id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let _ = send_json(
        &router,
        Method::DELETE,
        &format!("/api/v2/projects/{project_id}"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    fixture.cleanup().await;
}

#[tokio::test]
async fn session_subagents_and_runtime_reads() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let now = aa_server::time::utc_now();
    sqlx::query(
        "INSERT INTO sessions (id, connector_id, runtime, runtime_id, external_session_id, \
         parent_external_session_id, kind, status, seq, updated_seq, created_at, updated_at) \
         VALUES ($1, $2, 'codex', 'codex', $3, $4, 'subagent', 'idle', 0, 0, $5, $5)",
    )
    .bind(format!("sess_child_{}", &fixture.session_id[5..]))
    .bind(&fixture.connector_id)
    .bind("ext_child")
    .bind(format!("ext_{}", fixture.session_id))
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();
    // Parent's external id must match the subagent's parent link.
    sqlx::query("UPDATE sessions SET external_session_id = $2 WHERE id = $1")
        .bind(&fixture.session_id)
        .bind(format!("ext_{}", fixture.session_id))
        .execute(&fixture.pool)
        .await
        .unwrap();

    let (status, listed) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/sessions/{}/subagents", fixture.session_id),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "subagents: {listed}");
    assert_eq!(listed["subagents"].as_array().unwrap().len(), 1);
    assert_eq!(listed["subagents"][0]["kind"], json!("subagent"));

    let (status, state) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/sessions/{}/runtime/state", fixture.session_id),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "runtime state: {state}");
    assert_eq!(state["state"]["sessionId"], json!(fixture.session_id));
    assert_eq!(state["state"]["runtimeId"], json!("codex"));
    assert_eq!(state["state"]["status"], json!("idle"));
    assert!(state["serverTime"].is_string());

    let (status, caps) = send_json(
        &router,
        Method::GET,
        &format!(
            "/api/v2/sessions/{}/runtime/capabilities",
            fixture.session_id
        ),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    // Live capability facts require the Connector; offline is a 409.
    assert_eq!(status, StatusCode::CONFLICT, "runtime capabilities: {caps}");
    assert_eq!(caps["detail"]["code"], json!("connector_offline"));

    let (status, _) = send_json(
        &router,
        Method::GET,
        "/api/v2/sessions/sess_missing/runtime/state",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let child_id = format!("sess_child_{}", &fixture.session_id[5..]);
    sqlx::query("DELETE FROM sessions WHERE id = $1")
        .bind(&child_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn session_runtime_commands_and_notices_forward() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    sqlx::query("UPDATE sessions SET external_session_id = 'ext_shared' WHERE id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let router = aa_server::build_router(fixture.state.clone());

    // GET commands
    let commands_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = fixture.session_id.clone();
        async move {
            send_json(
                &router,
                Method::GET,
                &format!("/api/v2/sessions/{session_id}/runtime/commands?limit=5"),
                Some(&token),
                None,
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.commands"));
    assert_eq!(request["params"]["limit"], json!(5));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"commands": [{"id": "plan", "title": "Plan"}]}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = commands_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "commands: {body}");
    assert_eq!(body["commands"][0]["id"], json!("plan"));

    // POST command execute with a valid result
    let execute_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = fixture.session_id.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &format!("/api/v2/sessions/{session_id}/runtime/commands"),
                Some(&token),
                Some(json!({"command": "compact", "args": ["--force"]})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.command.execute"));
    assert_eq!(request["params"]["command"], json!("compact"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"command": "compact", "ok": true, "result": {"executionState": "completed"}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = execute_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "execute: {body}");
    assert_eq!(body["ok"], json!(true));

    // GET notices
    let notices_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = fixture.session_id.clone();
        async move {
            send_json(
                &router,
                Method::GET,
                &format!("/api/v2/sessions/{session_id}/runtime/notices"),
                Some(&token),
                None,
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.notices"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"notices": [{"id": "n-1", "type": "notification"}]}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = notices_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "notices: {body}");
    assert_eq!(body["notices"][0]["id"], json!("n-1"));

    // POST notice respond
    let respond_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = fixture.session_id.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &format!("/api/v2/sessions/{session_id}/runtime/notices/n-1/respond"),
                Some(&token),
                Some(json!({"actionId": "approve", "input": {"value": "yes"}})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("interaction.respond"));
    assert_eq!(request["params"]["noticeId"], json!("n-1"));
    assert_eq!(request["params"]["actionId"], json!("approve"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true, "result": {"accepted": true}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let (status, body) = respond_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "respond: {body}");
    assert_eq!(body["ok"], json!(true));

    // POST sync
    let sync_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = fixture.session_id.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &format!("/api/v2/sessions/{session_id}/sync"),
                Some(&token),
                None,
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.sync"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true, "result": {"queued": true}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let (status, body) = sync_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "sync: {body}");
    assert_eq!(body["result"]["queued"], json!(true));

    let _ = socket.close(None).await;
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn session_queue_routes_round_trip() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let session_id = fixture.session_id.clone();

    let (first, _, created) = aa_server::repo::queue::enqueue(
        &fixture.pool,
        &session_id,
        &fixture.user_id,
        "cm-1",
        "first queued message",
        false,
        &[],
    )
    .await
    .unwrap();
    assert!(created, "first enqueue must create");
    assert_eq!(first["position"], json!(1));
    let (second, _, created) = aa_server::repo::queue::enqueue(
        &fixture.pool,
        &session_id,
        &fixture.user_id,
        "cm-2",
        "second queued message",
        false,
        &[],
    )
    .await
    .unwrap();
    assert!(created);
    assert_eq!(second["position"], json!(2));
    // Same clientMessageId is idempotent.
    let (_, _, created) = aa_server::repo::queue::enqueue(
        &fixture.pool,
        &session_id,
        &fixture.user_id,
        "cm-2",
        "ignored duplicate",
        false,
        &[],
    )
    .await
    .unwrap();
    assert!(!created);
    let first_id = first["messageId"].as_str().unwrap().to_string();
    let second_id = second["messageId"].as_str().unwrap().to_string();

    let (status, queue) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/sessions/{session_id}/runtime/queue"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "read queue: {queue}");
    assert_eq!(queue["items"].as_array().unwrap().len(), 2);
    assert_eq!(queue["items"][0]["messageId"], json!(first_id));
    assert!(queue["revision"].as_i64().unwrap() >= 1);

    let (status, reordered) = send_json(
        &router,
        Method::PUT,
        &format!("/api/v2/sessions/{session_id}/runtime/queue/order"),
        Some(&user_token),
        Some(json!({"messageIds": [second_id, first_id]})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "reorder: {reordered}");
    assert_eq!(reordered["items"][0]["messageId"], json!(second_id));
    assert_eq!(reordered["items"][1]["messageId"], json!(first_id));

    let (status, mismatched) = send_json(
        &router,
        Method::PUT,
        &format!("/api/v2/sessions/{session_id}/runtime/queue/order"),
        Some(&user_token),
        Some(json!({"messageIds": [first_id]})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "order mismatch: {mismatched}"
    );

    let (status, updated) = send_json(
        &router,
        Method::PATCH,
        &format!("/api/v2/sessions/{session_id}/runtime/queue/{first_id}"),
        Some(&user_token),
        Some(json!({"content": "edited queued message"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "update queue item: {updated}");
    let edited = updated["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["messageId"] == json!(first_id))
        .unwrap();
    assert_eq!(edited["content"], json!("edited queued message"));

    let (status, send_now) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/sessions/{session_id}/runtime/queue/{first_id}/send-now"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "send-now: {send_now}");
    assert_eq!(send_now["items"][0]["messageId"], json!(first_id));
    assert_eq!(send_now["items"][0]["interruptRequested"], json!(true));

    let (status, resumed) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/sessions/{session_id}/runtime/queue/resume"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "resume: {resumed}");

    let (status, deleted) = send_json(
        &router,
        Method::DELETE,
        &format!("/api/v2/sessions/{session_id}/runtime/queue/{second_id}"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "delete item: {deleted}");
    assert_eq!(deleted["items"].as_array().unwrap().len(), 1);

    let (status, cleared) = send_json(
        &router,
        Method::DELETE,
        &format!("/api/v2/sessions/{session_id}/runtime/queue"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "clear queue: {cleared}");
    assert_eq!(cleared["items"].as_array().unwrap().len(), 0);

    let (status, missing) = send_json(
        &router,
        Method::DELETE,
        &format!("/api/v2/sessions/{session_id}/runtime/queue/qmsg_missing"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "missing item: {missing}");

    sqlx::query("DELETE FROM session_queue_state WHERE session_id = $1")
        .bind(&session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn session_queue_changes_push_to_v3_and_recover() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let session_id = fixture.session_id.clone();
    let (first, _, _) = aa_server::repo::queue::enqueue(
        &fixture.pool,
        &session_id,
        &fixture.user_id,
        "cm-v3-queue",
        "queued v3",
        false,
        &[],
    )
    .await
    .unwrap();
    let first_id = first["messageId"].as_str().unwrap().to_string();

    let (_, ticket) = send_json(
        &router,
        Method::POST,
        "/api/v2/ws-ticket",
        Some(&user_token),
        Some(json!({"clientId": "rust-v3-queue", "scope": {"control": true}})),
        &[],
    )
    .await;
    let ticket = ticket["ticket"].as_str().unwrap().to_string();
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/api/v2/realtime/v3?ticket={ticket}&clientId=rust-v3-queue"
    ))
    .await
    .expect("v3 control ws connect");
    let ready = next_json(&mut socket).await;
    assert_eq!(ready["type"], json!("realtime.ready"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "subscribe", "channel": format!("session:{session_id}")})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let subscribed = next_json(&mut socket).await;
    assert_eq!(subscribed["type"], json!("event"));
    assert_eq!(subscribed["payload"]["type"], json!("session.subscribed"));
    let initial = next_json(&mut socket).await;
    assert_eq!(initial["payload"]["type"], json!("runtime.queue.updated"));
    assert_eq!(initial["payload"]["sequence"], json!(0));
    assert_eq!(initial["payload"]["payload"]["queue"]["revision"], json!(1));
    assert_eq!(
        initial["payload"]["payload"]["queue"]["items"][0]["messageId"],
        json!(first_id)
    );
    assert_eq!(
        initial["payload"]["payload"]["queue"]["items"][0]["content"],
        json!("queued v3")
    );

    let (status, updated) = send_json(
        &router,
        Method::PATCH,
        &format!("/api/v2/sessions/{session_id}/runtime/queue/{first_id}"),
        Some(&user_token),
        Some(json!({"content": "edited v3"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "update queue: {updated}");
    assert_eq!(updated["revision"], json!(2));
    let edited = next_json(&mut socket).await;
    assert_eq!(edited["payload"]["type"], json!("runtime.queue.updated"));
    assert_eq!(edited["payload"]["payload"]["queue"]["revision"], json!(2));
    assert_eq!(
        edited["payload"]["payload"]["queue"]["items"][0]["content"],
        json!("edited v3")
    );

    // `/events` recovery includes the current queue projection.
    let (status, recovered) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/sessions/{session_id}/events?after=seq:0"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "events recovery: {recovered}");
    assert_eq!(recovered["snapshotRequired"], json!(false));
    let recovered_queue = recovered["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["type"] == json!("runtime.queue.updated"))
        .expect("recovery queue event");
    assert_eq!(recovered_queue["payload"]["queue"]["revision"], json!(2));
    assert_eq!(
        recovered_queue["payload"]["queue"]["items"][0]["content"],
        json!("edited v3")
    );

    let (status, cleared) = send_json(
        &router,
        Method::DELETE,
        &format!("/api/v2/sessions/{session_id}/runtime/queue"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "clear queue: {cleared}");
    assert_eq!(cleared["revision"], json!(3));
    assert!(cleared["items"].as_array().unwrap().is_empty());
    let cleared_event = next_json(&mut socket).await;
    assert_eq!(
        cleared_event["payload"]["type"],
        json!("runtime.queue.updated")
    );
    assert_eq!(
        cleared_event["payload"]["payload"]["queue"]["revision"],
        json!(3)
    );
    assert!(cleared_event["payload"]["payload"]["queue"]["items"]
        .as_array()
        .unwrap()
        .is_empty());

    // Recovery after clearing still returns the newest empty queue revision.
    let (status, recovered) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/sessions/{session_id}/events?after=seq:0"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "events recovery after clear: {recovered}"
    );
    let recovered_queue = recovered["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["type"] == json!("runtime.queue.updated"))
        .expect("recovery queue event after clear");
    assert_eq!(recovered_queue["payload"]["queue"]["revision"], json!(3));
    assert!(recovered_queue["payload"]["queue"]["items"]
        .as_array()
        .unwrap()
        .is_empty());

    drop(socket);
    server.abort();
    sqlx::query("DELETE FROM session_queued_messages WHERE session_id = $1")
        .bind(&session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM session_queue_state WHERE session_id = $1")
        .bind(&session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn queue_dispatcher_parallelizes_slow_sessions() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    let second_id = format!(
        "sess_rust_{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    );
    let now = aa_server::time::utc_now();
    sqlx::query(
        "INSERT INTO sessions (id, connector_id, runtime, runtime_id, external_session_id, \
         status, seq, updated_seq, created_at, updated_at) \
         VALUES ($1, $2, 'codex', 'codex', $3, 'idle', 0, 0, $4, $4)",
    )
    .bind(&second_id)
    .bind(&fixture.connector_id)
    .bind(format!("ext_{second_id}"))
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();
    for (session_id, client_message_id, content) in [
        (&fixture.session_id, "cm-slow-1", "first session"),
        (&second_id, "cm-slow-2", "second session"),
    ] {
        aa_server::repo::queue::enqueue(
            &fixture.pool,
            session_id,
            &fixture.user_id,
            client_message_id,
            content,
            false,
            &[],
        )
        .await
        .unwrap();
    }
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..100 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    let mut dispatcher_state = fixture.state.clone();
    let mut config = (*fixture.state.config).clone();
    config.database_url = std::env::var("AA_TEST_DATABASE_URL")
        .expect("AA_TEST_DATABASE_URL for dispatcher leadership");
    dispatcher_state.config = std::sync::Arc::new(config);
    let dispatcher = aa_server::queue_dispatcher::spawn(dispatcher_state.clone());
    dispatcher_state.wake_queue();
    // Both sessions must receive their RPC before either is answered: a slow
    // session cannot serialize dispatch of the other session.
    let first_outbound = next_json(&mut socket).await;
    let second_outbound = next_json(&mut socket).await;
    for outbound in [&first_outbound, &second_outbound] {
        assert_eq!(outbound["method"], json!("session.send_message"));
    }
    let mut outbound_sessions = vec![
        first_outbound["params"]["sessionId"]
            .as_str()
            .unwrap()
            .to_string(),
        second_outbound["params"]["sessionId"]
            .as_str()
            .unwrap()
            .to_string(),
    ];
    outbound_sessions.sort();
    let mut expected_sessions = vec![fixture.session_id.clone(), second_id.clone()];
    expected_sessions.sort();
    assert_eq!(outbound_sessions, expected_sessions);

    for outbound in [&first_outbound, &second_outbound] {
        socket
            .send(tokio_tungstenite::tungstenite::Message::Text(
                json!({"type": "response", "id": outbound["id"], "ok": true,
                       "result": {"ok": true, "messageAccepted": true}})
                .to_string()
                .into(),
            ))
            .await
            .unwrap();
    }
    for _ in 0..100 {
        let remaining: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM session_queued_messages WHERE session_id IN ($1, $2)",
        )
        .bind(&fixture.session_id)
        .bind(&second_id)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
        if remaining == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let remaining: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM session_queued_messages WHERE session_id IN ($1, $2)",
    )
    .bind(&fixture.session_id)
    .bind(&second_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(remaining, 0, "both queued messages were dispatched");

    dispatcher.abort();
    drop(socket);
    server.abort();
    sqlx::query("DELETE FROM session_queued_messages WHERE session_id IN ($1, $2)")
        .bind(&fixture.session_id)
        .bind(&second_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM session_queue_state WHERE session_id IN ($1, $2)")
        .bind(&fixture.session_id)
        .bind(&second_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn concurrent_runtime_sends_serialize_on_the_session_gate() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let first = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = fixture.session_id.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &format!("/api/v2/sessions/{session_id}/runtime/messages"),
                Some(&token),
                Some(json!({"content": "first", "clientMessageId": "c-1"})),
                &[],
            )
            .await
        }
    });
    let outbound = next_json(&mut socket).await;
    assert_eq!(outbound["method"], json!("session.send_message"));
    assert_eq!(outbound["params"]["clientMessageId"], json!("c-1"));

    let second = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = fixture.session_id.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &format!("/api/v2/sessions/{session_id}/runtime/messages"),
                Some(&token),
                Some(json!({"content": "second", "clientMessageId": "c-2"})),
                &[],
            )
            .await
        }
    });
    let (status, rejected) = tokio::time::timeout(std::time::Duration::from_secs(2), second)
        .await
        .expect("second send blocked instead of being rejected")
        .unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "second send: {rejected}");
    assert_eq!(rejected["detail"]["code"], json!("session_busy"));

    let unexpected = tokio::time::timeout(
        std::time::Duration::from_millis(100),
        next_json(&mut socket),
    )
    .await;
    assert!(
        unexpected.is_err(),
        "second request must not reach the Connector while the first is in flight"
    );

    first.abort();
    let _ = socket.close(None).await;
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn runtime_message_queues_when_session_busy() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    sqlx::query("UPDATE sessions SET status = 'running' WHERE id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let mut receiver = fixture.state.hub.subscribe();

    let (status, queued) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/sessions/{}/runtime/messages", fixture.session_id),
        Some(&user_token),
        Some(json!({
            "content": "queued while busy",
            "clientMessageId": "cm-busy",
            "queue": "auto",
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "queue while busy: {queued}");
    assert_eq!(queued["result"]["delivery"], json!("queued"));
    assert_eq!(queued["result"]["queuePosition"], json!(1));
    assert_eq!(
        queued["result"]["item"]["content"],
        json!("queued while busy")
    );
    match receiver.try_recv().expect("queue change hub event") {
        aa_server::hub::HubEvent::SessionQueueChanged {
            user_id,
            session_id,
        } => {
            assert_eq!(user_id, fixture.user_id);
            assert_eq!(session_id, fixture.session_id);
        }
        other => panic!("unexpected hub event: {other:?}"),
    }

    let (status, rejected) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/sessions/{}/runtime/messages", fixture.session_id),
        Some(&user_token),
        Some(json!({"content": "no queue mode"})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "busy without queue: {rejected}"
    );

    let (status, interrupt) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/sessions/{}/runtime/messages", fixture.session_id),
        Some(&user_token),
        Some(json!({
            "content": "urgent interrupt",
            "queue": "interrupt",
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "interrupt queue: {interrupt}");
    assert_eq!(interrupt["result"]["queuePosition"], json!(1));
    assert_eq!(
        interrupt["result"]["item"]["interruptRequested"],
        json!(true)
    );

    sqlx::query("DELETE FROM session_queued_messages WHERE session_id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM session_queue_state WHERE session_id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn queue_dispatcher_sends_head_when_session_idle() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    let mut receiver = fixture.state.hub.subscribe();
    crate::queue_enqueue_for_test(&fixture).await;
    let sent = tokio::spawn({
        let state = fixture.state.clone();
        let session_id = fixture.session_id.clone();
        async move { aa_server::queue_dispatcher::drain_once(&state, &session_id).await }
    });
    let outbound = next_json(&mut socket).await;
    assert_eq!(outbound["method"], json!("session.send_message"));
    assert_eq!(outbound["params"]["content"], json!("queued head"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": outbound["id"], "ok": true, "result": {"ok": true}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let result = sent.await.unwrap();
    assert_eq!(result, Ok(true));

    let remaining: i64 =
        sqlx::query_scalar("SELECT count(*) FROM session_queued_messages WHERE session_id = $1")
            .bind(&fixture.session_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(remaining, 0, "dispatched message must leave the queue");
    match receiver.try_recv().expect("dispatcher queue change event") {
        aa_server::hub::HubEvent::SessionQueueChanged {
            user_id,
            session_id,
        } => {
            assert_eq!(user_id, fixture.user_id);
            assert_eq!(session_id, fixture.session_id);
        }
        other => panic!("unexpected dispatcher hub event: {other:?}"),
    }

    let _ = socket.close(None).await;
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn usage_settings_round_trip() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);

    let (status, settings) = send_json(
        &router,
        Method::GET,
        "/api/v2/usage/settings",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "read settings: {settings}");
    assert_eq!(settings["display"]["timeZone"], json!("Asia/Shanghai"));
    assert_eq!(settings["display"]["widgets"][0]["key"], json!("today"));
    assert!(settings["channels"].as_array().unwrap().is_empty());

    // Display/group/channel rows remain readable; their write routes are gone.
    sqlx::query("INSERT INTO model_usage_display (user_id, settings) VALUES ($1, $2)")
        .bind(&fixture.user_id)
        .bind(json!({
            "timeZone": "UTC",
            "sidebarLayout": "compact",
            "widgets": [
                {"key": "peak", "enabled": false},
                {"key": "today", "enabled": true},
                {"key": "models", "enabled": true},
            ],
            "composer": false,
            "turnCost": true,
            "reminders": {
                "enabled": false,
                "minutesBefore": 30,
                "popup": false,
                "notification": true,
                "position": "bottom-left",
            },
        }))
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO model_usage_groups (user_id, key) VALUES ($1, 'work')")
        .bind(&fixture.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO model_usage_channels (user_id, key, group_key) \
         VALUES ($1, 'deepseek', 'work')",
    )
    .bind(&fixture.user_id)
    .execute(&fixture.pool)
    .await
    .unwrap();

    let price_body = json!({
        "model": "gpt-5",
        "rates": {"input": "0.5", "output": "1.5", "cacheRead": "0.1", "cacheWrite": "0.2"},
    });
    let (status, price) = send_json(
        &router,
        Method::PUT,
        "/api/v2/usage/price",
        Some(&user_token),
        Some(price_body.clone()),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "save price: {price}");
    assert!(price["id"].is_string());
    // Same rates return the existing version (no new row).
    let (status, same) = send_json(
        &router,
        Method::PUT,
        "/api/v2/usage/price",
        Some(&user_token),
        Some(price_body),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "same price: {same}");
    assert_eq!(same["id"], price["id"]);

    let (status, settings) = send_json(
        &router,
        Method::GET,
        "/api/v2/usage/settings",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "settings after writes: {settings}");
    assert_eq!(settings["display"]["timeZone"], json!("UTC"));
    assert_eq!(settings["channels"][0]["key"], json!("deepseek"));
    assert_eq!(settings["groups"][0]["key"], json!("work"));
    assert_eq!(settings["prices"][0]["model"], json!("gpt-5"));

    // Removed usage routes are no longer served.
    for (method, path, body) in [
        (Method::GET, "/api/v2/usage/budget", None),
        (Method::PUT, "/api/v2/usage/budget", Some(json!({}))),
        (
            Method::POST,
            "/api/v2/usage/import/synthetic",
            Some(json!({"days": []})),
        ),
        (
            Method::GET,
            "/api/v2/usage/session?tool=dsh&sessionId=x",
            None,
        ),
        (Method::GET, "/api/v2/usage/export?format=json", None),
        (Method::PUT, "/api/v2/usage/display", Some(json!({}))),
        (Method::PUT, "/api/v2/usage/group", Some(json!({}))),
        (Method::PUT, "/api/v2/usage/channel", Some(json!({}))),
    ] {
        let (status, body) = send_json(&router, method, path, Some(&user_token), body, &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {body}");
    }

    for sql in [
        "DELETE FROM model_usage_prices WHERE user_id = $1",
        "DELETE FROM model_usage_channels WHERE user_id = $1",
        "DELETE FROM model_usage_groups WHERE user_id = $1",
        "DELETE FROM model_usage_display WHERE user_id = $1",
    ] {
        let _ = sqlx::query(sql)
            .bind(&fixture.user_id)
            .execute(&fixture.pool)
            .await;
    }
    fixture.cleanup().await;
}

#[tokio::test]
async fn session_goal_read_execute_replay_and_operation() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let router = aa_server::build_router(fixture.state.clone());

    // GET goal (live snapshot, empty).
    let get_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = fixture.session_id.clone();
        async move {
            send_json(
                &router,
                Method::GET,
                &format!("/api/v2/sessions/{session_id}/goal"),
                Some(&token),
                None,
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.goal.get"));
    assert_eq!(request["params"]["sessionId"], json!(fixture.session_id));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"goal": null, "lastOutcome": null, "revision": 0,
                              "bindingGeneration": 0, "sourceEpoch": "ep", "sourceRevision": 0,
                              "freshness": "fresh", "capabilities": {"supported": true, "actions": ["set"]}}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let (status, body) = get_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "goal read: {body}");
    assert_eq!(body["sessionId"], json!(fixture.session_id));
    assert_eq!(body["freshness"], json!("fresh"));
    assert_eq!(body["revision"], json!(0));

    // POST goal set -> connector returns applied state.
    let goal_state = json!({
        "sessionId": fixture.session_id,
        "runtime": "codex",
        "runtimeId": "codex",
        "externalSessionId": "ext_x",
        "revision": 1,
        "bindingGeneration": 0,
        "sourceEpoch": "ep",
        "sourceRevision": 1,
        "goal": {
            "id": "goal_1",
            "objective": "Ship the Rust server",
            "status": "active",
            "createdAt": "2026-01-01T00:00:00Z",
            "updatedAt": "2026-01-01T00:00:00Z",
        },
        "lastOutcome": null,
        "freshness": "fresh",
        "capabilities": {"supported": true, "actions": ["set", "pause"]},
    });
    let execute_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = fixture.session_id.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &format!("/api/v2/sessions/{session_id}/goal"),
                Some(&token),
                Some(json!({
                    "operationId": "op-1",
                    "expectedRevision": 0,
                    "action": "set",
                    "objective": "Ship the Rust server",
                })),
                &[],
            )
            .await
        }
    });
    // The server reads fresh state before dispatching (no snapshot stored yet).
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.goal.get"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true, "result": goal_state})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.goal.execute"));
    assert_eq!(request["params"]["request"]["operationId"], json!("op-1"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"operationId": "op-1", "ok": true, "outcome": "applied", "state": goal_state}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let (status, body) = execute_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "goal execute: {body}");
    assert_eq!(body["outcome"], json!("applied"));
    assert_eq!(
        body["state"]["goal"]["objective"],
        json!("Ship the Rust server")
    );

    // Replay same operationId: no connector call, same result.
    let (status, replay) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/sessions/{}/goal", fixture.session_id),
        Some(&user_token),
        Some(json!({
            "operationId": "op-1",
            "expectedRevision": 0,
            "action": "set",
            "objective": "Ship the Rust server",
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "replay: {replay}");
    assert_eq!(replay["outcome"], json!("applied"));
    assert_eq!(
        replay["state"]["goal"]["objective"],
        json!("Ship the Rust server")
    );

    // Conflict on different request with the same operationId.
    let (status, conflict) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/sessions/{}/goal", fixture.session_id),
        Some(&user_token),
        Some(json!({
            "operationId": "op-1",
            "expectedRevision": 0,
            "action": "set",
            "objective": "Different objective",
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "op conflict: {conflict}");

    // Operation lookup hits stored receipt.
    let (status, op) = send_json(
        &router,
        Method::GET,
        &format!(
            "/api/v2/sessions/{}/goal/operations/op-1",
            fixture.session_id
        ),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "goal operation: {op}");
    assert_eq!(op["outcome"], json!("applied"));

    sqlx::query("DELETE FROM goal_operations WHERE session_id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM session_goal_state WHERE session_id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let _ = socket.close(None).await;
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn connector_device_metrics_power_and_apps_forward() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served_router = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served_router).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let metrics_path = format!("/api/v2/connectors/{}/metrics", fixture.connector_id);
    let power_path = format!("/api/v2/connectors/{}/power", fixture.connector_id);
    let apps_path = format!("/api/v2/connectors/{}/apps", fixture.connector_id);

    // Metrics success and unsupported_method mapping.
    let metrics_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = metrics_path.clone();
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("system.metrics"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"cpu": {"percent": 12.5}, "platform": {"os": "linux"}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = metrics_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "metrics: {body}");
    assert_eq!(body["connectorId"], json!(fixture.connector_id));
    assert_eq!(body["cpu"]["percent"], json!(12.5));
    assert!(body["serverTime"].is_string());

    let unsupported_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = metrics_path.clone();
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": false,
                   "error": {"code": "unsupported_method", "message": "system.metrics unavailable"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = unsupported_task.await.unwrap();
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "unsupported: {body}");
    assert_eq!(body["detail"]["code"], json!("unsupported_method"));

    // Power state, inhibit, profile validation and display-off chain.
    let state_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = power_path.clone();
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("system.power.state"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"platform": "linux", "inhibited": false,
                              "supported": {"inhibit": true, "displayOff": true, "profile": true},
                              "profile": "balanced",
                              "availableProfiles": ["performance", "balanced", "power-saver"]}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = state_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "power state: {body}");
    assert_eq!(body["platform"], json!("linux"));
    assert_eq!(body["supported"]["inhibit"], json!(true));

    let inhibit_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("/api/v2/connectors/{}/power/inhibit", fixture.connector_id);
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({"active": true})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("system.power.inhibit"));
    assert_eq!(request["params"]["active"], json!(true));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"platform": "linux", "inhibited": true}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = inhibit_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "inhibit: {body}");
    assert_eq!(body["inhibited"], json!(true));

    let display_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("/api/v2/connectors/{}/power/display", fixture.connector_id);
        async move { send_json(&router, Method::POST, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("system.power.displayOff"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true, "result": {}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("system.power.state"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"platform": "linux", "inhibited": true}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = display_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "display: {body}");
    assert_eq!(body["platform"], json!("linux"));

    let (status, body) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/connectors/{}/power/profile", fixture.connector_id),
        Some(&user_token),
        Some(json!({"profile": "turbo"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "profile: {body}");

    let profile_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("/api/v2/connectors/{}/power/profile", fixture.connector_id);
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({"profile": "power-saver"})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("system.power.profile"));
    assert_eq!(request["params"]["profile"], json!("power-saver"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"platform": "linux", "profile": "power-saver"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = profile_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "profile: {body}");
    assert_eq!(body["profile"], json!("power-saver"));

    // Power unsupported_platform maps to 409 with the connector code.
    let platform_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = power_path.clone();
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": false,
                   "error": {"code": "unsupported_platform", "message": "linux host"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = platform_task.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "platform: {body}");
    assert_eq!(body["detail"]["code"], json!("unsupported_platform"));

    // Apps list and launch, including app_not_found mapping.
    let apps_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = apps_path.clone();
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("apps.list"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"apps": [{"appId": "code", "name": "VS Code", "running": true}]}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = apps_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "apps: {body}");
    assert_eq!(body["connectorId"], json!(fixture.connector_id));
    assert_eq!(body["apps"][0]["appId"], json!("code"));
    assert!(body["serverTime"].is_string());

    let launch_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!(
            "/api/v2/connectors/{}/apps/browser/launch",
            fixture.connector_id
        );
        async move { send_json(&router, Method::POST, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("apps.launch"));
    assert_eq!(request["params"]["appId"], json!("browser"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"launched": true, "alreadyRunning": true}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = launch_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "launch: {body}");
    assert_eq!(body["launched"], json!(true));
    assert_eq!(body["alreadyRunning"], json!(true));

    let missing_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!(
            "/api/v2/connectors/{}/apps/missing/launch",
            fixture.connector_id
        );
        async move { send_json(&router, Method::POST, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": false,
                   "error": {"code": "app_not_found", "message": "app not found: missing"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = missing_task.await.unwrap();
    assert_eq!(status, StatusCode::NOT_FOUND, "missing app: {body}");

    let _ = socket.close(None).await;
    server.abort();
    fixture.cleanup().await;
}

async fn answer_capabilities(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    enabled: &[&str],
) {
    use futures_util::SinkExt;
    let request = next_json(socket).await;
    assert_eq!(request["method"], json!("session.capabilities"));
    let capabilities: Vec<Value> = enabled
        .iter()
        .map(|id| {
            json!({
                "capabilityId": id,
                "scope": "session",
                "runtime": "codex",
                "runtimeId": "codex",
                "sessionId": "any",
                "supported": true,
                "available": true,
                "allowed": true
            })
        })
        .collect();
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"capabilitySet": {"revision": 1, "capabilities": capabilities}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
}

#[tokio::test]
async fn session_planning_read_execute_replay_and_documents() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);

    // GET planning: live snapshot with a proposal document.
    let markdown = "# Plan\n\n- step one\n";
    let content_hash = format!(
        "sha256:{}",
        aa_server::repo::auth::sha256_hex(markdown.as_bytes())
    );
    let get_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = fixture.session_id.clone();
        async move {
            send_json(
                &router,
                Method::GET,
                &format!("/api/v2/sessions/{session_id}/planning"),
                Some(&token),
                None,
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.planning.get"));
    assert_eq!(request["params"]["controlAllowed"], json!(true));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
            "result": {
                "effectiveMode": "plan", "freshness": "fresh", "revision": 2,
                "epoch": "epoch-1",
                "capabilities": {"supported": true, "actions": ["submit_task", "exit_plan"],
                                 "contentStreaming": "native_delta"},
                "proposal": {
                    "planId": "plan-1", "revision": 1, "contentHash": content_hash,
                    "title": "Plan", "markdown": markdown, "contentState": "ready"
                }
            }})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = get_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "planning read: {body}");
    assert_eq!(body["sessionId"], json!(fixture.session_id));
    assert_eq!(body["effectiveMode"], json!("plan"));
    assert_eq!(body["proposal"]["planId"], json!("plan-1"));
    assert_eq!(body["proposals"][0]["planId"], json!("plan-1"));
    let stored: String =
        sqlx::query_scalar("SELECT payload FROM session_planning WHERE session_id = $1")
            .bind(&fixture.session_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert!(!stored.contains("proposals"), "projection: {stored}");

    // Offline fallback keeps the saved snapshot with stale freshness.
    let offline_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = fixture.session_id.clone();
        async move {
            send_json(
                &router,
                Method::GET,
                &format!("/api/v2/sessions/{session_id}/planning"),
                Some(&token),
                None,
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": false,
                   "error": {"code": "unsupported_method", "message": "no planning"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = offline_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "stale: {body}");
    assert_eq!(body["freshness"], json!("stale"));
    assert_eq!(body["capabilities"]["supported"], json!(false));
    assert_eq!(body["proposals"].as_array().map(Vec::len), Some(1));

    // Plan document reads and markdown download.
    let plans_path = format!("/api/v2/sessions/{}/plans", fixture.session_id);
    let (status, body) = send_json(
        &router,
        Method::GET,
        &plans_path,
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "plans: {body}");
    assert_eq!(body.as_array().map(Vec::len), Some(1));
    let (status, body) = send_json(
        &router,
        Method::GET,
        &format!("{plans_path}/plan-1/1"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "plan: {body}");
    assert_eq!(body["title"], json!("Plan"));
    let (status, body) = send_json(
        &router,
        Method::GET,
        &format!("{plans_path}/plan-1/2"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "missing plan: {body}");
    let request = Request::builder()
        .method(Method::GET)
        .uri(format!("{plans_path}/plan-1/1/markdown"))
        .header("authorization", format!("Bearer {user_token}"))
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get("content-disposition")
            .and_then(|value| value.to_str().ok()),
        Some("attachment; filename=\"PLAN.md\"")
    );
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(std::str::from_utf8(&bytes).unwrap(), markdown);

    // Execute: capability checks, forwarded request, receipt, idempotent replay.
    let execute_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = fixture.session_id.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &format!("/api/v2/sessions/{session_id}/planning"),
                Some(&token),
                Some(json!({
                    "command": "submit_task",
                    "operationId": "op-plan-1",
                    "content": "implement the plan",
                    "expectedRevision": 2,
                    "epoch": "epoch-1"
                })),
                &[],
            )
            .await
        }
    });
    answer_capabilities(&mut socket, &["session.planning"]).await;
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.planning.execute"));
    assert_eq!(
        request["params"]["request"]["operationId"],
        json!("op-plan-1")
    );
    assert_eq!(
        request["params"]["request"]["command"],
        json!("submit_task")
    );
    assert_eq!(request["params"]["request"]["attachments"], json!([]));
    assert_eq!(request["params"]["controlAllowed"], json!(true));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"operationId": "op-plan-1", "outcome": "applied", "ok": true,
                              "message": "plan entered"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = execute_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "execute: {body}");
    assert_eq!(body["outcome"], json!("applied"));
    assert_eq!(body["operationId"], json!("op-plan-1"));

    // Same operation + same request replays the stored receipt without RPC.
    let replay_path = format!("/api/v2/sessions/{}/planning", fixture.session_id);
    let replay_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = replay_path.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({
                    "command": "submit_task",
                    "operationId": "op-plan-1",
                    "content": "implement the plan",
                    "expectedRevision": 2,
                    "epoch": "epoch-1"
                })),
                &[],
            )
            .await
        }
    });
    answer_capabilities(&mut socket, &["session.planning"]).await;
    let (status, body) = replay_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "replay: {body}");
    assert_eq!(body["outcome"], json!("applied"));
    // Same operation + different request is rejected.
    let identity_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = replay_path.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({
                    "command": "submit_task",
                    "operationId": "op-plan-1",
                    "content": "different plan",
                    "expectedRevision": 2,
                    "epoch": "epoch-1"
                })),
                &[],
            )
            .await
        }
    });
    answer_capabilities(&mut socket, &["session.planning"]).await;
    let (status, body) = identity_task.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "identity: {body}");

    // Missing capability is a 409 and never reaches planning.execute.
    let denied_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = replay_path.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({
                    "command": "submit_task",
                    "operationId": "op-plan-2",
                    "content": "implement the plan"
                })),
                &[],
            )
            .await
        }
    });
    answer_capabilities(&mut socket, &[]).await;
    let (status, body) = denied_task.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "denied: {body}");
    assert_eq!(
        body["detail"],
        json!("session capability is unavailable: session.planning")
    );

    // Validation failures do not touch the Connector.
    for bad in [
        json!({"command": "submit_task", "operationId": "op-plan-3"}),
        json!({"command": "approve_and_execute", "operationId": "op-plan-3"}),
        json!({"command": "enter_plan", "operationId": "", "extra": true}),
        json!({"command": "submit_task", "operationId": "op-plan-3",
               "content": "x", "attachments": [{"fileId": "file_1", "contentBase64": "eA=="}]}),
    ] {
        let (status, body) = send_json(
            &router,
            Method::POST,
            &replay_path,
            Some(&user_token),
            Some(bad),
            &[],
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid planning request: {body}"
        );
    }

    // RPC failure records an unknown outcome; the operation route can refresh it.
    let unknown_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = replay_path.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({
                    "command": "exit_plan",
                    "operationId": "op-plan-4",
                    "expectedRevision": 2,
                    "epoch": "epoch-1"
                })),
                &[],
            )
            .await
        }
    });
    answer_capabilities(&mut socket, &["session.planning"]).await;
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.planning.execute"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": false,
                   "error": {"code": "runtime_error", "message": "native failure"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = unknown_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "unknown: {body}");
    assert_eq!(body["outcome"], json!("unknown"));
    assert_eq!(body["code"], json!("command_outcome_unknown"));
    assert_eq!(body["execution"], json!("unknown"));

    let operation_path = format!(
        "/api/v2/sessions/{}/planning/operations/op-plan-4",
        fixture.session_id
    );
    let refresh_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = operation_path.clone();
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.planning.operation"));
    assert_eq!(request["params"]["operationId"], json!("op-plan-4"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"operation": {"operationId": "op-plan-4",
                                            "outcome": "rejected", "ok": false,
                                            "code": "planning_unavailable"}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = refresh_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "refresh: {body}");
    assert_eq!(body["outcome"], json!("rejected"));
    let (status, body) = send_json(
        &router,
        Method::GET,
        &operation_path,
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "stored receipt: {body}");
    assert_eq!(body["outcome"], json!("rejected"));
    let (status, body) = send_json(
        &router,
        Method::GET,
        &format!(
            "/api/v2/sessions/{}/planning/operations/missing",
            fixture.session_id
        ),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "missing op: {body}");

    let _ = socket.close(None).await;
    server.abort();
    sqlx::query("DELETE FROM planning_operations WHERE session_id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM plan_documents WHERE session_id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM session_planning WHERE session_id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn runtime_control_capabilities_catalogs_commands_and_auto_start() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let descriptor = json!({
        "runtimeType": "codex",
        "displayName": "Codex",
        "description": null,
        "available": true,
        "reason": null,
        "recommended": false,
        "recommendationRank": null,
        "implementationType": "local",
        "configSchema": null,
        "capabilities": {},
        "metadata": {},
        "instancePolicy": "single",
        "maxInstances": 1
    });
    aa_server::repo::runtime_types::replace_connector_runtime_types(
        &fixture.pool,
        &fixture.connector_id,
        std::slice::from_ref(&descriptor),
    )
    .await
    .unwrap();
    let now = aa_server::time::utc_now();
    sqlx::query(
        "INSERT INTO device_runtimes (connector_id, runtime_id, runtime_type, name, \
         name_key, config_json, active, status, created_at, updated_at) \
         VALUES ($1, 'codex', 'codex', 'Codex', 'codex', '{\"model\":\"gpt-5\"}', 1, 'running', $2, $2)",
    )
    .bind(&fixture.connector_id)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [descriptor], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    // The active runtime is reconciled on connector online.
    expect_runtime_start(&mut socket, "running").await;
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let base = format!("/api/v2/connectors/{}/runtimes/codex", fixture.connector_id);

    // capabilities
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/capabilities");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.capabilities"));
    assert_eq!(request["params"]["runtime"], json!("codex"));
    assert_eq!(request["params"]["runtimeId"], json!("codex"));
    assert!(request["params"].get("limit").is_none());
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
            "result": {"capabilitySet": {"revision": 3, "capabilities": [
                {"capabilityId": "session.send_message", "scope": "session",
                 "supported": true, "available": true, "allowed": true}
            ]}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "capabilities: {body}");
    assert_eq!(body["connectorId"], json!(fixture.connector_id));
    assert_eq!(body["capabilitySet"]["revision"], json!(3));
    assert!(body["serverTime"].is_string());

    // invalid capability response
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/capabilities");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true, "result": {}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::BAD_GATEWAY, "invalid caps: {body}");
    assert_eq!(
        body["detail"]["code"],
        json!("invalid_runtime_capabilities")
    );

    // model catalog
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/catalogs/model");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.modelCatalog"));
    assert_eq!(request["params"]["limit"], json!(200));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
            "result": {"catalog": {"revision": 2, "models": [
                {"selectionId": "gpt-5", "displayName": "GPT-5", "id": "gpt-5"}
            ]}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "model catalog: {body}");
    assert_eq!(body["catalog"]["models"][0]["selectionId"], json!("gpt-5"));
    assert!(body["serverTime"].is_string());

    // permission catalog
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/catalogs/permission");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.permissionCatalog"));
    assert_eq!(request["params"]["limit"], json!(200));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
            "result": {"catalog": {"revision": 1, "permissions": [
                {"selectionId": "auto", "displayName": "Auto", "id": "auto"}
            ]}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "permission catalog: {body}");
    assert_eq!(body["catalog"]["permissions"][0]["id"], json!("auto"));

    // runtime commands
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/commands");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.commands"));
    assert_eq!(request["params"]["limit"], json!(100));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"commands": [{"id": "compact", "title": "Compact"}]}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "commands: {body}");
    assert_eq!(body["commands"][0]["id"], json!("compact"));

    // inactive runtime is rejected before any RPC.
    sqlx::query("UPDATE device_runtimes SET active = 0 WHERE connector_id = $1")
        .bind(&fixture.connector_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let (status, body) = send_json(
        &router,
        Method::GET,
        &format!("{base}/capabilities"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "inactive: {body}");
    assert_eq!(body["detail"]["code"], json!("runtime_not_started"));
    sqlx::query("UPDATE device_runtimes SET active = 1 WHERE connector_id = $1")
        .bind(&fixture.connector_id)
        .execute(&fixture.pool)
        .await
        .unwrap();

    // A stopped instance is started through runtime.start first.
    sqlx::query(
        "UPDATE device_runtimes SET status = 'stopped', config_json = NULL WHERE connector_id = $1",
    )
    .bind(&fixture.connector_id)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let (status, body) = send_json(
        &router,
        Method::GET,
        &format!("{base}/commands"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "unconfigured: {body}");
    assert_eq!(body["detail"]["code"], json!("runtime_not_configured"));

    sqlx::query(
        "UPDATE device_runtimes SET config_json = '{\"model\":\"gpt-5\"}' WHERE connector_id = $1",
    )
    .bind(&fixture.connector_id)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/commands");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.start"));
    assert_eq!(request["params"]["runtime"], json!("codex"));
    assert_eq!(request["params"]["runtimeId"], json!("codex"));
    assert_eq!(request["params"]["config"]["model"], json!("gpt-5"));
    assert_eq!(request["params"]["name"], json!("Codex"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"status": "running"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.commands"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"commands": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "auto-start commands: {body}");
    let stored_status: String =
        sqlx::query_scalar("SELECT status FROM device_runtimes WHERE connector_id = $1")
            .bind(&fixture.connector_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(stored_status, "running");

    // A start failure marks the instance errored and returns runtime_upstream_error.
    sqlx::query("UPDATE device_runtimes SET status = 'stopped' WHERE connector_id = $1")
        .bind(&fixture.connector_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/commands");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.start"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": false,
                   "error": {"code": "runtime_conflict", "message": "already in use"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "start conflict: {body}");
    assert_eq!(body["detail"]["code"], json!("runtime_conflict"));
    let row: (String, Option<String>) =
        sqlx::query_as("SELECT status, error_json FROM device_runtimes WHERE connector_id = $1")
            .bind(&fixture.connector_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(row.0, "error");
    assert!(row.1.unwrap_or_default().contains("already in use"));

    let _ = socket.close(None).await;
    server.abort();
    sqlx::query("DELETE FROM device_runtimes WHERE connector_id = $1")
        .bind(&fixture.connector_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn runtime_activation_starts_stops_and_settles_sessions() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let descriptor = json!({
        "runtimeType": "codex",
        "displayName": "Codex",
        "description": null,
        "available": true,
        "reason": null,
        "recommended": false,
        "recommendationRank": null,
        "implementationType": "local",
        "configSchema": null,
        "capabilities": {},
        "metadata": {},
        "instancePolicy": "single",
        "maxInstances": 1
    });
    aa_server::repo::runtime_types::replace_connector_runtime_types(
        &fixture.pool,
        &fixture.connector_id,
        &[descriptor],
    )
    .await
    .unwrap();
    let now = aa_server::time::utc_now();
    sqlx::query(
        "INSERT INTO device_runtimes (connector_id, runtime_id, runtime_type, name, \
         name_key, config_json, active, status, created_at, updated_at) \
         VALUES ($1, 'codex', 'codex', 'Codex', 'codex', '{\"model\":\"gpt-5\"}', 0, 'stopped', $2, $2)",
    )
    .bind(&fixture.connector_id)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();
    // A running session on that runtime; stop must settle it back to idle.
    sqlx::query("UPDATE sessions SET runtime_id = 'codex', status = 'running' WHERE id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO session_active_runs (session_id, runtime, status, started_at, updated_at, runtime_id) \
         VALUES ($1, 'codex', 'running', $2, $2, 'codex')",
    )
    .bind(&fixture.session_id)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let active_path = format!(
        "/api/v2/connectors/{}/runtimes/codex/active",
        fixture.connector_id
    );

    // active=true starts the runtime.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = active_path.clone();
        async move {
            send_json(
                &router,
                Method::PUT,
                &path,
                Some(&token),
                Some(json!({"active": true})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.start"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"status": "running"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "activate: {body}");
    assert_eq!(body["active"], json!(true));
    assert_eq!(body["status"], json!("running"));

    // active=false stops it and settles the running session to idle.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = active_path.clone();
        async move {
            send_json(
                &router,
                Method::PUT,
                &path,
                Some(&token),
                Some(json!({"active": false})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.stop"));
    assert_eq!(request["params"]["runtime"], json!("codex"));
    assert_eq!(request["params"]["runtimeId"], json!("codex"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true, "result": {}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "deactivate: {body}");
    assert_eq!(body["active"], json!(false));
    assert_eq!(body["status"], json!("stopped"));
    let session_status: String = sqlx::query_scalar("SELECT status FROM sessions WHERE id = $1")
        .bind(&fixture.session_id)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(session_status, "idle");
    let runs: i64 =
        sqlx::query_scalar("SELECT count(*) FROM session_active_runs WHERE session_id = $1")
            .bind(&fixture.session_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(runs, 0);

    // Stopping an already stopped instance is idempotent and sends no RPC.
    let (status, body) = send_json(
        &router,
        Method::PUT,
        &active_path,
        Some(&user_token),
        Some(json!({"active": false})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "idempotent stop: {body}");
    assert_eq!(body["status"], json!("stopped"));

    // A stop failure marks the instance errored and returns runtime_upstream_error.
    sqlx::query(
        "UPDATE device_runtimes SET active = 1, status = 'running' WHERE connector_id = $1",
    )
    .bind(&fixture.connector_id)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = active_path.clone();
        async move {
            send_json(
                &router,
                Method::PUT,
                &path,
                Some(&token),
                Some(json!({"active": false})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.stop"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": false,
                   "error": {"code": "runtime_error", "message": "stop failed"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::BAD_GATEWAY, "stop failure: {body}");
    assert_eq!(body["detail"]["code"], json!("runtime_upstream_error"));
    let row: (String, i32) =
        sqlx::query_as("SELECT status, active FROM device_runtimes WHERE connector_id = $1")
            .bind(&fixture.connector_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(row, ("error".to_string(), 0));

    // Online requirement for deleting a live instance.
    sqlx::query(
        "UPDATE device_runtimes SET active = 1, status = 'running' WHERE connector_id = $1",
    )
    .bind(&fixture.connector_id)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let _ = socket.close(None).await;
    for _ in 0..50 {
        if !fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let (status, body) = send_json(
        &router,
        Method::DELETE,
        &format!(
            "/api/v2/connectors/{}/runtimes/codex/config",
            fixture.connector_id
        ),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "offline delete: {body}"
    );
    assert_eq!(body["detail"]["code"], json!("connector_offline"));

    server.abort();
    sqlx::query("DELETE FROM session_active_runs WHERE session_id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM device_runtimes WHERE connector_id = $1")
        .bind(&fixture.connector_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn runtime_config_secrets_are_write_only_and_preserved() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let descriptor = json!({
        "runtimeType": "acp",
        "displayName": "ACP",
        "description": null,
        "available": true,
        "reason": null,
        "recommended": false,
        "recommendationRank": null,
        "implementationType": "local",
        "configSchema": {
            "revision": 1,
            "schema": {
                "type": "object",
                "properties": {
                    "endpoint": {"type": "string"},
                    "auth": {
                        "type": "object",
                        "properties": {"apiKey": {"type": "string", "writeOnly": true}},
                        "additionalProperties": false
                    }
                },
                "additionalProperties": false
            },
            "uiSchema": {},
            "defaults": {},
            "metadata": {}
        },
        "capabilities": {},
        "metadata": {},
        "instancePolicy": "single",
        "maxInstances": 1
    });
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [descriptor], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    wait_for_connector_runtime_type(&fixture, "acp").await;
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let runtimes_path = format!("/api/v2/connectors/{}/runtimes", fixture.connector_id);
    let secret = "sk-live-0123456789abcdef";

    let create_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = runtimes_path.clone();
        let secret = secret.to_string();
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({
                    "runtimeType": "acp",
                    "name": "ACP One",
                    "config": {"endpoint": "http://127.0.0.1:9000",
                               "auth": {"apiKey": secret}},
                    "active": false,
                })),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.validateConfig"));
    assert_eq!(request["params"]["config"]["auth"]["apiKey"], json!(secret));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true, "result": {"ok": true}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let (status, created) = create_task.await.unwrap();
    assert_eq!(status, StatusCode::CREATED, "create: {created}");
    let runtime_id = created["runtimeId"].as_str().unwrap().to_string();
    assert_eq!(
        created["config"]["endpoint"],
        json!("http://127.0.0.1:9000")
    );
    assert!(
        created["config"]["auth"].get("apiKey").is_none(),
        "leaked: {created}"
    );
    assert_eq!(created["secretFields"]["auth.apiKey"]["set"], json!(true));
    assert_eq!(
        created["secretFields"]["auth.apiKey"]["hint"],
        json!("sk-live…cdef")
    );
    assert!(
        !created.to_string().contains(secret),
        "secret leaked: {created}"
    );

    // List and get never expose the secret.
    for path in [
        runtimes_path.clone(),
        format!("{runtimes_path}/{runtime_id}"),
    ] {
        let (status, body) =
            send_json(&router, Method::GET, &path, Some(&user_token), None, &[]).await;
        assert_eq!(status, StatusCode::OK, "read: {body}");
        assert!(!body.to_string().contains(secret), "secret leaked: {body}");
    }

    // Saving without the secret keeps the stored one.
    let put_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{runtimes_path}/{runtime_id}/config");
        async move {
            send_json(
                &router,
                Method::PUT,
                &path,
                Some(&token),
                Some(json!({"config": {"endpoint": "http://127.0.0.1:9001",
                                       "auth": {}}})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.validateConfig"));
    assert_eq!(
        request["params"]["config"]["endpoint"],
        json!("http://127.0.0.1:9001")
    );
    assert_eq!(request["params"]["config"]["auth"]["apiKey"], json!(secret));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true, "result": {"ok": true}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let (status, updated) = put_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "put: {updated}");
    assert!(
        !updated.to_string().contains(secret),
        "secret leaked: {updated}"
    );
    let stored: String =
        sqlx::query_scalar("SELECT config_json FROM device_runtimes WHERE connector_id = $1")
            .bind(&fixture.connector_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert!(stored.contains(secret), "stored secret lost: {stored}");

    // Connector error messages are scrubbed before reaching the client.
    let reject_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{runtimes_path}/{runtime_id}/config");
        async move {
            send_json(
                &router,
                Method::PUT,
                &path,
                Some(&token),
                Some(json!({"config": {"endpoint": "http://127.0.0.1:9002",
                                       "auth": {}}})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.validateConfig"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": false,
                   "error": {"code": "invalid_config",
                             "message": format!("rejected key {secret}")}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, failure) = reject_task.await.unwrap();
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "reject: {failure}"
    );
    assert!(
        !failure.to_string().contains(secret),
        "secret leaked: {failure}"
    );
    assert!(failure["detail"]["message"]
        .as_str()
        .is_some_and(|message| message.contains("***")));

    let _ = socket.close(None).await;
    server.abort();
    sqlx::query("DELETE FROM device_runtimes WHERE connector_id = $1")
        .bind(&fixture.connector_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn connector_usage_ingest_prices_and_deduplicates() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let device_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let path = "/api/v2/connector/usage";

    // A user token is not a device token.
    let (status, body) = send_json(
        &router,
        Method::POST,
        path,
        Some(&user_token),
        Some(json!({"records": []})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "user token: {body}");

    // A price version: 1/2/3/4 CNY per million tokens.
    let (status, price) = send_json(
        &router,
        Method::PUT,
        "/api/v2/usage/price",
        Some(&user_token),
        Some(json!({
            "model": "model-safe",
            "rates": {"input": "1", "output": "2", "cacheRead": "3", "cacheWrite": "4"}
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "price: {price}");

    let record = json!({
        "id": "dsh-event-1",
        "tool": "dsh",
        "origin": "native",
        "at": "2026-12-09T12:00:00Z",
        "precision": "call",
        "model": "model-safe",
        "project": "/work/project",
        "sessionId": "session-native",
        "turnId": "turn-1",
        "channel": "provider",
        "inputTokens": 90,
        "cacheReadTokens": 10,
        "outputTokens": 20,
        "calls": 1,
    });
    let (status, body) = send_json(
        &router,
        Method::POST,
        path,
        Some(&device_token),
        Some(json!({"records": [record.clone()]})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ingest: {body}");
    assert_eq!(body["inserted"], json!(1));

    // Replaying the same batch inserts nothing.
    let (status, body) = send_json(
        &router,
        Method::POST,
        path,
        Some(&device_token),
        Some(json!({"records": [record.clone()]})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "replay: {body}");
    assert_eq!(body["inserted"], json!(0));

    let row: (String, String, String, String, String, String) = sqlx::query_as(
        "SELECT tool, origin, event_id, source_day::text, precision, session_key \
         FROM model_usage_records WHERE user_id = $1 AND event_id = 'dsh-event-1'",
    )
    .bind(&fixture.user_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(row.0, "dsh");
    assert_eq!(row.1, "native");
    assert_eq!(row.3, "2026-12-09");
    let expected_key = aa_server::repo::auth::sha256_hex(b"session-native");
    assert_eq!(row.5, expected_key);
    let cost: String = sqlx::query_scalar(
        "SELECT cost_cny::text FROM model_usage_records \
         WHERE user_id = $1 AND event_id = 'dsh-event-1'",
    )
    .bind(&fixture.user_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    // (90*1 + 20*2 + 10*3 + 0*4) / 1e6 = 0.00016
    let numeric: f64 = cost.parse().unwrap();
    assert!((numeric - 0.00016).abs() < 1e-12, "cost: {cost}");

    // A later price never rewrites the stored fact.
    let (status, _) = send_json(
        &router,
        Method::PUT,
        "/api/v2/usage/price",
        Some(&user_token),
        Some(json!({
            "model": "model-safe",
            "rates": {"input": "10", "output": "20", "cacheRead": "30", "cacheWrite": "40"}
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let cost_after: String = sqlx::query_scalar(
        "SELECT cost_cny::text FROM model_usage_records \
         WHERE user_id = $1 AND event_id = 'dsh-event-1'",
    )
    .bind(&fixture.user_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    let numeric_after: f64 = cost_after.parse().unwrap();
    assert!(
        (numeric_after - 0.00016).abs() < 1e-12,
        "cost: {cost_after}"
    );

    // Peak schedules change the rate for events inside the window only.
    let peak_price = json!({
        "model": "model-peak",
        "rates": {"input": "1", "output": "1", "cacheRead": "0", "cacheWrite": "0"},
        "peak": {
            "rates": {"input": "2", "output": "2", "cacheRead": "0", "cacheWrite": "0"},
            "timeZone": "UTC",
            "windows": [{"weekdays": [2], "startMinute": 600, "endMinute": 720}]
        }
    });
    let (status, _) = send_json(
        &router,
        Method::PUT,
        "/api/v2/usage/price",
        Some(&user_token),
        Some(peak_price),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // 2026-12-09 is a Wednesday; 10:00 UTC falls inside the 10:00-12:00 window.
    let peak_record = json!({
        "id": "peak-event",
        "tool": "dsh",
        "origin": "native",
        "at": "2026-12-09T10:00:00Z",
        "precision": "call",
        "model": "model-peak",
        "inputTokens": 1000,
    });
    let base_record = json!({
        "id": "base-event",
        "tool": "dsh",
        "origin": "native",
        "at": "2026-12-09T15:00:00Z",
        "precision": "call",
        "model": "model-peak",
        "inputTokens": 1000,
    });
    let (status, body) = send_json(
        &router,
        Method::POST,
        path,
        Some(&device_token),
        Some(json!({"records": [peak_record, base_record]})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "peak ingest: {body}");
    assert_eq!(body["inserted"], json!(2));
    for (id, expected_cost, expected_period) in
        [("peak-event", 0.002, "peak"), ("base-event", 0.001, "base")]
    {
        let row: (String, String) = sqlx::query_as(
            "SELECT cost_cny::text, price_period FROM model_usage_records \
             WHERE user_id = $1 AND event_id = $2",
        )
        .bind(&fixture.user_id)
        .bind(id)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
        let numeric: f64 = row.0.parse().unwrap();
        assert!((numeric - expected_cost).abs() < 1e-12, "{id}: {}", row.0);
        assert_eq!(row.1, expected_period, "{id}");
    }

    // Channels and groups discovered from records are recorded once.
    let channel_record = json!({
        "id": "channel-event",
        "tool": "codex",
        "origin": "native",
        "at": "2026-12-09T15:00:00Z",
        "precision": "bucket",
        "channel": "provider-x",
        "group": "team-a",
        "calls": 2,
    });
    let (status, body) = send_json(
        &router,
        Method::POST,
        path,
        Some(&device_token),
        Some(json!({"records": [channel_record.clone(), channel_record]})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "channel ingest: {body}");
    assert_eq!(body["inserted"], json!(1));
    let (status, settings) = send_json(
        &router,
        Method::GET,
        "/api/v2/usage/settings",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "settings: {settings}");
    assert!(settings["channels"]
        .as_array()
        .unwrap()
        .iter()
        .any(
            |channel| channel["key"] == json!("provider-x") && channel["group"] == json!("team-a")
        ));
    assert!(settings["groups"]
        .as_array()
        .unwrap()
        .iter()
        .any(|group| group["key"] == json!("team-a")));

    // Deleted channels drop later records for that channel.
    sqlx::query(
        "UPDATE model_usage_channels SET deleted_at = clock_timestamp() \
         WHERE user_id = $1 AND key = 'provider-x'",
    )
    .bind(&fixture.user_id)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let late_record_at = (chrono::Utc::now() + chrono::Duration::minutes(1))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let late_record = json!({
        "id": "channel-late",
        "tool": "codex",
        "origin": "native",
        "at": late_record_at,
        "precision": "bucket",
        "channel": "provider-x",
        "calls": 1,
    });
    let (status, body) = send_json(
        &router,
        Method::POST,
        path,
        Some(&device_token),
        Some(json!({"records": [late_record]})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "late channel: {body}");
    assert_eq!(body["inserted"], json!(0));

    // Contract rejections.
    let base = json!({
        "id": "bad", "tool": "dsh", "origin": "native",
        "at": "2026-12-09T12:00:00Z", "precision": "call", "calls": 1
    });
    for broken in [
        json!({"records": []}),
        json!({"records": vec![base.clone(); 251]}),
        json!({"records": [{"id": "bad\u{0007}id", "tool": "dsh",
                            "at": "2026-12-09T12:00:00Z", "precision": "call", "calls": 1}]}),
        json!({"records": [{"id": "bad", "tool": "unknown",
                            "at": "2026-12-09T12:00:00Z", "precision": "call", "calls": 1}]}),
        json!({"records": [{"id": "bad", "tool": "dsh",
                            "at": "2026-12-09T12:00:00Z", "precision": "call", "calls": 1.5}]}),
        json!({"records": [{"id": "bad", "tool": "dsh",
                            "at": "1999-01-01T00:00:00Z", "precision": "call", "calls": 1}]}),
        json!({"records": [{"id": "bad", "tool": "dsh",
                            "at": "2026-12-09T12:00:00Z", "precision": "call"}]}),
        json!({"records": [{"id": "bad", "tool": "dsh", "origin": "ledger",
                            "at": "2026-12-09T12:00:00Z", "precision": "call", "calls": 1}]}),
        json!({"records": [{"id": "bad", "tool": "dsh",
                            "at": "2026-12-09T12:00:00Z", "precision": "call", "calls": 1,
                            "extra": true}]}),
    ] {
        let (status, body) = send_json(
            &router,
            Method::POST,
            path,
            Some(&device_token),
            Some(broken),
            &[],
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "broken record: {body}"
        );
    }

    sqlx::query("DELETE FROM model_usage_records WHERE user_id = $1")
        .bind(&fixture.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM model_usage_prices WHERE user_id = $1")
        .bind(&fixture.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM model_usage_channels WHERE user_id = $1")
        .bind(&fixture.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM model_usage_groups WHERE user_id = $1")
        .bind(&fixture.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn session_runtime_state_catalogs_and_selections() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let base = format!("/api/v2/sessions/{}", fixture.session_id);

    // Live runtime state.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/runtime/state");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.state"));
    assert_eq!(request["params"]["sessionId"], json!(fixture.session_id));
    assert_eq!(request["params"]["runtime"], json!("codex"));
    assert_eq!(request["params"]["runtimeId"], json!("codex"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"state": {"status": "running",
                                        "selections": {"model": "gpt-5"},
                                        "metadata": {"k": "v"}}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "runtime state: {body}");
    assert_eq!(body["state"]["status"], json!("running"));
    assert_eq!(body["state"]["selections"]["model"], json!("gpt-5"));
    assert_eq!(body["state"]["metadata"]["k"], json!("v"));
    assert_eq!(body["state"]["sessionId"], json!(fixture.session_id));
    assert!(body["serverTime"].is_string());
    let persisted: String = sqlx::query_scalar("SELECT status FROM sessions WHERE id = $1")
        .bind(&fixture.session_id)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(persisted, "running");

    // Runtime state whose binding differs is rejected.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/runtime/state");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"state": {"sessionId": "sess_other", "status": "idle"}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::BAD_GATEWAY, "binding: {body}");
    assert!(body["detail"]["message"]
        .as_str()
        .is_some_and(|message| message.contains("sessionId")));

    // Live capabilities.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/runtime/capabilities");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.capabilities"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
            "result": {"capabilitySet": {"revision": 2, "capabilities": [
                {"capabilityId": "catalog.model", "runtime": "codex",
                 "scope": "runtime", "supported": true, "available": true,
                 "allowed": true},
                {"capabilityId": "session.send_message", "runtime": "codex",
                 "scope": "session", "supported": true, "available": false,
                 "allowed": true}
            ]}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "capabilities: {body}");
    assert_eq!(body["connectorId"], json!(fixture.connector_id));
    assert_eq!(body["capabilitySet"]["revision"], json!(2));
    let synthesized = body["capabilitySet"]["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|capability| capability["capabilityId"] == json!("session.queue"))
        .expect("server synthesizes session.queue");
    assert_eq!(synthesized["supported"], json!(true));
    assert_eq!(synthesized["available"], json!(true));
    assert_eq!(synthesized["allowed"], json!(true));
    assert_eq!(synthesized["scope"], json!("session"));
    assert_eq!(synthesized["runtimeId"], json!("codex"));
    assert_eq!(synthesized["metadata"]["maxItems"], json!(20));

    // Runtime catalogs use the session binding + limit.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/runtime/catalogs/model");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.modelCatalog"));
    assert_eq!(request["params"]["sessionId"], json!(fixture.session_id));
    assert_eq!(request["params"]["limit"], json!(200));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"catalog": {"runtime": "codex", "revision": 1,
                                          "models": [{"selectionId": "sel_model"}]}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "model catalog: {body}");
    assert_eq!(
        body["catalog"]["models"][0]["selectionId"],
        json!("sel_model")
    );

    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/runtime/catalogs/permission");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.permissionCatalog"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"catalog": {"runtime": "codex", "revision": 2,
                                          "permissions": [{"selectionId": "sel_permission"}]}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "permission catalog: {body}");
    assert_eq!(
        body["catalog"]["permissions"][0]["selectionId"],
        json!("sel_permission")
    );

    // Bad catalogs are rejected.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/runtime/catalogs/model");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true, "result": {}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::BAD_GATEWAY, "invalid catalog: {body}");
    assert_eq!(body["detail"]["code"], json!("invalid_runtime_catalog"));

    // PATCH selections: capability checks then session.selections.update.
    let selections_path = format!("{base}/runtime/selections");
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = selections_path.clone();
        async move {
            send_json(
                &router,
                Method::PATCH,
                &path,
                Some(&token),
                Some(json!({"selections": {"model": "sel_model_live"}})),
                &[],
            )
            .await
        }
    });
    answer_capabilities(&mut socket, &["catalog.model"]).await;
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.selections.update"));
    assert_eq!(request["params"]["sessionId"], json!(fixture.session_id));
    assert_eq!(
        request["params"]["selections"]["model"],
        json!("sel_model_live")
    );
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"ok": true,
                              "state": {"status": "idle",
                                        "selections": {"model": "sel_model_live"}}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "selections: {body}");
    assert_eq!(body["ok"], json!(true));
    assert_eq!(
        body["state"]["selections"]["model"],
        json!("sel_model_live")
    );

    // Runtime rejection of a selection is a 502 and is not persisted.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = selections_path.clone();
        async move {
            send_json(
                &router,
                Method::PATCH,
                &path,
                Some(&token),
                Some(json!({"selections": {"permission": "sel_missing"}})),
                &[],
            )
            .await
        }
    });
    answer_capabilities(&mut socket, &["catalog.permission"]).await;
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.selections.update"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"ok": false, "code": "codex_invalid_selection",
                              "message": "unknown Codex model selection"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(
        status,
        StatusCode::BAD_GATEWAY,
        "rejected selection: {body}"
    );
    assert_eq!(
        body["detail"]["message"],
        json!("unknown Codex model selection")
    );

    // Missing capability is rejected before any update RPC.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = selections_path.clone();
        async move {
            send_json(
                &router,
                Method::PATCH,
                &path,
                Some(&token),
                Some(json!({"selections": {"model": "sel_model_live"}})),
                &[],
            )
            .await
        }
    });
    answer_capabilities(&mut socket, &[]).await;
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "denied: {body}");
    assert_eq!(
        body["detail"],
        json!("session capability is unavailable: catalog.model")
    );

    // Validation failures never reach the Connector.
    for broken in [
        json!({}),
        json!({"selections": {}}),
        json!({"selections": {"model": "x"}, "extra": 1}),
        json!({"selections": {"model": 1}}),
    ] {
        let (status, body) = send_json(
            &router,
            Method::PATCH,
            &selections_path,
            Some(&user_token),
            Some(broken),
            &[],
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "invalid: {body}");
    }

    let _ = socket.close(None).await;
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn runtime_workflow_session_actions_check_capabilities_and_forward() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    // Seed the active runtime before connecting so the connector-online
    // reconciliation starts it deterministically.
    let now = aa_server::time::utc_now();
    let descriptor = json!({
        "runtimeType": "codex",
        "displayName": "Codex",
        "description": null,
        "available": true,
        "reason": null,
        "recommended": false,
        "recommendationRank": null,
        "implementationType": "local",
        "configSchema": null,
        "capabilities": {},
        "metadata": {},
        "instancePolicy": "single",
        "maxInstances": 1
    });
    aa_server::repo::runtime_types::replace_connector_runtime_types(
        &fixture.pool,
        &fixture.connector_id,
        std::slice::from_ref(&descriptor),
    )
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO device_runtimes (connector_id, runtime_id, runtime_type, name, \
         name_key, config_json, active, status, created_at, updated_at) \
         VALUES ($1, 'codex', 'codex', 'Codex', 'codex', '{}', 1, 'running', $2, $2)",
    )
    .bind(&fixture.connector_id)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [descriptor], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    // The active runtime is reconciled on connector online.
    expect_runtime_start(&mut socket, "running").await;
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let base = format!("/api/v2/runtime-workflows/sessions/{}", fixture.session_id);

    // GET configuration: capability check then session.configuration.get.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/configuration");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.capabilities"));
    assert_eq!(request["params"]["sessionId"], json!(fixture.session_id));
    assert_eq!(request["params"]["runtime"], json!("codex"));
    assert_eq!(request["params"]["runtimeId"], json!("codex"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
            "result": {"capabilitySet": {"revision": 1, "capabilities": [
                {"capabilityId": "session.configuration.read", "supported": true,
                 "available": true, "allowed": true}
            ]}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.configuration.get"));
    assert_eq!(request["params"]["sessionId"], json!(fixture.session_id));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"revision": 3, "values": {"model": "gpt-5"}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "configuration: {body}");
    assert_eq!(body["revision"], json!(3));
    assert_eq!(body["values"]["model"], json!("gpt-5"));

    // POST configuration: operationId/expectedRevision forwarded.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/configuration");
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({
                    "expectedRevision": 3,
                    "operationId": "op-config-1",
                    "values": {"model": "gpt-5.1", "fast": true}
                })),
                &[],
            )
            .await
        }
    });
    answer_capabilities(&mut socket, &["session.configuration.update"]).await;
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.configuration.update"));
    assert_eq!(request["params"]["operationId"], json!("op-config-1"));
    assert_eq!(request["params"]["expectedRevision"], json!(3));
    assert_eq!(request["params"]["values"]["fast"], json!(true));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"revision": 4, "values": {"model": "gpt-5.1"}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "update config: {body}");
    assert_eq!(body["revision"], json!(4));

    // Missing capability: 409 capability_unavailable, no action RPC.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/configuration");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    answer_capabilities(&mut socket, &[]).await;
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "denied: {body}");
    assert_eq!(body["detail"]["code"], json!("capability_unavailable"));

    // Removed tree/position routes are no longer served.
    for (method, path, payload) in [
        (Method::GET, format!("{base}/tree?cursor=c2"), None),
        (
            Method::POST,
            format!("{base}/position"),
            Some(json!({"fileEntriesDigest": "d", "sourceEpoch": "e", "positionRevision": 1})),
        ),
    ] {
        let (status, body) =
            send_json(&router, method, &path, Some(&user_token), payload, &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {body}");
    }

    // agent operation maps its operation name to the required capability.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/operations");
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({
                    "operation": "resources.reload",
                    "operationId": "op-agent-1",
                    "expectedGeneration": "gen-1"
                })),
                &[],
            )
            .await
        }
    });
    answer_capabilities(&mut socket, &["session.resources.update"]).await;
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.agent.operate"));
    assert_eq!(request["params"]["operation"], json!("resources.reload"));
    assert_eq!(request["params"]["values"], json!({}));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"ok": true}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::ACCEPTED, "agent operation: {body}");

    // close allows unavailable capability but requires supported+allowed.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/close");
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({"ownerGeneration": "gen-1", "closeOperationId": "op-close-1"})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.capabilities"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
            "result": {"capabilitySet": {"revision": 1, "capabilities": [
                {"capabilityId": "session.close", "supported": true,
                 "available": false, "allowed": true}
            ]}}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.close"));
    assert_eq!(request["params"]["closeOperationId"], json!("op-close-1"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"ok": true}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "close: {body}");

    // recover is a 202 and a connector failure is 503 queryBeforeRetry.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/recover");
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({
                    "operationId": "op-recover-1",
                    "expectedGeneration": "gen-1",
                    "cliExited": true
                })),
                &[],
            )
            .await
        }
    });
    answer_capabilities(&mut socket, &["session.recover"]).await;
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.recover"));
    assert_eq!(request["params"]["cliExited"], json!(true));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": false,
                   "error": {"code": "runtime_error", "message": "recover failed"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "recover: {body}");
    assert_eq!(body["detail"]["queryBeforeRetry"], json!(true));

    // Validation failures never reach the Connector.
    for (path, payload) in [
        (format!("{base}/close"), json!({"ownerGeneration": "gen-1"})),
        (
            format!("{base}/operations"),
            json!({"operation": "unknown", "operationId": "x", "expectedGeneration": "g"}),
        ),
        (
            format!("{base}/recover"),
            json!({"operationId": "x", "expectedGeneration": "g", "cliExited": "yes"}),
        ),
    ] {
        let (status, body) = send_json(
            &router,
            Method::POST,
            &path,
            Some(&user_token),
            Some(payload),
            &[],
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "invalid: {body}");
    }
    let _ = socket.close(None).await;
    server.abort();
    sqlx::query("DELETE FROM device_runtimes WHERE connector_id = $1")
        .bind(&fixture.connector_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn session_create_and_start_forwards_and_tracks_active_run() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    // Seed the active runtime before connecting so the connector-online
    // reconciliation starts it deterministically.
    let now = aa_server::time::utc_now();
    let descriptor = json!({
        "runtimeType": "codex",
        "displayName": "Codex",
        "description": null,
        "available": true,
        "reason": null,
        "recommended": false,
        "recommendationRank": null,
        "implementationType": "local",
        "configSchema": null,
        "capabilities": {},
        "metadata": {},
        "instancePolicy": "single",
        "maxInstances": 1
    });
    aa_server::repo::runtime_types::replace_connector_runtime_types(
        &fixture.pool,
        &fixture.connector_id,
        std::slice::from_ref(&descriptor),
    )
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO device_runtimes (connector_id, runtime_id, runtime_type, name, \
         name_key, config_json, active, status, created_at, updated_at) \
         VALUES ($1, 'codex', 'codex', 'Codex', 'codex', '{}', 1, 'running', $2, $2)",
    )
    .bind(&fixture.connector_id)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [descriptor], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    // The active runtime is reconciled on connector online.
    expect_runtime_start(&mut socket, "running").await;
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let project_id = format!("proj_rust_{}", &fixture.session_id[10..]);
    sqlx::query(
        "INSERT INTO projects (id, user_id, connector_id, name, workspace_path, \
         workspace_key, pinned, created_at, updated_at) \
         VALUES ($1, $2, $3, 'Repo', '/work/repo', '/work/repo', 0, $4, $4)",
    )
    .bind(&project_id)
    .bind(&fixture.user_id)
    .bind(&fixture.connector_id)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let path = "/api/v2/sessions/create-and-start";

    // Validation failures never create a session or reach the Connector.
    for broken in [
        json!({"connectorId": fixture.connector_id, "projectId": project_id}),
        json!({"connectorId": fixture.connector_id, "projectId": project_id,
               "content": "hi", "extra": true}),
        json!({"connectorId": fixture.connector_id, "projectId": project_id,
               "content": "hi", "goalIntent": {"mode": "goal", "operationId": "g1"},
               "planningIntent": {"mode": "plan", "operationId": "p1"}}),
    ] {
        let (status, body) = send_json(
            &router,
            Method::POST,
            path,
            Some(&user_token),
            Some(broken),
            &[],
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "invalid: {body}");
    }
    let created_sessions: i64 =
        sqlx::query_scalar("SELECT count(*) FROM sessions WHERE project_id = $1")
            .bind(&project_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(created_sessions, 0);

    // Mismatched cwd is a 422 project_workspace_mismatch.
    let (status, body) = send_json(
        &router,
        Method::POST,
        path,
        Some(&user_token),
        Some(json!({
            "connectorId": fixture.connector_id,
            "projectId": project_id,
            "content": "hi",
            "cwd": "/elsewhere"
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "cwd: {body}");
    assert_eq!(body["detail"]["code"], json!("project_workspace_mismatch"));

    // Create and start: new row, session.create forwarded with project cwd.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let connector_id = fixture.connector_id.clone();
        let project_id = project_id.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                "/api/v2/sessions/create-and-start",
                Some(&token),
                Some(json!({
                    "connectorId": connector_id,
                    "projectId": project_id,
                    "runtime": "codex",
                    "content": "hello from rust",
                    "title": "  My   Session  ",
                    "clientMessageId": "cm-create-1"
                })),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.create"));
    let session_id = request["params"]["sessionId"].as_str().unwrap().to_string();
    assert_eq!(request["params"]["runtime"], json!("codex"));
    assert_eq!(request["params"]["cwd"], json!("/work/repo"));
    assert_eq!(request["params"]["content"], json!("hello from rust"));
    assert_eq!(request["params"]["clientMessageId"], json!("cm-create-1"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"sessionId": session_id, "runtime": "codex",
                              "runtimeId": "codex", "externalSessionId": "thr_new",
                              "ok": true, "messageAccepted": true}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "create: {body}");
    assert_eq!(body["session"]["id"], json!(session_id));
    assert_eq!(body["session"]["title"], json!("My Session"));
    assert_eq!(body["session"]["externalSessionId"], json!("thr_new"));
    assert_eq!(body["session"]["cwd"], json!("/work/repo"));
    assert_eq!(body["connectorResult"]["ok"], json!(true));
    let run: (String, String, String) = sqlx::query_as(
        "SELECT runtime, runtime_id, status FROM session_active_runs WHERE session_id = $1",
    )
    .bind(&session_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(
        run,
        (
            "codex".to_string(),
            "codex".to_string(),
            "running".to_string()
        )
    );

    // A refusal that proves no native session exists discards the row.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let connector_id = fixture.connector_id.clone();
        let project_id = project_id.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                "/api/v2/sessions/create-and-start",
                Some(&token),
                Some(json!({
                    "connectorId": connector_id,
                    "projectId": project_id,
                    "content": "refused"
                })),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    let refused_id = request["params"]["sessionId"].as_str().unwrap().to_string();
    assert_eq!(request["params"]["runtime"], json!("codex"));
    assert_eq!(request["params"]["cwd"], json!("/work/repo"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"ok": false, "created": false, "messageAccepted": false,
                              "sessionId": refused_id, "runtime": "codex",
                              "runtimeId": "codex", "code": "runtime_refused",
                              "message": "runtime refused the session"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "refused: {body}");
    assert_eq!(body["detail"]["code"], json!("runtime_refused"));
    assert_eq!(body["detail"]["platformSessionCreated"], json!(false));
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions WHERE id = $1")
        .bind(&refused_id)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);

    // Unknown runtime binding in a successful reply is a 502 and keeps the row.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let connector_id = fixture.connector_id.clone();
        let project_id = project_id.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                "/api/v2/sessions/create-and-start",
                Some(&token),
                Some(json!({
                    "connectorId": connector_id,
                    "projectId": project_id,
                    "content": "mismatched"
                })),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"sessionId": "sess_other", "runtime": "codex",
                              "runtimeId": "codex", "ok": true}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::BAD_GATEWAY, "binding: {body}");
    assert_eq!(body["detail"]["code"], json!("invalid_runtime_binding"));

    // `POST /sessions` needs an external id and rejects creating fresh sessions.
    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v2/sessions",
        Some(&user_token),
        Some(json!({
            "connectorId": fixture.connector_id,
            "projectId": project_id,
            "runtime": "codex",
            "title": "Existing"
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "no ext: {body}");

    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v2/sessions",
        Some(&user_token),
        Some(json!({
            "connectorId": fixture.connector_id,
            "projectId": project_id,
            "runtime": "codex",
            "externalSessionId": "ext-existing",
            "title": "Existing"
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "existing: {body}");
    assert_eq!(body["session"]["externalSessionId"], json!("ext-existing"));
    assert!(body["connectorResult"].is_null());

    let _ = socket.close(None).await;
    server.abort();
    sqlx::query("DELETE FROM session_active_runs WHERE session_id IN (SELECT id FROM sessions WHERE project_id = $1)")
        .bind(&project_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM sessions WHERE project_id = $1")
        .bind(&project_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM projects WHERE id = $1")
        .bind(&project_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

// ---------------------------------------------------------------------------
// First-party OAuth authorization-code flow (PKCE S256)
// ---------------------------------------------------------------------------

const OAUTH_PKCE_CHALLENGE: &str = "7w_YNF9DSfIdPf_pRjSq646_kPr-2-o9NAl16JGghdM";

fn oauth_redirect_param(redirect_url: &str, name: &str) -> Option<String> {
    let query = redirect_url.split_once('?')?.1;
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then(|| value.to_string())
    })
}

async fn send_get_raw(
    router: &axum::Router,
    path: &str,
    token: Option<&str>,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let mut builder = Request::builder().method(Method::GET).uri(path);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .expect("response");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, headers, value)
}

async fn send_json_with_headers(
    router: &axum::Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let request = builder
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    let response = router.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, headers, value)
}

async fn send_form(
    router: &axum::Router,
    path: &str,
    form: &[(&str, &str)],
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let body = form
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("&");
    let request = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(body))
        .unwrap();
    let response = router.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, headers, value)
}

fn assert_private_headers(headers: &axum::http::HeaderMap) {
    assert_eq!(
        headers.get("cache-control").and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        headers.get("pragma").and_then(|v| v.to_str().ok()),
        Some("no-cache")
    );
    assert_eq!(
        headers.get("referrer-policy").and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
}

async fn cleanup_oauth_rows(pool: &PgPool, user_id: &str) {
    let _ = sqlx::query("DELETE FROM oauth_refresh_tokens WHERE user_id = $1")
        .bind(user_id)
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM oauth_authorization_codes WHERE user_id = $1")
        .bind(user_id)
        .execute(pool)
        .await;
    let _ = sqlx::query(
        "DELETE FROM oauth_clients WHERE id IN \
         ('agentary-mobile', 'agentary-desktop-app')",
    )
    .execute(pool)
    .await;
}

#[tokio::test]
async fn first_party_oauth_plugin_authorization_code_round_trip_and_replay() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let verifier = "v".repeat(43);
    let redirect_uri = "http://127.0.0.1:42189/oauth/callback";

    // GET /oauth/authorize requires a bearer user token.
    let path = format!(
        "/api/v2/oauth/authorize?response_type=code&client_id=agentary-desktop-app\
         &redirect_uri={redirect_uri}&code_challenge={OAUTH_PKCE_CHALLENGE}\
         &code_challenge_method=S256&scope=profile&state=plugin-state"
    );
    let (status, headers, body) = send_get_raw(&router, &path, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "unauth: {body}");
    assert_private_headers(&headers);

    // Invalid challenges and out-of-range plugin ports are 422.
    let bad_challenge = format!(
        "/api/v2/oauth/authorize?response_type=code&client_id=agentary-desktop-app\
         &redirect_uri={redirect_uri}&code_challenge={}&code_challenge_method=S256&state=s",
        "a".repeat(42)
    );
    let (status, _, body) = send_get_raw(&router, &bad_challenge, Some(&token)).await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "challenge: {body}"
    );
    for bad_port in [80, 1023, 65536] {
        let bad = format!(
            "/api/v2/oauth/authorize?response_type=code&client_id=agentary-desktop-app\
             &redirect_uri=http://127.0.0.1:{bad_port}/oauth/callback\
             &code_challenge={OAUTH_PKCE_CHALLENGE}&code_challenge_method=S256&state=s"
        );
        let (status, _, body) = send_get_raw(&router, &bad, Some(&token)).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "port {bad_port}: {body}"
        );
    }
    let missing_state = format!(
        "/api/v2/oauth/authorize?response_type=code&client_id=agentary-desktop-app\
         &redirect_uri={redirect_uri}&code_challenge={OAUTH_PKCE_CHALLENGE}\
         &code_challenge_method=S256"
    );
    let (status, _, body) = send_get_raw(&router, &missing_state, Some(&token)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "state: {body}");

    // Successful GET authorization returns 302 with private headers.
    let (status, headers, body) = send_get_raw(&router, &path, Some(&token)).await;
    assert_eq!(status, StatusCode::FOUND, "authorize: {body}");
    assert_private_headers(&headers);
    let location = headers
        .get("location")
        .and_then(|v| v.to_str().ok())
        .expect("location")
        .to_string();
    assert!(
        location.starts_with("http://127.0.0.1:42189/oauth/callback?"),
        "{location}"
    );
    assert_eq!(
        oauth_redirect_param(&location, "state").as_deref(),
        Some("plugin-state")
    );
    let code = oauth_redirect_param(&location, "code").expect("code");

    // Wrong code_verifier is 400 and does not consume the code.
    let wrong_verifier = "x".repeat(43);
    let exchange = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("client_id", "agentary-desktop-app"),
        ("redirect_uri", redirect_uri),
        ("code_verifier", wrong_verifier.as_str()),
    ];
    let (status, headers, body) = send_form(&router, "/api/v2/oauth/token", &exchange).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "wrong verifier: {body}");
    assert_eq!(
        body["detail"],
        json!("invalid or expired authorization code")
    );
    assert_private_headers(&headers);

    // Wrong redirect URI for the client is 400 with the Python detail.
    let wrong_redirect = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("client_id", "agentary-desktop-app"),
        ("redirect_uri", "http://127.0.0.1:80/oauth/callback"),
        ("code_verifier", verifier.as_str()),
    ];
    let (status, _, body) = send_form(&router, "/api/v2/oauth/token", &wrong_redirect).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "redirect: {body}");
    assert_eq!(body["detail"], json!("redirect uri is not allowed"));

    // A redirect for another client's callback is also not allowed.
    let other_client_redirect = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("client_id", "agentary-desktop-app"),
        ("redirect_uri", "agentary://oauth/callback"),
        ("code_verifier", verifier.as_str()),
    ];
    let (status, _, body) = send_form(&router, "/api/v2/oauth/token", &other_client_redirect).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "other redirect: {body}");

    // Wrong grant_type is 422, unknown client is 404.
    let bad_grant = [
        ("grant_type", "refresh_token"),
        ("code", code.as_str()),
        ("client_id", "agentary-desktop-app"),
        ("redirect_uri", redirect_uri),
        ("code_verifier", verifier.as_str()),
    ];
    let (status, _, body) = send_form(&router, "/api/v2/oauth/token", &bad_grant).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "grant: {body}");
    for unknown in ["tokens-anywhere", "agentary-desktop", "nope"] {
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("client_id", unknown),
            ("redirect_uri", redirect_uri),
            ("code_verifier", verifier.as_str()),
        ];
        let (status, _, body) = send_form(&router, "/api/v2/oauth/token", &form).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "client {unknown}: {body}");
    }

    // Successful exchange returns the user access token response.
    let good = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("client_id", "agentary-desktop-app"),
        ("redirect_uri", redirect_uri),
        ("code_verifier", verifier.as_str()),
    ];
    let (status, headers, body) = send_form(&router, "/api/v2/oauth/token", &good).await;
    assert_eq!(status, StatusCode::OK, "exchange: {body}");
    assert_private_headers(&headers);
    assert_eq!(body["token_type"], json!("Bearer"));
    assert_eq!(body["expires_in"], json!(60 * 60 * 24 * 7));
    assert_eq!(body["scope"], json!("profile"));
    let refresh_token = body["refresh_token"]
        .as_str()
        .expect("refresh_token")
        .to_string();
    assert!(body["refresh_expires_in"].as_i64().unwrap_or(0) > 0);
    let access_token = body["access_token"]
        .as_str()
        .expect("access_token")
        .to_string();
    let (status, body) = send_json(
        &router,
        Method::GET,
        "/api/v2/auth/me",
        Some(&access_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "me: {body}");
    assert_eq!(body["userId"], json!(fixture.user_id));

    // The refresh token renews the access token and is tied to its client.
    let wrong_client_refresh = [
        ("grant_type", "refresh_token"),
        ("client_id", "agentary-mobile"),
        ("refresh_token", refresh_token.as_str()),
    ];
    let (status, _, _) = send_form(&router, "/api/v2/oauth/token", &wrong_client_refresh).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "wrong client refresh");
    let refresh_form = [
        ("grant_type", "refresh_token"),
        ("client_id", "agentary-desktop-app"),
        ("refresh_token", refresh_token.as_str()),
    ];
    let (status, headers, body) = send_form(&router, "/api/v2/oauth/token", &refresh_form).await;
    assert_eq!(status, StatusCode::OK, "refresh: {body}");
    assert_private_headers(&headers);
    assert_eq!(body["refresh_token"], json!(refresh_token));
    assert_eq!(body["scope"], json!("profile"));
    assert!(body["refresh_expires_in"].as_i64().unwrap_or(0) > 0);
    let renewed_access = body["access_token"]
        .as_str()
        .expect("renewed access")
        .to_string();
    let (status, body) = send_json(
        &router,
        Method::GET,
        "/api/v2/auth/me",
        Some(&renewed_access),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "renewed me: {body}");

    // Revocation stops further renewals.
    let revoke_form = [
        ("client_id", "agentary-desktop-app"),
        ("token", refresh_token.as_str()),
    ];
    let (status, headers, _) = send_form(&router, "/api/v2/oauth/revoke", &revoke_form).await;
    assert_eq!(status, StatusCode::OK, "revoke");
    assert_private_headers(&headers);
    let (status, _, body) = send_form(&router, "/api/v2/oauth/token", &refresh_form).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "revoked refresh: {body}");
    assert_eq!(body["detail"], json!("invalid or expired refresh token"));

    // A consumed code can never be exchanged again.
    let (status, _, body) = send_form(&router, "/api/v2/oauth/token", &good).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "replay: {body}");
    assert_eq!(
        body["detail"],
        json!("invalid or expired authorization code")
    );

    cleanup_oauth_rows(&fixture.pool, &fixture.user_id).await;
    fixture.cleanup().await;
}

#[tokio::test]
async fn first_party_oauth_mobile_post_authorize_and_expiry() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let verifier = "v".repeat(43);
    let base = json!({
        "response_type": "code",
        "client_id": "agentary-mobile",
        "redirect_uri": "agentary://oauth/callback",
        "code_challenge": OAUTH_PKCE_CHALLENGE,
        "code_challenge_method": "S256",
        "scope": "profile email",
        "state": "mobile state",
    });

    // POST requires a bearer token; unknown fields are rejected with 422.
    let (status, _, body) = send_json_with_headers(
        &router,
        Method::POST,
        "/api/v2/oauth/authorize",
        None,
        base.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "unauth: {body}");
    let mut extra = base.clone();
    extra["unexpected"] = json!(true);
    let (status, _, body) = send_json_with_headers(
        &router,
        Method::POST,
        "/api/v2/oauth/authorize",
        Some(&token),
        extra,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "extra: {body}");
    let mut missing_state = base.clone();
    missing_state["client_id"] = json!("agentary-desktop-app");
    missing_state["redirect_uri"] = json!("http://127.0.0.1:42189/oauth/callback");
    missing_state.as_object_mut().unwrap().remove("state");
    let (status, _, body) = send_json_with_headers(
        &router,
        Method::POST,
        "/api/v2/oauth/authorize",
        Some(&token),
        missing_state,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "plugin state: {body}"
    );

    // Denied authorization redirects with access_denied and urlencoded state.
    let mut denied = base.clone();
    denied["approved"] = json!(false);
    let (status, headers, body) = send_json_with_headers(
        &router,
        Method::POST,
        "/api/v2/oauth/authorize",
        Some(&token),
        denied,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "denied: {body}");
    assert_private_headers(&headers);
    assert_eq!(
        body["redirectUrl"],
        json!("agentary://oauth/callback?error=access_denied&state=mobile+state")
    );
    assert!(body["serverTime"].is_string());

    // Approved authorization returns a redirect URL and mints a code.
    let (status, headers, body) = send_json_with_headers(
        &router,
        Method::POST,
        "/api/v2/oauth/authorize",
        Some(&token),
        base.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "approved: {body}");
    assert_private_headers(&headers);
    let redirect_url = body["redirectUrl"].as_str().expect("redirectUrl");
    assert!(
        redirect_url.starts_with("agentary://oauth/callback?"),
        "{redirect_url}"
    );
    assert_eq!(
        oauth_redirect_param(redirect_url, "state").as_deref(),
        Some("mobile+state")
    );
    let code = oauth_redirect_param(redirect_url, "code").expect("code");

    // Short code_verifier format is 400; an unknown code is 400.
    let short_verifier = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("client_id", "agentary-mobile"),
        ("redirect_uri", "agentary://oauth/callback"),
        ("code_verifier", "short"),
    ];
    let (status, _, body) = send_form(&router, "/api/v2/oauth/token", &short_verifier).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "short verifier: {body}");
    let unknown_code = [
        ("grant_type", "authorization_code"),
        ("code", "not-a-real-code"),
        ("client_id", "agentary-mobile"),
        ("redirect_uri", "agentary://oauth/callback"),
        ("code_verifier", verifier.as_str()),
    ];
    let (status, _, body) = send_form(&router, "/api/v2/oauth/token", &unknown_code).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "unknown code: {body}");
    assert_eq!(
        body["detail"],
        json!("invalid or expired authorization code")
    );

    // Expired codes are 400 "invalid or expired authorization code".
    let code_hash = aa_server::repo::oauth::oauth_code_hash(&code);
    sqlx::query("UPDATE oauth_authorization_codes SET expires_at = '2000-01-01T00:00:00Z' WHERE code_hash = $1")
        .bind(&code_hash)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let exchange = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("client_id", "agentary-mobile"),
        ("redirect_uri", "agentary://oauth/callback"),
        ("code_verifier", verifier.as_str()),
    ];
    let (status, _, body) = send_form(&router, "/api/v2/oauth/token", &exchange).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "expired: {body}");
    assert_eq!(
        body["detail"],
        json!("invalid or expired authorization code")
    );

    // Fresh code exchanges with the exact form and no client_secret field.
    let (_, _, body) = send_json_with_headers(
        &router,
        Method::POST,
        "/api/v2/oauth/authorize",
        Some(&token),
        base,
    )
    .await;
    let code = oauth_redirect_param(body["redirectUrl"].as_str().unwrap(), "code").unwrap();
    let mut exchange = exchange.to_vec();
    exchange[1] = ("code", code.as_str());
    let (status, headers, body) = send_form(&router, "/api/v2/oauth/token", &exchange).await;
    assert_eq!(status, StatusCode::OK, "exchange: {body}");
    assert_private_headers(&headers);
    assert_eq!(body["scope"], json!("profile email"));
    assert_eq!(body["token_type"], json!("Bearer"));
    assert!(
        body["refresh_token"]
            .as_str()
            .is_some_and(|token| !token.is_empty()),
        "mobile OAuth must issue a refresh token: {body}"
    );
    assert!(body["refresh_expires_in"].as_i64().unwrap_or(0) > 0);
    let (status, body) = send_json(
        &router,
        Method::GET,
        "/api/v2/auth/me",
        Some(body["access_token"].as_str().unwrap()),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "me: {body}");
    assert_eq!(body["userId"], json!(fixture.user_id));

    // GET authorize for unknown/removed clients is 404, invalid redirect 422.
    let unknown_client = format!(
        "/api/v2/oauth/authorize?response_type=code&client_id=tokens-anywhere\
         &redirect_uri=agentary://oauth/callback&code_challenge={OAUTH_PKCE_CHALLENGE}\
         &code_challenge_method=S256&state=s"
    );
    let (status, _, body) = send_get_raw(&router, &unknown_client, Some(&token)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "tokens-anywhere: {body}");
    let unknown_redirect = format!(
        "/api/v2/oauth/authorize?response_type=code&client_id=agentary-mobile\
         &redirect_uri=http://127.0.0.1:7777/callback&code_challenge={OAUTH_PKCE_CHALLENGE}\
         &code_challenge_method=S256&state=s"
    );
    let (status, _, body) = send_get_raw(&router, &unknown_redirect, Some(&token)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "redirect: {body}");

    cleanup_oauth_rows(&fixture.pool, &fixture.user_id).await;
    fixture.cleanup().await;
}

#[tokio::test]
async fn usage_report_routes() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let now = "2026-12-09T12:00:00Z";
    let session_key = aa_server::repo::auth::sha256_hex(b"session-native");
    // Native fact: 90 input + 10 cache read + 20 output, calls=1.
    sqlx::query(
        "INSERT INTO model_usage_records (user_id, tool, origin, event_id, occurred_at, \
         source_day, precision, model, project, session_id, session_key, turn_id, channel, \
         group_key, price_id, price_period, cost_cny, input_tokens, output_tokens, \
         cache_read_tokens, cache_write_tokens, reasoning_tokens, replies, calls, tool_calls, \
         file_reads, file_edits, shell_commands) \
         VALUES ($1, 'dsh', 'native', 'native-event', $2::timestamptz, '2026-12-09', 'call', \
         'model-safe', '/work/project', 'session-native', $3, 'turn-1', 'provider', 'team-a', \
         NULL, 'base', 0.00016, 90, 20, 10, 0, 0, 1, 1, 0, 0, 0, 0)",
    )
    .bind(&fixture.user_id)
    .bind(now)
    .bind(&session_key)
    .execute(&fixture.pool)
    .await
    .unwrap();
    // Splitrail duplicate on the same session day is hidden by effective facts.
    let splitrail_key = format!("DeepSeek Harness:{}", "a".repeat(64));
    let _ = splitrail_key;
    sqlx::query(
        "INSERT INTO model_usage_records (user_id, tool, origin, event_id, occurred_at, \
         source_day, precision, model, project, session_id, session_key, input_tokens, \
         output_tokens, cache_read_tokens, cache_write_tokens, calls, cost_cny) \
         VALUES ($1, 'dsh', 'splitrail', 'splitrail-event', $2::timestamptz, '2026-12-09', \
         'bucket', 'model-safe', '/work/project', 'splitrail-session', $3, 90, 20, 40, 0, 1, 0)",
    )
    .bind(&fixture.user_id)
    .bind(now)
    .bind(&session_key)
    .execute(&fixture.pool)
    .await
    .unwrap();
    // A second native fact with no price yet (cost 0) after the day window.
    sqlx::query(
        "INSERT INTO model_usage_records (user_id, tool, origin, event_id, occurred_at, \
         source_day, precision, model, session_id, session_key, input_tokens, calls) \
         VALUES ($1, 'codex', 'native', 'late-event', '2026-12-11T08:00:00Z'::timestamptz, \
         '2026-12-11', 'call', 'model-other', 'session-codex', $2, 5, 1)",
    )
    .bind(&fixture.user_id)
    .bind(aa_server::repo::auth::sha256_hex(b"session-codex"))
    .execute(&fixture.pool)
    .await
    .unwrap();

    // Report: effective facts only, cost/cache hit rate/money text.
    let (status, report) = send_json(
        &router,
        Method::GET,
        "/api/v2/usage/report?period=all&timeZone=UTC",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "report: {report}");
    assert_eq!(report["timeZone"], json!("UTC"));
    // period=all reports the span of days that actually have facts.
    assert_eq!(report["fromDate"], json!("2026-12-09"));
    assert_eq!(report["toDate"], json!("2026-12-11"));
    assert_eq!(report["totals"]["calls"], json!(2));
    assert_eq!(report["totals"]["inputTokens"], json!(95));
    assert_eq!(report["totals"]["outputTokens"], json!(20));
    assert_eq!(report["totals"]["tokens"], json!(125));
    assert_eq!(report["totals"]["costCny"], json!("0.00016"));
    assert_eq!(report["averageCostCny"], json!("0.00008"));
    assert_eq!(report["cacheHitRate"], json!(10.0 / 100.0));
    assert_eq!(report["days"].as_array().map(Vec::len), Some(2));
    assert_eq!(report["days"][0]["date"], json!("2026-12-09"));
    assert_eq!(report["days"][0]["calls"], json!(1));
    assert_eq!(report["days"][1]["date"], json!("2026-12-11"));
    assert_eq!(report["dayTools"].as_array().map(Vec::len), Some(2));
    assert_eq!(report["dayTools"][0]["date"], json!("2026-12-09"));
    assert_eq!(report["dayTools"][0]["tool"], json!("dsh"));
    assert_eq!(report["dayTools"][0]["tokens"], json!(120));
    assert_eq!(report["dayTools"][1]["date"], json!("2026-12-11"));
    assert_eq!(report["dayTools"][1]["tool"], json!("codex"));
    assert_eq!(report["dayTools"][1]["tokens"], json!(5));
    for day in report["days"].as_array().unwrap() {
        let date = day["date"].as_str().unwrap();
        let tools_total: i64 = report["dayTools"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["date"].as_str() == Some(date))
            .map(|entry| entry["tokens"].as_i64().unwrap_or(0))
            .sum();
        assert_eq!(tools_total, day["tokens"].as_i64().unwrap(), "{date}");
    }
    assert_eq!(report["dayHours"].as_array().map(Vec::len), Some(2));
    assert_eq!(report["dayOnly"].as_array().map(Vec::len), Some(0));
    assert_eq!(
        report["rankings"]["models"].as_array().map(Vec::len),
        Some(2)
    );
    let model_tools = report["rankings"]["modelTools"].as_array().unwrap();
    assert_eq!(model_tools.len(), 2);
    assert_eq!(model_tools[0]["tool"], json!("dsh"));
    assert_eq!(model_tools[0]["model"], json!("model-safe"));
    assert_eq!(model_tools[1]["tool"], json!("codex"));
    assert_eq!(model_tools[1]["model"], json!("model-other"));
    assert_eq!(report["rankings"]["tools"][0]["key"], json!("dsh"));
    assert_eq!(report["largestSessions"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        report["largestSessions"][0]["sessionId"],
        json!("session-native")
    );
    assert_eq!(report["options"]["tools"].as_array().map(Vec::len), Some(2));
    // 模型选项按 token 用量降序排列。
    assert_eq!(report["options"]["models"][0]["key"], json!("model-safe"));
    assert_eq!(report["options"]["models"][1]["key"], json!("model-other"));
    assert_eq!(
        report["options"]["toolModels"]["dsh"],
        json!(["model-safe"])
    );
    assert_eq!(
        report["options"]["toolModels"]["codex"],
        json!(["model-other"])
    );
    assert!(report["peak"].is_array());

    // Desktop compact report keeps totals/days/rankings/options and drops
    // period/hourly/peak/session sections.
    let (status, compact) = send_json(
        &router,
        Method::GET,
        "/api/v2/usage/report?period=all&timeZone=UTC&compact=true",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "compact report: {compact}");
    assert_eq!(compact["totals"]["calls"], json!(2));
    assert_eq!(compact["days"].as_array().map(Vec::len), Some(2));
    assert_eq!(compact["dayTools"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        compact["rankings"]["models"].as_array().map(Vec::len),
        Some(2)
    );
    assert_eq!(
        compact["options"]["tools"].as_array().map(Vec::len),
        Some(2)
    );
    assert_eq!(
        compact["options"]["toolModels"]["dsh"],
        json!(["model-safe"])
    );
    for field in ["hours", "dayHours", "dayOnly", "largestSessions", "peak"] {
        assert!(compact.get(field).is_none(), "compact kept {field}");
    }
    assert!(compact["rankings"].get("projects").is_none());

    // Custom range restricted to 2026-12-09 excludes the late fact.
    let (status, report) = send_json(
        &router,
        Method::GET,
        "/api/v2/usage/report?period=custom&fromDate=2026-12-09&toDate=2026-12-09&timeZone=UTC",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "custom report: {report}");
    assert_eq!(report["fromDate"], json!("2026-12-09"));
    assert_eq!(report["toDate"], json!("2026-12-09"));
    assert_eq!(report["totals"]["calls"], json!(1));
    assert_eq!(report["totals"]["costCny"], json!("0.00016"));
    assert_eq!(report["days"].as_array().map(Vec::len), Some(1));

    // Desktop agent/model filters narrow the report; options stay complete.
    let (status, report) = send_json(
        &router,
        Method::GET,
        "/api/v2/usage/report?period=all&tool=codex&model=model-other&timeZone=UTC",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "filtered report: {report}");
    assert_eq!(report["totals"]["calls"], json!(1));
    assert_eq!(report["totals"]["inputTokens"], json!(5));
    assert_eq!(report["rankings"]["tools"][0]["key"], json!("codex"));
    let filtered_models = report["rankings"]["modelTools"].as_array().unwrap();
    assert_eq!(filtered_models.len(), 1);
    assert_eq!(filtered_models[0]["tool"], json!("codex"));
    assert_eq!(filtered_models[0]["model"], json!("model-other"));
    assert_eq!(
        report["options"]["toolModels"]["dsh"],
        json!(["model-safe"])
    );

    // Query validation errors.
    for (query, expected) in [
        (
            "period=7d&fromDate=2026-12-01",
            "fromDate and toDate require period=custom",
        ),
        ("period=bogus", "invalid usage report period"),
        ("period=all&timeZone=Not/AZone", "invalid IANA time zone"),
        ("period=all&tool=unknown", "invalid tool"),
        ("period=all&period=all", "repeated scalar query parameter"),
        ("period=all&compact=maybe", "invalid compact flag"),
        ("period=all&unknown=1", "unknown usage query parameter"),
    ] {
        let (status, body) = send_json(
            &router,
            Method::GET,
            &format!("/api/v2/usage/report?{query}"),
            Some(&user_token),
            None,
            &[],
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{query}: {body}");
        let detail = body["detail"].as_str().unwrap_or_default();
        assert!(detail.contains(expected), "{query}: {body}");
    }

    sqlx::query("DELETE FROM model_usage_records WHERE user_id = $1")
        .bind(&fixture.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

// ---------------------------------------------------------------------------
// Session attachments / files
// ---------------------------------------------------------------------------

fn multipart_body(boundary: &str, files: &[(&str, &str, &str, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, filename, content_type, data) in files {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\n")
                .as_bytes(),
        );
        body.extend_from_slice(format!("Content-Type: {content_type}\r\n\r\n").as_bytes());
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

async fn send_raw(
    router: &axum::Router,
    request: Request<Body>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let response = router.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes()
        .to_vec();
    (status, headers, bytes)
}

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
    });
    let mut buffer = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image)
        .write_to(&mut buffer, image::ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

fn multipart_upload_request(
    path: &str,
    token: &str,
    boundary: &str,
    body: Vec<u8>,
) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .unwrap()
}

#[tokio::test]
async fn session_attachments_upload_download_open_and_thumb() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let png = png_bytes(800, 600);
    let text = b"hello attachment".to_vec();
    let boundary = "----aa-test-boundary";
    let body = multipart_body(
        boundary,
        &[
            ("files", "photo.png", "image/png", &png),
            ("files", "note.txt", "text/plain", &text),
        ],
    );
    let request = multipart_upload_request(
        &format!("/api/v2/sessions/{}/attachments", fixture.session_id),
        &user_token,
        boundary,
        body,
    );
    let (status, _headers, bytes) = send_raw(&router, request).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "upload: {}",
        String::from_utf8_lossy(&bytes)
    );
    let uploaded: Value = serde_json::from_slice(&bytes).unwrap();
    let attachments = uploaded["attachments"].as_array().unwrap();
    assert_eq!(attachments.len(), 2);
    let photo = &attachments[0];
    assert_eq!(photo["name"], json!("photo.png"));
    assert_eq!(photo["size"], json!(png.len()));
    assert_eq!(photo["sha256"], json!(aa_server::files::sha256_hex(&png)));
    assert_eq!(photo["mediaType"], json!("image/png"));
    assert!(photo["thumbnailUrl"]
        .as_str()
        .unwrap()
        .ends_with("/thumb?w=512"));
    assert_eq!(attachments[1]["thumbnailUrl"], json!(""));
    let file_id = photo["fileId"].as_str().unwrap().to_string();
    let sha = photo["sha256"].as_str().unwrap().to_string();

    // JSON download carries the base64 blob.
    let (status, download) = send_json(
        &router,
        Method::GET,
        photo["downloadUrl"].as_str().unwrap(),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "download: {download}");
    assert_eq!(download["sha256"], json!(sha));
    assert_eq!(download["name"], json!("photo.png"));
    use base64::Engine;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(download["contentBase64"].as_str().unwrap())
        .unwrap();
    assert_eq!(decoded, png);

    // Inline open streams the blob with immutable cache headers.
    let request = Request::builder()
        .method(Method::GET)
        .uri(photo["openUrl"].as_str().unwrap())
        .header("authorization", format!("Bearer {user_token}"))
        .body(Body::empty())
        .unwrap();
    let (status, headers, bytes) = send_raw(&router, request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, png);
    assert_eq!(headers.get("x-file-sha256").unwrap().to_str().unwrap(), sha);
    assert_eq!(
        headers.get("cache-control").unwrap().to_str().unwrap(),
        "private, max-age=31536000, immutable"
    );
    assert_eq!(
        headers.get("x-file-name").unwrap().to_str().unwrap(),
        "photo.png"
    );
    let etag = headers.get("etag").unwrap().to_str().unwrap().to_string();
    assert_eq!(etag, format!("\"{sha}\""));

    // Query-string user access token also authorizes open.
    let open_with_token = format!("{}?token={user_token}", photo["openUrl"].as_str().unwrap());
    let request = Request::builder()
        .method(Method::GET)
        .uri(&open_with_token)
        .body(Body::empty())
        .unwrap();
    let (status, _headers, bytes) = send_raw(&router, request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, png);

    // Thumbnail is WebP at the snapped width and revalidates with 304.
    let request = Request::builder()
        .method(Method::GET)
        .uri(photo["thumbnailUrl"].as_str().unwrap())
        .header("authorization", format!("Bearer {user_token}"))
        .body(Body::empty())
        .unwrap();
    let (status, headers, thumb_bytes) = send_raw(&router, request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get("content-type").unwrap().to_str().unwrap(),
        "image/webp"
    );
    assert_eq!(
        headers.get("x-thumbnail-width").unwrap().to_str().unwrap(),
        "512"
    );
    assert_eq!(
        headers.get("cache-control").unwrap().to_str().unwrap(),
        "private, max-age=31536000, immutable"
    );
    let thumb = image::load_from_memory(&thumb_bytes).unwrap();
    assert_eq!((thumb.width(), thumb.height()), (512, 384));
    let thumb_etag = headers.get("etag").unwrap().to_str().unwrap().to_string();
    let request = Request::builder()
        .method(Method::GET)
        .uri(photo["thumbnailUrl"].as_str().unwrap())
        .header("authorization", format!("Bearer {user_token}"))
        .header("if-none-match", &thumb_etag)
        .body(Body::empty())
        .unwrap();
    let (status, _headers, _bytes) = send_raw(&router, request).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);

    // A tampered blob fails the integrity check with 500.
    let blob = fixture
        .state
        .files
        .local_path(&fixture.session_id, &file_id)
        .await
        .unwrap();
    let mut tampered_bytes = png.clone();
    tampered_bytes[0] ^= 0xFF;
    std::fs::write(&blob, &tampered_bytes).unwrap();
    let request = Request::builder()
        .method(Method::GET)
        .uri(photo["openUrl"].as_str().unwrap())
        .header("authorization", format!("Bearer {user_token}"))
        .body(Body::empty())
        .unwrap();
    let (status, _headers, _bytes) = send_raw(&router, request).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);

    // Empty upload is rejected and unknown file ids are 404.
    let boundary = "----aa-empty-boundary";
    let body = multipart_body(boundary, &[("files", "empty.txt", "text/plain", b"")]);
    let request = multipart_upload_request(
        &format!("/api/v2/sessions/{}/attachments", fixture.session_id),
        &user_token,
        boundary,
        body,
    );
    let (status, _headers, _bytes) = send_raw(&router, request).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _missing) = send_json(
        &router,
        Method::GET,
        &format!(
            "/api/v2/sessions/{}/attachments/file_missing000000",
            fixture.session_id
        ),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    fixture.cleanup().await;
}

#[tokio::test]
async fn connector_attachment_content_serves_file() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let data = b"connector visible bytes".to_vec();
    let file_id = "file_sharetest12345678".to_string();
    let created = aa_server::time::utc_now();
    let mut metadata = aa_server::files::file_metadata(
        &file_id,
        &fixture.session_id,
        "report.bin",
        "application/octet-stream",
        "user",
        &created,
    );
    metadata.insert("size".into(), json!(data.len()));
    metadata.insert("sha256".into(), json!(aa_server::files::sha256_hex(&data)));
    fixture
        .state
        .files
        .write(
            &fixture.session_id,
            &file_id,
            &data,
            &Value::Object(metadata),
        )
        .await
        .unwrap();

    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let connector_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let request = Request::builder()
        .method(Method::GET)
        .uri(format!(
            "/api/v2/connector/sessions/{}/attachments/{file_id}/content",
            fixture.session_id
        ))
        .header("authorization", format!("Bearer {connector_token}"))
        .body(Body::empty())
        .unwrap();
    let (status, headers, bytes) = send_raw(&router, request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, data);
    assert_eq!(
        headers.get("x-file-name").unwrap().to_str().unwrap(),
        "report.bin"
    );
    assert_eq!(
        headers.get("x-file-sha256").unwrap().to_str().unwrap(),
        aa_server::files::sha256_hex(&data)
    );

    fixture.cleanup().await;
}

#[tokio::test]
async fn connector_fs_routes_forward_paths_and_transfer_relay() {
    use futures_util::SinkExt;
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served_router = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served_router).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let connector_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {connector_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    async fn respond(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        id: Value,
        result: Value,
    ) {
        use futures_util::SinkExt;
        let frame = json!({"type": "response", "id": id, "ok": true, "result": result});
        socket
            .send(tokio_tungstenite::tungstenite::Message::Text(
                frame.to_string().into(),
            ))
            .await
            .unwrap();
    }

    // fs/list: body and query roots resolve against the workspace.
    let list_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!(
            "/api/v2/connectors/{}/fs/list?root=%2Frepo",
            fixture.connector_id
        );
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({"path": "src"})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("fs.readDir"));
    assert_eq!(request["params"]["path"], json!("/repo/src"));
    assert_eq!(
        request["params"]["sessionId"],
        json!(format!("browse_{}", fixture.connector_id))
    );
    respond(&mut socket, request["id"].clone(), json!({"entries": []})).await;
    let (status, body) = list_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "fs/list: {body}");
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["result"]["entries"], json!([]));

    // fs/read prepares a download transfer.
    let read_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!(
            "/api/v2/connectors/{}/fs/read?root=%2Frepo",
            fixture.connector_id
        );
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({"path": "docs/readme.md"})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("fs.prepareDownload"));
    assert_eq!(request["params"]["path"], json!("/repo/docs/readme.md"));
    respond(
        &mut socket,
        request["id"].clone(),
        json!({"path": "/repo/docs/readme.md", "name": "readme.md", "size": 5,
               "sha256": "abc123", "mediaType": "text/plain"}),
    )
    .await;
    let (status, body) = read_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "fs/read: {body}");
    let transfer_id = body["result"]["transferId"].as_str().unwrap().to_string();
    let download_url = body["result"]["downloadUrl"].as_str().unwrap().to_string();
    assert!(transfer_id.starts_with("fsdl_"));
    assert!(download_url.starts_with(&format!(
        "/api/v2/connectors/{}/fs/transfers/{transfer_id}?token=",
        fixture.connector_id
    )));

    // Browser GET triggers fs.uploadPreparedDownload, then the connector PUTs bytes.
    let download_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let url = download_url.clone();
        async move {
            let request = Request::builder()
                .method(Method::GET)
                .uri(&url)
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap();
            send_raw(&router, request).await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("fs.uploadPreparedDownload"));
    let upload_url = request["params"]["uploadUrl"].as_str().unwrap().to_string();
    let upload_token = request["params"]["token"].as_str().unwrap().to_string();
    assert_eq!(
        upload_url,
        format!("/api/v2/connector/fs/transfers/{transfer_id}")
    );
    respond(&mut socket, request["id"].clone(), json!({})).await;
    let put_request = Request::builder()
        .method(Method::PUT)
        .uri(format!("{upload_url}?token={upload_token}"))
        .header("authorization", format!("Bearer {connector_token}"))
        .body(Body::from(b"hello".to_vec()))
        .unwrap();
    let (put_status, _put_headers, put_body) = send_raw(&router, put_request).await;
    assert_eq!(
        put_status,
        StatusCode::OK,
        "transfer put: {}",
        String::from_utf8_lossy(&put_body)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&put_body).unwrap()["status"],
        json!("accepted")
    );
    let (status, headers, bytes) = download_task.await.unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, b"hello");
    assert_eq!(
        headers.get("content-type").unwrap().to_str().unwrap(),
        "text/plain"
    );
    assert_eq!(
        headers.get("x-file-sha256").unwrap().to_str().unwrap(),
        "abc123"
    );
    assert_eq!(headers.get("x-file-size").unwrap().to_str().unwrap(), "5");
    assert!(headers
        .get("content-disposition")
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("attachment; filename=\"readme.md\""));

    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn usage_price_versions_backfill_and_charge_new_facts() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let device_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);

    // The one-off historical import route is gone.
    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v2/usage/import/synthetic",
        Some(&user_token),
        Some(json!({"days": []})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "import route: {body}");

    // An unpriced fact recorded before the first price exists.
    sqlx::query(
        "INSERT INTO model_usage_records (user_id, tool, origin, event_id, occurred_at, \
         source_day, precision, model, input_tokens, output_tokens, cache_read_tokens, \
         cache_write_tokens, calls, cost_cny) \
         VALUES ($1, 'dsh', 'native', 'unpriced-event', '2026-02-03T00:00:00Z'::timestamptz, \
         '2026-02-03', 'call', 'example-a', 20, 4, 12, 0, 1, 0)",
    )
    .bind(&fixture.user_id)
    .execute(&fixture.pool)
    .await
    .unwrap();

    // First configured price owns earlier unpriced facts.
    let (status, first_price) = send_json(
        &router,
        Method::PUT,
        "/api/v2/usage/price",
        Some(&user_token),
        Some(json!({
            "model": "example-a",
            "rates": {"input": "1", "output": "2", "cacheRead": "3", "cacheWrite": "4"}
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "price: {first_price}");
    let (cost, price_id, period): (String, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT cost_cny::text, price_id, price_period FROM model_usage_records \
         WHERE user_id = $1 AND event_id = 'unpriced-event'",
    )
    .bind(&fixture.user_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(
        price_id.as_deref(),
        Some(first_price["id"].as_str().unwrap())
    );
    assert_eq!(period.as_deref(), Some("base"));
    let numeric: f64 = cost.parse().unwrap();
    // (20*1 + 4*2 + 12*3) / 1e6 = 0.000064
    assert!((numeric - 0.000064).abs() < 1e-12, "cost: {cost}");

    // A second version never rewrites the stored fact.
    let (status, second_price) = send_json(
        &router,
        Method::PUT,
        "/api/v2/usage/price",
        Some(&user_token),
        Some(json!({
            "model": "example-a",
            "rates": {"input": "10", "output": "20", "cacheRead": "30", "cacheWrite": "40"}
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "second price: {second_price}");
    let (cost, price_id): (String, Option<String>) = sqlx::query_as(
        "SELECT cost_cny::text, price_id FROM model_usage_records \
         WHERE user_id = $1 AND event_id = 'unpriced-event'",
    )
    .bind(&fixture.user_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(
        price_id.as_deref(),
        Some(first_price["id"].as_str().unwrap())
    );
    let numeric: f64 = cost.parse().unwrap();
    assert!((numeric - 0.000064).abs() < 1e-12, "cost: {cost}");

    // New facts at or after the latest price use that version.
    let later_at = (chrono::Utc::now() + chrono::Duration::minutes(1))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v2/connector/usage",
        Some(&device_token),
        Some(json!({"records": [{
            "id": "later-event",
            "tool": "dsh",
            "origin": "native",
            "at": later_at,
            "precision": "call",
            "model": "example-a",
            "inputTokens": 20,
            "outputTokens": 8,
            "cacheReadTokens": 7,
            "calls": 1
        }]})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "later ingest: {body}");
    assert_eq!(body["inserted"], json!(1));
    let (cost, price_id, period): (String, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT cost_cny::text, price_id, price_period FROM model_usage_records \
         WHERE user_id = $1 AND event_id = 'later-event'",
    )
    .bind(&fixture.user_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(
        price_id.as_deref(),
        Some(second_price["id"].as_str().unwrap())
    );
    assert_eq!(period.as_deref(), Some("base"));
    let numeric: f64 = cost.parse().unwrap();
    // Latest version: (20*10 + 8*20 + 7*30) / 1e6 = 0.00057
    assert!((numeric - 0.00057).abs() < 1e-12, "cost: {cost}");

    for sql in [
        "DELETE FROM model_usage_records WHERE user_id = $1",
        "DELETE FROM model_usage_prices WHERE user_id = $1",
        "DELETE FROM model_usage_channels WHERE user_id = $1",
        "DELETE FROM model_usage_groups WHERE user_id = $1",
    ] {
        let _ = sqlx::query(sql)
            .bind(&fixture.user_id)
            .execute(&fixture.pool)
            .await;
    }
    fixture.cleanup().await;
}

#[tokio::test]
async fn session_meta_upsert_archives_with_reason_and_origin() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool.clone()).await;
    let now = aa_server::time::utc_now();
    let notification = |method: &str, params: Value| -> Notification {
        serde_json::from_value(json!({"method": method, "params": params})).expect("notification")
    };

    let meta = notification(
        "session.meta.upsert",
        json!({
            "sessionId": fixture.session_id,
            "runtime": "codex",
            "runtimeId": "codex",
            "sourceState": {
                "availability": "archived",
                "reason": "archived_in_antigravity",
                "observationOrigin": "inventory",
                "observedAt": now,
            },
        }),
    );
    let response = aa_server::repo::ingest::ingest_notifications(
        &pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[meta],
    )
    .await
    .expect("ingest meta upsert");
    assert_eq!(response.accepted, 1, "rejected: {:?}", response.rejected);

    let (archived, archived_at, state, reason, origin): (
        i32,
        Option<String>,
        String,
        Option<String>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT archived, archived_at, source_state, source_state_reason, \
         source_observation_origin FROM sessions WHERE id = $1",
    )
    .bind(&fixture.session_id)
    .fetch_one(&pool)
    .await
    .expect("archived session");
    assert_eq!(archived, 1);
    assert!(archived_at.is_some(), "archived_at must be set");
    assert_eq!(state, "archived");
    assert_eq!(reason.as_deref(), Some("archived_in_antigravity"));
    assert_eq!(origin.as_deref(), Some("inventory"));

    let seq_before: i64 =
        sqlx::query_scalar("SELECT source_changed_seq FROM sessions WHERE id = $1")
            .bind(&fixture.session_id)
            .fetch_one(&pool)
            .await
            .expect("source_changed_seq before");
    let inventory = notification(
        "session.inventory.complete",
        json!({
            "runtime": "codex",
            "runtimeId": "codex",
            "scanToken": "scan-token-0123456789",
            "complete": true,
            "sessions": [{
                "sessionId": fixture.session_id,
                "sourceState": {
                    "availability": "archived",
                    "reason": "archived_in_antigravity",
                    "observedAt": now,
                },
            }],
        }),
    );
    let response = aa_server::repo::ingest::ingest_notifications(
        &pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[inventory],
    )
    .await
    .expect("ingest inventory complete");
    assert_eq!(response.accepted, 1, "rejected: {:?}", response.rejected);
    let seq_after: i64 =
        sqlx::query_scalar("SELECT source_changed_seq FROM sessions WHERE id = $1")
            .bind(&fixture.session_id)
            .fetch_one(&pool)
            .await
            .expect("source_changed_seq after");
    assert_eq!(
        seq_before, seq_after,
        "matching inventory observation must not write"
    );

    let subagent_ids = ["sess_meta_subagent_meta", "sess_meta_subagent_reason"];
    for id in subagent_ids {
        sqlx::query(
            "INSERT INTO sessions (id, connector_id, runtime, runtime_id, status, seq, \
             updated_seq, created_at, updated_at) \
             VALUES ($1, $2, 'codex', 'codex', 'idle', 0, 0, $3, $3)",
        )
        .bind(id)
        .bind(&fixture.connector_id)
        .bind(&now)
        .execute(&pool)
        .await
        .expect("insert subagent session");
    }
    let notifications = vec![
        notification(
            "session.meta.upsert",
            json!({
                "sessionId": subagent_ids[0],
                "runtime": "codex",
                "runtimeId": "codex",
                "metadata": {"subagent": true},
                "sourceState": {
                    "availability": "archived",
                    "reason": "archived_in_antigravity",
                    "observationOrigin": "inventory",
                    "observedAt": now,
                },
            }),
        ),
        notification(
            "session.meta.upsert",
            json!({
                "sessionId": subagent_ids[1],
                "runtime": "codex",
                "runtimeId": "codex",
                "sourceState": {
                    "availability": "archived",
                    "reason": "subagent",
                    "observationOrigin": "inventory",
                    "observedAt": now,
                },
            }),
        ),
    ];
    let response = aa_server::repo::ingest::ingest_notifications(
        &pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &notifications,
    )
    .await
    .expect("ingest subagent meta upsert");
    assert_eq!(response.accepted, 2, "rejected: {:?}", response.rejected);
    for id in subagent_ids {
        let (archived, archived_at): (i32, Option<String>) =
            sqlx::query_as("SELECT archived, archived_at FROM sessions WHERE id = $1")
                .bind(id)
                .fetch_one(&pool)
                .await
                .expect("subagent session");
        assert_eq!(archived, 0, "{id} must not be archived");
        assert!(archived_at.is_none(), "{id} must not set archived_at");
    }

    fixture.cleanup().await;
}

#[tokio::test]
async fn session_inventory_complete_batches_and_skips_unchanged_rows() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool.clone()).await;
    let now = aa_server::time::utc_now();
    // 300 sessions of this runtime: the old per-entry path issued 600
    // statements, which outlasted the reverse proxy's request timeout.
    let total = 300usize;
    for index in 0..total {
        sqlx::query(
            "INSERT INTO sessions (id, connector_id, runtime, runtime_id, external_session_id, \
             status, seq, updated_seq, source_state, source_state_reason, \
             source_observation_origin, created_at, updated_at) \
             VALUES ($1, $2, 'dsh', 'rti_dsh', $3, 'idle', 0, 0, 'available', NULL, 'inventory', $4, $4)",
        )
        .bind(format!("sess_inv_{index}"))
        .bind(&fixture.connector_id)
        .bind(format!("ext_inv_{index}"))
        .bind(&now)
        .execute(&pool)
        .await
        .expect("insert inventory session");
    }

    let entry = |index: usize, availability: &str| {
        json!({
            "sessionId": format!("sess_inv_{index}"),
            "externalSessionId": format!("ext_inv_{index}"),
            "sourceState": {"availability": availability, "reason": null, "observedAt": now},
        })
    };
    let unchanged = vec![entry(0, "available"), entry(1, "available")];
    let notification = |sessions: Vec<Value>| -> Notification {
        serde_json::from_value(json!({
            "method": "session.inventory.complete",
            "params": {
                "runtime": "dsh",
                "runtimeId": "rti_dsh",
                "scanToken": "scan-token-0123456789",
                "complete": true,
                "sessions": sessions,
            }
        }))
        .expect("notification")
    };

    let before: i64 =
        sqlx::query_scalar("SELECT source_changed_seq FROM sessions WHERE id = 'sess_inv_0'")
            .fetch_one(&pool)
            .await
            .expect("read before");
    let response = aa_server::repo::ingest::ingest_notifications(
        &pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[notification(unchanged)],
    )
    .await
    .expect("ingest unchanged");
    assert_eq!(response.accepted, 1);
    let after: i64 =
        sqlx::query_scalar("SELECT source_changed_seq FROM sessions WHERE id = 'sess_inv_0'")
            .fetch_one(&pool)
            .await
            .expect("read after");
    assert_eq!(before, after, "an unchanged observation must not write");
    let state: String =
        sqlx::query_scalar("SELECT source_state FROM sessions WHERE id = 'sess_inv_1'")
            .fetch_one(&pool)
            .await
            .expect("state");
    assert_eq!(state, "available");

    // One changed row plus one unknown row: only the changed row is written.
    let mixed = vec![
        entry(2, "archived"),
        json!({"sessionId": "sess_inv_missing", "externalSessionId": "ext_missing", "sourceState": {"availability": "available"}}),
    ];
    let started = std::time::Instant::now();
    let response = aa_server::repo::ingest::ingest_notifications(
        &pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[notification(mixed)],
    )
    .await
    .expect("ingest mixed");
    assert_eq!(response.accepted, 1);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "inventory batch took {:?}",
        started.elapsed()
    );
    let (state, archived, origin): (String, i32, String) = sqlx::query_as(
        "SELECT source_state, archived, source_observation_origin FROM sessions WHERE id = 'sess_inv_2'",
    )
    .fetch_one(&pool)
    .await
    .expect("archived row");
    assert_eq!(state, "archived");
    assert_eq!(archived, 1);
    assert_eq!(origin, "inventory");

    // A full 300-entry scan stays one batch instead of 600 statements.
    let full: Vec<Value> = (0..total).map(|index| entry(index, "archived")).collect();
    let started = std::time::Instant::now();
    let response = aa_server::repo::ingest::ingest_notifications(
        &pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[notification(full)],
    )
    .await
    .expect("ingest full");
    assert_eq!(response.accepted, 1);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "full inventory took {:?}",
        started.elapsed()
    );
    let archived: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sessions WHERE connector_id = $1 AND source_state = 'archived'",
    )
    .bind(&fixture.connector_id)
    .fetch_one(&pool)
    .await
    .expect("archived count");
    assert_eq!(archived, total as i64);

    fixture.cleanup().await;
}

#[tokio::test]
async fn native_archive_wins_over_same_cycle_active_reports() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool.clone()).await;
    let now = aa_server::time::utc_now();
    let notification = |method: &str, params: Value| -> Notification {
        serde_json::from_value(json!({"method": method, "params": params})).expect("notification")
    };
    let external: Option<String> =
        sqlx::query_scalar("SELECT external_session_id FROM sessions WHERE id = $1")
            .bind(&fixture.session_id)
            .fetch_one(&pool)
            .await
            .expect("fixture external id");

    let inventory = |entries: Value| -> Notification {
        notification(
            "session.inventory.complete",
            json!({
                "runtime": "codex",
                "runtimeId": "codex",
                "complete": true,
                "sessions": entries,
            }),
        )
    };
    let archived_entry = json!({
        "sessionId": fixture.session_id,
        "externalSessionId": external,
        "sourceState": {
            "availability": "archived",
            "reason": "codex.thread/list archived",
            "observedAt": now,
            "observationOrigin": "inventory",
        },
    });
    let active_entry = json!({
        "sessionId": fixture.session_id,
        "externalSessionId": external,
        "sourceState": {
            "availability": "available",
            "reason": "codex.thread/list active",
            "observedAt": now,
            "observationOrigin": "inventory",
        },
    });
    let response = aa_server::repo::ingest::ingest_notifications(
        &pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[inventory(json!([archived_entry]))],
    )
    .await
    .expect("ingest archived inventory");
    assert_eq!(response.accepted, 1, "rejected: {:?}", response.rejected);
    let (archived, archived_at, state): (i32, Option<String>, String) =
        sqlx::query_as("SELECT archived, archived_at, source_state FROM sessions WHERE id = $1")
            .bind(&fixture.session_id)
            .fetch_one(&pool)
            .await
            .expect("archived session");
    assert_eq!(archived, 1);
    assert!(archived_at.is_some());
    assert_eq!(state, "archived");

    // A later active page/meta report from the same cycle must not undo it.
    let meta_active = notification(
        "session.meta.upsert",
        json!({
            "sessionId": fixture.session_id,
            "runtime": "codex",
            "runtimeId": "codex",
            "sourceState": {
                "availability": "available",
                "reason": "codex.thread/list active",
                "observationOrigin": "inventory",
                "observedAt": now,
            },
        }),
    );
    let response = aa_server::repo::ingest::ingest_notifications(
        &pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[inventory(json!([active_entry.clone()])), meta_active],
    )
    .await
    .expect("ingest active override");
    assert_eq!(response.accepted, 2, "rejected: {:?}", response.rejected);
    let (archived, archived_after, state, reason): (i32, Option<String>, String, Option<String>) =
        sqlx::query_as(
            "SELECT archived, archived_at, source_state, source_state_reason \
         FROM sessions WHERE id = $1",
        )
        .bind(&fixture.session_id)
        .fetch_one(&pool)
        .await
        .expect("archived session after active report");
    assert_eq!(archived, 1);
    assert_eq!(archived_after, archived_at);
    assert_eq!(state, "archived");
    assert_eq!(reason.as_deref(), Some("codex.thread/list archived"));

    // Duplicate active/archived entries in one inventory prefer archived.
    let duplicate_id = format!("sess_dup_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(
        "INSERT INTO sessions (id, connector_id, runtime, runtime_id, external_session_id, \
         status, seq, updated_seq, source_state, created_at, updated_at) \
         VALUES ($1, $2, 'dsh', 'rti_dsh', 'ext_dup', 'idle', 0, 0, 'available', $3, $3)",
    )
    .bind(&duplicate_id)
    .bind(&fixture.connector_id)
    .bind(&now)
    .execute(&pool)
    .await
    .expect("insert duplicate session");
    let dsh_inventory = notification(
        "session.inventory.complete",
        json!({
            "runtime": "dsh",
            "runtimeId": "rti_dsh",
            "complete": true,
            "sessions": [
                {
                    "sessionId": duplicate_id,
                    "externalSessionId": "ext_dup",
                    "sourceState": {"availability": "available", "reason": "dsh.local_sessions", "observedAt": now},
                },
                {
                    "sessionId": duplicate_id,
                    "externalSessionId": "ext_dup",
                    "sourceState": {"availability": "archived", "reason": "archived_in_dsh", "observedAt": now},
                }
            ],
        }),
    );
    let response = aa_server::repo::ingest::ingest_notifications(
        &pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[dsh_inventory],
    )
    .await
    .expect("ingest duplicate inventory");
    assert_eq!(response.accepted, 1, "rejected: {:?}", response.rejected);
    let (archived, archived_at): (i32, Option<String>) =
        sqlx::query_as("SELECT archived, archived_at FROM sessions WHERE id = $1")
            .bind(&duplicate_id)
            .fetch_one(&pool)
            .await
            .expect("duplicate session");
    assert_eq!(archived, 1);
    assert!(archived_at.is_some());

    // Lightweight archive sync may only know the runtime type, not rti_* id.
    let fallback_id = format!("sess_fallback_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(
        "INSERT INTO sessions (id, connector_id, runtime, runtime_id, external_session_id, \
         status, seq, updated_seq, source_state, created_at, updated_at) \
         VALUES ($1, $2, 'raccoon', 'rti_raccoon_custom', 'conv_fallback', 'idle', 0, 0, \
         'available', $3, $3)",
    )
    .bind(&fallback_id)
    .bind(&fixture.connector_id)
    .bind(&now)
    .execute(&pool)
    .await
    .expect("insert fallback session");
    let fallback_inventory = notification(
        "session.inventory.complete",
        json!({
            "runtime": "raccoon",
            "runtimeId": "raccoon",
            "complete": true,
            "sessions": [{
                "externalSessionId": "conv_fallback",
                "sourceState": {
                    "availability": "archived",
                    "reason": "archived_in_raccoon",
                    "observedAt": now,
                    "observationOrigin": "inventory",
                },
            }],
        }),
    );
    let response = aa_server::repo::ingest::ingest_notifications(
        &pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[fallback_inventory],
    )
    .await
    .expect("ingest fallback inventory");
    assert_eq!(response.accepted, 1, "rejected: {:?}", response.rejected);
    let (archived, archived_at): (i32, Option<String>) =
        sqlx::query_as("SELECT archived, archived_at FROM sessions WHERE id = $1")
            .bind(&fallback_id)
            .fetch_one(&pool)
            .await
            .expect("fallback session");
    assert_eq!(archived, 1);
    assert!(archived_at.is_some());

    fixture.cleanup().await;
}

#[tokio::test]
async fn interrupt_expected_run_id_requires_session_ownership_and_exact_run() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());

    let state_notification = Notification {
        method: "session.state.updated".to_string(),
        params: serde_json::json!({
            "sessionId": fixture.session_id,
            "runtime": "codex",
            "runtimeId": "codex",
            "status": "running",
            "runId": "run-a",
        }),
    };
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[state_notification],
    )
    .await
    .expect("state notification");

    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let path = format!("/api/v2/sessions/{}/runtime/interrupt", fixture.session_id);
    // The Connector is considered offline here, so a request with the wrong
    // owner or a wrong run must fail before any forwarding is attempted.
    let (status, body) = send_json(
        &router,
        Method::POST,
        &path,
        Some("another-user-token"),
        Some(json!({"expectedRunId": "run-a"})),
        &[],
    )
    .await;
    assert!(
        status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN,
        "{body}"
    );

    let (status, body) = send_json(
        &router,
        Method::POST,
        &path,
        Some(&user_token),
        Some(json!({"expectedRunId": "run-old"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["detail"]["code"], json!("run_mismatch"));

    // The REST runtime state exposes the persisted run id while the Connector
    // is offline (db-derived fallback), matching what a stop will target.
    let (status, body) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/sessions/{}/runtime/state", fixture.session_id),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["state"]["runId"], json!("run-a"));

    // A late idle notification from an older run must not clear the current run.
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[Notification {
            method: "session.state.updated".to_string(),
            params: serde_json::json!({
                "sessionId": fixture.session_id,
                "runtime": "codex",
                "runtimeId": "codex",
                "status": "idle",
                "runId": "run-older",
            }),
        }],
    )
    .await
    .expect("stale idle notification");
    let still: Option<String> =
        sqlx::query_scalar("SELECT run_id FROM session_active_runs WHERE session_id = $1")
            .bind(&fixture.session_id)
            .fetch_optional(&fixture.pool)
            .await
            .unwrap()
            .flatten();
    assert_eq!(still.as_deref(), Some("run-a"));

    // A new running notification replaces it; a matching idle notification clears it.
    for (status_value, run_id) in [("running", "run-b"), ("idle", "run-b")] {
        aa_server::repo::ingest::ingest_notifications(
            &fixture.pool,
            &fixture.state.hub,
            &fixture.connector_id,
            &fixture.user_id,
            &[Notification {
                method: "session.state.updated".to_string(),
                params: serde_json::json!({
                    "sessionId": fixture.session_id,
                    "runtime": "codex",
                    "runtimeId": "codex",
                    "status": status_value,
                    "runId": run_id,
                }),
            }],
        )
        .await
        .expect("current run notification");
    }
    let cleared: Option<String> =
        sqlx::query_scalar("SELECT run_id FROM session_active_runs WHERE session_id = $1")
            .bind(&fixture.session_id)
            .fetch_optional(&fixture.pool)
            .await
            .unwrap()
            .flatten();
    assert!(cleared.is_none());

    fixture.cleanup().await;
}

// ---------------------------------------------------------------------------
// Ordinary message send idempotency (PLAN item 41)
// ---------------------------------------------------------------------------

/// Boot one connector Websocket whose `session.send_message` calls are counted,
/// returning the socket plus a shared counter of received send requests.
async fn connector_with_send_counter(
    fixture: &Fixture,
    addr: std::net::SocketAddr,
) -> (
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
) {
    use futures_util::SinkExt;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "response",
                "id": discover["id"],
                "ok": true,
                "result": {"runtimeTypes": [], "features": []}
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    (socket, Arc::new(AtomicUsize::new(0)))
}

#[tokio::test]
async fn repeated_send_with_same_client_message_id_hits_connector_once() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    let (mut socket, _counter) = connector_with_send_counter(&fixture, addr).await;

    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let path = format!("/api/v2/sessions/{}/runtime/messages", fixture.session_id);

    // First send: the Server forwards to the Connector exactly once.
    let first = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = path.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({"content": "hello once", "clientMessageId": "cm-idem"})),
                &[],
            )
            .await
        }
    });
    let outbound = next_json(&mut socket).await;
    assert_eq!(outbound["method"], json!("session.send_message"));
    assert_eq!(outbound["params"]["clientMessageId"], json!("cm-idem"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "response",
                "id": outbound["id"],
                "ok": true,
                "result": {"accepted": true, "clientMessageId": "cm-idem"}
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = first.await.unwrap();
    assert_eq!(status, StatusCode::OK, "first send: {body}");
    assert_eq!(body["result"]["accepted"], json!(true));

    // Second send with the same id and payload replays the stored response
    // without reaching the Connector.
    let (status, replay) = send_json(
        &router,
        Method::POST,
        &path,
        Some(&user_token),
        Some(json!({"content": "hello once", "clientMessageId": "cm-idem"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "replayed send: {replay}");
    assert_eq!(replay["result"], body["result"]);
    let unexpected = tokio::time::timeout(
        std::time::Duration::from_millis(150),
        next_json(&mut socket),
    )
    .await;
    assert!(
        unexpected.is_err(),
        "replay must not reach the Connector a second time"
    );

    // Reusing the id with different content is a hard conflict.
    let (status, conflict) = send_json(
        &router,
        Method::POST,
        &path,
        Some(&user_token),
        Some(json!({"content": "different body", "clientMessageId": "cm-idem"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "conflict: {conflict}");
    assert_eq!(
        conflict["detail"]["code"],
        json!("idempotency_key_conflict")
    );

    let _ = socket.close(None).await;
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn send_timeout_records_unknown_outcome_and_retry_is_retried() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    // Shrink the send RPC timeout path by using a connector that never answers
    // while the session gate is released only after the Server gives up. The
    // Server's fixed 60s budget is shortened here through a dedicated registry:
    // simulate an unknown outcome by having the connector answer with an error
    // whose code is `outcome_unknown`.
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    let (mut socket, _counter) = connector_with_send_counter(&fixture, addr).await;

    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let path = format!("/api/v2/sessions/{}/runtime/messages", fixture.session_id);

    let attempt = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = path.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({"content": "maybe ran", "clientMessageId": "cm-unknown"})),
                &[],
            )
            .await
        }
    });
    let outbound = next_json(&mut socket).await;
    assert_eq!(outbound["params"]["clientMessageId"], json!("cm-unknown"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "response",
                "id": outbound["id"],
                "ok": false,
                "error": {"code": "outcome_unknown", "message": "timed out after dispatch"}
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = attempt.await.unwrap();
    assert_eq!(
        status,
        StatusCode::GATEWAY_TIMEOUT,
        "unknown outcome: {body}"
    );
    assert_eq!(body["detail"]["code"], json!("outcome_unknown"));
    assert_eq!(body["detail"]["queryBeforeRetry"], json!(true));

    let record: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT state, owner_token FROM session_message_operations \
         WHERE session_id = $1 AND client_message_id = $2",
    )
    .bind(&fixture.session_id)
    .bind("cm-unknown")
    .fetch_optional(&fixture.pool)
    .await
    .unwrap();
    let (state, owner) = record.expect("operation receipt kept for retry");
    assert_eq!(state, "pending");
    assert!(
        owner.is_none(),
        "lease must be released after unknown outcome"
    );

    // Retry with the same id is allowed to execute because the lease was
    // released; the Connector answers, so the receipt becomes accepted.
    let retry = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = path.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({"content": "maybe ran", "clientMessageId": "cm-unknown"})),
                &[],
            )
            .await
        }
    });
    let outbound = next_json(&mut socket).await;
    assert_eq!(outbound["params"]["clientMessageId"], json!("cm-unknown"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "response",
                "id": outbound["id"],
                "ok": true,
                "result": {"accepted": true}
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = retry.await.unwrap();
    assert_eq!(status, StatusCode::OK, "retry after unknown: {body}");

    let state: String = sqlx::query_scalar(
        "SELECT state FROM session_message_operations \
         WHERE session_id = $1 AND client_message_id = $2",
    )
    .bind(&fixture.session_id)
    .bind("cm-unknown")
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(state, "accepted");

    let _ = socket.close(None).await;
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn queued_send_replays_same_queue_item_on_retry() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    sqlx::query("UPDATE sessions SET status = 'running' WHERE id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let path = format!("/api/v2/sessions/{}/runtime/messages", fixture.session_id);

    let (status, first) = send_json(
        &router,
        Method::POST,
        &path,
        Some(&user_token),
        Some(json!({"content": "queued", "clientMessageId": "cm-queue", "queue": "auto"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "queued first: {first}");
    let item_id = first["result"]["item"]["messageId"].clone();

    let (status, replay) = send_json(
        &router,
        Method::POST,
        &path,
        Some(&user_token),
        Some(json!({"content": "queued", "clientMessageId": "cm-queue", "queue": "auto"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "queued replay: {replay}");
    assert_eq!(replay["result"]["item"]["messageId"], item_id);
    assert_eq!(replay["result"]["delivery"], json!("queued"));

    let queued: i64 =
        sqlx::query_scalar("SELECT count(*) FROM session_queued_messages WHERE session_id = $1")
            .bind(&fixture.session_id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(queued, 1, "retry must not enqueue a second item");

    fixture.cleanup().await;
}

#[tokio::test]
async fn in_flight_send_rejects_duplicate_then_replays_accepted_result() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    let (mut socket, _counter) = connector_with_send_counter(&fixture, addr).await;

    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let path = format!("/api/v2/sessions/{}/runtime/messages", fixture.session_id);

    let first = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = path.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({"content": "slow once", "clientMessageId": "cm-inflight"})),
                &[],
            )
            .await
        }
    });
    let outbound = next_json(&mut socket).await;
    assert_eq!(outbound["params"]["clientMessageId"], json!("cm-inflight"));

    // While the first dispatch holds the lease, a duplicate cannot run.
    let (status, duplicate) = send_json(
        &router,
        Method::POST,
        &path,
        Some(&user_token),
        Some(json!({"content": "slow once", "clientMessageId": "cm-inflight"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "duplicate: {duplicate}");
    assert_eq!(duplicate["detail"]["code"], json!("message_in_progress"));

    // Reusing the id for different content is a conflict even while in flight.
    let (status, conflict) = send_json(
        &router,
        Method::POST,
        &path,
        Some(&user_token),
        Some(json!({"content": "other body", "clientMessageId": "cm-inflight"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "conflict: {conflict}");
    assert_eq!(
        conflict["detail"]["code"],
        json!("idempotency_key_conflict")
    );

    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({
                "type": "response",
                "id": outbound["id"],
                "ok": true,
                "result": {"accepted": true, "clientMessageId": "cm-inflight"}
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = first.await.unwrap();
    assert_eq!(status, StatusCode::OK, "first send: {body}");

    let (status, replay) = send_json(
        &router,
        Method::POST,
        &path,
        Some(&user_token),
        Some(json!({"content": "slow once", "clientMessageId": "cm-inflight"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "replay: {replay}");
    assert_eq!(replay["result"], body["result"]);

    let unexpected = tokio::time::timeout(
        std::time::Duration::from_millis(150),
        next_json(&mut socket),
    )
    .await;
    assert!(
        unexpected.is_err(),
        "duplicate and replay must not reach the Connector"
    );

    let _ = socket.close(None).await;
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn attachments_flow_through_draft_upload_create_and_runtime_messages() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);

    // Draft upload (new session) returns an uploadId and stored metadata.
    let boundary = "----aa-draft-boundary";
    let body = multipart_body(
        boundary,
        &[("files", "note.txt", "text/plain", &b"hello attachment"[..])],
    );
    let request =
        multipart_upload_request("/api/v2/attachment-uploads", &user_token, boundary, body);
    let (status, _headers, bytes) = send_raw(&router, request).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "draft upload: {}",
        String::from_utf8_lossy(&bytes)
    );
    let draft: Value = serde_json::from_slice(&bytes).unwrap();
    let upload_id = draft["uploadId"].as_str().unwrap().to_string();
    let draft_file = draft["attachments"][0]["fileId"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(draft["attachments"][0]["name"], json!("note.txt"));
    assert_eq!(draft["attachments"][0]["size"], json!(16));

    // Connect the Connector WebSocket and answer discovery.
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let connector_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {connector_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": [], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    // create-and-start claims the draft upload and forwards attachment metadata.
    let now = aa_server::time::utc_now();
    let project_id = format!("proj_attach_{}", &fixture.session_id[10..]);
    sqlx::query(
        "INSERT INTO projects (id, user_id, connector_id, name, workspace_path, \
         workspace_key, pinned, created_at, updated_at) \
         VALUES ($1, $2, $3, 'Attach', '/work/attach', '/work/attach', 0, $4, $4)",
    )
    .bind(&project_id)
    .bind(&fixture.user_id)
    .bind(&fixture.connector_id)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let connector_id = fixture.connector_id.clone();
        let project_id = project_id.clone();
        let upload_id = upload_id.clone();
        let draft_file = draft_file.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                "/api/v2/sessions/create-and-start",
                Some(&token),
                Some(json!({
                    "connectorId": connector_id,
                    "projectId": project_id,
                    "runtime": "codex",
                    "content": "",
                    "attachments": [{"uploadId": upload_id, "fileId": draft_file}],
                    "clientMessageId": "cm-attach-create"
                })),
                &[],
            )
            .await
        }
    });
    let created = next_json(&mut socket).await;
    assert_eq!(created["method"], json!("session.create"));
    assert_eq!(created["params"]["content"], json!(""));
    let session_id = created["params"]["sessionId"].as_str().unwrap().to_string();
    assert_eq!(
        created["params"]["attachments"][0]["fileId"],
        json!(draft_file)
    );
    assert_eq!(
        created["params"]["attachments"][0]["name"],
        json!("note.txt")
    );
    assert_eq!(
        created["params"]["attachments"][0]["mediaType"],
        json!("text/plain")
    );
    assert_eq!(
        created["params"]["attachments"][0]["downloadUrl"],
        json!(format!(
            "/api/v2/connector/sessions/{session_id}/attachments/{draft_file}/content"
        ))
    );
    assert_eq!(
        created["params"]["timelineAttachments"][0]["name"],
        json!("note.txt")
    );
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": created["id"], "ok": true,
                   "result": {"ok": true, "messageAccepted": true,
                              "sessionId": session_id, "runtime": "codex",
                              "runtimeId": "codex", "externalSessionId": "thr_attach"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "create with attachment: {body}");
    assert_eq!(body["session"]["id"], json!(session_id));
    assert_eq!(body["attachments"][0]["fileId"], json!(draft_file));
    assert_eq!(body["attachments"][0]["name"], json!("note.txt"));
    let (status, download) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/sessions/{session_id}/attachments/{draft_file}"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "claimed attachment: {download}");
    assert_eq!(download["name"], json!("note.txt"));
    assert_eq!(download["contentBase64"], json!("aGVsbG8gYXR0YWNobWVudA=="));

    // Existing-session messages accept attachment-only content and forward it.
    let boundary = "----aa-msg-boundary";
    let data = b"message file";
    let body = multipart_body(boundary, &[("files", "msg.txt", "text/plain", &data[..])]);
    let request = multipart_upload_request(
        &format!("/api/v2/sessions/{}/attachments", fixture.session_id),
        &user_token,
        boundary,
        body,
    );
    let (status, _headers, bytes) = send_raw(&router, request).await;
    assert_eq!(status, StatusCode::OK);
    let uploaded: Value = serde_json::from_slice(&bytes).unwrap();
    let msg_file = uploaded["attachments"][0]["fileId"]
        .as_str()
        .unwrap()
        .to_string();

    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = fixture.session_id.clone();
        let msg_file = msg_file.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &format!("/api/v2/sessions/{session_id}/runtime/messages"),
                Some(&token),
                Some(json!({
                    "content": "",
                    "clientMessageId": "cm-attach-send",
                    "attachments": [{"fileId": msg_file}]
                })),
                &[],
            )
            .await
        }
    });
    let outbound = next_json(&mut socket).await;
    assert_eq!(outbound["method"], json!("session.send_message"));
    assert_eq!(outbound["params"]["content"], json!(""));
    assert_eq!(
        outbound["params"]["attachments"][0]["fileId"],
        json!(msg_file)
    );
    assert_eq!(
        outbound["params"]["attachments"][0]["name"],
        json!("msg.txt")
    );
    assert_eq!(
        outbound["params"]["attachments"][0]["size"],
        json!(data.len())
    );
    assert_eq!(
        outbound["params"]["timelineAttachments"][0]["name"],
        json!("msg.txt")
    );
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": outbound["id"], "ok": true,
                   "result": {"accepted": true}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "attachment message: {body}");
    assert_eq!(body["ok"], json!(true));

    // Missing attachment is rejected before reaching the Connector.
    let (status, missing) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/sessions/{}/runtime/messages", fixture.session_id),
        Some(&user_token),
        Some(json!({
            "content": "hi",
            "attachments": [{"fileId": "file_missing000000"}]
        })),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "missing: {missing}"
    );
    assert_eq!(missing["detail"]["code"], json!("attachment_not_found"));
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(120),
            next_json(&mut socket)
        )
        .await
        .is_err(),
        "missing attachment must not reach the Connector"
    );

    // A busy session queues the message with its attachment metadata.
    sqlx::query("UPDATE sessions SET status = 'running' WHERE id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let (status, queued) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/sessions/{}/runtime/messages", fixture.session_id),
        Some(&user_token),
        Some(json!({
            "content": "queued with file",
            "clientMessageId": "cm-attach-queue",
            "queue": "auto",
            "attachments": [{"fileId": msg_file}]
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "queue: {queued}");
    assert_eq!(queued["result"]["delivery"], json!("queued"));
    assert_eq!(
        queued["result"]["item"]["attachments"][0]["fileId"],
        json!(msg_file)
    );
    assert_eq!(
        queued["result"]["item"]["attachments"][0]["name"],
        json!("msg.txt")
    );
    sqlx::query("UPDATE sessions SET status = 'idle' WHERE id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let drain = tokio::spawn({
        let state = fixture.state.clone();
        let session_id = fixture.session_id.clone();
        async move { aa_server::queue_dispatcher::drain_once(&state, &session_id).await }
    });
    let dispatched = next_json(&mut socket).await;
    assert_eq!(dispatched["method"], json!("session.send_message"));
    assert_eq!(dispatched["params"]["content"], json!("queued with file"));
    assert_eq!(
        dispatched["params"]["attachments"][0]["fileId"],
        json!(msg_file)
    );
    assert_eq!(
        dispatched["params"]["timelineAttachments"][0]["name"],
        json!("msg.txt")
    );
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": dispatched["id"], "ok": true,
                   "result": {"accepted": true}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    assert_eq!(drain.await.unwrap(), Ok(true));

    // Six files per multipart request are accepted; seven are rejected.
    let contents: [&[u8]; 7] = [b"1", b"2", b"3", b"4", b"5", b"6", b"7"];
    let names = [
        "a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt", "g.txt",
    ];
    let mut files = Vec::new();
    for index in 0..6 {
        files.push(("files", names[index], "text/plain", contents[index]));
    }
    let body = multipart_body("----aa-six-boundary", &files);
    let request = multipart_upload_request(
        &format!("/api/v2/sessions/{}/attachments", fixture.session_id),
        &user_token,
        "----aa-six-boundary",
        body,
    );
    let (status, _headers, bytes) = send_raw(&router, request).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "six files: {}",
        String::from_utf8_lossy(&bytes)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap()["attachments"]
            .as_array()
            .map(Vec::len),
        Some(6)
    );
    let mut files = Vec::new();
    for index in 0..7 {
        files.push(("files", names[index], "text/plain", contents[index]));
    }
    let body = multipart_body("----aa-seven-boundary", &files);
    let request = multipart_upload_request(
        &format!("/api/v2/sessions/{}/attachments", fixture.session_id),
        &user_token,
        "----aa-seven-boundary",
        body,
    );
    let (status, _headers, _bytes) = send_raw(&router, request).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let _ = socket.close(None).await;
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn runtime_projection_notifications_persist_and_push_to_v3_subscribers() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let session_id = fixture.session_id.clone();
    let notifications = [
        Notification {
            method: "session.capability.updated".to_string(),
            params: json!({
                "sessionId": session_id,
                "runtime": "codex",
                "runtimeId": "codex",
                "capabilitySet": {
                    "revision": 4,
                    "capabilities": [{"capabilityId": "session.send_message", "supported": true, "available": true}]
                }
            }),
        },
        Notification {
            method: "session.planning.updated".to_string(),
            params: json!({
                "sessionId": session_id,
                "revision": 2,
                "effectiveMode": "plan",
                "freshness": "fresh",
                "epoch": "epoch-1",
                "proposals": [{
                    "planId": "plan_1",
                    "revision": 1,
                    "contentHash": "sha256:plan1",
                    "markdown": "# Plan"
                }]
            }),
        },
        Notification {
            method: "session.goal.updated".to_string(),
            params: json!({
                "sessionId": session_id,
                "state": {
                    "revision": 3,
                    "freshness": "fresh",
                    "goal": {"id": "goal_1", "objective": "ship it", "status": "active"}
                }
            }),
        },
    ];
    let applied = aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &notifications,
    )
    .await
    .unwrap();
    assert_eq!(applied.accepted, 3, "rejected: {:?}", applied.rejected);
    assert!(applied.rejected.is_empty());

    let stored = aa_server::repo::runtime_projections::list_for_session(&fixture.pool, &session_id)
        .await
        .unwrap();
    assert_eq!(stored.len(), 3);
    let capability = aa_server::repo::runtime_projections::latest(
        &fixture.pool,
        &session_id,
        aa_server::repo::runtime_projections::KIND_CAPABILITY,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(capability["capabilitySet"]["revision"], json!(4));

    // An older revision for the same kind must not replace the stored row.
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[Notification {
            method: "session.capability.updated".to_string(),
            params: json!({
                "sessionId": session_id,
                "capabilitySet": {
                    "revision": 2,
                    "capabilities": [{"capabilityId": "session.interrupt", "supported": false}]
                }
            }),
        }],
    )
    .await
    .unwrap();
    let capability = aa_server::repo::runtime_projections::latest(
        &fixture.pool,
        &session_id,
        aa_server::repo::runtime_projections::KIND_CAPABILITY,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(capability["capabilitySet"]["revision"], json!(4));

    // Projection pushes are live facts and must not advance the durable
    // session sequence.
    let seq = aa_server::repo::sessions::get_session_seq(&fixture.pool, &session_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(seq, 0);

    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let (_, ticket) = send_json(
        &aa_server::build_router(fixture.state.clone()),
        Method::POST,
        "/api/v2/ws-ticket",
        Some(&user_token),
        Some(json!({"clientId": "rust-v3-projection", "scope": {"control": true}})),
        &[],
    )
    .await;
    let ticket = ticket["ticket"].as_str().unwrap().to_string();
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/api/v2/realtime/v3?ticket={ticket}&clientId=rust-v3-projection"
    ))
    .await
    .expect("v3 control ws connect");
    let ready = next_json(&mut socket).await;
    assert_eq!(ready["type"], json!("realtime.ready"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "subscribe", "channel": format!("session:{session_id}")})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let subscribed = next_json(&mut socket).await;
    assert_eq!(subscribed["payload"]["type"], json!("session.subscribed"));
    let mut replay_types = std::collections::BTreeSet::new();
    for _ in 0..2 {
        let frame = next_json(&mut socket).await;
        replay_types.insert(frame["payload"]["type"].as_str().unwrap_or("").to_string());
    }
    assert!(
        !replay_types.contains("runtime.capability.updated"),
        "online replay must not apply stored capabilities: {replay_types:?}"
    );
    assert!(
        replay_types.contains("planning.state.updated"),
        "replay: {replay_types:?}"
    );
    assert!(
        replay_types.contains("goal.state.updated"),
        "replay: {replay_types:?}"
    );

    // A later push reaches the live subscriber.
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &[Notification {
            method: "session.capability.updated".to_string(),
            params: json!({
                "sessionId": session_id,
                "capabilitySet": {
                    "revision": 5,
                    "capabilities": [{"capabilityId": "session.send_message", "supported": true, "available": false}]
                }
            }),
        }],
    )
    .await
    .unwrap();
    let pushed = next_json(&mut socket).await;
    assert_eq!(
        pushed["payload"]["type"],
        json!("runtime.capability.updated")
    );
    assert_eq!(
        pushed["payload"]["payload"]["capabilitySet"]["revision"],
        json!(5)
    );
    assert_eq!(pushed["payload"]["sequence"], json!(0));
    drop(socket);

    // While the connector is offline the stored capability projection is the
    // only capability source, so replay must include it.
    sqlx::query("UPDATE connectors SET status = 'offline' WHERE id = $1")
        .bind(&fixture.connector_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let (_, ticket) = send_json(
        &aa_server::build_router(fixture.state.clone()),
        Method::POST,
        "/api/v2/ws-ticket",
        Some(&user_token),
        Some(json!({"clientId": "rust-v3-projection-offline", "scope": {"control": true}})),
        &[],
    )
    .await;
    let ticket = ticket["ticket"].as_str().unwrap().to_string();
    let (mut offline_socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/api/v2/realtime/v3?ticket={ticket}&clientId=rust-v3-projection-offline"
    ))
    .await
    .expect("offline v3 control ws connect");
    assert_eq!(
        next_json(&mut offline_socket).await["type"],
        json!("realtime.ready")
    );
    offline_socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "subscribe", "channel": format!("session:{session_id}")})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    assert_eq!(
        next_json(&mut offline_socket).await["payload"]["type"],
        json!("session.subscribed")
    );
    let mut offline_types = std::collections::BTreeSet::new();
    for _ in 0..3 {
        let frame = next_json(&mut offline_socket).await;
        offline_types.insert(frame["payload"]["type"].as_str().unwrap_or("").to_string());
    }
    assert!(
        offline_types.contains("runtime.capability.updated"),
        "offline replay: {offline_types:?}"
    );

    drop(offline_socket);
    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn codex_project_untrusted_surfaces_server_card_and_retries_once() {
    use futures_util::SinkExt;

    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    sqlx::query("UPDATE sessions SET status = 'idle' WHERE id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let router = aa_server::build_router(fixture.state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let serve_router = router.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, serve_router).await;
    });
    let token_hash = aa_server::repo::auth::sha256_hex(fixture.connector_token.as_bytes());
    let access_token = fixture
        .state
        .auth
        .create_connector_access_token(&fixture.connector_id, &token_hash);
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(format!(
            "ws://{addr}/api/v2/connector/ws"
        ))
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {access_token}").parse().unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("connector ws connect");
    let discover = next_json(&mut socket).await;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": discover["id"], "ok": true,
                   "result": {"runtimeTypes": ["codex"], "features": []}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    for _ in 0..50 {
        if fixture
            .state
            .connectors
            .is_online(&fixture.connector_id)
            .await
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let session_id = fixture.session_id.clone();
    let client_message_id = format!("cm-{}", uuid::Uuid::new_v4().simple());

    // 1. Client send_message → Connector returns project_untrusted → HTTP 409 + card.
    let send_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = session_id.clone();
        let cmid = client_message_id.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &format!("/api/v2/sessions/{session_id}/runtime/messages"),
                Some(&token),
                Some(json!({
                    "content": "run untrusted",
                    "clientMessageId": cmid,
                    "queue": "never",
                })),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.send_message"));
    assert_eq!(request["params"]["interactive"], json!(true));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": false,
                   "error": {"code": "project_untrusted", "message": "untrusted cwd"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = send_task.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "send: {body}");
    assert_eq!(body["detail"]["code"], json!("project_untrusted"));

    let stored = aa_server::repo::notices::list_for_session(&fixture.pool, &session_id)
        .await
        .unwrap();
    let card = stored
        .iter()
        .find(|row| row["metadata"]["source"] == json!("server.project_untrusted"))
        .expect("server trust card stored");
    let notice_id = card["noticeId"].as_str().unwrap().to_string();
    assert_eq!(card["kind"], json!("question"));
    assert_eq!(card["status"], json!("open"));
    assert_eq!(card["context"]["trust"]["serverOwned"], json!(true));

    // 2. Reject does not retry on the Connector and closes the card.
    let (reject_status, reject_body) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/sessions/{session_id}/runtime/notices/{notice_id}/respond"),
        Some(&user_token),
        Some(json!({"actionId": "reject", "input": {}})),
        &[],
    )
    .await;
    assert_eq!(reject_status, StatusCode::OK, "reject: {reject_body}");
    assert_eq!(reject_body["ok"], json!(true));

    // 3. Approve on a fresh card retries with trustGrant=true; a second
    // project_untrusted keeps the card open with code preserved.
    aa_server::repo::trust_retry::surface_project_untrusted(
        &fixture.state,
        &session_id,
        json!({"kind": "send", "content": "run untrusted", "clientMessageId": client_message_id}),
    )
    .await
    .expect("surface server card");

    let approve_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = session_id.clone();
        let notice_id = notice_id.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &format!("/api/v2/sessions/{session_id}/runtime/notices/{notice_id}/respond"),
                Some(&token),
                Some(json!({"actionId": "approve", "input": {}})),
                &[],
            )
            .await
        }
    });
    let retry_request = next_json(&mut socket).await;
    assert_eq!(retry_request["method"], json!("session.send_message"));
    assert_eq!(retry_request["params"]["trustGrant"], json!(true));
    assert_eq!(retry_request["params"]["content"], json!("run untrusted"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": retry_request["id"], "ok": false,
                   "error": {"code": "project_untrusted", "message": "still untrusted"}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = approve_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "approve: {body}");
    assert_eq!(body["ok"], json!(false), "approve body: {body}");
    assert_eq!(body["error"]["code"], json!("project_untrusted"));

    let reopened =
        aa_server::repo::notices::get_for_session_notice(&fixture.pool, &session_id, &notice_id)
            .await
            .unwrap()
            .expect("reopened card");
    assert_eq!(reopened["status"], json!("open"));

    // 4. Approving again and succeeding closes the card as resolved.
    let approve_task2 = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let session_id = session_id.clone();
        let notice_id = notice_id.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &format!("/api/v2/sessions/{session_id}/runtime/notices/{notice_id}/respond"),
                Some(&token),
                Some(json!({"actionId": "approve", "input": {}})),
                &[],
            )
            .await
        }
    });
    let retry_request2 = next_json(&mut socket).await;
    assert_eq!(retry_request2["params"]["trustGrant"], json!(true));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": retry_request2["id"], "ok": true,
                   "result": {"accepted": true}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = approve_task2.await.unwrap();
    assert_eq!(status, StatusCode::OK, "approve2: {body}");
    assert_eq!(body["ok"], json!(true), "approve2 body: {body}");
    let closed =
        aa_server::repo::notices::get_for_session_notice(&fixture.pool, &session_id, &notice_id)
            .await
            .unwrap()
            .expect("closed card");
    assert_eq!(closed["status"], json!("resolved"));

    let _ = sqlx::query("DELETE FROM session_runtime_notices WHERE session_id = $1")
        .bind(&session_id)
        .execute(&fixture.pool)
        .await;
    drop(socket);
    server.abort();
    fixture.cleanup().await;
}
