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

#[tokio::test]
async fn websocket_dashboard_and_session_streams() {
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

    // Mint a dashboard ticket through the public endpoint.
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
        Some(json!({"clientId": "rust-test", "scope": {"dashboard": true}})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ticket: {ticket}");
    let dashboard_ticket = ticket["ticket"].as_str().unwrap();

    let (mut dashboard, _) = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/api/v2/dashboard/ws?ticket={dashboard_ticket}&mode=delta-v1"
    ))
    .await
    .expect("dashboard ws connect");
    let snapshot = next_json(&mut dashboard).await;
    assert_eq!(snapshot["type"], json!("dashboard.snapshot"));
    assert_eq!(snapshot["dashboardProtocol"], json!("delta-v1"));
    assert_eq!(snapshot["revision"], json!(1));
    assert!(snapshot["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|session| session["id"] == json!(fixture.session_id)));

    let notifications = vec![timeline_sync(
        &fixture.session_id,
        vec![timeline_item(
            &fixture.session_id,
            "ws-item",
            1,
            "user",
            "streamed",
            "sha256:ws1",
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
    let delta = next_json(&mut dashboard).await;
    assert_eq!(delta["type"], json!("dashboard.delta"));
    assert_eq!(delta["revision"], json!(2));
    assert!(delta["sessionsUpsert"]
        .as_array()
        .unwrap()
        .iter()
        .any(|session| session["id"] == json!(fixture.session_id)));
    drop(dashboard);

    // Session-scoped stream.
    let (status, session_ticket) = send_json(
        &router,
        Method::POST,
        "/api/v2/ws-ticket",
        Some(&user_token),
        Some(json!({
            "clientId": "rust-test",
            "scope": {"sessionId": fixture.session_id}
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "session ticket: {session_ticket}");
    let session_ticket = session_ticket["ticket"].as_str().unwrap();
    let (mut session_socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/api/v2/sessions/{}/ws?ticket={session_ticket}",
        fixture.session_id
    ))
    .await
    .expect("session ws connect");
    let subscribed = next_json(&mut session_socket).await;
    assert_eq!(subscribed["type"], json!("session.subscribed"));
    assert_eq!(subscribed["sequence"], json!(1));

    let next_notification = vec![timeline_sync(
        &fixture.session_id,
        vec![timeline_item(
            &fixture.session_id,
            "ws-item-2",
            2,
            "assistant",
            "second",
            "sha256:ws2",
        )],
        false,
    )];
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &next_notification,
    )
    .await
    .unwrap();
    let event = next_json(&mut session_socket).await;
    assert_eq!(event["type"], json!("timeline.item_created"));
    assert_eq!(event["sequence"], json!(2));
    assert_eq!(event["payload"]["item"]["id"], json!("ws-item-2"));
    drop(session_socket);

    server.abort();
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
    let desktop_descriptor = json!({
        "runtimeType": "antigravity-desktop",
        "displayName": "Antigravity Desktop (Bridge)",
        "description": "test desktop bridge runtime",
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
                    "runtimeTypes": [descriptor, desktop_descriptor],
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
    let desktop = stored
        .iter()
        .find(|item| item["runtimeType"] == json!("antigravity-desktop"))
        .expect("antigravity-desktop runtime type was not persisted");
    assert_eq!(
        desktop["displayName"],
        json!("Antigravity Desktop (Bridge)")
    );
    assert_eq!(desktop["available"], json!(true));
    assert_eq!(desktop["instancePolicy"], json!("multiple"));
    assert_eq!(desktop["maxInstances"], Value::Null);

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
async fn auth_profile_avatar_password_and_mobile_login_round_trip() {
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

    let (status, profile) = send_json(
        &router,
        Method::PUT,
        "/api/v2/auth/me/profile",
        Some(&user_token),
        Some(json!({"displayName": "Renamed"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "profile: {profile}");
    assert_eq!(profile["displayName"], json!("Renamed"));

    let (status, avatar) = send_json(
        &router,
        Method::PUT,
        "/api/v2/auth/me/avatar",
        Some(&user_token),
        Some(json!({"avatar": "data:image/png;base64,aGVsbG8="})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "avatar: {avatar}");
    assert!(avatar["avatar"]
        .as_str()
        .unwrap()
        .starts_with("data:image/png"));
    let (status, cleared) = send_json(
        &router,
        Method::DELETE,
        "/api/v2/auth/me/avatar",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "clear avatar: {cleared}");
    assert!(cleared["avatar"].is_null());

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

    let (status, bound) = send_json(
        &router,
        Method::PUT,
        "/api/v2/auth/me/email",
        Some(&user_token),
        Some(json!({"email": format!("bound_{}@test.local", &fixture.user_id[8..])})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "bind email: {bound}");
    assert_eq!(bound["emailVerified"], json!(true));

    // Mobile QR login: request -> phone scan -> web confirm -> exchange -> refresh.
    let (status, qr) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/mobile-login/qr",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "qr: {qr}");
    let login_token = qr["loginToken"].as_str().unwrap().to_string();
    let (status, premature) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/mobile-login/exchange",
        None,
        Some(json!({"userId": fixture.user_id, "loginToken": login_token})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "premature exchange: {premature}"
    );

    let (status, requested) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/mobile-login/request",
        None,
        Some(json!({"userId": fixture.user_id, "loginToken": login_token, "deviceName": "iPhone"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "request: {requested}");
    assert_eq!(requested["status"], json!("pending_web_confirm"));
    assert_eq!(requested["deviceName"], json!("iPhone"));

    let (status, confirmed) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/mobile-login/confirm",
        Some(&user_token),
        Some(json!({"loginToken": login_token, "approved": true})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "confirm: {confirmed}");
    assert_eq!(confirmed["status"], json!("approved"));

    let (status, exchanged) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/mobile-login/exchange",
        None,
        Some(json!({"userId": fixture.user_id, "loginToken": login_token})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "exchange: {exchanged}");
    assert_eq!(exchanged["auth"]["userId"], json!(fixture.user_id));
    let refresh_token = exchanged["refreshToken"].as_str().unwrap().to_string();
    let (status, auth) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/mobile-login/refresh",
        None,
        Some(json!({"refreshToken": refresh_token})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "refresh: {auth}");
    assert_eq!(auth["userId"], json!(fixture.user_id));

    let _ = sqlx::query("DELETE FROM mobile_login_tokens WHERE user_id = $1")
        .bind(&fixture.user_id)
        .execute(&fixture.pool)
        .await;
    fixture.cleanup().await;
}

#[tokio::test]
async fn auth_register_respects_registration_gate_and_hashes_verifier() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let email = format!("register_{}@test.local", &suffix[..10]);
    let now = aa_server::time::utc_now();

    sqlx::query(
        "INSERT INTO instance_settings (key, value, updated_at) \
         VALUES ('registration_open', 'false', $1) \
         ON CONFLICT (key) DO UPDATE SET value = 'false', updated_at = EXCLUDED.updated_at",
    )
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();

    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/register",
        None,
        Some(json!({"email": email, "displayName": "Closed", "password": "secret"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "closed registration: {body}");

    sqlx::query(
        "UPDATE instance_settings SET value = 'true', updated_at = $1 \
         WHERE key = 'registration_open'",
    )
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();

    let auth = aa_server::auth::AuthConfig::new(SECRET, 1_000);
    let salt = "register-salt";
    let verifier = auth
        .hash_password("verifier-secret", salt)
        .rsplit('$')
        .next()
        .unwrap()
        .to_string();
    let (status, created) = send_json(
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
    assert_eq!(status, StatusCode::OK, "register member: {created}");
    assert_eq!(created["role"], json!("member"));
    let new_id = created["userId"].as_str().unwrap().to_string();

    let (status, duplicate) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/register",
        None,
        Some(json!({"email": email, "displayName": "Dup", "password": "secret"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "duplicate email: {duplicate}");

    let (status, login) = send_json(
        &router,
        Method::POST,
        "/api/v2/auth/login",
        None,
        Some(json!({"email": email, "password": "verifier-secret"})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "login with verifier password: {login}"
    );

    sqlx::query(
        "UPDATE instance_settings SET value = 'false', updated_at = $1 \
         WHERE key = 'registration_open'",
    )
    .bind(aa_server::time::utc_now())
    .execute(&fixture.pool)
    .await
    .unwrap();
    let _ = sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(&new_id)
        .execute(&fixture.pool)
        .await;
    fixture.cleanup().await;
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

fn session_notification(session_id: &str, id: &str, text: &str) -> Notification {
    serde_json::from_value(json!({
        "method": "timeline.sync",
        "params": {
            "sessionId": session_id,
            "complete": false,
            "items": [{
                "id": id,
                "sessionId": session_id,
                "type": "message",
                "status": "done",
                "role": "assistant",
                "content": {"text": text},
                "source": {"runtime": "codex"},
                "orderSeq": 9,
                "revision": 1,
                "contentHash": "sha256:mut",
                "createdAt": "2026-01-01T00:00:00Z",
                "updatedAt": "2026-01-01T00:00:00Z"
            }]
        }
    }))
    .unwrap()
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
async fn admin_settings_and_users_round_trip() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    // Promote the fixture user so admin routes can be exercised.
    sqlx::query("UPDATE users SET role = 'admin' WHERE id = $1")
        .bind(&fixture.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let router = aa_server::build_router(fixture.state.clone());
    let admin_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let now = aa_server::time::utc_now();
    sqlx::query(
        "INSERT INTO instance_settings (key, value, updated_at) VALUES ('registration_open', 'false', $1) \
         ON CONFLICT (key) DO UPDATE SET value = 'false', updated_at = EXCLUDED.updated_at",
    )
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .unwrap();

    let (status, settings) = send_json(
        &router,
        Method::GET,
        "/api/v2/admin/settings",
        Some(&admin_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "get settings: {settings}");
    assert_eq!(settings["registrationOpen"], json!(false));

    let (status, settings) = send_json(
        &router,
        Method::PATCH,
        "/api/v2/admin/settings",
        Some(&admin_token),
        Some(json!({"registrationOpen": true})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "patch settings: {settings}");
    assert_eq!(settings["registrationOpen"], json!(true));

    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let created_email = format!("admin_created_{}@test.local", &suffix[..8]);
    let (status, created) = send_json(
        &router,
        Method::POST,
        "/api/v2/admin/users",
        Some(&admin_token),
        Some(json!({
            "email": created_email,
            "displayName": "Created By Admin",
            "password": "secret",
            "role": "member",
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create user: {created}");
    let created_id = created["userId"].as_str().unwrap().to_string();
    assert_eq!(created["role"], json!("member"));

    let (status, listed) = send_json(
        &router,
        Method::GET,
        "/api/v2/admin/users?limit=1000",
        Some(&admin_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "list users: {listed}");
    assert!(listed["users"]
        .as_array()
        .unwrap()
        .iter()
        .any(|user| user["userId"] == json!(created_id)));
    assert!(listed["total"].as_i64().unwrap() >= 1);

    let (status, disabled) = send_json(
        &router,
        Method::PATCH,
        &format!("/api/v2/admin/users/{created_id}"),
        Some(&admin_token),
        Some(json!({"disabled": true, "displayName": "Disabled User"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "update user: {disabled}");
    assert_eq!(disabled["disabled"], json!(true));
    assert_eq!(disabled["displayName"], json!("Disabled User"));

    let (status, self_disable) = send_json(
        &router,
        Method::PATCH,
        &format!("/api/v2/admin/users/{}", fixture.user_id),
        Some(&admin_token),
        Some(json!({"disabled": true})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "self disable: {self_disable}");

    let (status, _) = send_json(
        &router,
        Method::DELETE,
        &format!("/api/v2/admin/users/{created_id}"),
        Some(&admin_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, no_admin) = send_json(
        &router,
        Method::GET,
        "/api/v2/admin/users",
        Some(
            &fixture
                .state
                .auth
                .create_user_access_token(&fixture.user_id),
        ),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin list: {no_admin}");

    // Restore registration flag after the test so other tests are unaffected.
    sqlx::query(
        "INSERT INTO instance_settings (key, value, updated_at) VALUES ('registration_open', 'false', $1) \
         ON CONFLICT (key) DO UPDATE SET value = 'false', updated_at = EXCLUDED.updated_at",
    )
    .bind(aa_server::time::utc_now())
    .execute(&fixture.pool)
    .await
    .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn announcement_public_and_admin_round_trip() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    sqlx::query("UPDATE users SET role = 'admin' WHERE id = $1")
        .bind(&fixture.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let router = aa_server::build_router(fixture.state.clone());
    let admin_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    sqlx::query("DELETE FROM instance_settings WHERE key = 'public_announcement'")
        .execute(&fixture.pool)
        .await
        .unwrap();

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v2/announcement")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers().get("cache-control").unwrap(), "no-store");
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert!(body["announcement"].is_null());

    let (status, updated) = send_json(
        &router,
        Method::PUT,
        "/api/v2/admin/announcement",
        Some(&admin_token),
        Some(json!({"enabled": true, "markdown": "# Hello"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "update announcement: {updated}");
    assert_eq!(updated["enabled"], json!(true));
    assert!(updated["publishedAt"].is_string());

    let (status, public) = send_json(
        &router,
        Method::GET,
        "/api/v2/announcement",
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(public["announcement"]["markdown"], json!("# Hello"));

    let (status, invalid) = send_json(
        &router,
        Method::PUT,
        "/api/v2/admin/announcement",
        Some(&admin_token),
        Some(json!({"enabled": true, "markdown": "   "})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "blank markdown: {invalid}"
    );

    let (status, _) = send_json(
        &router,
        Method::PUT,
        "/api/v2/admin/announcement",
        Some(&admin_token),
        Some(json!({"enabled": false, "markdown": "# Hello"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, public) = send_json(
        &router,
        Method::GET,
        "/api/v2/announcement",
        None,
        None,
        &[],
    )
    .await;
    assert!(public["announcement"].is_null());

    sqlx::query("DELETE FROM instance_settings WHERE key = 'public_announcement'")
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn pairing_start_claim_poll_round_trip() {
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

    let (status, started) = send_json(
        &router,
        Method::POST,
        "/api/v2/pairing/start",
        None,
        Some(json!({"serverUrl": "https://example.test", "ttlSeconds": 600})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "start pairing: {started}");
    let pairing_id = started["pairingId"].as_str().unwrap().to_string();
    let code = started["code"].as_str().unwrap().to_string();
    assert_eq!(code.len(), 6);

    let (status, polled) = send_json(
        &router,
        Method::POST,
        "/api/v2/pairing/poll",
        None,
        Some(json!({"pairingId": pairing_id})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "poll pending: {polled}");
    assert_eq!(polled["status"], json!("pending"));

    let (status, claimed) = send_json(
        &router,
        Method::POST,
        "/api/v2/pairing/claim",
        Some(&user_token),
        Some(json!({
            "code": code,
            "name": "Paired Connector",
            "serverUrl": "https://example.test",
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "claim pairing: {claimed}");
    assert_eq!(claimed["status"], json!("claimed"));
    let connector_id = claimed["connector"]["id"].as_str().unwrap().to_string();

    let (status, bundle) = send_json(
        &router,
        Method::POST,
        "/api/v2/pairing/poll",
        None,
        Some(json!({"pairingId": pairing_id})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "poll claimed: {bundle}");
    assert_eq!(bundle["status"], json!("claimed"));
    assert_eq!(bundle["config"]["serverUrl"], json!("https://example.test"));
    assert_eq!(bundle["config"]["connectorId"], json!(connector_id));
    assert!(bundle["config"]["connectorToken"]
        .as_str()
        .unwrap()
        .starts_with("cxt_"));

    let (status, consumed) = send_json(
        &router,
        Method::POST,
        "/api/v2/pairing/poll",
        None,
        Some(json!({"pairingId": pairing_id})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "poll consumed: {consumed}");
    assert_eq!(consumed["status"], json!("consumed"));

    let (status, reused) = send_json(
        &router,
        Method::POST,
        "/api/v2/pairing/claim",
        Some(&user_token),
        Some(json!({"code": code, "name": "Again"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "re-claim: {reused}");

    sqlx::query("DELETE FROM pairing_codes WHERE id = $1")
        .bind(&pairing_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM connectors WHERE id = $1")
        .bind(&connector_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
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
async fn tasks_create_patch_link_delete_round_trip() {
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

    let (status, created_project) = send_json(
        &router,
        Method::POST,
        "/api/v2/projects",
        Some(&user_token),
        Some(json!({
            "name": "Task Project",
            "connectorId": fixture.connector_id,
            "workspacePath": "/tmp/task-workspace",
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create project: {created_project}");
    let project_id = created_project["project"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, created) = send_json(
        &router,
        Method::POST,
        "/api/v2/tasks",
        Some(&user_token),
        Some(json!({
            "connectorId": fixture.connector_id,
            "projectId": project_id,
            "runtime": "codex",
            "title": "  Write docs  ",
            "prompt": "Document the Rust server",
            "priority": "high",
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create task: {created}");
    let task_id = created["task"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["task"]["title"], json!("Write docs"));
    assert_eq!(created["task"]["projectName"], json!("Task Project"));
    assert_eq!(created["task"]["runtimeId"], json!("codex"));
    assert_eq!(created["task"]["state"], json!("open"));

    let (status, listed) = send_json(
        &router,
        Method::GET,
        "/api/v2/tasks?state=open",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "list tasks: {listed}");
    assert!(listed["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|task| task["id"] == json!(task_id)));

    let (status, patched) = send_json(
        &router,
        Method::PATCH,
        &format!("/api/v2/tasks/{task_id}"),
        Some(&user_token),
        Some(json!({"state": "done", "priority": "normal"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "patch task: {patched}");
    assert_eq!(patched["task"]["state"], json!("done"));

    let (status, linked) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/tasks/{task_id}/sessions"),
        Some(&user_token),
        Some(json!({"sessionId": fixture.session_id})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "link session: {linked}");
    assert_eq!(linked["task"]["sessionIds"], json!([fixture.session_id]));

    let (status, invalid) = send_json(
        &router,
        Method::PATCH,
        &format!("/api/v2/tasks/{task_id}"),
        Some(&user_token),
        Some(json!({"state": "bogus"})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid state: {invalid}"
    );

    let (status, deleted) = send_json(
        &router,
        Method::DELETE,
        &format!("/api/v2/tasks/{task_id}"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "delete task: {deleted}");
    let (status, _) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/tasks/{task_id}"),
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Remove the project created for this test (no sessions attached to it).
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

    let (status, unarchived) = send_json(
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
    assert_eq!(status, StatusCode::OK, "connector unarchive: {unarchived}");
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
async fn session_shares_create_and_public_read() {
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
    let notifications = vec![
        timeline_sync(
            &fixture.session_id,
            vec![timeline_item(
                &fixture.session_id,
                "share-user",
                1,
                "user",
                "question",
                "sha256:su",
            )],
            false,
        ),
        timeline_sync(
            &fixture.session_id,
            vec![timeline_item(
                &fixture.session_id,
                "share-assistant",
                2,
                "assistant",
                "answer",
                "sha256:sa",
            )],
            false,
        ),
    ];
    aa_server::repo::ingest::ingest_notifications(
        &fixture.pool,
        &fixture.state.hub,
        &fixture.connector_id,
        &fixture.user_id,
        &notifications,
    )
    .await
    .unwrap();

    let (status, created) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/sessions/{}/shares", fixture.session_id),
        Some(&user_token),
        Some(json!({"scope": "message", "itemIds": ["share-assistant"]})),
        &[("host", "example.test")],
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create share: {created}");
    let share_id = created["shareId"].as_str().unwrap().to_string();
    assert_eq!(created["sharePath"], json!(format!("/share/{share_id}")));
    assert_eq!(created["scope"], json!("message"));

    let (status, public) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/public/shares/{share_id}"),
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "public share: {public}");
    assert_eq!(public["shareId"], json!(share_id));
    assert_eq!(public["session"]["id"], json!(fixture.session_id));
    assert_eq!(public["items"].as_array().unwrap().len(), 1);
    assert_eq!(public["items"][0]["id"], json!("share-assistant"));
    assert_eq!(public["items"][0]["content"]["text"], json!("answer"));

    let (status, rejected) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/sessions/{}/shares", fixture.session_id),
        Some(&user_token),
        Some(json!({"scope": "message", "itemIds": ["share-user"]})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "user message share: {rejected}"
    );

    let (status, full) = send_json(
        &router,
        Method::POST,
        &format!("/api/v2/sessions/{}/shares", fixture.session_id),
        Some(&user_token),
        Some(json!({"scope": "session"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "session share: {full}");
    let full_id = full["shareId"].as_str().unwrap().to_string();
    let (status, full_public) = send_json(
        &router,
        Method::GET,
        &format!("/api/v2/public/shares/{full_id}"),
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(full_public["items"].as_array().unwrap().len(), 2);

    let (status, _) = send_json(
        &router,
        Method::GET,
        "/api/v2/public/shares/shr_missing",
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    sqlx::query("DELETE FROM session_shares WHERE session_id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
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

    let display = json!({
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
    });
    let (status, saved) = send_json(
        &router,
        Method::PUT,
        "/api/v2/usage/display",
        Some(&user_token),
        Some(display.clone()),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "save display: {saved}");
    assert_eq!(saved["sidebarLayout"], json!("compact"));

    let (status, invalid) = send_json(
        &router,
        Method::PUT,
        "/api/v2/usage/display",
        Some(&user_token),
        Some(json!({"timeZone": "UTC", "widgets": [{"key": "today"}]})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "bad widgets: {invalid}"
    );

    let (status, group) = send_json(
        &router,
        Method::PUT,
        "/api/v2/usage/group",
        Some(&user_token),
        Some(json!({"key": "work", "deleted": false})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "save group: {group}");

    let (status, channel) = send_json(
        &router,
        Method::PUT,
        "/api/v2/usage/channel",
        Some(&user_token),
        Some(json!({"key": "deepseek", "group": "work"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "save channel: {channel}");
    assert_eq!(channel["group"], json!("work"));

    let (status, missing_group) = send_json(
        &router,
        Method::PUT,
        "/api/v2/usage/channel",
        Some(&user_token),
        Some(json!({"key": "other", "group": "nope"})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "missing group: {missing_group}"
    );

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

    sqlx::query("DELETE FROM goal_event_outbox WHERE session_id = $1")
        .bind(&fixture.session_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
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
async fn admin_service_reports_runtime_and_schema() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let member_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let (status, body) = send_json(
        &router,
        Method::GET,
        "/api/v2/admin/service",
        Some(&member_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "member: {body}");
    sqlx::query("UPDATE users SET role = 'admin' WHERE id = $1")
        .bind(&fixture.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let admin_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let (status, body) = send_json(
        &router,
        Method::GET,
        "/api/v2/admin/service",
        Some(&admin_token),
        None,
        &[("host", "aa.example.test"), ("x-forwarded-proto", "https")],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "service: {body}");
    assert_eq!(body["endpoint"], json!("https://aa.example.test"));
    assert_eq!(body["version"], json!(env!("CARGO_PKG_VERSION")));
    assert_eq!(body["database"], json!("PostgreSQL"));
    // The fixture config carries a URL without a database name, so the
    // sanitized path is null; with a real URL it is `host:port/dbname`.
    assert!(body["databasePath"].is_null());
    let schema = body["databaseSchemaVersion"].as_str().unwrap_or_default();
    assert!(
        !schema.is_empty() && schema != "unknown",
        "schema: {schema}"
    );
    assert_eq!(body["coordination"], json!("postgres-advisory"));
    assert!(body["instanceId"].as_str().is_some_and(|id| !id.is_empty()));
    assert!(body["startedAt"].is_string());
    assert!(body["uptimeSeconds"]
        .as_i64()
        .is_some_and(|value| value >= 0));
    assert!(body["serverTime"].is_string());
    fixture.cleanup().await;
}

#[tokio::test]
async fn legacy_agent_catalog_routes_return_gone() {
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
    let (status, body) = send_json(
        &router,
        Method::GET,
        "/api/v2/agents/codex/model-catalog",
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "unauthenticated: {body}");
    for (runtime, catalog) in [("codex", "model-catalog"), ("dsh", "permission-catalog")] {
        // `claude` and `opencode` were removed and now fail runtime validation.

        let (status, body) = send_json(
            &router,
            Method::GET,
            &format!("/api/v2/agents/{runtime}/{catalog}"),
            Some(&token),
            None,
            &[],
        )
        .await;
        assert_eq!(status, StatusCode::GONE, "{runtime} {catalog}: {body}");
        assert_eq!(body["detail"]["code"], json!("agent_catalog_route_removed"));
        let expected = if catalog == "model-catalog" {
            "model"
        } else {
            "permission"
        };
        assert_eq!(
            body["detail"]["use"],
            json!(format!(
                "/connectors/{{connectorId}}/runtimes/{runtime}/catalogs/{expected}"
            ))
        );
    }
    let (status, _) = send_json(
        &router,
        Method::GET,
        "/api/v2/agents/unknown/model-catalog",
        Some(&token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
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
    let (status, _) = send_json(
        &router,
        Method::PUT,
        "/api/v2/usage/channel",
        Some(&user_token),
        Some(json!({"key": "provider-x", "group": "team-a", "deleted": true})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let late_record = json!({
        "id": "channel-late",
        "tool": "codex",
        "origin": "native",
        "at": "2026-12-16T15:00:00Z",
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
async fn oauth_metadata_and_removed_protocol_capabilities_route() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let router = aa_server::build_router(fixture.state.clone());
    let (status, body) = send_json(
        &router,
        Method::GET,
        "/api/v2/.well-known/oauth-authorization-server",
        None,
        None,
        &[("host", "aa.example.test"), ("x-forwarded-proto", "https")],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "metadata: {body}");
    assert_eq!(body["issuer"], json!("https://aa.example.test"));
    assert_eq!(
        body["authorization_endpoint"],
        json!("https://aa.example.test/api/v2/oauth/authorize")
    );
    assert_eq!(
        body["token_endpoint"],
        json!("https://aa.example.test/api/v2/oauth/token")
    );
    assert_eq!(body["response_types_supported"], json!(["code"]));
    assert_eq!(body["grant_types_supported"], json!(["authorization_code"]));
    assert_eq!(body["code_challenge_methods_supported"], json!(["S256"]));

    let token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let path = format!(
        "/api/v2/connectors/{}/protocol/capabilities",
        fixture.connector_id
    );
    let (status, body) = send_json(&router, Method::GET, &path, None, None, &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "unauthenticated: {body}");
    let (status, body) = send_json(&router, Method::GET, &path, Some(&token), None, &[]).await;
    assert_eq!(status, StatusCode::GONE, "removed route: {body}");
    assert_eq!(
        body["detail"]["code"],
        json!("connector_protocol_capabilities_route_removed")
    );
    assert_eq!(
        body["detail"]["use"],
        json!(format!(
            "/connectors/{}/runtimes/{{runtimeId}}/capabilities",
            fixture.connector_id
        ))
    );
    let (status, body) = send_json(
        &router,
        Method::GET,
        "/api/v2/connectors/conn_missing/protocol/capabilities",
        Some(&token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "missing: {body}");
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
        let path = format!("{base}/tree?cursor=c2");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    answer_capabilities(&mut socket, &[]).await;
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "denied: {body}");
    assert_eq!(body["detail"]["code"], json!("capability_unavailable"));

    // tree with cursor forwards limit 500 + cursor.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/tree?cursor=c2");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    answer_capabilities(&mut socket, &["session.execution_position.read"]).await;
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.tree"));
    assert_eq!(request["params"]["limit"], json!(500));
    assert_eq!(request["params"]["cursor"], json!("c2"));
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type": "response", "id": request["id"], "ok": true,
                   "result": {"items": [], "nextCursor": null}})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "tree: {body}");
    assert_eq!(body["items"], json!([]));

    // position select forwards validated payload.
    let task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("{base}/position");
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({
                    "fileEntriesDigest": "digest-1",
                    "sourceEpoch": "epoch-2",
                    "positionRevision": 7,
                    "leafId": "leaf-3"
                })),
                &[],
            )
            .await
        }
    });
    answer_capabilities(&mut socket, &["session.execution_position.select"]).await;
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.position.select"));
    assert_eq!(request["params"]["positionRevision"], json!(7));
    assert_eq!(request["params"]["leafId"], json!("leaf-3"));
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
    assert_eq!(status, StatusCode::OK, "position: {body}");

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
            format!("{base}/position"),
            json!({"fileEntriesDigest": "d", "sourceEpoch": "e", "positionRevision": -1}),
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
    let (status, body) = send_json(
        &router,
        Method::GET,
        "/api/v2/runtime-workflows/sessions/sess_missing/tree",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "missing session: {body}");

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
    let _ = sqlx::query("DELETE FROM oauth_authorization_codes WHERE user_id = $1")
        .bind(user_id)
        .execute(pool)
        .await;
    let _ = sqlx::query(
        "DELETE FROM oauth_clients WHERE id IN \
         ('agents-anywhere-mobile', 'agents-anywhere-dsh-plugin')",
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
        "/api/v2/oauth/authorize?response_type=code&client_id=agents-anywhere-dsh-plugin\
         &redirect_uri={redirect_uri}&code_challenge={OAUTH_PKCE_CHALLENGE}\
         &code_challenge_method=S256&scope=profile&state=plugin-state"
    );
    let (status, headers, body) = send_get_raw(&router, &path, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "unauth: {body}");
    assert_private_headers(&headers);

    // Invalid challenges and out-of-range plugin ports are 422.
    let bad_challenge = format!(
        "/api/v2/oauth/authorize?response_type=code&client_id=agents-anywhere-dsh-plugin\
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
            "/api/v2/oauth/authorize?response_type=code&client_id=agents-anywhere-dsh-plugin\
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
        "/api/v2/oauth/authorize?response_type=code&client_id=agents-anywhere-dsh-plugin\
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
        ("client_id", "agents-anywhere-dsh-plugin"),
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
        ("client_id", "agents-anywhere-dsh-plugin"),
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
        ("client_id", "agents-anywhere-dsh-plugin"),
        ("redirect_uri", "agents-anywhere://oauth/callback"),
        ("code_verifier", verifier.as_str()),
    ];
    let (status, _, body) = send_form(&router, "/api/v2/oauth/token", &other_client_redirect).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "other redirect: {body}");

    // Wrong grant_type is 422, unknown client is 404.
    let bad_grant = [
        ("grant_type", "refresh_token"),
        ("code", code.as_str()),
        ("client_id", "agents-anywhere-dsh-plugin"),
        ("redirect_uri", redirect_uri),
        ("code_verifier", verifier.as_str()),
    ];
    let (status, _, body) = send_form(&router, "/api/v2/oauth/token", &bad_grant).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "grant: {body}");
    for unknown in ["tokens-anywhere", "agents-anywhere-desktop", "nope"] {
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
        ("client_id", "agents-anywhere-dsh-plugin"),
        ("redirect_uri", redirect_uri),
        ("code_verifier", verifier.as_str()),
    ];
    let (status, headers, body) = send_form(&router, "/api/v2/oauth/token", &good).await;
    assert_eq!(status, StatusCode::OK, "exchange: {body}");
    assert_private_headers(&headers);
    assert_eq!(body["token_type"], json!("Bearer"));
    assert_eq!(body["expires_in"], json!(60 * 60 * 24 * 7));
    assert_eq!(body["scope"], json!("profile"));
    assert_eq!(body["refresh_token"], Value::Null);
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
        "client_id": "agents-anywhere-mobile",
        "redirect_uri": "agents-anywhere://oauth/callback",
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
    missing_state["client_id"] = json!("agents-anywhere-dsh-plugin");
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
        json!("agents-anywhere://oauth/callback?error=access_denied&state=mobile+state")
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
        redirect_url.starts_with("agents-anywhere://oauth/callback?"),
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
        ("client_id", "agents-anywhere-mobile"),
        ("redirect_uri", "agents-anywhere://oauth/callback"),
        ("code_verifier", "short"),
    ];
    let (status, _, body) = send_form(&router, "/api/v2/oauth/token", &short_verifier).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "short verifier: {body}");
    let unknown_code = [
        ("grant_type", "authorization_code"),
        ("code", "not-a-real-code"),
        ("client_id", "agents-anywhere-mobile"),
        ("redirect_uri", "agents-anywhere://oauth/callback"),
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
        ("client_id", "agents-anywhere-mobile"),
        ("redirect_uri", "agents-anywhere://oauth/callback"),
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
         &redirect_uri=agents-anywhere://oauth/callback&code_challenge={OAUTH_PKCE_CHALLENGE}\
         &code_challenge_method=S256&state=s"
    );
    let (status, _, body) = send_get_raw(&router, &unknown_client, Some(&token)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "tokens-anywhere: {body}");
    let unknown_redirect = format!(
        "/api/v2/oauth/authorize?response_type=code&client_id=agents-anywhere-mobile\
         &redirect_uri=http://127.0.0.1:7777/callback&code_challenge={OAUTH_PKCE_CHALLENGE}\
         &code_challenge_method=S256&state=s"
    );
    let (status, _, body) = send_get_raw(&router, &unknown_redirect, Some(&token)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "redirect: {body}");

    cleanup_oauth_rows(&fixture.pool, &fixture.user_id).await;
    fixture.cleanup().await;
}

#[tokio::test]
async fn usage_report_session_export_routes() {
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
    assert_eq!(report["dayHours"].as_array().map(Vec::len), Some(2));
    assert_eq!(report["dayOnly"].as_array().map(Vec::len), Some(0));
    assert_eq!(
        report["rankings"]["models"].as_array().map(Vec::len),
        Some(2)
    );
    assert_eq!(report["rankings"]["tools"][0]["key"], json!("dsh"));
    assert_eq!(report["largestSessions"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        report["largestSessions"][0]["sessionId"],
        json!("session-native")
    );
    assert_eq!(report["options"]["tools"].as_array().map(Vec::len), Some(2));
    assert!(report["peak"].is_array());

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

    // Session report: exact turn grouping and totals.
    let (status, session) = send_json(
        &router,
        Method::GET,
        "/api/v2/usage/session?tool=dsh&sessionId=session-native",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "session: {session}");
    assert_eq!(session["totals"]["calls"], json!(1));
    assert_eq!(session["totals"]["inputTokens"], json!(90));
    assert_eq!(session["totals"]["costCny"], json!("0.00016"));
    assert_eq!(session["turns"].as_array().map(Vec::len), Some(1));
    assert_eq!(session["turns"][0]["turnId"], json!("turn-1"));
    assert_eq!(session["display"]["timeZone"], json!("Asia/Shanghai"));
    let (status, body) = send_json(
        &router,
        Method::GET,
        "/api/v2/usage/session?tool=dsh&tool=codex&sessionId=session-native",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "two tools: {body}"
    );
    let (status, _) = send_json(
        &router,
        Method::GET,
        "/api/v2/usage/session?sessionId=session-native",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Exports: three formats with content types and CSV injection protection.
    let request = Request::builder()
        .method(Method::GET)
        .uri("/api/v2/usage/export?period=all&timeZone=UTC&format=summary-csv")
        .header("authorization", format!("Bearer {user_token}"))
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response
        .headers()
        .get("content-disposition")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("usage-summary.csv")));
    assert!(response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/csv")));
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(text.starts_with("date,inputTokens,outputTokens,"), "{text}");
    assert!(text.contains("2026-12-09,90,20,"), "{text}");

    let request = Request::builder()
        .method(Method::GET)
        .uri("/api/v2/usage/export?period=all&timeZone=UTC&format=calls-csv")
        .header("authorization", format!("Bearer {user_token}"))
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let text = String::from_utf8(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(text.starts_with("id,tool,origin,at,precision,"), "{text}");
    assert!(text.contains("native-event,dsh,native,"), "{text}");
    assert!(
        !text.contains("splitrail-event"),
        "hidden duplicate: {text}"
    );

    let request = Request::builder()
        .method(Method::GET)
        .uri("/api/v2/usage/export?period=all&timeZone=UTC&format=json")
        .header("authorization", format!("Bearer {user_token}"))
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["report"]["totals"]["calls"], json!(2));
    assert_eq!(body["records"].as_array().map(Vec::len), Some(2));
    assert_eq!(body["records"][0]["costCny"], json!("0.00016"));

    // Exports require a format; bad formats and hidden scalar repeats fail.
    let (status, body) = send_json(
        &router,
        Method::GET,
        "/api/v2/usage/export?period=all",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "no format: {body}"
    );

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
async fn session_attachments_upload_download_open_thumb_and_signed_local() {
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

    // Signed local URL works without an Authorization header.
    let signed = aa_server::routes::session_files::signed_local_file_url(
        &fixture.state,
        &fixture.session_id,
        &file_id,
    );
    let request = Request::builder()
        .method(Method::GET)
        .uri(&signed)
        .body(Body::empty())
        .unwrap();
    let (status, _headers, bytes) = send_raw(&router, request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, png);
    let tampered = signed.replace(&file_id, "file_other000000000");
    let request = Request::builder()
        .method(Method::GET)
        .uri(&tampered)
        .body(Body::empty())
        .unwrap();
    let (status, _headers, _bytes) = send_raw(&router, request).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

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
async fn share_attachment_and_connector_attachment_content() {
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

    // Public share attachments are limited to allowedFileIds.
    let share_id = format!("shr_rust_{}", &fixture.session_id[12..]);
    let allowed = serde_json::to_string(&vec![file_id.clone()]).unwrap();
    sqlx::query(
        "INSERT INTO session_shares (id, user_id, session_id, scope, snapshot_json, \
         allowed_file_ids_json, created_at) VALUES ($1, $2, $3, 'session', '{}', $4, $5)",
    )
    .bind(&share_id)
    .bind(&fixture.user_id)
    .bind(&fixture.session_id)
    .bind(&allowed)
    .bind(&created)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let request = Request::builder()
        .method(Method::GET)
        .uri(format!(
            "/api/v2/public/shares/{share_id}/attachments/{file_id}"
        ))
        .body(Body::empty())
        .unwrap();
    let (status, headers, bytes) = send_raw(&router, request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, data);
    assert_eq!(
        headers.get("cache-control").unwrap().to_str().unwrap(),
        "private, max-age=3600"
    );
    assert_eq!(
        headers.get("etag").unwrap().to_str().unwrap(),
        format!("\"{}\"", aa_server::files::sha256_hex(&data))
    );
    let request = Request::builder()
        .method(Method::GET)
        .uri(format!(
            "/api/v2/public/shares/{share_id}/attachments/file_notallowed1"
        ))
        .body(Body::empty())
        .unwrap();
    let (status, _headers, _bytes) = send_raw(&router, request).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    sqlx::query("DELETE FROM session_shares WHERE id = $1")
        .bind(&share_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
async fn connector_fs_routes_forward_paths_preview_tokens_and_transfer_relay() {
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

    // Preview token is single-use and produces a short-lived access token.
    let (status, preview) = send_json(
        &router,
        Method::POST,
        &format!(
            "/api/v2/connectors/{}/fs/preview-token?root=%2Frepo",
            fixture.connector_id
        ),
        Some(&user_token),
        Some(json!({"path": "notes/todo.md"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "preview-token: {preview}");
    let preview_token = preview["previewToken"].as_str().unwrap().to_string();
    assert!(preview["expiresAt"].is_string());
    let (status, session) = send_json(
        &router,
        Method::POST,
        "/api/v2/connectors/fs/preview-session",
        None,
        Some(json!({"previewToken": preview_token})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "preview-session: {session}");
    assert_eq!(session["connectorId"], json!(fixture.connector_id));
    assert_eq!(session["root"], json!("/repo"));
    assert_eq!(session["path"], json!("/repo/notes/todo.md"));
    let access_token = session["previewAccessToken"].as_str().unwrap().to_string();
    let (status, _replay) = send_json(
        &router,
        Method::POST,
        "/api/v2/connectors/fs/preview-session",
        None,
        Some(json!({"previewToken": preview_token})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // preview/readText forwards the signed path without a user header.
    let text_task = tokio::spawn({
        let router = router.clone();
        let access = access_token.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                "/api/v2/connectors/fs/preview/readText",
                None,
                Some(json!({"previewAccessToken": access, "maxBytes": 64})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("fs.readText"));
    assert_eq!(request["params"]["path"], json!("/repo/notes/todo.md"));
    assert_eq!(request["params"]["maxBytes"], json!(64));
    respond(
        &mut socket,
        request["id"].clone(),
        json!({"path": "/repo/notes/todo.md", "name": "todo.md", "size": 8,
               "sha256": "def456", "encoding": "utf-8", "content": "- [ ] hi",
               "truncated": false, "binary": false}),
    )
    .await;
    let (status, body) = text_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "preview readText: {body}");
    assert_eq!(body["content"], json!("- [ ] hi"));
    assert!(body["serverTime"].is_string());

    // fs/write forwards encoding and the optional ifMatch token.
    let if_match = "a".repeat(64);
    let write_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!(
            "/api/v2/connectors/{}/fs/write?root=%2Frepo",
            fixture.connector_id
        );
        let if_match = if_match.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                &path,
                Some(&token),
                Some(json!({"path": "a.txt", "content": "x", "encoding": "utf-8",
                            "ifMatch": if_match})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("fs.writeFile"));
    assert_eq!(request["params"]["path"], json!("/repo/a.txt"));
    assert_eq!(request["params"]["encoding"], json!("utf-8"));
    assert_eq!(request["params"]["ifMatch"], json!(if_match));
    respond(&mut socket, request["id"].clone(), json!({"bytes": 1})).await;
    let (status, body) = write_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "fs/write: {body}");
    assert_eq!(body["ok"], json!(true));

    // preview/read reuses the same transfer flow and appends the access token.
    let preview_read_task = tokio::spawn({
        let router = router.clone();
        let access = access_token.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                "/api/v2/connectors/fs/preview/read",
                None,
                Some(json!({"previewAccessToken": access})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("fs.prepareDownload"));
    respond(
        &mut socket,
        request["id"].clone(),
        json!({"path": "/repo/notes/todo.md", "name": "todo.md", "size": 8,
               "sha256": "def456", "mediaType": "text/markdown"}),
    )
    .await;
    let (status, body) = preview_read_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "preview read: {body}");
    let preview_url = body["result"]["downloadUrl"].as_str().unwrap();
    assert!(preview_url.contains("previewAccessToken="));
    let (status, _) = send_json(
        &router,
        Method::POST,
        "/api/v2/connectors/fs/preview/read",
        None,
        Some(json!({"previewAccessToken": "bogus"})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    server.abort();
    fixture.cleanup().await;
}

async fn workflow_fixture_setup(fixture: &Fixture) -> (String, String, String) {
    // project + runtime instance rows used by the workspace workflow tests.
    let now = aa_server::time::utc_now();
    let project = aa_server::repo::projects::create_project(
        &fixture.pool,
        aa_server::repo::projects::NewProject {
            user_id: &fixture.user_id,
            connector_id: &fixture.connector_id,
            name: "Workflow Project",
            workspace_path: "/repo",
            manually_created: false,
        },
    )
    .await
    .expect("create project");
    sqlx::query(
        "INSERT INTO connector_runtime_types (connector_id, runtime_type, implementation_type, \
         display_name, present, available, discovery_json, defaults_json, capabilities_json, \
         metadata_json, instance_policy, last_discovered_at, created_at, updated_at) \
         VALUES ($1, 'codex', 'codex', 'Codex', 1, 1, '{}', '{}', '{}', '{}', 'single', $2, $2, $2)",
    )
    .bind(&fixture.connector_id)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .expect("insert runtime type");
    let runtime_id = "codex".to_string();
    sqlx::query(
        "INSERT INTO device_runtimes (connector_id, runtime_id, runtime_type, name, name_key, \
         config_json, active, status, created_at, updated_at) \
         VALUES ($1, $2, 'codex', 'Codex', 'codex', '{}', 1, 'running', $3, $3)",
    )
    .bind(&fixture.connector_id)
    .bind(&runtime_id)
    .bind(&now)
    .execute(&fixture.pool)
    .await
    .expect("insert runtime instance");
    (project.id, runtime_id, fixture.connector_id.clone())
}

#[tokio::test]
async fn runtime_workflow_prepare_create_respond_cancel_and_reject() {
    use futures_util::SinkExt;
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool).await;
    let (project_id, runtime_id, connector_id) = workflow_fixture_setup(&fixture).await;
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
    assert_eq!(discover["method"], json!("runtime.discover"));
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

    let capabilities_ok = json!({"capabilitySet": {"capabilities": [
        {"capabilityId": "runtime.workspace.prepare", "supported": true, "available": true, "allowed": true}
    ]}});
    let prepare_path = "/api/v2/runtime-workflows/preparations";
    let prepare_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let body = json!({"connectorId": connector_id, "runtimeId": runtime_id,
                          "projectId": project_id, "clientPreparationId": "prep-client-1"});
        async move {
            send_json(
                &router,
                Method::POST,
                prepare_path,
                Some(&token),
                Some(body),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.capabilities"));
    assert_eq!(request["params"]["runtime"], json!("codex"));
    assert_eq!(request["params"]["runtimeId"], json!("codex"));
    respond(&mut socket, request["id"].clone(), capabilities_ok.clone()).await;
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("workspace.prepare"));
    let preparation_id = request["params"]["preparationId"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(preparation_id.starts_with("prep_"));
    assert_eq!(request["params"]["cwd"], json!("/repo"));
    assert_eq!(request["params"]["projectId"], json!(project_id));
    respond(
        &mut socket,
        request["id"].clone(),
        json!({"phase": "ready", "revision": 1}),
    )
    .await;
    let (status, view) = prepare_task.await.unwrap();
    assert_eq!(status, StatusCode::ACCEPTED, "prepare: {view}");
    assert_eq!(view["protocolVersion"], json!("1.1"));
    assert_eq!(view["id"], json!(preparation_id));
    assert_eq!(view["kind"], json!("preparation"));
    assert_eq!(view["connectorId"], json!(connector_id));
    assert_eq!(view["runtimeId"], json!("codex"));
    assert_eq!(view["projectId"], json!(project_id));
    assert_eq!(view["sessionId"], Value::Null);
    assert_eq!(view["state"]["phase"], json!("ready"));

    // GET without a stored truthy result re-runs workspace.prepare; after the
    // first prepare stored a result it reads through workspace.preparation.get.
    let get_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let path = format!("/api/v2/runtime-workflows/preparation/{preparation_id}");
        async move { send_json(&router, Method::GET, &path, Some(&token), None, &[]).await }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("workspace.preparation.get"));
    assert_eq!(request["params"]["preparationId"], json!(preparation_id));
    respond(
        &mut socket,
        request["id"].clone(),
        json!({"phase": "ready", "revision": 1}),
    )
    .await;
    let (status, got) = get_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "get workflow: {got}");
    assert_eq!(got["id"], json!(preparation_id));

    // Creation: reserve → session row → session.creation.begin.
    use base64::Engine;
    let attachment_bytes = b"hello-attachment".to_vec();
    let attachment_b64 = base64::engine::general_purpose::STANDARD.encode(&attachment_bytes);
    let creation_body = json!({
        "preparationId": preparation_id,
        "createOperationId": "create-op-1",
        "expectedRevision": 2,
        "catalogRevision": 3,
        "selections": {"model": "model-a", "permission": null},
        "clientMessageId": "msg-1",
        "content": "please build it",
        "title": "  Workflow   session  ",
        "attachments": [{
            "fileId": "file_inline001",
            "name": "note.txt",
            "mediaType": "text/plain",
            "size": attachment_bytes.len(),
            "sha256": aa_server::files::sha256_hex(&attachment_bytes),
            "contentBase64": attachment_b64,
        }],
    });
    let creation_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let body = creation_body.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                "/api/v2/runtime-workflows/creations",
                Some(&token),
                Some(body),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("workspace.preparation.reserve"));
    assert_eq!(request["params"]["preparationId"], json!(preparation_id));
    assert_eq!(request["params"]["createOperationId"], json!("create-op-1"));
    assert_eq!(request["params"]["expectedRevision"], json!(2));
    assert_eq!(request["params"]["catalogRevision"], json!(3));
    assert_eq!(request["params"]["selections"]["model"], json!("model-a"));
    let session_id = request["params"]["platformSessionId"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(session_id.starts_with("sess_"));
    respond(
        &mut socket,
        request["id"].clone(),
        json!({"reserved": true}),
    )
    .await;
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.creation.begin"));
    assert_eq!(request["params"]["sessionId"], json!(session_id));
    assert_eq!(request["params"]["content"], json!("please build it"));
    assert_eq!(request["params"]["clientMessageId"], json!("msg-1"));
    assert_eq!(request["params"]["title"], json!("  Workflow   session  "));
    assert_eq!(
        request["params"]["attachments"].as_array().unwrap().len(),
        1
    );
    let attachment_ref = request["params"]["attachments"][0].clone();
    assert!(attachment_ref["fileId"]
        .as_str()
        .unwrap()
        .starts_with("file_"));
    assert_eq!(attachment_ref["name"], json!("note.txt"));
    assert_eq!(attachment_ref["size"], json!(attachment_bytes.len()));
    assert_eq!(
        request["params"]["timelineAttachments"],
        json!([attachment_ref.clone()])
    );
    assert_eq!(request["params"]["selections"]["model"], json!("model-a"));
    assert_eq!(request["params"]["selections"]["permission"], Value::Null);
    respond(
        &mut socket,
        request["id"].clone(),
        json!({"phase": "running", "revision": 1, "platformSessionCreated": true}),
    )
    .await;
    let (status, created) = creation_task.await.unwrap();
    assert_eq!(status, StatusCode::ACCEPTED, "creation: {created}");
    assert_eq!(created["kind"], json!("creation"));
    assert_eq!(created["sessionId"], json!(session_id));
    assert_eq!(created["protocolVersion"], json!("1.1"));
    assert_eq!(created["state"]["phase"], json!("running"));

    // The platform session row carries the selections and cwd from preparation.
    let row = sqlx::query(
        "SELECT project_id, runtime, runtime_id, model_selection_id, permission_selection_id, \
         title, cwd, origin FROM sessions WHERE id = $1",
    )
    .bind(&session_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(
        row.get::<Option<String>, _>("project_id"),
        Some(project_id.clone())
    );
    assert_eq!(row.get::<String, _>("runtime"), "codex");
    assert_eq!(row.get::<String, _>("model_selection_id"), "model-a");
    assert_eq!(
        row.get::<Option<String>, _>("permission_selection_id"),
        None
    );
    assert_eq!(
        row.get::<Option<String>, _>("title"),
        Some("Workflow session".to_string())
    );
    assert_eq!(
        row.get::<Option<String>, _>("cwd"),
        Some("/repo".to_string())
    );
    assert_eq!(row.get::<String, _>("origin"), "platform");

    // The inline attachment was persisted under the same session.
    let stored_file = attachment_ref["fileId"].as_str().unwrap();
    assert!(fixture.state.files.exists(&session_id, stored_file).await);

    // Interaction response forwards the validated payload and returns runtime JSON.
    let response_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let body = json!({
            "interactionId": "int-1",
            "requestRevision": 1,
            "ownerGeneration": "gen-1",
            "responseOperationId": "resp-op-1",
            "actionId": "approve",
            "input": {"choice": "yes"},
        });
        async move {
            send_json(
                &router,
                Method::POST,
                "/api/v2/runtime-workflows/creation/create-op-1/responses",
                Some(&token),
                Some(body),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.creation.respond"));
    assert_eq!(request["params"]["createOperationId"], json!("create-op-1"));
    assert_eq!(request["params"]["interactionId"], json!("int-1"));
    assert_eq!(request["params"]["actionId"], json!("approve"));
    assert_eq!(request["params"]["input"]["choice"], json!("yes"));
    respond(
        &mut socket,
        request["id"].clone(),
        json!({"accepted": true}),
    )
    .await;
    let (status, responded) = response_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "respond: {responded}");
    assert_eq!(responded["accepted"], json!(true));

    // Cancel stores the result and returns the workflow view.
    let cancel_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                "/api/v2/runtime-workflows/creation/create-op-1/cancel",
                Some(&token),
                Some(json!({"operationId": "cancel-op-1"})),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("session.creation.cancel"));
    assert_eq!(request["params"]["createOperationId"], json!("create-op-1"));
    assert_eq!(request["params"]["cancelOperationId"], json!("cancel-op-1"));
    respond(
        &mut socket,
        request["id"].clone(),
        json!({"phase": "cancelled", "revision": 2}),
    )
    .await;
    let (status, cancelled) = cancel_task.await.unwrap();
    assert_eq!(status, StatusCode::OK, "cancel: {cancelled}");
    assert_eq!(cancelled["state"]["phase"], json!("cancelled"));
    assert_eq!(cancelled["id"], json!("create-op-1"));

    // Reservation rejection path: a second creation is explicitly refused.
    let prepare2_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let body = json!({"connectorId": connector_id, "runtimeId": runtime_id,
                          "projectId": project_id, "clientPreparationId": "prep-client-2"});
        async move {
            send_json(
                &router,
                Method::POST,
                prepare_path,
                Some(&token),
                Some(body),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("runtime.capabilities"));
    respond(&mut socket, request["id"].clone(), capabilities_ok.clone()).await;
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("workspace.prepare"));
    let preparation2_id = request["params"]["preparationId"]
        .as_str()
        .unwrap()
        .to_string();
    respond(
        &mut socket,
        request["id"].clone(),
        json!({"phase": "ready", "revision": 1}),
    )
    .await;
    let (status, _view) = prepare2_task.await.unwrap();
    assert_eq!(status, StatusCode::ACCEPTED);

    let reject_body = json!({
        "preparationId": preparation2_id,
        "createOperationId": "create-op-2",
        "expectedRevision": 0,
        "catalogRevision": 0,
        "selections": {},
        "clientMessageId": "msg-2",
        "content": "will be refused",
    });
    let reject_task = tokio::spawn({
        let router = router.clone();
        let token = user_token.clone();
        let body = reject_body.clone();
        async move {
            send_json(
                &router,
                Method::POST,
                "/api/v2/runtime-workflows/creations",
                Some(&token),
                Some(body),
                &[],
            )
            .await
        }
    });
    let request = next_json(&mut socket).await;
    assert_eq!(request["method"], json!("workspace.preparation.reserve"));
    respond(
        &mut socket,
        request["id"].clone(),
        json!({"reserved": false, "failure": {"code": "busy", "message": "busy now"}}),
    )
    .await;
    let (status, rejected) = reject_task.await.unwrap();
    assert_eq!(
        status,
        StatusCode::ACCEPTED,
        "rejected creation: {rejected}"
    );
    assert_eq!(rejected["state"]["phase"], json!("rejected"));
    assert_eq!(rejected["state"]["failure"]["code"], json!("busy"));
    assert_eq!(rejected["state"]["platformSessionCreated"], json!(false));
    assert_eq!(rejected["sessionId"], Value::Null);

    // Rejected creations have no pending interaction and report conflicts on reuse.
    let (status, conflict) = send_json(
        &router,
        Method::POST,
        "/api/v2/runtime-workflows/creation/create-op-2/responses",
        Some(&user_token),
        Some(
            json!({"interactionId": "i", "requestRevision": 0, "ownerGeneration": "g",
                    "responseOperationId": "r", "actionId": "a"}),
        ),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "responses on rejected: {conflict}"
    );
    assert_eq!(conflict["detail"]["code"], json!("not_pending"));
    let (status, cancelled_rejected) = send_json(
        &router,
        Method::POST,
        "/api/v2/runtime-workflows/creation/create-op-2/cancel",
        Some(&user_token),
        Some(json!({"operationId": "cancel-2"})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "cancel rejected: {cancelled_rejected}"
    );
    assert_eq!(cancelled_rejected["state"]["phase"], json!("rejected"));

    let mut changed = reject_body.clone();
    changed["content"] = json!("different content");
    let (status, mismatch) = send_json(
        &router,
        Method::POST,
        "/api/v2/runtime-workflows/creations",
        Some(&user_token),
        Some(changed),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "identity mismatch: {mismatch}"
    );
    assert_eq!(mismatch["detail"]["code"], json!("operation_conflict"));

    // Validation rejects unknown fields and unknown kinds.
    let (status, _invalid) = send_json(
        &router,
        Method::POST,
        "/api/v2/runtime-workflows/preparations",
        Some(&user_token),
        Some(json!({"connectorId": connector_id, "runtimeId": runtime_id,
                    "projectId": project_id, "clientPreparationId": "x", "extra": 1})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _invalid_kind) = send_json(
        &router,
        Method::GET,
        "/api/v2/runtime-workflows/other/whatever",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    server.abort();
    fixture.cleanup().await;
}

#[tokio::test]
async fn usage_import_route_and_historical_pricing() {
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

    // Authentication and request-shape rejections.
    let (status, _) = send_json(
        &router,
        Method::POST,
        "/api/v2/usage/import/synthetic",
        None,
        Some(json!({"days": []})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/v2/usage/import/synthetic")
        .header("authorization", format!("Bearer {user_token}"))
        .header("content-type", "text/plain")
        .body(Body::from("{}"))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let (status, _) = send_json(
        &router,
        Method::POST,
        "/api/v2/usage/import/bogus",
        Some(&user_token),
        Some(json!({"days": []})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, invalid_zone) = send_json(
        &router,
        Method::POST,
        "/api/v2/usage/import/synthetic?timeZone=Not%2FAZone",
        Some(&user_token),
        Some(json!({"days": []})),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "zone: {invalid_zone}"
    );
    assert_eq!(
        invalid_zone["detail"],
        json!("invalid JSON or IANA time zone")
    );

    let synthetic = json!({
        "schema": "agents-anywhere/usage-baseline/v1",
        "totalTokens": 46,
        "days": [{
            "date": "2026-02-03",
            "rows": [
                {"model": "example-a", "input": 20, "output": 4, "cached": 12, "calls": 3},
                {"model": "example-b", "input": 8, "output": 2, "cached": 0, "calls": 1}
            ]
        }]
    });
    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v2/usage/import/synthetic",
        Some(&user_token),
        Some(synthetic.clone()),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "import: {body}");
    assert_eq!(body["inserted"], json!(2));
    assert_eq!(body["records"], json!(2));
    assert_eq!(body["notices"], json!([]));
    let row: (String, String, String, String, i64) = sqlx::query_as(
        "SELECT to_char(occurred_at AT TIME ZONE 'UTC', \
                         'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'), \
                source_day::text, origin, tool, input_tokens \
         FROM model_usage_records WHERE user_id = $1 \
           AND event_id = 'synthetic:3f97c3fcc30f7f98e9b5bc482ceea641a41ab42271a310824ac05fb3a8d47039:1'",
    )
    .bind(&fixture.user_id)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(row.0, "2026-02-02T16:00:00Z");
    assert_eq!(row.1, "2026-02-03");
    assert_eq!(row.2, "synthetic");
    assert_eq!(row.3, "dsh");
    assert_eq!(row.4, 20);

    // Repeated import is idempotent and reports parsed counts.
    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v2/usage/import/synthetic",
        Some(&user_token),
        Some(synthetic),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "repeat: {body}");
    assert_eq!(body["inserted"], json!(0));
    assert_eq!(body["records"], json!(2));

    let (status, malformed) = send_json(
        &router,
        Method::POST,
        "/api/v2/usage/import/synthetic",
        Some(&user_token),
        Some(json!({"totalTokens": 1, "days": [{"date": "2026-02-03", "rows": []}]})),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        malformed["detail"],
        json!("synthetic.totalTokens disagrees with the sum of daily rows")
    );

    // First configured price backfills earlier unpriced facts.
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
         WHERE user_id = $1 \
           AND event_id = 'synthetic:3f97c3fcc30f7f98e9b5bc482ceea641a41ab42271a310824ac05fb3a8d47039:1'",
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

    // A second version does not rewrite old facts, but historical imports use
    // the latest configured version regardless of event time.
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

    let ledger = json!({
        "days": {
            "2079-95-20": {
                "date": "2079-95-20",
                "at": "2026-12-10T01:15:00Z",
                "input": 31,
                "output": 12,
                "cacheRead": 8,
                "cacheWrite": 4,
                "reasoning": 2,
                "calls": 5,
                "byProviderModel": {
                    "example-route:example-a": {
                        "input": 27, "output": 10, "cacheRead": 8,
                        "cacheWrite": 4, "reasoning": 2, "calls": 4
                    }
                },
                "sessions": [{
                    "id": "fixture-dsh-session",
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
    });
    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v2/usage/import/dsh-ledger",
        Some(&user_token),
        Some(ledger),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ledger: {body}");
    assert_eq!(body["inserted"], json!(3));
    assert_eq!(body["records"], json!(3));
    assert_eq!(body["notices"].as_array().unwrap().len(), 2);

    let (cost, period, price_id): (String, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT cost_cny::text, price_period, price_id FROM model_usage_records \
         WHERE user_id = $1 \
           AND event_id = 'ledger:40c4f15a5a90fc2ff13ec76a29bfd7592c215eb61a9687c0fd95816d0d9b723c:1'",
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
    // Historical import uses the last version: (20*10 + 8*20 + 7*30) / 1e6
    assert!((numeric - 0.00057).abs() < 1e-12, "cost: {cost}");

    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v2/usage/import/splitrail?timeZone=UTC",
        Some(&user_token),
        Some(json!({
            "projects": [{"id": "example", "paths": ["relative", "/work/example"]}],
            "rows": [{
                "tool": "DeepSeek Harness",
                "timestamp": 1770051600000i64,
                "date": "2026-02-03",
                "session": "DeepSeek Harness:09d0dd884322049556286aa171dfa6fd196d070934c0d9b7eb548c771e3bf8e6",
                "model": "example-a",
                "project": "example",
                "inputTokens": 20,
                "outputTokens": 8,
                "cachedTokens": 7,
                "messages": 3
            }]
        })),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "splitrail: {body}");
    assert_eq!(body["inserted"], json!(1));
    assert_eq!(body["records"], json!(1));
    assert_eq!(body["notices"].as_array().unwrap().len(), 2);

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
async fn message_search_matches_message_text_but_not_tool_output() {
    let Some(pool) = pool().await else {
        eprintln!("skipping: AA_TEST_DATABASE_URL is not set");
        return;
    };
    let fixture = Fixture::new(pool.clone()).await;
    let router = aa_server::build_router(fixture.state.clone());
    let user_token = fixture
        .state
        .auth
        .create_user_access_token(&fixture.user_id);
    let now = aa_server::time::utc_now();
    // A message and a tool result both contain the term. The search index now
    // covers message text only, so tool output must not match.
    for (id, item_type, role, payload) in [
        (
            "msg-search",
            "message",
            "assistant",
            json!({"content": {"text": "the needle is in the message"}}),
        ),
        (
            "tool-search",
            "tool",
            "assistant",
            json!({"content": {"diff": "the needle is in a tool diff"}}),
        ),
    ] {
        sqlx::query(
            "INSERT INTO timeline_items (session_id, id, type, status, role, order_seq, \
             updated_seq, item_time, payload_json) VALUES ($1,$2,$3,'done',$4,1,1,$5,$6)",
        )
        .bind(&fixture.session_id)
        .bind(id)
        .bind(item_type)
        .bind(role)
        .bind(&now)
        .bind(payload.to_string())
        .execute(&pool)
        .await
        .expect("insert search item");
    }

    let (status, body) = send_json(
        &router,
        Method::GET,
        "/api/v2/search?q=needle&types=messages",
        Some(&user_token),
        None,
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "search: {body}");
    let ids: Vec<&str> = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|hit| hit["itemId"].as_str())
        .collect();
    assert!(ids.contains(&"msg-search"), "message hit missing: {body}");
    assert!(
        !ids.contains(&"tool-search"),
        "tool output must not be searched: {body}"
    );

    let index: Option<String> = sqlx::query_scalar(
        "SELECT indexname FROM pg_indexes WHERE indexname = 'idx_timeline_items_message_trgm'",
    )
    .fetch_optional(&pool)
    .await
    .expect("read index");
    assert_eq!(index.as_deref(), Some("idx_timeline_items_message_trgm"));

    fixture.cleanup().await;
}
